use super::hello;
#[allow(dead_code)]
#[path = "../../crates/deadlib-net/src/tls/kdf.rs"]
mod kdf;
#[allow(dead_code)]
#[path = "../../crates/deadlib-net/src/tls/mlkem768/mod.rs"]
mod mlkem768;
#[allow(dead_code, unused_imports)]
#[path = "../../crates/deadlib-net/src/tls/p256/mod.rs"]
mod p256;
#[allow(dead_code)]
#[path = "../../crates/deadlib-net/src/tls/p384/mod.rs"]
mod p384;
#[allow(dead_code)]
#[path = "../../crates/deadlib-net/src/tls/p521/mod.rs"]
mod p521;
#[allow(dead_code)]
#[path = "../../crates/deadlib-net/src/tls/record/mod.rs"]
mod record;
#[allow(dead_code)]
#[path = "../../crates/deadlib-net/src/tls/schedule/mod.rs"]
mod schedule;
#[allow(dead_code)]
#[path = "../../crates/deadlib-net/src/tls/x25519/mod.rs"]
mod x25519;
#[allow(dead_code)]
#[path = "../../crates/deadlib-net/src/tls/x509/mod.rs"]
pub(super) mod x509;

#[path = "../../crates/deadlib-net/src/tls/client/mod.rs"]
pub(super) mod client;
