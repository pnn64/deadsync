//! Run via run.py. The standard suite uses a local test peer.
mod alerts;
mod alpn;
mod auth;
mod certificates;
mod certwire;
mod checks;
mod client;
mod coalesced;
mod configuration;
mod duplex;
mod empty_io;
mod encrypted;
mod failed;
mod finished;
mod flight;
mod hints;
mod keyshare;
mod keyshare13;
mod peer;
mod pending;
mod post;
mod proofs;
mod protected_io;
mod renewal;
mod requests;
mod roots;
mod tickets;
mod updates;
mod writes;

#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
mod bench;

use client::{Candidate, Client, Reference};
use peer::*;
use rustls::{ServerConfig, version};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::Arc;
use std::time::Duration;

fn main() {
    static CA: std::sync::LazyLock<Vec<u8>> =
        std::sync::LazyLock::new(|| std::fs::read("ca.der").unwrap());
    let ca = CA.as_slice();
    let mode = std::env::args().nth(1);
    if mode.as_deref() == Some("proxy-child") {
        return checks::proxy_child(ca);
    }
    let control = std::any::TypeId::of::<Reference>() == std::any::TypeId::of::<Candidate>();
    if control && std::env::var_os("REQUIRE_TLS_CANDIDATE").is_some() {
        eprintln!("Control build. No independent candidate has been installed.");
        std::process::exit(2);
    }
    eprintln!(
        "reference={} candidate={} control={control}",
        std::any::type_name::<Reference>(),
        std::any::type_name::<Candidate>()
    );
    if let Some(side) = mode.as_deref().and_then(|s| s.strip_prefix("--stateless-")) {
        return keyshare13::retry::stateless(
            ca,
            side,
            std::env::args().nth(2).unwrap().parse().unwrap(),
        );
    }
    if mode.is_none() {
        keyshare13::suites::check(ca);
        configuration::clock::check(ca);
        configuration::roots::check(ca);
        failed::zero_hello();
        failed::initial();
        checks::entropy_failures();
        checks::first_io(&Reference::new(None, false));
        checks::first_io(&Candidate::new(None, false));
        eprintln!("7 first I/O comparisons passed");
        if std::env::var_os("DEADSYNC_TEST_BOUNDS").is_some() {
            keyshare13::bounds::check(ca);
        }
        if std::env::var_os("DEADSYNC_TEST_MISPLACED").is_some() {
            keyshare13::misplaced::check(ca);
        }
        if std::env::var_os("DEADSYNC_TEST_ORDERING").is_some() {
            keyshare13::ordering::check(ca);
        }
        if std::env::var_os("DEADSYNC_TEST_POST").is_some() {
            post::check(ca);
        }
        if std::env::var_os("DEADSYNC_TEST_CCS").is_some() {
            keyshare13::resumption::ccs::check(ca);
        }
        if std::env::var_os("DEADSYNC_TEST_RESUMPTION").is_some() {
            keyshare13::resumption::check(ca);
        }
        if std::env::var_os("DEADSYNC_TEST_ENCRYPTED").is_some() {
            encrypted::check(ca);
        }
        if std::env::var_os("DEADSYNC_TEST_NEGOTIATION").is_some() {
            keyshare13::negotiation::check();
        }
        if std::env::var_os("DEADSYNC_TEST_SELECTION").is_some() {
            keyshare13::selection::check(ca);
        }
        if std::env::var_os("DEADSYNC_TEST_RETRY").is_some() {
            keyshare13::retry::check();
        }
        if std::path::Path::new("reversed.der").exists() {
            proofs::check(ca);
        }
        if std::env::var_os("DEADSYNC_TEST_FINISHED").is_some() {
            finished::check(ca);
        }
        if std::env::var_os("DEADSYNC_TEST_CERTWIRE").is_some() {
            certwire::check(ca);
        }
        if std::env::var_os("DEADSYNC_TEST_REQUESTS").is_some() {
            requests::check(ca);
        }
        if std::env::var_os("DEADSYNC_TEST_KEYSHARE").is_some() {
            keyshare::check(ca);
            keyshare13::check();
        }
        proofs::schemes(ca);
        certificates::check(ca);
        alerts::initial();
        alpn::check(ca);
        auth::check(ca);
        hints::check(ca);
        renewal::check(ca);
        if std::env::var_os("DEADSYNC_TEST_HOSTS").is_some() {
            hints::hosts(ca);
        }
    }
    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    if std::env::args().nth(2).as_deref() == Some("alerts") {
        return alerts::measure();
    }
    for (name, version) in [("tls12", &version::TLS12), ("tls13", &version::TLS13)] {
        let config = server(version);
        if mode.is_none() {
            checks::interrupted_hellos(ca, &config, false);
            if name == "tls13" {
                let retry = hints::peer(rustls::crypto::aws_lc_rs::kx_group::X25519, 0);
                checks::interrupted_hellos(ca, &retry, true);
            }
            pending::check(ca, &config);
            protected_io::check(name == "tls12", ca, &config);
            checks::paused_hello(&Reference::new(Some(ca), true), &config);
            checks::paused_hello(&Candidate::new(Some(ca), true), &config);
            eprintln!("{name} partial ServerHello retries passed");
            let reference = checks::exercise::<Reference>(ca, &config);
            let candidate = checks::exercise::<Candidate>(ca, &config);
            assert_eq!(reference, candidate, "{name}");
            assert_eq!(reference.protocol, version.version);
            checks::production(ca, &config, false);
            checks::production(ca, &config, true);
            checks::shared(ca, &config);
            configuration::check(ca, &config);
            coalesced::check(ca, &config, name == "tls13");
            duplex::check(ca, &config);
            pending::flight::check(ca, &config, name == "tls12");
            failed::check(ca, &config);
            empty_io::check(ca, &config);
            writes::check(ca, &config, name == "tls13");
            alerts::established(ca, version);
            if name == "tls13" {
                updates::check(ca, &config);
            }
            eprintln!("{name} passed {reference:?}");
        } else {
            #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
            bench::measure(name, ca, &config);
            #[cfg(not(any(windows, all(target_os = "linux", target_arch = "x86_64"))))]
            panic!("cycle counter unavailable on this host");
        }
    }
}
