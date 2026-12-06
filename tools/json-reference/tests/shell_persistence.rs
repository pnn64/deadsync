//! Local shell persistence retains the actual preceding Serde schemas.
#![cfg(feature = "native")]
#![allow(dead_code)]

#[path = "../../../crates/deadsync-shell/src/coin/bookkeeping.rs"]
mod bookkeeping;
#[path = "../../../crates/deadsync-shell/src/sync_analysis_cache/wire.rs"]
mod native;
mod old {
    use serde::{Deserialize, Serialize};
    use std::path::PathBuf;

    #[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
    pub(crate) struct SourceStamp {
        pub(crate) path: PathBuf,
        pub(crate) len: u64,
        pub(crate) modified_ns: u64,
        pub(crate) sha256: [u8; 32],
    }

    #[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
    pub(crate) struct AnalysisOptions {
        pub(crate) revision: u32,
        pub(crate) fingerprint_ms: u64,
        pub(crate) window_ms: u64,
        pub(crate) step_ms: u64,
        pub(crate) magic_offset_ms: u64,
        pub(crate) kernel_target: u8,
        pub(crate) kernel_type: u8,
        pub(crate) full_spectrogram: bool,
        pub(crate) confidence_percent: u8,
    }

    #[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
    pub(crate) struct CachedResult {
        pub(crate) bias_ms: f64,
        pub(crate) confidence: f64,
        pub(crate) applied: bool,
    }

    #[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
    pub(crate) struct CachedPlot {
        #[serde(default)]
        pub(crate) freq_rows: usize,
        #[serde(default)]
        pub(crate) digest_rows: usize,
        #[serde(default)]
        pub(crate) cols: usize,
        #[serde(default)]
        pub(crate) post_rows: usize,
        #[serde(default)]
        pub(crate) freq_domain: Vec<f64>,
        #[serde(default)]
        pub(crate) beat_digest: Vec<f64>,
        #[serde(default)]
        pub(crate) post_kernel: Vec<f64>,
        pub(crate) times_ms: Vec<f64>,
        pub(crate) convolution: Vec<f64>,
        pub(crate) edge_discard: usize,
    }

    #[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
    pub(crate) struct CachedPlotEntry {
        pub(crate) simfile_path: PathBuf,
        pub(crate) chart_ix: usize,
        pub(crate) options: AnalysisOptions,
        #[serde(default)]
        pub(crate) last_used_ns: u64,
        #[serde(alias = "curve")]
        pub(crate) plot: CachedPlot,
    }

    #[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
    pub(crate) struct CacheEntry {
        pub(crate) simfile: SourceStamp,
        pub(crate) music: SourceStamp,
        pub(crate) chart_ix: usize,
        pub(crate) options: AnalysisOptions,
        pub(crate) result: CachedResult,
    }

    #[derive(Clone, Debug, Deserialize, Serialize)]
    pub(crate) struct CacheFile {
        pub(crate) version: u32,
        pub(crate) entries: Vec<CacheEntry>,
        #[serde(default)]
        pub(crate) plots: Vec<CachedPlotEntry>,
        #[serde(default, alias = "plot", alias = "curve", skip_serializing)]
        pub(crate) legacy_plot: Option<CachedPlotEntry>,
    }

    #[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
    pub struct Bookkeeping {
        pub coins_inserted: u64,
        pub credits_spent: u64,
        pub plays_started: u64,
        pub stages_played: u64,
    }
}
use deadlib_serialize::json;
use serde_json::{Value, json};

fn options() -> Value {
    json!({"revision": 2, "fingerprint_ms": 4621819117588971520u64,
        "window_ms": 4617315517961601024u64, "step_ms": 4607182418800017408u64,
        "magic_offset_ms": 0, "kernel_target": 1, "kernel_type": 0,
        "full_spectrogram": true, "confidence_percent": 87})
}

fn plot() -> Value {
    json!({"simfile_path": "C:\\Songs\\??\\song.ssc", "chart_ix": 3,
        "options": options(), "last_used_ns": u64::MAX,
        "plot": {"freq_rows": 1, "digest_rows": 1, "cols": 3, "post_rows": 1,
            "freq_domain": [0.0,-0.0,987654.123456789], "beat_digest": [0.01,0.2,0.3],
            "post_kernel": [0.0,0.8,0.2], "times_ms": [-1.0,0.0,1.0],
            "convolution": [0.1,0.8,0.2], "edge_discard": 1}})
}

fn representative() -> Value {
    let stamp = json!({"path": "C:\\Songs\\??\\song.ssc", "len": 12345,
        "modified_ns": u64::MAX, "sha256": (0..32).map(|n| n*7).collect::<Vec<_>>()});
    json!({"version": 1, "entries": [{"simfile": stamp, "music": stamp,
        "chart_ix": 3, "options": options(), "result": {
            "bias_ms": -3.005, "confidence": 0.9123456789012345, "applied": false}}],
        "plots": [plot()]})
}

fn compare(raw: &[u8]) {
    let old = serde_json::from_slice::<old::CacheFile>(raw);
    let new = json::decode_slice::<native::CacheFile>(raw);
    match (old, new) {
        (Ok(old), Ok(new)) => {
            assert_eq!(
                serde_json::to_vec(&old).unwrap(),
                new.encode_json().unwrap().as_bytes()
            );
            // The legacy slot is intentionally omitted from the normal writer,
            // but the runtime merges it into the plots before any cache use.
            let mut old = old;
            let mut new = new;
            if let Some(plot) = old.legacy_plot.take() {
                old.plots.push(plot);
            }
            if let Some(plot) = new.legacy_plot.take() {
                new.plots.push(plot);
            }
            assert_eq!(
                serde_json::to_vec(&old).unwrap(),
                new.encode_json().unwrap().as_bytes()
            );
        }
        (Err(_), Err(_)) => {}
        (old, new) => panic!(
            "acceptance mismatch for {:?}: old={old:?}; new={new:?}",
            String::from_utf8_lossy(raw)
        ),
    }
}

#[test]
fn sync_cache_schema_and_legacy_aliases() {
    let sample = representative();
    let raw = serde_json::to_vec(&sample).unwrap();
    compare(&raw);
    for n in 0..raw.len() {
        compare(&raw[..n]);
    }
    let mut legacy = sample.clone();
    legacy.as_object_mut().unwrap().remove("plots");
    for outer in ["legacy_plot", "plot", "curve"] {
        for inner in ["plot", "curve"] {
            let mut p = plot();
            let data = p.as_object_mut().unwrap().remove("plot").unwrap();
            p[inner] = data;
            p.as_object_mut().unwrap().remove("last_used_ns");
            for name in [
                "freq_rows",
                "digest_rows",
                "cols",
                "post_rows",
                "freq_domain",
                "beat_digest",
                "post_kernel",
            ] {
                p[inner].as_object_mut().unwrap().remove(name);
            }
            let mut v = legacy.clone();
            v[outer] = p;
            compare(&serde_json::to_vec(&v).unwrap());
        }
    }
    compare(br#"{"version":1,"entries":[],"curve":null,"plot":null}"#);
    compare(br#"{"version":1,"entries":[],"legacy_plot":null,"curve":null}"#);
    let mut duplicated = plot();
    duplicated["curve"] = duplicated["plot"].clone();
    let mut v = sample.clone();
    v["plots"] = json!([duplicated]);
    compare(&serde_json::to_vec(&v).unwrap());
    let mut wrong = sample.clone();
    wrong["entries"][0]["simfile"]["sha256"] = json!([1, 2]);
    compare(&serde_json::to_vec(&wrong).unwrap());
    let mut ignored = sample;
    ignored["unknown"] = json!({"nested":[1,2,3]});
    compare(&serde_json::to_vec(&ignored).unwrap());
    for raw in [
        "[1,[]]",
        "[1,[],[]]",
        "[1,[],[],null]",
        "[1,[],[],null,false]",
        "{\"version\":1,\"entries\":[]}",
    ] {
        compare(raw.as_bytes());
    }
}

#[test]
fn coin_bookkeeping_same_bytes_and_acceptance() {
    let sample = old::Bookkeeping {
        coins_inserted: u64::MAX,
        credits_spent: 2,
        plays_started: 0,
        stages_played: 334,
    };
    let raw = serde_json::to_vec_pretty(&sample).unwrap();
    let decode = |raw: &[u8]| {
        let old = serde_json::from_slice::<old::Bookkeeping>(raw);
        let new = json::decode_slice::<bookkeeping::Bookkeeping>(raw);
        match (old, new) {
            (Ok(old), Ok(new)) => assert_eq!(
                serde_json::to_vec_pretty(&old).unwrap(),
                json::to_vec_pretty(&new)
            ),
            (Err(_), Err(_)) => {}
            (old, new) => panic!("acceptance mismatch: {old:?} {new:?}"),
        }
    };
    decode(&raw);
    for n in 0..raw.len() {
        decode(&raw[..n]);
    }
    for raw in [
        r#"[1,2,3,4]"#,
        r#"[1,2,3]"#,
        r#"{"coins_inserted":1,"credits_spent":2,"plays_started":3,"stages_played":4,"unknown":true}"#,
        r#"{"coins_inserted":1,"coins_inserted":3,"credits_spent":2,"plays_started":3,"stages_played":4}"#,
    ] {
        decode(raw.as_bytes());
    }
}

#[test]
fn invalid_native_path_is_not_lossy_and_append_rolls_back() {
    let sample = serde_json::to_vec(&representative()).unwrap();
    let mut old: old::CacheFile = serde_json::from_slice(&sample).unwrap();
    let mut new: native::CacheFile = json::decode_slice(&sample).unwrap();
    #[cfg(windows)]
    let invalid = {
        use std::os::windows::ffi::OsStringExt;
        std::ffi::OsString::from_wide(&[0xd800])
    };
    #[cfg(unix)]
    let invalid = {
        use std::os::unix::ffi::OsStringExt;
        std::ffi::OsString::from_vec(vec![0xff])
    };
    old.entries[0].music.path = invalid.clone().into();
    new.entries[0].music.path = invalid.into();
    assert_eq!(
        serde_json::to_vec(&old).unwrap_err().to_string(),
        new.encode_json().unwrap_err()
    );
    let mut out = String::from("previous bytes");
    assert!(new.append_json(&mut out).is_err());
    assert_eq!(out, "previous bytes");
}

#[test]
fn long_decimal_reciprocal_matches_exact_f64_bits() {
    let mut x = 0x170a_af23_ee62_442du64;
    for i in 0..200_000 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        let mantissa = x.max((1u64 << 53) + 1);
        let exponent = 1 + i % 19;
        let token = format!(
            "{}{}e-{}",
            if i % 2 == 0 { "" } else { "-" },
            mantissa,
            exponent
        );
        let expected = serde_json::from_str::<f64>(&token).unwrap();
        let actual = json::decode_str::<f64>(&token).unwrap();
        assert_eq!(actual.to_bits(), expected.to_bits(), "{token}");
    }
    // Exact halfway cases and nearby values across the normalization boundary.
    for &a in &[
        9_007_199_254_740_993u64,
        18_014_398_509_481_985,
        u64::MAX - 2,
        u64::MAX,
    ] {
        for n in 1..=19 {
            let token = format!("{a}e-{n}");
            assert_eq!(
                json::decode_str::<f64>(&token).unwrap().to_bits(),
                serde_json::from_str::<f64>(&token).unwrap().to_bits(),
                "{token}"
            );
        }
    }
}
