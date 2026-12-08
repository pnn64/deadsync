use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, TimeZone, Utc};
use std::{hint::black_box, time::Instant};

const DATES: &[&str] = &[
    "2026-12-07T13:45:02.504Z",
    "2025-02-28T22:33:44Z",
    "2000-02-29T11:42:12.123456789+05:30",
    "1970-01-01t00:00:00z",
    "2016-12-31T23:59:60.999Z",
    "2025-02-29T12:30:45Z",
    "2025-12-01T03:12:14-08:00",
    "invalid",
];
const LOCAL: &[&str] = &[
    "2026-12-07 13:45:02",
    "2000-02-29 11:42:12",
    "2025-03-30 02:20:10",
    "2025-10-26 02:20:10",
    "2026-2-7 3:04:5",
    "2016-12-31 23:59:60",
    "2025-02-29 12:30:45",
    "invalid",
];
const EPOCHS: [i64; 8] = [
    0,
    -1,
    1_777_835_417_504,
    1_734_666_005_000,
    -2_208_988_800_000,
    946_684_800_000,
    1_748_782_123_456,
    4_102_444_800_000,
];

fn canonical_rfc(input: &str) -> Option<DateTime<Utc>> {
    let b = input.as_bytes();
    if (b.len() == 20 || b.len() == 24)
        && b[4] == b'-'
        && b[7] == b'-'
        && b[10] == b'T'
        && b[13] == b':'
        && b[16] == b':'
        && b[b.len() - 1] == b'Z'
        && (b.len() == 20 || b[19] == b'.')
        && b[5] <= b'1'
        && b[17] < b'6'
    {
        let digits = |p: &[u8]| {
            p.iter().try_fold(0u32, |v, &x| {
                x.is_ascii_digit().then(|| v * 10 + u32::from(x - b'0'))
            })
        };
        let result = (|| {
            NaiveDate::from_ymd_opt(
                digits(&b[..4])? as i32,
                digits(&b[5..7])?,
                digits(&b[8..10])?,
            )?
            .and_hms_milli_opt(
                digits(&b[11..13])?,
                digits(&b[14..16])?,
                digits(&b[17..19])?,
                if b.len() == 24 {
                    digits(&b[20..23])?
                } else {
                    0
                },
            )
            .map(|t| t.and_utc())
        })();
        if result.is_some() {
            return result;
        }
    }
    DateTime::parse_from_rfc3339(input)
        .ok()
        .map(|d| d.with_timezone(&Utc))
}

fn canonical_local(input: &str) -> Option<i64> {
    let input = input.trim();
    let b = input.as_bytes();
    let fixed = || {
        if b.len() != 19
            || b[4] != b'-'
            || b[7] != b'-'
            || b[10] != b' '
            || b[13] != b':'
            || b[16] != b':'
            || b[5] > b'1'
            || b[17] >= b'6'
        {
            return None;
        }
        let digits = |p: &[u8]| {
            p.iter().try_fold(0u32, |v, &x| {
                x.is_ascii_digit().then(|| v * 10 + u32::from(x - b'0'))
            })
        };
        Some(
            NaiveDate::from_ymd_opt(
                digits(&b[..4])? as i32,
                digits(&b[5..7])?,
                digits(&b[8..10])?,
            )
            .and_then(|d| {
                d.and_hms_opt(
                    digits(&b[11..13])?,
                    digits(&b[14..16])?,
                    digits(&b[17..19])?,
                )
            }),
        )
    };
    let naive = fixed()
        .unwrap_or_else(|| NaiveDateTime::parse_from_str(input, "%Y-%m-%d %H:%M:%S").ok())?;
    Local
        .from_local_datetime(&naive)
        .earliest()
        .map(|d| d.timestamp_millis())
}
fn measure<T>(n: usize, mut f: impl FnMut(usize) -> T) -> f64 {
    let start = Instant::now();
    for i in 0..n {
        black_box(f(black_box(i)));
    }
    start.elapsed().as_secs_f64() * 1e9 / n as f64
}
#[cfg(not(feature = "native"))]
fn main() {
    for _ in 0..5 {
        println!(
            "chrono rfc3339 {:.1} ns, local parse {:.1} ns, local format {:.1} ns, local now+format {:.1} ns, UTC now {:.1} ns",
            measure(200_000, |i| canonical_rfc(DATES[i % DATES.len()])),
            measure(10_000, |i| canonical_local(LOCAL[i % LOCAL.len()])),
            measure(10_000, |i| Local
                .timestamp_millis_opt(EPOCHS[i % EPOCHS.len()])
                .single()
                .unwrap()
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()),
            measure(10_000, |_| Local::now()
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()),
            measure(200_000, |_| Utc::now().timestamp())
        );
    }
}

#[cfg(feature = "native")]
mod native {
    use super::*;
    use chrono::{Datelike, Timelike};
    use deadlib_os::calendar::{
        self as cal, CivilDateTime, Date, DateFormat, LocalDateTime, UtcDateTime,
    };
    fn local_expected(ms: i64) -> Option<String> {
        use chrono::format::{Item, Numeric, Pad};
        const ITEMS: [Item<'static>; 11] = [
            Item::Numeric(Numeric::Year, Pad::Zero),
            Item::Literal("-"),
            Item::Numeric(Numeric::Month, Pad::Zero),
            Item::Literal("-"),
            Item::Numeric(Numeric::Day, Pad::Zero),
            Item::Literal(" "),
            Item::Numeric(Numeric::Hour, Pad::Zero),
            Item::Literal(":"),
            Item::Numeric(Numeric::Minute, Pad::Zero),
            Item::Literal(":"),
            Item::Numeric(Numeric::Second, Pad::Zero),
        ];
        let dt = Local.timestamp_millis_opt(ms).single()?.fixed_offset();
        let Some(local) = dt.naive_utc().checked_add_offset(*dt.offset()) else {
            return Some(dt.format("%Y-%m-%d %H:%M:%S").to_string());
        };
        let mut text = String::with_capacity(22);
        local
            .format_with_items(ITEMS.iter())
            .write_to(&mut text)
            .unwrap();
        Some(text)
    }
    fn local_actual(ms: i64) -> Option<String> {
        LocalDateTime::from_millis(ms).map(|d| d.format(DateFormat::Timestamp).as_str().to_owned())
    }
    pub fn verify() {
        // Native civil-now reads must agree with both sides of the reference
        // wall-clock read, allowing one second for sampling/timer granularity.
        for _ in 0..32 {
            let before = Local::now().naive_local().and_utc().timestamp();
            let actual = CivilDateTime::local_now().utc().timestamp();
            let after = Local::now().naive_local().and_utc().timestamp();
            assert!(
                (before.min(after) - 1..=before.max(after) + 1).contains(&actual),
                "current local civil time {actual}, reference {before}..{after}"
            );
        }
        for year in [
            -262143, -10000, -400, -1, 0, 1, 4, 100, 400, 1582, 1600, 1900, 1970, 2000, 2026, 2038,
            9999, 10000, 262142,
        ] {
            for month in 0..=13 {
                for day in 0..=32 {
                    let old = NaiveDate::from_ymd_opt(year, month, day);
                    let new = Date::new(year, month, day);
                    assert_eq!(
                        new.map(|d| d.to_string()),
                        old.map(|d| d.to_string()),
                        "ymd {year} {month} {day}"
                    );
                    if let (Some(old), Some(new)) = (old, new) {
                        assert_eq!(new.ordinal0(), old.ordinal0());
                    }
                }
            }
        }
        for input in DATES.iter().copied().chain([
            "2020-02-29T12:30:60.123456789999-05:30",
            "2026-01-01T00:00:00\u{2212}05:00",
            "0000-01-01T00:00:00+23:59",
            "9999-12-31T23:59:59-23:59",
            "2000-01-01T00:00:00.1Z",
            "2025-01-01T00:00:00.Z",
            "2020-10-01T00:00:00+24:00",
            "2020-10-01T00:00:00+00:60",
            "2020-10-01T00:00:00+0000",
            "2020-10-01 00:00:00z",
            "2020-10-01T00:00:00Z ",
            "٢٠٢٠-10-01T00:00:00Z",
        ]) {
            let expected =
                canonical_rfc(input).map(|d| (d.timestamp(), d.timestamp_subsec_nanos()));
            let actual = cal::parse_rfc3339(input).map(|d| (d.timestamp(), d.subsec_nanos()));
            assert_eq!(actual, expected, "rfc {input:?}");
        }
        for input in LOCAL.iter().copied().chain([
            "0000-01-01 00:00:00",
            "-0001-1-1 0:0:0",
            "+10000-01-01 00:00:00",
            "2026- 1- 1  1: 1: 1",
            "2026-01-0112:30:00",
            "2026 -01-01 12:30:00",
            "2026-01-01 24:00:00",
            "2026-01-01 00:00:61",
            "2026-01-01 00:00:00junk",
            "2026-01-01 \t01:02:03",
        ]) {
            let old = NaiveDateTime::parse_from_str(input, "%Y-%m-%d %H:%M:%S")
                .ok()
                .map(|d| {
                    (
                        d.and_utc().timestamp(),
                        d.and_utc().timestamp_subsec_nanos(),
                    )
                });
            let new =
                cal::parse_civil(input).map(|d| (d.utc().timestamp(), d.utc().subsec_nanos()));
            assert_eq!(new, old, "civil {input:?}");
            assert_eq!(
                cal::parse_local_millis(input),
                canonical_local(input),
                "local {input:?}"
            );
        }
        // Every calendar day over 400 Gregorian years, including transition
        // dates. UTC arithmetic also gets a wide randomized coverage pass.
        let mut x = 1u64;
        for _ in 0..150_000 {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1);
            let ms = (x as i64) % 8_000_000_000_000_000;
            let a = UtcDateTime::from_millis(ms);
            let b = Utc.timestamp_millis_opt(ms).single();
            assert_eq!(
                a.map(|d| (d.timestamp_millis(), d.date().to_string())),
                b.map(|d| (d.timestamp_millis(), d.date_naive().to_string())),
                "UTC {ms}"
            );
        }
        for ms in EPOCHS.into_iter().chain([
            -8_334_601_222_400_000,
            8_210_298_412_799_999,
            i64::MIN,
            i64::MAX,
        ]) {
            assert_eq!(local_actual(ms), local_expected(ms), "local format {ms}");
        }
        for year in [1900, 1940, 1970, 2000, 2024, 2025, 2026, 2038, 2099] {
            for month in [1, 3, 4, 9, 10, 11, 12] {
                for day in 1..=31 {
                    let Some(d) = NaiveDate::from_ymd_opt(year, month, day) else {
                        continue;
                    };
                    for h in [0, 1, 2, 3, 12, 23] {
                        let civil = d.and_hms_opt(h, 30, 0).unwrap();
                        let ms = civil.and_utc().timestamp_millis();
                        assert_eq!(local_actual(ms), local_expected(ms), "local format {ms}");
                        let input = civil.format("%Y-%m-%d %H:%M:%S").to_string();
                        assert_eq!(
                            cal::parse_local_millis(&input),
                            canonical_local(&input),
                            "local parse {input}"
                        );
                    }
                }
            }
        }
        // Locate transition instants using the reference and exercise each
        // wall-clock endpoint, not only the middle of a gap or fold.
        for year in [1900, 1940, 1970, 2024, 2025, 2026, 2038, 2099] {
            let start = NaiveDate::from_ymd_opt(year, 1, 1)
                .unwrap()
                .and_hms_opt(0, 0, 0)
                .unwrap()
                .and_utc()
                .timestamp();
            let end = NaiveDate::from_ymd_opt(year + 1, 1, 1)
                .unwrap()
                .and_hms_opt(0, 0, 0)
                .unwrap()
                .and_utc()
                .timestamp();
            let offset = |s| {
                Local
                    .timestamp_opt(s, 0)
                    .single()
                    .unwrap()
                    .offset()
                    .local_minus_utc()
            };
            let mut a = start;
            let mut before = offset(a);
            while a < end {
                let b = (a + 86400).min(end);
                let after = offset(b);
                if before != after {
                    let mut lo = a;
                    let mut hi = b;
                    while hi - lo > 1 {
                        let mid = (lo + hi) / 2;
                        if offset(mid) == before {
                            lo = mid;
                        } else {
                            hi = mid;
                        }
                    }
                    for off in [before, after] {
                        for delta in [-1, 0, 1] {
                            let civil = Utc
                                .timestamp_opt(hi + i64::from(off) + delta, 0)
                                .single()
                                .unwrap();
                            let input = civil.format("%Y-%m-%d %H:%M:%S").to_string();
                            assert_eq!(
                                cal::parse_local_millis(&input),
                                canonical_local(&input),
                                "transition {input} (before {before}, after {after})"
                            );
                        }
                    }
                }
                a = b;
                before = after;
            }
        }
        // Byte edits around fixed-width parsing and relaxed widths cover
        // malformed separators, ASCII digits, and offset/fraction fields.
        for example in [
            "2026-12-07 13:45:02",
            "-0010-1-1 1:1:1",
            "2026-12-07T13:45:02.504+01:30",
        ] {
            for i in 0..example.len() {
                for ch in [b'0', b'9', b' ', b'\t', b'-', b'+', b':', b'.', b'Z', b'a'] {
                    let mut bytes = example.as_bytes().to_vec();
                    bytes[i] = ch;
                    let input = std::str::from_utf8(&bytes).unwrap();
                    if example.contains('T') {
                        assert_eq!(
                            cal::parse_rfc3339(input).map(|d| (d.timestamp(), d.subsec_nanos())),
                            canonical_rfc(input)
                                .map(|d| (d.timestamp(), d.timestamp_subsec_nanos())),
                            "rfc mutation {input:?}"
                        );
                    } else {
                        assert_eq!(
                            cal::parse_civil(input)
                                .map(|d| (d.utc().timestamp(), d.utc().subsec_nanos())),
                            NaiveDateTime::parse_from_str(input.trim(), "%Y-%m-%d %H:%M:%S")
                                .ok()
                                .map(|d| (
                                    d.and_utc().timestamp(),
                                    d.and_utc().timestamp_subsec_nanos()
                                )),
                            "civil mutation {input:?}"
                        );
                    }
                }
            }
        }
        println!("calendar reference parity passed");
    }
    pub fn bench() {
        const NAMES: [&str; 9] = [
            "RFC3339 score timestamp",
            "ITG local import",
            "Leaderboard local datetime",
            "Local now + timestamp format",
            "UTC now + epoch seconds",
            "Local now + calendar fields",
            "Local now + date format",
            "UTC now + date fields",
            "Local now + epoch minute + footer",
        ];
        const SAMPLES: usize = 9;
        let old = |case| match case {
            0 => measure(400_000, |i| canonical_rfc(DATES[i % DATES.len()])),
            1 => measure(40_000, |i| canonical_local(LOCAL[i % LOCAL.len()])),
            2 => measure(40_000, |i| local_expected(EPOCHS[i % EPOCHS.len()])),
            3 => measure(20_000, |_| {
                Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
            }),
            4 => measure(400_000, |_| Utc::now().timestamp()),
            5 => measure(20_000, |_| {
                let d = Local::now();
                (
                    d.year(),
                    d.month0(),
                    d.day(),
                    d.hour(),
                    d.minute(),
                    d.second(),
                )
            }),
            6 => measure(20_000, |_| Local::now().date_naive().to_string()),
            7 => measure(400_000, |_| {
                let d = Utc::now().date_naive();
                (d.year(), d.month(), d.day())
            }),
            8 => measure(20_000, |_| {
                let d = Local::now();
                (
                    d.timestamp().div_euclid(60),
                    std::sync::Arc::<str>::from(d.format("%Y/%m/%d %H:%M").to_string()),
                )
            }),
            _ => unreachable!(),
        };
        let new = |case| match case {
            0 => measure(400_000, |i| cal::parse_rfc3339(DATES[i % DATES.len()])),
            1 => measure(40_000, |i| cal::parse_local_millis(LOCAL[i % LOCAL.len()])),
            2 => measure(40_000, |i| local_actual(EPOCHS[i % EPOCHS.len()])),
            3 => measure(20_000, |_| {
                CivilDateTime::local_now()
                    .format(DateFormat::Timestamp)
                    .as_str()
                    .to_owned()
            }),
            4 => measure(400_000, |_| UtcDateTime::now().timestamp()),
            5 => measure(20_000, |_| {
                let d = CivilDateTime::local_now();
                (
                    d.year(),
                    d.month0(),
                    d.day(),
                    d.hour(),
                    d.minute(),
                    d.second(),
                )
            }),
            6 => measure(20_000, |_| CivilDateTime::local_now().date().to_string()),
            7 => measure(400_000, |_| {
                let d = Date::utc_today();
                (d.year(), d.month(), d.day())
            }),
            8 => measure(20_000, |_| {
                let d = LocalDateTime::now();
                (
                    d.timestamp().div_euclid(60),
                    std::sync::Arc::<str>::from(d.format(DateFormat::Footer).as_str()),
                )
            }),
            _ => unreachable!(),
        };
        // Alternate A/B within each workload to minimize scheduler, CPU
        // frequency and registry cache variations between measurements.
        println!("Median ns/op (old -> native), {SAMPLES} interleaved samples:");
        for (case, name) in NAMES.iter().enumerate() {
            let mut a = [0.0; SAMPLES];
            let mut b = [0.0; SAMPLES];
            for i in 0..SAMPLES {
                if i % 2 == 0 {
                    a[i] = old(case);
                    b[i] = new(case);
                } else {
                    b[i] = new(case);
                    a[i] = old(case);
                }
            }
            a.sort_by(f64::total_cmp);
            b.sort_by(f64::total_cmp);
            println!(
                "{name}: {:.1} -> {:.1}, {:.2}x (ranges {:.1}..{:.1}, {:.1}..{:.1})",
                a[SAMPLES / 2],
                b[SAMPLES / 2],
                a[SAMPLES / 2] / b[SAMPLES / 2],
                a[0],
                a[SAMPLES - 1],
                b[0],
                b[SAMPLES - 1]
            );
        }
    }
}

#[cfg(feature = "native")]
fn main() {
    native::verify();
    if !std::env::args().any(|arg| arg == "--verify-only") {
        native::bench();
    }
}
