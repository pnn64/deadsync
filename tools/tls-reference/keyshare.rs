//! Exercise TLS 1.2 server key exchange decoding and authentication.
use super::*;
use rustls::{
    NamedGroup,
    crypto::{
        ActiveKeyExchange, SharedSecret, SupportedKxGroup,
        aws_lc_rs::{
            default_provider,
            kx_group::{SECP256R1, SECP384R1, X25519},
        },
    },
};

// Let the local server sign the test parameter bytes normally. Keep its
// real exchange to process any client key exchange sent before the alert.
#[derive(Debug, Clone, Copy)]
pub(super) struct Group {
    base: &'static dyn SupportedKxGroup,
    announced: u16,
    public: &'static [u8],
}
struct Exchange(Group, Box<dyn ActiveKeyExchange>);
impl SupportedKxGroup for Group {
    fn name(&self) -> NamedGroup {
        self.base.name()
    }
    fn start(&self) -> Result<Box<dyn ActiveKeyExchange>, rustls::Error> {
        Ok(Box::new(Exchange(*self, self.base.start()?)))
    }
}
impl ActiveKeyExchange for Exchange {
    fn pub_key(&self) -> &[u8] {
        self.0.public
    }
    fn group(&self) -> NamedGroup {
        self.0.announced.into()
    }
    fn complete(self: Box<Self>, key: &[u8]) -> Result<SharedSecret, rustls::Error> {
        self.1.complete(key)
    }
}

pub(super) static X_ZERO: Group = Group {
    base: X25519,
    announced: 29,
    public: &[0; 32],
};
pub(super) static P256_BAD: Group = Group {
    base: SECP256R1,
    announced: 23,
    public: &[4; 65],
};
pub(super) static P384_BAD: Group = Group {
    base: SECP384R1,
    announced: 24,
    public: &[4; 97],
};
pub(super) static UNSUPPORTED: Group = Group {
    base: X25519,
    announced: 0xfefe,
    public: &[1; 32],
};

pub(super) fn peer(group: &'static dyn SupportedKxGroup) -> Arc<ServerConfig> {
    let mut provider = default_provider();
    provider.kx_groups = vec![group];
    server_with_provider(&version::TLS12, provider)
}

pub(super) fn check(ca: &'static [u8]) {
    static X_SHORT: Group = Group {
        public: &[1; 31],
        ..X_ZERO
    };
    static X_LONG: Group = Group {
        public: &[1; 33],
        ..X_ZERO
    };
    static P256_SHORT: Group = Group {
        public: &[4; 32],
        ..P256_BAD
    };
    static P384_SHORT: Group = Group {
        public: &[4; 48],
        ..P384_BAD
    };
    static P521: Group = Group {
        announced: 25,
        ..UNSUPPORTED
    };
    static HYBRID: Group = Group {
        announced: 0x11ec,
        ..UNSUPPORTED
    };
    let old = Reference::new(Some(ca), false);
    let new = Candidate::new(Some(ca), false);
    let mut count = 0;
    let mut compare = |case: &str, cfg: &Arc<ServerConfig>| {
        for limit in [16384, 7] {
            let a = auth::observe_exchange(&old, cfg, limit, "localhost");
            let b = auth::observe_exchange(&new, cfg, limit, "localhost");
            assert_eq!(a.0.succeeded(), case.starts_with("valid_"), "{case} {a:?}");
            assert_eq!(a, b, "{case} limit={limit}");
            count += 1;
        }
    };
    for (name, group) in [
        ("valid_x", X25519),
        ("valid_p256", SECP256R1),
        ("valid_p384", SECP384R1),
    ] {
        compare(name, &peer(group));
    }
    for (name, group) in [
        ("x_zero", &X_ZERO),
        ("x_short", &X_SHORT),
        ("x_long", &X_LONG),
        ("p256_bad", &P256_BAD),
        ("p256_short", &P256_SHORT),
        ("p384_bad", &P384_BAD),
        ("p384_short", &P384_SHORT),
        ("unknown", &UNSUPPORTED),
        ("p521", &P521),
        ("hybrid", &HYBRID),
    ] {
        compare(name, &peer(group));
    }
    let cfg = peer(X25519);
    for (case, data) in [
        ("empty", &[][..]),
        ("only_type", &[3]),
        ("partial_group", &[3, 0]),
        ("no_point_len", &[3, 0, 29]),
        ("no_point", &[3, 0, 29, 1]),
        ("short_point", &[3, 0, 29, 255, 1, 2]),
        ("empty_point", &[3, 0, 29, 0, 4, 3, 0, 0]),
        ("explicit", &[1, 0, 29, 1, 2, 4, 3, 0, 0]),
        ("other_type", &[255, 0, 29, 1, 1, 4, 3, 0, 0]),
        ("unknown_missing_sig", &[3, 255, 255, 1, 1]),
        (
            "unknown_wrong_family",
            &[3, 255, 255, 1, 1, 0xff, 0xff, 0, 0],
        ),
    ] {
        flight::with_exchange(data, || compare(case, &cfg));
    }
    let bad = proofs::peer(
        &peer(&UNSUPPORTED),
        proofs::Proof::Changed,
        vec![std::fs::read("leaf.der").unwrap()],
    );
    compare("unknown_bad_sig", &bad);
    for (name, body) in [("done", &[1][..]), ("done_long", &[0; 16])] {
        flight::with_body(14, body, || compare(name, &cfg));
    }
    flight::with_body(14, &[1], || compare("bad_sig_done", &bad));
    let untrusted = certificates::peer(&cfg, vec![vec![0]]);
    flight::with_body(14, &[1], || compare("bad_cert_done", &untrusted));
    flight::with_exchange(&[3], || compare("bad_cert_malformed", &untrusted));
    assert_eq!(count, 60);
    eprintln!("{count} key share checks passed");
}
