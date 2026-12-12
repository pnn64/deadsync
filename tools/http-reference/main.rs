#[cfg(feature = "allocations")]
mod allocations;
#[cfg(feature = "allocations")]
use allocations::compare;
#[cfg(not(feature = "allocations"))]
mod cycles;
#[cfg(not(feature = "allocations"))]
use cycles::compare;
use std::{
    hint::black_box,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    sync::Arc,
    time::Duration,
};
const CERT: &[u8] = include_bytes!("server.der");

fn serve<S: Read + Write>(stream: S) {
    let mut stream = BufReader::new(stream);
    let mut request = String::new();
    let mut data = Vec::new();
    let mut response = Vec::new();
    while {
        request.clear();
        stream.read_line(&mut request).unwrap_or(0) > 0
    } {
        loop {
            let start = request.len();
            if stream.read_line(&mut request).unwrap_or(0) == 0 {
                return;
            }
            if &request[start..] == "\r\n" {
                break;
            }
        }
        let len = request
            .lines()
            .find_map(|s| {
                s.split_once(':')
                    .filter(|(k, _)| k.eq_ignore_ascii_case("content-length"))
                    .map(|(_, v)| v.trim().parse::<usize>().unwrap())
            })
            .unwrap_or(0);
        data.resize(len, 0);
        stream.read_exact(&mut data).unwrap();
        let path = request.split_whitespace().nth(1).unwrap();
        response.clear();
        let mut headers = "";
        let mut status = "200 OK";
        let result = match path {
            "/chunk" => {
                response.extend_from_slice(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\ntest\r\n3\r\n123\r\n0\r\n\r\n");
                &[][..]
            }
            "/stream" => {
                let gz = include_bytes!("body.gz");
                write!(response, "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Encoding: gzip\r\n\r\n").unwrap();
                for chunk in gz.chunks(31) {
                    write!(response, "{:x}\r\n", chunk.len()).unwrap();
                    response.extend_from_slice(chunk);
                    response.extend_from_slice(b"\r\n");
                }
                response.extend_from_slice(b"0\r\n\r\n");
                &[][..]
            }
            "/gzip" => {
                headers = "Content-Encoding: gzip\r\n";
                &include_bytes!("body.gz")[..]
            }
            p if p.starts_with("/query") => p.as_bytes(),
            "/range" => {
                let head = request.to_ascii_lowercase();
                assert!(
                    head.contains("range: bytes=8-") && head.contains("accept-encoding: identity")
                );
                status = "206 Partial Content";
                headers = "Content-Range: bytes 8-262151/262152\r\n";
                &[7u8; 262144][..]
            }
            "/redirect" => {
                status = "302 Found";
                headers = "Location: /ok\r\n";
                b"turn"
            }
            "/login" => {
                headers = "Set-Cookie: session=fixture; Path=/; HttpOnly\r\n";
                b"ok"
            }
            "/conditional" => {
                status = "304 Not Modified";
                b""
            }
            "/retry" => {
                status = "307 Temporary Redirect";
                headers = "Location: /ok\r\n";
                b""
            }
            "/missing" => {
                status = "404 Not Found";
                b""
            }
            "/echo" | "/form" => &data[..],
            "/cookie" => {
                assert!(
                    request
                        .to_ascii_lowercase()
                        .contains("cookie: session=fixture")
                );
                b"cookie"
            }
            _ => br#"{"ok":true}"#,
        };
        if response.is_empty() {
            write!(
                response,
                "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nETag: abc\r\n\r\n",
                result.len()
            )
            .unwrap();
            response.extend_from_slice(result);
        }
        if stream
            .get_mut()
            .write_all(&response)
            .and_then(|_| stream.get_mut().flush())
            .is_err()
        {
            break;
        }
    }
}

fn server(tls: bool) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!(
        "{}://{}",
        if tls { "https" } else { "http" },
        listener.local_addr().unwrap()
    );
    let config = Arc::new(
        rustls::ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(
                vec![CERT.to_vec().into()],
                rustls::pki_types::PrivatePkcs8KeyDer::from(include_bytes!("key.der").to_vec())
                    .into(),
            )
            .unwrap(),
    );
    std::thread::spawn(move || {
        for socket in listener.incoming() {
            let tcp = socket.unwrap();
            tcp.set_nodelay(true).unwrap();
            let config = config.clone();
            std::thread::spawn(move || {
                if tls {
                    serve(rustls::StreamOwned::new(
                        rustls::ServerConnection::new(config).unwrap(),
                        tcp,
                    ));
                } else {
                    serve(tcp)
                }
            });
        }
    });
    url
}

fn reference() -> ureq::Agent {
    let roots = ureq::tls::RootCerts::new_with_certs(&[ureq::tls::Certificate::from_der(CERT)]);
    ureq::Agent::config_builder()
        .user_agent("DeadSync/test")
        .timeout_global(Some(Duration::from_secs(10)))
        .tls_config(ureq::tls::TlsConfig::builder().root_certs(roots).build())
        .build()
        .into()
}
#[cfg(feature = "baseline")]
use reference as native;
#[cfg(not(feature = "baseline"))]
fn native() -> deadlib_net::HttpAgent {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(CERT.to_vec().into()).unwrap();
    let tls = rustls::ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    deadlib_net::HttpAgent::config_builder()
        .user_agent("DeadSync/test")
        .timeout_global(Some(Duration::from_secs(10)))
        .tls_config(Arc::new(tls))
        .build()
}

macro_rules! run {
    ($agent:expr,$case:expr,$url:expr) => {{
        let r = match $case {
            "post" => $agent
                .post($url)
                .header("Content-Type", "application/json")
                .send(br#"{"ok":true}"#.as_slice()),
            "form" => $agent
                .post($url)
                .send_form([("user", "a+b c"), ("xs", "%?&")]),
            "range" => $agent
                .get($url)
                .header("Accept-Encoding", "identity")
                .header("Range", "bytes=8-")
                .call(),
            "conditional" => $agent.get($url).header("If-None-Match", "abc").call(),
            "query" => $agent
                .get($url)
                .query("player", "Alice + Bob")
                .query("page", "1")
                .call(),
            _ => $agent.get($url).call(),
        };
        let res = r.unwrap();
        let status = res.status().as_u16();
        if matches!($case, "stream" | "gzip") {
            assert!(res.headers().get("content-encoding").is_none());
            assert!(res.headers().get("content-length").is_none());
            assert!(res.body().content_length().is_none());
        }
        black_box(res.headers().get("etag").and_then(|v| v.to_str().ok()));
        if matches!($case, "range" | "stream") {
            let mut reader = res.into_body().into_reader();
            let mut bytes = [0u8; 65536];
            let mut len = 0;
            loop {
                let n = reader.read(&mut bytes).unwrap();
                if n == 0 {
                    break;
                }
                black_box(&bytes[..n]);
                len += n;
            }
            assert_eq!(len, if $case == "stream" { 65536 } else { 262144 });
            (status, Vec::new())
        } else {
            (status, res.into_body().read_to_vec().unwrap())
        }
    }};
}
fn main() {
    #[cfg(feature = "allocations")]
    println!("label,side,n,calls,bytes,reallocs,growth,live,peak");
    #[cfg(not(feature = "allocations"))]
    println!("label,pair,n,old_cycles,new_cycles,old_ns,new_ns");
    let plain = server(false);
    let secure = server(true);
    let old = reference();
    let new = native();
    let missing = format!("{plain}/missing");
    assert_eq!(
        old.get(&missing).call().err().unwrap().to_string(),
        new.get(&missing).call().err().unwrap().to_string()
    );
    let retry = format!("{plain}/retry");
    assert_eq!(
        old.post(&retry).send("score").err().unwrap().to_string(),
        new.post(&retry).send("score").err().unwrap().to_string()
    );
    // Default trust must reject our self-signed fixture.
    #[cfg(not(feature = "baseline"))]
    assert!(
        deadlib_net::HttpAgent::config_builder()
            .build()
            .get(&secure)
            .call()
            .is_err()
    );
    for (name, path, n) in [
        ("get", "/ok", 128),
        ("query", "/query", 128),
        ("post", "/echo", 128),
        ("form", "/form", 128),
        ("chunk", "/chunk", 128),
        ("gzip", "/gzip", 48),
        ("stream", "/stream", 48),
        ("range", "/range", 16),
        ("conditional", "/conditional", 128),
        ("redirect", "/redirect", 64),
        ("login", "/login", 64),
        ("cookie", "/cookie", 96),
        ("https", "/ok", 96),
    ] {
        let url = format!("{}{path}", if name == "https" { &secure } else { &plain });
        let a = run!(old, name, &url);
        let b = run!(new, name, &url);
        assert_eq!(a, b, "{name}");
        if name == "query" {
            assert_eq!(a.1, b"/query?player=Alice%20%2B%20Bob&page=1");
        }
        if name == "stream" || name == "gzip" {
            let exact = b"0123456789abcdef".repeat(4096);
            assert_eq!(
                old.get(&url)
                    .call()
                    .unwrap()
                    .into_body()
                    .read_to_vec()
                    .unwrap(),
                exact
            );
            assert_eq!(
                new.get(&url)
                    .call()
                    .unwrap()
                    .into_body()
                    .read_to_vec()
                    .unwrap(),
                exact
            );
        }
        compare(
            name,
            n,
            || {
                black_box(run!(old, name, &url));
            },
            || {
                black_box(run!(new, name, &url));
            },
        );
    }
}
