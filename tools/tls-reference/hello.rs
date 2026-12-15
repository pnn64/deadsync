//! Compare real ClientHello bytes and server choices with the pinned Rustls client.
// Shared NIST arithmetic is specialized inside each curve module.
#![allow(clippy::duplicate_mod)]
#[cfg(feature = "allocations")]
#[path = "../serial-reference/allocations.rs"]
mod counter;
#[cfg(all(
    not(feature = "allocations"),
    any(windows, all(target_arch = "x86_64", target_os = "linux"))
))]
#[path = "../serial-reference/cycles.rs"]
mod counter;

#[path = "../../crates/deadlib-net/src/tls/hello/mod.rs"]
mod hello;
use hello::{ClientHello, Reply, Resume, Retry, Share};
use rustls::{
    ClientConfig, ClientConnection, Connection, ContentType, ProtocolVersion, RootCertStore,
    ServerConnection,
    crypto::{
        GetRandomFailed, SecureRandom,
        aws_lc_rs::{default_provider, kx_group},
    },
    internal::msgs::{codec::Codec, message::MessagePayload},
};
use std::{cell::Cell, hint::black_box, sync::Arc};

thread_local! {
    static SEED: Cell<u16> = const { Cell::new(0) };
}
#[derive(Debug)]
struct Random;
impl SecureRandom for Random {
    fn fill(&self, out: &mut [u8]) -> Result<(), GetRandomFailed> {
        default_provider().secure_random.fill(out)?;
        if let [a, b] = *out {
            SEED.set(u16::from_be_bytes([a, b]));
        }
        Ok(())
    }
}

fn parsed(input: &[u8]) -> MessagePayload<'_> {
    MessagePayload::new(ContentType::Handshake, ProtocolVersion::TLSv1_3, input).unwrap()
}

fn word(bytes: &[u8]) -> usize {
    u16::from_be_bytes([bytes[0], bytes[1]]) as usize
}

// Recover only the variable inputs (random, session, public keys and ticket)
// from the reference. All other fields and wire lengths come from DeadSync.
fn inputs<'a>(
    input: &'a [u8],
    shares: &'a mut Vec<Share<'a>>,
    dns: Option<&'a str>,
    alpn: &'a hello::Protocols,
    retry: Option<Retry<'a>>,
) -> ClientHello<'a> {
    assert_eq!(input[0], 1);
    let session = &input[39..39 + input[38] as usize];
    let suites = &input[39 + session.len()..];
    let mut exts = &suites[2 + word(suites) + 2 + 2..];
    let mut resume = Resume::Fresh;
    while !exts.is_empty() {
        let n = word(&exts[2..]);
        let data = &exts[4..4 + n];
        match word(exts) {
            51 => {
                let mut entries = &data[2..];
                while !entries.is_empty() {
                    let len = word(&entries[2..]);
                    shares.push(Share {
                        group: word(entries) as u16,
                        key: &entries[4..4 + len],
                    });
                    entries = &entries[4 + len..];
                }
            }
            35 if n > 0 => resume = Resume::Tls12(data),
            41 => {
                let end = 4 + word(&data[2..]);
                let binder = &data[end + 7..];
                resume = Resume::Tls13 {
                    ticket: &data[4..end],
                    age: u32::from_be_bytes(data[end..end + 4].try_into().unwrap()),
                    suite: if binder.len() == 48 { 0x1302 } else { 0x1301 },
                    binder,
                };
            }
            _ => {}
        }
        exts = &exts[4 + n..];
    }
    ClientHello {
        suites: &hello::Suites::DEFAULT,
        random: input[6..38].try_into().unwrap(),
        session,
        seed: SEED.get(),
        dns,
        alpn,
        shares,
        resume,
        retry,
    }
}

fn compare_client(label: &str, input: &[u8], offer: &ClientHello<'_>) {
    let mut out = vec![0; input.len()];
    let encoded = offer.encode(&mut out).unwrap();
    if let Some(i) = input.iter().zip(encoded.iter()).position(|(a, b)| a != b) {
        panic!("{label} byte {i}, expected {} got {}", input[i], encoded[i]);
    }
    assert_eq!(input.len(), encoded.len());
    let MessagePayload::Handshake { parsed, .. } = parsed(input) else {
        panic!()
    };
    // Deserializing clears Rustls's private permutation seed. Time the
    // canonical re-encoding with seed zero on both sides, using warm buffers.
    let mut old = Vec::with_capacity(input.len());
    parsed.encode(&mut old);
    let canonical = ClientHello { seed: 0, ..*offer };
    assert_eq!(canonical.encode(&mut out).unwrap(), old);
    #[cfg(any(windows, all(target_arch = "x86_64", target_os = "linux")))]
    if !label.is_empty() && std::env::args().nth(1).is_some() {
        counter::compare(
            label,
            1024,
            || {
                old.clear();
                black_box(&parsed).encode(&mut old);
                black_box(old.as_slice());
            },
            || {
                black_box(black_box(&canonical).encode(&mut out).unwrap());
            },
        );
    }
}

fn compare_server(label: &str, input: &[u8], offer: &ClientHello<'_>) {
    let decode = |msg| {
        if input[0] == 8 {
            black_box(offer.encrypted(msg).unwrap());
        } else {
            black_box(offer.server(msg).unwrap());
        }
    };
    decode(input);
    drop(parsed(input));
    #[cfg(any(windows, all(target_arch = "x86_64", target_os = "linux")))]
    if !label.is_empty() && std::env::args().nth(1).is_some() {
        counter::compare(
            label,
            2048,
            || {
                black_box(parsed(black_box(input)));
            },
            || decode(black_box(input)),
        );
    }
}

fn send(from: &mut Connection, to: &mut Connection) -> Vec<u8> {
    let mut wire = Vec::new();
    while from.wants_write() {
        assert_ne!(from.write_tls(&mut wire).unwrap(), 0);
    }
    let mut src = wire.as_slice();
    while !src.is_empty() {
        assert_ne!(to.read_tls(&mut src).unwrap(), 0);
        to.process_new_packets().unwrap();
    }
    wire
}

fn first(mut wire: &[u8]) -> &[u8] {
    while wire[0] == 20 {
        wire = &wire[5 + word(&wire[3..])..];
    }
    assert_eq!(wire[0], 22);
    let n = u32::from_be_bytes([0, wire[6], wire[7], wire[8]]) as usize;
    &wire[5..9 + n]
}

mod test_server;
use test_server::server;

fn client() -> ClientConfig {
    let mut roots = RootCertStore::empty();
    roots.add(std::fs::read("ca.der").unwrap().into()).unwrap();
    let mut provider = default_provider();
    provider.secure_random = &Random;
    ClientConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth()
}

fn run(tls12: bool, retry: bool) {
    let mut provider = default_provider();
    if retry {
        provider.kx_groups = vec![kx_group::X25519];
    }
    let server = Arc::new(server(provider, tls12));
    let client = Arc::new(client());
    for resumed in [false, true] {
        let mut c = Connection::Client(
            ClientConnection::new(client.clone(), "localhost".try_into().unwrap()).unwrap(),
        );
        let mut s = Connection::Server(ServerConnection::new(server.clone()).unwrap());
        let ch = send(&mut c, &mut s);
        let sh = send(&mut s, &mut c);
        let mut shares = vec![];
        let none = hello::Protocols::default();
        let mut offer = inputs(first(&ch), &mut shares, Some("localhost"), &none, None);
        if tls12 && resumed && matches!(offer.resume, Resume::Fresh) {
            // Session-ID resumption carries an empty ticket extension, just
            // like a new connection. Only the session cache distinguishes it.
            offer.resume = Resume::Tls12(&[]);
        }
        if !resumed {
            assert_eq!(
                offer.shares.iter().map(|k| k.group).collect::<Vec<_>>(),
                [hello::HYBRID, hello::P384]
            );
        }
        let label = match (tls12, retry, resumed) {
            (false, false, false) => "client_default",
            (false, false, true) => "client_resumed",
            _ => "",
        };
        compare_client(label, first(&ch), &offer);
        let response = first(&sh);
        match offer
            .server(response)
            .unwrap_or_else(|e| panic!("tls12={tls12} retry={retry} resumed={resumed} {e:?}"))
        {
            Reply::Retry(hrr) => {
                assert!(retry && !resumed);
                assert_eq!(hrr.group, Some(hello::X25519));
                compare_server("server_retry", response, &offer);
                let ch2 = send(&mut c, &mut s);
                let sh2 = send(&mut s, &mut c);
                let mut shares = vec![];
                let next = inputs(first(&ch2), &mut shares, offer.dns, &none, Some(hrr));
                assert_eq!(next.seed, offer.seed);
                compare_client("client_retry", first(&ch2), &next);
                compare_server("server_x25519", first(&sh2), &next);
            }
            Reply::Tls13 {
                resumed: accepted,
                share,
                ..
            } => {
                assert_eq!(accepted, resumed);
                if !retry {
                    assert_eq!(share.group, hello::HYBRID);
                    if !resumed {
                        compare_server("server_hybrid", response, &offer);
                    }
                }
            }
            Reply::Tls12 { extensions, .. } => {
                assert!(tls12 && extensions.extended_master_secret);
                if !resumed {
                    compare_server("server_tls12", response, &offer);
                }
            }
        }
        for _ in 0..4 {
            if c.wants_write() {
                send(&mut c, &mut s);
            }
            if s.wants_write() {
                send(&mut s, &mut c);
            }
        }
        assert!(!c.is_handshaking() && !s.is_handshaking());
        assert_eq!(
            c.handshake_kind() == Some(rustls::HandshakeKind::Resumed),
            resumed
        );
    }
}

#[cfg(target_arch = "x86_64")]
mod hello_peer;
#[cfg(target_arch = "x86_64")]
#[allow(dead_code)]
mod local;
// Feed the same isolated ServerHello into the configured client state
// and the local negotiation parser. Each case gets fresh peer state.
fn check_replies() {
    let mut provider = default_provider();
    provider.kx_groups = vec![kx_group::SECP384R1];
    let peer = Arc::new(server(provider, false));
    let client = Arc::new(client());
    for i in 0..14 {
        let mut c = Connection::Client(
            ClientConnection::new(client.clone(), "localhost".try_into().unwrap()).unwrap(),
        );
        let mut s = Connection::Server(ServerConnection::new(peer.clone()).unwrap());
        let ch = send(&mut c, &mut s);
        let mut shares = vec![];
        let none = hello::Protocols::default();
        let offer = inputs(first(&ch), &mut shares, Some("localhost"), &none, None);
        let mut wire = vec![];
        while s.wants_write() {
            s.write_tls(&mut wire).unwrap();
        }
        let mut msg = first(&wire).to_vec();
        let suite = 39 + msg[38] as usize;
        let ext = suite + 3;
        let mut pos = ext + 2;
        let (mut version, mut share) = (0, 0);
        while pos < msg.len() {
            match word(&msg[pos..]) {
                43 => version = pos + 4,
                51 => share = pos + 4,
                _ => {}
            }
            pos += 4 + word(&msg[pos + 2..]);
        }
        assert!(share > 0 && version > 0);
        match i {
            0 => {}
            1 => msg[suite] = 0xff,
            2 => msg[suite + 2] = 1,
            3 => msg[version + 1] = 3,
            4 => msg[share + 1] = 23,
            5 => msg[share + 3] ^= 1,
            6 => msg[ext + 1] ^= 1,
            7 => msg[5] = 1,
            8 => msg.extend([0, 43, 0, 2, 3, 4]),
            9 => msg.extend([0, 41, 0, 2, 0, 0]),
            10 => msg.extend([0, 0, 0, 0]),
            11 => msg.extend([0xfe, 0xff, 0, 0]),
            12 => msg[39] ^= 1,
            13 => msg[5] = 4,
            _ => unreachable!(),
        }
        let n = msg.len() as u16;
        msg[2..4].copy_from_slice(&(n - 4).to_be_bytes());
        if (8..12).contains(&i) {
            msg[ext..ext + 2].copy_from_slice(&(n - ext as u16 - 2).to_be_bytes());
        }
        let mut packet = vec![22, 3, 3];
        packet.extend(n.to_be_bytes());
        packet.extend(&msg);
        assert_eq!(c.read_tls(&mut &packet[..]).unwrap(), packet.len());
        let reference = c.process_new_packets().is_ok();
        let ours = offer.server(&msg).is_ok();
        // Rustls accepts both of these legacy field variants at this
        // stage. Neither change may be normalized out of the transcript.
        assert_eq!(reference, matches!(i, 0 | 12 | 13), "case {i}");
        assert_eq!(ours, reference, "case {i}");
        if i >= 12 {
            let mut rest = &wire[5 + word(&wire[3..])..];
            // An ML-DSA certificate flight can span several read buffers.
            loop {
                assert_ne!(c.read_tls(&mut rest).unwrap(), 0);
                if c.process_new_packets().is_err() {
                    break;
                }
                assert!(!rest.is_empty(), "altered transcript was accepted");
            }
        }
    }
    eprintln!("14 ServerHello negotiation outcomes matched Rustls");
}

mod mldsa_peer;
fn main() {
    if std::env::var_os("REQUIRE_TLS_CANDIDATE").is_some() {
        std::process::exit(2);
    }
    eprintln!("reference=rustls candidate=hello-only");
    let ml = std::path::Path::new("mldsa.id").exists();
    if ml {
        use std::io::Write;
        let id = std::fs::read_to_string("mldsa.id")
            .unwrap()
            .parse()
            .unwrap();
        let (ca, leaf, key) = mldsa_peer::issue(id);
        for (name, data) in [("ca.der", ca), ("leaf.der", leaf), ("key.der", key)] {
            std::fs::File::create_new(name)
                .unwrap()
                .write_all(&data)
                .unwrap();
        }
    }
    check_replies();
    run(false, false);
    run(false, true);
    if !ml {
        run(true, false);
    }
    let mut client = client();
    client.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    let client = Arc::new(client);
    let protocols = hello::Protocols::new(&[b"h2", b"http/1.1"]).unwrap();
    for dns in [None, Some("LoCALhost."), Some("test.example")] {
        for _ in 0..8 {
            let mut c = ClientConnection::new(
                client.clone(),
                dns.unwrap_or("127.0.0.1").try_into().unwrap(),
            )
            .unwrap();
            let mut ch = vec![];
            c.write_tls(&mut ch).unwrap();
            let mut shares = vec![];
            let offer = inputs(first(&ch), &mut shares, dns, &protocols, None);
            compare_client("", first(&ch), &offer);
        }
    }
    #[cfg(target_arch = "x86_64")]
    hello_peer::run();
    let offer = ClientHello {
        suites: &hello::Suites::DEFAULT,
        random: &[0; 32],
        session: &[],
        seed: 0,
        dns: Some("localhost"),
        alpn: &hello::Protocols::new(&[b"http/1.1"]).unwrap(),
        shares: &[],
        resume: Resume::Fresh,
        retry: None,
    };
    compare_server(
        "encrypted_extensions",
        b"\x08\0\0\x11\0\x0f\0\x10\0\x0b\0\x09\x08http/1.1",
        &offer,
    );
    eprintln!("ClientHello and ServerHello checks passed");
}
