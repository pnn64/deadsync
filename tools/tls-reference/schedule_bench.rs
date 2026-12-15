//! Rustls keeps its TLS 1.3 key schedule private. Apply its public provider
//! operations to the same captured bytes as the independent implementation.
use crate::{
    counter,
    schedule::{ScheduleHash, Secret, Transcript},
};
use rustls::{
    Tls13CipherSuite,
    crypto::tls13::{HkdfExpander, OkmBlock},
};
use std::hint::black_box;

pub struct Trace<'a, H: ScheduleHash> {
    pub suite: &'static Tls13CipherSuite,
    pub client_hello: &'a [u8],
    pub server_hello: &'a [u8],
    pub shared: &'a [u8],
    pub psk: Option<&'a Secret<H>>,
    pub messages: &'a [u8],
    pub finished: &'a [u8],
    pub nonce: &'a [u8],
}

fn expand(keys: &dyn HkdfExpander, label: &[u8], context: &[u8]) -> OkmBlock {
    keys.expand_block(&[
        &[0, keys.hash_len() as u8],
        &[6 + label.len() as u8],
        b"tls13 ",
        label,
        &[context.len() as u8],
        context,
    ])
}

type Keys<const N: usize> = ([u8; N], [u8; 12]);

// The caller observes every key and IV, plus the client Finished, exporter
// and per-ticket secret. No network I/O or crypto provider setup is timed.
#[derive(Debug, PartialEq)]
struct Output<const N: usize> {
    traffic: [Keys<N>; 4],
    verify: OkmBlockBytes,
    exporter: OkmBlockBytes,
    ticket: OkmBlockBytes,
}
type OkmBlockBytes = [u8; 48];
fn padded(bytes: &[u8]) -> OkmBlockBytes {
    let mut dst = [0; 48];
    dst[..bytes.len()].copy_from_slice(bytes);
    dst
}

impl<H: ScheduleHash> Trace<'_, H> {
    fn keys<const N: usize>(&self, secret: &OkmBlock) -> Keys<N> {
        let e = self.suite.hkdf_provider.expander_for_okm(secret);
        let mut key = [0; N];
        let mut iv = [0; 12];
        e.expand_slice(
            &[&[0, N as u8], &[9], b"tls13 ", b"key", &[0], &[]],
            &mut key,
        )
        .unwrap();
        e.expand_slice(&[&[0, 12], &[8], b"tls13 ", b"iv", &[0], &[]], &mut iv)
            .unwrap();
        (key, iv)
    }
    fn reference<const N: usize>(&self) -> Output<N> {
        let mut t = self.suite.common.hash_provider.start();
        t.update(self.client_hello);
        t.update(self.server_hello);
        let hash = t.fork_finish();
        let k = self.suite.hkdf_provider;
        let early = match self.psk {
            None => k.extract_from_zero_ikm(None),
            Some(psk) => k.extract_from_secret(None, psk.bytes()),
        };
        let salt = expand(&*early, b"derived", H::EMPTY_HASH.as_ref());
        drop(early);
        let hs = k.extract_from_secret(Some(salt.as_ref()), self.shared);
        let ch = expand(&*hs, b"c hs traffic", hash.as_ref());
        let sh = expand(&*hs, b"s hs traffic", hash.as_ref());
        let salt = expand(&*hs, b"derived", H::EMPTY_HASH.as_ref());
        drop(hs);
        let sign = |traffic: &OkmBlock, msg: &[u8]| {
            let key = expand(&*k.expander_for_okm(traffic), b"finished", &[]);
            k.hmac_sign(&key, msg)
        };
        t.update(self.messages);
        let tag = sign(&sh, t.fork_finish().as_ref());
        let diff = tag
            .as_ref()
            .iter()
            .zip(&self.finished[4..])
            .fold(0u8, |d, (a, b)| d | (a ^ b));
        assert_eq!(black_box(diff), 0);
        t.update(self.finished);
        let hash = t.fork_finish();
        let master = k.extract_from_zero_ikm(Some(salt.as_ref()));
        let ca = expand(&*master, b"c ap traffic", hash.as_ref());
        let sa = expand(&*master, b"s ap traffic", hash.as_ref());
        let exp = expand(&*master, b"exp master", hash.as_ref());
        let client = sign(&ch, hash.as_ref());
        t.update(&self.finished[..4]);
        t.update(client.as_ref());
        let res = expand(&*master, b"res master", t.finish().as_ref());
        let ticket = expand(&*k.expander_for_okm(&res), b"resumption", self.nonce);
        Output {
            traffic: [
                self.keys(&ch),
                self.keys(&sh),
                self.keys(&ca),
                self.keys(&sa),
            ],
            verify: padded(client.as_ref()),
            exporter: padded(exp.as_ref()),
            ticket: padded(ticket.as_ref()),
        }
    }

    fn local<const N: usize>(&self) -> Output<N> {
        let keys = |s: &Secret<H>| {
            let material = s.record_keys::<N>();
            (material.key, material.iv)
        };
        let mut t = Transcript::<H>::default();
        t.push(self.client_hello);
        t.push(self.server_hello);
        let mut hs = t.handshake(self.shared, self.psk);
        let ch = keys(&hs.client);
        let sh = keys(&hs.server);
        hs.transcript.push(self.messages);
        let app = hs.verify(&self.finished[4..], &[]).unwrap();
        Output {
            traffic: [ch, sh, keys(&app.client), keys(&app.server)],
            verify: padded(app.client_finished.as_ref()),
            exporter: padded(app.exporter.bytes()),
            ticket: padded(app.ticket(self.nonce).unwrap().bytes()),
        }
    }

    pub fn check<const N: usize>(&self) {
        assert_eq!(self.finished.len(), H::LEN + 4);
        assert_eq!(self.reference::<N>(), self.local::<N>());
        if std::env::args().nth(1).is_none() {
            return;
        }
        let name = format!("sha{}", H::LEN * 8);
        let mode = if self.psk.is_some() {
            "resumed"
        } else {
            "full"
        };
        counter::compare(
            &format!("{name}_{mode}"),
            32,
            || {
                black_box(black_box(self).reference::<N>());
            },
            || {
                black_box(black_box(self).local::<N>());
            },
        );
        if let Some(psk) = self.psk {
            // Timed separately from the resumed schedule, which starts
            // with a complete ClientHello after the binder is inserted.
            let prefix = &self.client_hello[..self.client_hello.len() - 3 - H::LEN];
            let k = self.suite.hkdf_provider;
            let reference = || {
                let early = k.extract_from_secret(None, black_box(psk.bytes()));
                let binder = expand(&*early, b"res binder", H::EMPTY_HASH.as_ref());
                let key = expand(&*k.expander_for_okm(&binder), b"finished", &[]);
                let hash = self.suite.common.hash_provider.hash(black_box(prefix));
                k.hmac_sign(&key, hash.as_ref())
            };
            let local = || {
                let mut t = Transcript::<H>::default();
                t.push(black_box(prefix));
                black_box(psk).binder(&t)
            };
            assert_eq!(reference().as_ref(), local().as_ref());
            counter::compare(
                &format!("{name}_binder"),
                128,
                || {
                    black_box(reference());
                },
                || {
                    black_box(local());
                },
            );
            return;
        }
        let parts = [
            self.client_hello,
            self.server_hello,
            self.messages,
            self.finished,
        ];
        counter::compare(
            &format!("{name}_transcript"),
            192,
            || {
                let mut t = self.suite.common.hash_provider.start();
                for p in black_box(parts) {
                    t.update(p);
                    black_box(t.fork_finish());
                }
            },
            || {
                let mut t = Transcript::<H>::default();
                for p in black_box(parts) {
                    t.push(p);
                    black_box(t.hash());
                }
            },
        );
        let mut t = Transcript::<H>::default();
        t.push(self.client_hello);
        t.push(self.server_hello);
        let mut h = t.handshake(self.shared, None);
        h.transcript.push(self.messages);
        let app = h.verify(&self.finished[4..], &[]).unwrap();
        let mut old = OkmBlock::new(app.client.bytes());
        let mut new = Some(app.client);
        let k = self.suite.hkdf_provider;
        counter::compare(
            &format!("{name}_update"),
            256,
            || {
                old = expand(&*k.expander_for_okm(&old), b"traffic upd", &[]);
                black_box(self.keys::<N>(&old));
            },
            || {
                let next = new.take().unwrap().update();
                black_box(next.record_keys::<N>());
                new = Some(next);
            },
        );
        assert_eq!(old.as_ref(), new.unwrap().bytes());
    }
}
