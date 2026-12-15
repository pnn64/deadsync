use super::*;
use std::io::{BufRead, BufReader};
use std::net::{TcpListener, TcpStream};
use std::thread;

fn agent() -> HttpAgent {
    let mut config = Config::default().timeout_global(Some(Duration::from_secs(3)));
    config.proxy = None;
    config.build()
}

fn fixture(server: impl FnOnce(TcpListener) + Send + 'static) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    (url, thread::spawn(move || server(listener)))
}

fn request(tcp: &TcpStream) -> String {
    tcp.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    let mut reader = BufReader::new(tcp);
    let mut head = String::new();
    while !head.ends_with("\r\n\r\n") {
        assert_ne!(reader.read_line(&mut head).unwrap(), 0);
    }
    let n = head
        .lines()
        .find_map(|s| s.strip_prefix("content-length: "))
        .unwrap_or("0")
        .parse()
        .unwrap();
    let mut data = vec![0; n];
    reader.read_exact(&mut data).unwrap();
    head.push_str(str::from_utf8(&data).unwrap());
    head
}

#[test]
fn login_redirect_reuses_connection_and_scopes_credentials() {
    let (url, peer) = fixture(|listener| {
        let (mut tcp, _) = listener.accept().unwrap();
        let req = request(&tcp);
        assert!(req.starts_with("POST /shop/login HTTP/1.1"));
        assert!(req.ends_with("name=a+b%2Bc&x=%3F%26"));
        tcp.write_all(b"HTTP/1.1 302 Found\r\nLocation: ../items/list\r\nSet-Cookie: id=value; Path=/items; HttpOnly\r\nSet-Cookie: priv=x; Secure; Path=/\r\nSet-Cookie: other=y\r\nContent-Length: 4\r\n\r\nturn").unwrap();
        let req = request(&tcp);
        assert!(req.starts_with("GET /items/list HTTP/1.1"));
        assert!(req.contains("cookie: id=value\r\n"));
        assert!(!req.to_ascii_lowercase().contains("authorization:"));
        tcp.write_all(b"HTTP/1.1 200 OK\r\nSet-Cookie: id=deleted; Max-Age=0; Path=/items\r\nContent-Length: 0\r\n\r\n").unwrap();
        assert!(!request(&tcp).contains("cookie:"));
        tcp.write_all(b"HTTP/1.1 304 Not Modified\r\nETag: t\r\nContent-Length: 25\r\n\r\n")
            .unwrap();
    });
    let agent = agent();
    let res = agent
        .post(format!("{url}/shop/login"))
        .header("Authorization", "Bearer fixture")
        .send_form([("name", "a b+c"), ("x", "?&")])
        .unwrap();
    assert!(res.status().is_success());
    let res = agent.get(format!("{url}/items/list")).call().unwrap();
    assert_eq!(res.status().as_u16(), 304);
    assert_eq!(res.headers().get("etag").unwrap().to_str().unwrap(), "t");
    assert!(res.into_body().read_to_vec().unwrap().is_empty());
    peer.join().unwrap();
}

#[test]
fn fragmented_chunks_trailers_and_limits() {
    let (url, peer) = fixture(|listener| {
        let (mut tcp, _) = listener.accept().unwrap();
        assert!(request(&tcp).starts_with("GET /a?x=1&q=%2B%20%2F%3D%27 HTTP/1.1"));
        for &b in b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2;ext=y\r\nab\r\n3\r\ncde\r\n0\r\nX-End: yes\r\n\r\n"{
            tcp.write_all(&[b]).unwrap();
        }
        request(&tcp);
        tcp.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\nabcdef")
            .unwrap();
    });
    let agent = agent();
    let mut body = agent
        .get(format!("{url}/a?x=1"))
        .query("q", "+ /='")
        .call()
        .unwrap()
        .into_body();
    assert_eq!(body.content_length(), None);
    assert_eq!(body.read_limited(5).unwrap(), b"abcde");
    let mut body = agent.get(url).call().unwrap().into_body();
    assert!(matches!(body.read_limited(5), Err(Error::Limit(5))));
    peer.join().unwrap();
}

fn reply(bytes: &'static [u8]) -> (String, thread::JoinHandle<()>) {
    fixture(move |listener| {
        let (mut tcp, _) = listener.accept().unwrap();
        request(&tcp);
        tcp.write_all(bytes).unwrap();
    })
}
#[test]
fn status_override_and_text_replacement() {
    const RESPONSE: &[u8] = b"HTTP/1.1 404 Not Found\r\nContent-Length: 3\r\n\r\na\xffb";
    let (url, peer) = reply(RESPONSE);
    assert!(matches!(
        agent().get(url).call(),
        Err(Error::StatusCode(404))
    ));
    peer.join().unwrap();
    let (url, peer) = reply(RESPONSE);
    let res = agent().get(url).http_status_as_error(false).call().unwrap();
    assert_eq!(res.status().as_u16(), 404);
    assert_eq!(res.into_body().read_to_string().unwrap(), "a?b");
    peer.join().unwrap();
}

#[test]
fn reject_bad_framing_and_partial_bodies() {
    for bytes in [
        &b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\n\r\nabc"[..],
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nA\r\nabc",
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nz\r\n",
        b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\nContent-Length: 2\r\n\r\naa",
    ] {
        let (url, peer) = reply(bytes);
        assert!(
            agent()
                .get(url)
                .call()
                .and_then(|r| r.into_body().read_to_vec())
                .is_err()
        );
        peer.join().unwrap();
    }
    assert!(
        agent()
            .get("http://localhost/")
            .header("test", "a\r\nb: injected")
            .call()
            .is_err()
    );
}

#[test]
fn idle_body_obeys_stall_timeout() {
    let (url, peer) = fixture(|listener| {
        let (mut tcp, _) = listener.accept().unwrap();
        request(&tcp);
        tcp.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\n\r\n")
            .unwrap();
        let _ = tcp.read(&mut [0]);
    });
    let mut body = agent()
        .get(url)
        .timeout_per_read(Some(Duration::from_millis(100)))
        .call()
        .unwrap()
        .into_body();
    let err = body.read_to_vec().unwrap_err();
    assert_eq!(err.to_string(), "timeout: per read");
    assert_eq!(crate::error_from_http(err), crate::NetworkError::Timeout);
    drop(body);
    peer.join().unwrap();
}

#[test]
fn cookie_scope_and_expiry() {
    let mut jar = cookie::Jar::default();
    let page = Endpoint::parse("https://a.example.test/path/page", false).unwrap();
    jar.store(page, "id=gone; Expires=Thu, 01 Jan 1970 00:00:00 GMT");
    jar.store(page, "id=good; Domain=example.test; Secure");
    jar.store(page, "id=bad; Domain=unrelated.test");
    for (url, send) in [
        ("https://b.example.test/path", true),
        ("https://example.test/paths", false),
        ("http://a.example.test/path/", false),
        ("https://otherexample.test/path/", false),
    ] {
        let mut out = vec![];
        jar.append(Endpoint::parse(url, false).unwrap(), &mut out);
        assert_eq!(
            out,
            if send {
                &b"cookie: id=good\r\n"[..]
            } else {
                b""
            }
        );
    }
}

#[test]
fn chunked_gzip_returns_connection_only_after_trailers() {
    let (url, peer) = fixture(|listener| {
        let (mut tcp, _) = listener.accept().unwrap();
        request(&tcp);
        tcp.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Encoding: gzip\r\n\r\n17\r\n").unwrap();
        // One gzip member containing "abc".
        tcp.write_all(&[
            31, 139, 8, 0, 0, 0, 0, 0, 0, 3, 75, 76, 74, 6, 0, 194, 65, 36, 53, 3, 0, 0, 0,
        ])
        .unwrap();
        tcp.write_all(b"\r\n0\r\nX-Checksum: end\r\n\r\n").unwrap();
        request(&tcp);
        tcp.write_all(b"HTTP/1.1 204 No Content\r\n\r\n").unwrap();
    });
    let agent = agent();
    let mut res = agent.get(&url).call().unwrap();
    assert!(res.headers().get("content-encoding").is_none());
    assert_eq!(res.body_mut().read_to_vec().unwrap(), b"abc");
    assert_eq!(agent.get(url).call().unwrap().status().as_u16(), 204);
    peer.join().unwrap();
}

#[test]
fn put_sends_its_body_under_put() {
    let (url, peer) = fixture(|listener| {
        let (mut tcp, _) = listener.accept().unwrap();
        let req = request(&tcp);
        assert!(req.starts_with("PUT /upload?sig=x HTTP/1.1"), "{req}");
        assert!(req.contains("content-length: 5\r\n"));
        assert!(req.ends_with("bytes"));
        tcp.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
            .unwrap();
    });
    let res = agent()
        .put(format!("{url}/upload?sig=x"))
        .send("bytes")
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    peer.join().unwrap();
}

#[test]
fn redirects_never_replay_a_post_body() {
    let (url, peer) =
        reply(b"HTTP/1.1 307 Temporary Redirect\r\nLocation: /again\r\nContent-Length: 0\r\n\r\n");
    let err = agent().post(url).send("score").err().unwrap();
    assert_eq!(err.to_string(), "redirect failed");
    peer.join().unwrap();
}
