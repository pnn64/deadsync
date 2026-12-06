//! Pack date, chart first, and cache sidecar wire compatibility against the preceding Serde readers.
#![cfg(feature = "native")]
#![allow(dead_code)]

#[path = "../../../crates/deadsync-online/src/rip_packs/lists/wire.rs"]
mod native;
mod rip_packs {
    pub(crate) mod dates {
        pub(crate) const YEAR_DAYS: i64 = 366;
        pub(crate) fn day_number(date: u32) -> i64 {
            let date = if date < 10_000 {
                date * 10_000 + 101
            } else {
                date
            };
            let (year, month, day) = (
                i64::from(date / 10_000),
                i64::from(date / 100 % 100),
                i64::from(date % 100),
            );
            // Days from civil, months counted from March (Howard Hinnant's), with
            // the month and day allowed to overflow as Date.UTC allows them.
            let months = year * 12 + (month - 1);
            let (year, month) = (months.div_euclid(12), months.rem_euclid(12) + 1);
            let y = if month <= 2 { year - 1 } else { year };
            let era = y.div_euclid(400);
            let yoe = y - era * 400;
            let mp = (month + 9) % 12;
            let doy = (153 * mp + 2) / 5;
            let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
            era * 146_097 + doe - 719_468 + (day - 1)
        }
    }
}
mod old {
    use crate::rip_packs::dates::{YEAR_DAYS, day_number};
    use serde::de::{self, IgnoredAny, SeqAccess, Visitor};
    use serde::{Deserialize, Deserializer, Serialize};
    use std::{
        collections::{HashMap, HashSet},
        fmt,
    };
    #[derive(Debug, Default)]
    pub(crate) struct PackDates {
        pub packs: HashMap<u64, (u32, u32)>,
        pub bulk: HashSet<u32>,
    }
    #[derive(Debug, Default)]
    pub(crate) struct ChartFirsts {
        pub charts: HashMap<String, Vec<u64>>,
    }
    #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    pub(crate) struct Meta {
        /// The validators the site sent with the copy, sent back to ask whether
        /// it changed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub(crate) etag: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub(crate) last_modified: Option<String>,
        /// When the site last gave or confirmed the copy, Unix seconds.
        #[serde(default)]
        pub(crate) fetched_at: u64,
    }
    #[derive(Deserialize)]
    struct PackDatesFile {
        packs: Vec<PackRow>,
    }

    /// `[id, uploaded, released]`; anything after is a later addition, passed
    /// over.
    struct PackRow(u64, u32, u32);

    impl<'de> Deserialize<'de> for PackRow {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            struct Row;
            impl<'de> Visitor<'de> for Row {
                type Value = PackRow;
                fn expecting(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
                    out.write_str("[pack id, uploaded, released]")
                }
                fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<PackRow, A::Error> {
                    let id = seq
                        .next_element()?
                        .ok_or_else(|| de::Error::invalid_length(0, &self))?;
                    let uploaded = seq
                        .next_element()?
                        .ok_or_else(|| de::Error::invalid_length(1, &self))?;
                    let released = seq
                        .next_element()?
                        .ok_or_else(|| de::Error::invalid_length(2, &self))?;
                    while seq.next_element::<IgnoredAny>()?.is_some() {}
                    Ok(PackRow(id, uploaded, released))
                }
            }
            deserializer.deserialize_seq(Row)
        }
    }

    /// `pack-dates.json`: `{"packs": [[id, uploaded, released], ...]}`, and the
    /// bulk days counted from it as relay `weekly()` counts them -- every row,
    /// its dates as written.
    pub(crate) fn parse_pack_dates(bytes: &[u8]) -> Result<PackDates, String> {
        let file: PackDatesFile =
            serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
        if file.packs.is_empty() {
            return Err("it lists no packs".to_owned());
        }
        let mut packs = HashMap::with_capacity(file.packs.len());
        // Upload day -> (packs itgdb dates, of them over a year old by then).
        let mut tally: HashMap<u32, (u32, u32)> = HashMap::new();
        for PackRow(id, uploaded, released) in file.packs {
            packs.insert(id, (uploaded, released));
            if uploaded == 0 || released == 0 {
                continue;
            }
            let day = tally.entry(uploaded).or_default();
            day.0 += 1;
            if day_number(uploaded) - day_number(released) > YEAR_DAYS {
                day.1 += 1;
            }
        }
        let bulk = tally
            .into_iter()
            .filter(|&(_, (dated, old))| dated >= 2 && old * 2 >= dated)
            .map(|(day, _)| day)
            .collect();
        Ok(PackDates { packs, bulk })
    }

    #[derive(Deserialize)]
    struct ChartFirstsFile {
        charts: Vec<ChartRow>,
    }

    /// `["key", pack id, pack id, ...]`.
    struct ChartRow(String, Vec<u64>);

    impl<'de> Deserialize<'de> for ChartRow {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            struct Row;
            impl<'de> Visitor<'de> for Row {
                type Value = ChartRow;
                fn expecting(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
                    out.write_str("[key, pack id, ...]")
                }
                fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<ChartRow, A::Error> {
                    let key = seq
                        .next_element()?
                        .ok_or_else(|| de::Error::invalid_length(0, &self))?;
                    let mut packs = Vec::new();
                    while let Some(id) = seq.next_element()? {
                        packs.push(id);
                    }
                    Ok(ChartRow(key, packs))
                }
            }
            deserializer.deserialize_seq(Row)
        }
    }

    /// `chart-firsts.json`: `{"charts": [["key", id, ...], ...]}`. A key listed
    /// twice keeps its last row, as the relay's map does.
    pub(crate) fn parse_chart_firsts(bytes: &[u8]) -> Result<ChartFirsts, String> {
        let file: ChartFirstsFile =
            serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
        if file.charts.is_empty() {
            return Err("it lists no charts".to_owned());
        }
        let charts = file
            .charts
            .into_iter()
            .map(|ChartRow(key, packs)| (key, packs))
            .collect();
        Ok(ChartFirsts { charts })
    }
}

const PACK_DATES: &str = r#"{"generated":"2026-10-17","matched":1619,"packs":[
[1,20120428,0],
[2,20260125,20240203],
[4,20260410,20231028],
[5,20160816,2016],
[8,20160913,2014],
[15,20160913,2014],
[16,20181220,20181223],
[40,20160913,20160901],
[10782,20261016,0]
]}
"#;

const CHART_FIRSTS: &str = r#"{"generated":"2026-10-17","packs":9831,"charts":[
["00heaven|naoki",3628,8887],
["09chatterbox|benpai",3224,9598,9696],
["09dogjam|mimmons",9598,9696]
]}
"#;

fn dates(body: &[u8]) {
    match (old::parse_pack_dates(body), native::parse_pack_dates(body)) {
        (Ok(a), Ok(b)) => {
            assert_eq!(a.packs, b.packs);
            assert_eq!(a.bulk, b.bulk);
        }
        (Err(a), Err(b)) => assert_eq!(a, b, "{}", String::from_utf8_lossy(body)),
        (a, b) => panic!("acceptance mismatch: {a:?} {b:?}"),
    }
}
fn firsts(body: &[u8]) {
    match (
        old::parse_chart_firsts(body),
        native::parse_chart_firsts(body),
    ) {
        (Ok(a), Ok(b)) => assert_eq!(a.charts, b.charts),
        (Err(a), Err(b)) => assert_eq!(a, b, "{}", String::from_utf8_lossy(body)),
        (a, b) => panic!("acceptance mismatch: {a:?} {b:?}"),
    }
}
fn meta(body: &[u8]) {
    match (
        serde_json::from_slice::<old::Meta>(body),
        deadlib_serialize::json::decode_slice::<native::Meta>(body),
    ) {
        (Ok(a), Ok(b)) => assert_eq!(
            serde_json::to_vec(&a).unwrap(),
            deadlib_serialize::json::to_vec(&b)
        ),
        (Err(a), Err(b)) => assert_eq!(
            a.to_string(),
            b.to_string(),
            "{}",
            String::from_utf8_lossy(body)
        ),
        (a, b) => panic!("acceptance mismatch: {a:?} {b:?}"),
    }
}
fn mutations(source: &[u8], compare: impl Fn(&[u8])) {
    for end in 0..=source.len() {
        compare(&source[..end]);
    }
    let mut bytes = source.to_vec();
    for i in 0..bytes.len() {
        let original = bytes[i];
        for b in [b'"', b'\\', b',', b']', b'{', b'0', b'x', 0x01, 0xff] {
            bytes[i] = b;
            compare(&bytes);
        }
        bytes[i] = original;
    }
}

#[test]
fn pack_dates_rows_and_bulk_semantics_match() {
    mutations(PACK_DATES.as_bytes(), dates);
    for body in [
        "{}",
        r#"{"packs":[]}"#,
        r#"{"packs":[[]]}"#,
        r#"{"packs":[[1]]}"#,
        r#"{"packs":[[1,2]]}"#,
        r#"{"packs":[[1,20190103,2017,"future",{"x":[1]}]]}"#,
        r#"{"packs":[[1,20200101,2017],[1,20200101,2018],[2,20200101,2020]]}"#,
        r#"{"packs":[[18446744073709551615,4294967295,0]]}"#,
        r#"{"packs":[[1,4294967296,0]]}"#,
        r#"{"packs":[[1,20260101.0,2]]}"#,
        r#"{"packs":[[01,2,3]]}"#,
        r#"[[[1,20260101,0]]]"#,
        r#"{"packs":[[1,2,3,1e9999,"\ud800"]]}"#,
    ] {
        dates(body.as_bytes());
    }
    let deep = format!(
        r#"{{"packs":[[1,2,3,{}0{}]]}}"#,
        "[".repeat(200),
        "]".repeat(200)
    );
    dates(deep.as_bytes());
}

#[test]
fn chart_first_rows_and_repeated_keys_match() {
    mutations(CHART_FIRSTS.as_bytes(), firsts);
    for body in [
        "{}",
        r#"{"charts":[]}"#,
        r#"{"charts":[[]]}"#,
        r#"{"charts":[["a"]]}"#,
        r#"{"charts":[["a",1,2],["a",3],["b",0,18446744073709551615]]}"#,
        r#"{"charts":[["\u00e9",1],["?",2]]}"#,
        r#"{"charts":[["x",1.0]]}"#,
        r#"{"charts":[["x",-1]]}"#,
        r#"{"charts":[["x",18446744073709551616]]}"#,
        r#"[[["x",1,2]]]"#,
        r#"{"charts":[["x",1]],"charts":[]}"#,
    ] {
        firsts(body.as_bytes());
    }
}

#[test]
fn cache_sidecar_defaulted_and_ignored_docs_match() {
    mutations(br#"{"etag":"\"5668012c\"","last_modified":"Sat, 17 Oct 2026 20:16:26 GMT","fetched_at":1792268721}"#,meta);
    for body in [
        "{}",
        "[]",
        r#"{"fetched_at":18446744073709551615}"#,
        r#"{"etag":null,"last_modified":null,"extra":1e9999}"#,
        r#"["etag",null,19]"#,
        r#"{"etag":"x","etag":null}"#,
    ] {
        meta(body.as_bytes());
    }
    let compare = |body: &[u8]| {
        let a = serde_json::from_slice::<serde::de::IgnoredAny>(body)
            .map(|_| ())
            .map_err(|e| e.to_string());
        assert_eq!(
            a,
            native::validate_ignored(body),
            "{}",
            String::from_utf8_lossy(body)
        );
    };
    mutations(br#"{"ignored":[1, "\ud800", {"a": true}]}"#, compare);
}
