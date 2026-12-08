//! Native Unix timezone data. TZif is the system's binary timezone database;
//! load it once per thread and refresh when the environment or localtime file
//! changes. Compact UTC transitions permit binary search for both UTC and
//! civil queries, rather than scanning the entire timezone history.
use super::{CivilDateTime, DAY, UtcDateTime, civil_from_days, days_from_civil, leap, month_days};
use std::{
    cell::RefCell,
    fs,
    path::Path,
    time::{Duration, SystemTime},
};

#[derive(Clone, Copy)]
struct Transition {
    utc: i64,
    before: i32,
    after: i32,
}
impl Transition {
    fn low(self) -> i64 {
        self.utc
            .saturating_add(i64::from(self.before.min(self.after)))
    }
    fn high(self) -> i64 {
        self.utc
            .saturating_add(i64::from(self.before.max(self.after)))
    }
    // Keep the legacy Unix import convention: the smaller offset is first
    // at a fold, including the closing endpoint. A forward transition's
    // opening endpoint uses the preceding offset (also legacy behavior).
    fn local(self, seconds: i64, inclusive_gap_start: bool) -> Option<i32> {
        if seconds < self.low() {
            return Some(self.before);
        }
        if self.after <= self.before {
            return Some(self.after);
        }
        if seconds == self.low() && inclusive_gap_start {
            return Some(self.before);
        }
        if seconds == self.high() {
            return Some(self.after);
        }
        None
    }
}
#[derive(Clone, Copy)]
enum RuleDay {
    JulianNoLeap(u32),
    Julian(u32),
    Weekday { month: u32, week: u32, weekday: u32 },
}
#[derive(Clone, Copy)]
struct Rule {
    day: RuleDay,
    time: i32,
}
impl Rule {
    fn day_index(self, year: i32) -> i32 {
        match self.day {
            RuleDay::JulianNoLeap(n) => {
                days_from_civil(year, 1, 1) + (n - 1 + u32::from(n >= 60 && leap(year))) as i32
            }
            RuleDay::Julian(n) => days_from_civil(year, 1, 1) + n as i32,
            RuleDay::Weekday {
                month,
                week,
                weekday,
            } => {
                let first = days_from_civil(year, month, 1);
                let mut day =
                    1 + (weekday + 7 - ((first + 4).rem_euclid(7) as u32)) % 7 + 7 * (week - 1);
                if day > month_days(year, month) {
                    day -= 7;
                }
                first + day as i32 - 1
            }
        }
    }
    fn local(self, year: i32) -> i64 {
        self.day_index(year) as i64 * DAY + i64::from(self.time)
    }
}
#[derive(Clone, Copy)]
struct Alternate {
    daylight: i32,
    start: Rule,
    end: Rule,
}
#[derive(Clone, Copy)]
struct Posix {
    standard: i32,
    alternate: Option<Alternate>,
}
impl Posix {
    fn transitions(self, year: i32, alt: Alternate) -> [Transition; 2] {
        [
            Transition {
                utc: alt.start.local(year) - i64::from(self.standard),
                before: self.standard,
                after: alt.daylight,
            },
            Transition {
                utc: alt.end.local(year) - i64::from(alt.daylight),
                before: alt.daylight,
                after: self.standard,
            },
        ]
    }
    fn utc(self, seconds: i64) -> i32 {
        let Some(alt) = self.alternate else {
            return self.standard;
        };
        let days = seconds.div_euclid(DAY) as i32;
        let year = civil_from_days(days).year;
        let [start, end] = self.transitions(year, alt);
        // A rule's time and offset shift its UTC date by less than eight
        // days. Away from New Year the current year's two transitions are
        // sufficient, including southern-hemisphere DST.
        if days >= days_from_civil(year, 1, 1) + 9 && days < days_from_civil(year + 1, 1, 1) - 9 {
            let daylight = if start.utc < end.utc {
                seconds >= start.utc && seconds < end.utc
            } else {
                seconds >= start.utc || seconds < end.utc
            };
            return if daylight {
                alt.daylight
            } else {
                self.standard
            };
        }
        // A rule's signed transition time can cross New Year. Use the last
        // transition before the instant from the adjacent rule years.
        let mut best = i64::MIN;
        let mut found = self.standard;
        for y in [year - 1, year, year + 1] {
            for t in self.transitions(y, alt) {
                if t.utc <= seconds && t.utc > best {
                    best = t.utc;
                    found = t.after;
                }
            }
        }
        found
    }
    fn local(self, civil: CivilDateTime) -> Option<i32> {
        let Some(alt) = self.alternate else {
            return Some(self.standard);
        };
        if alt.daylight == self.standard {
            return Some(self.standard);
        }
        let year = civil.date.year;
        let [start, end] = self.transitions(year, alt);
        let ordered = if start.low() < end.low() {
            [start, end]
        } else {
            [end, start]
        };
        let second = civil.seconds();
        for t in ordered {
            if second <= t.high() {
                // POSIX tails have the old local parser's asymmetry at the
                // first second of a DST gap (inclusive only for the first
                // forward transition in the year).
                let inclusive = t.low() == ordered[0].low();
                return t.local(second, inclusive);
            }
        }
        Some(ordered[1].after)
    }
}

struct Parser<'a>(&'a [u8]);
impl Parser<'_> {
    fn byte(&mut self, b: u8) -> bool {
        if self.0.first() == Some(&b) {
            self.0 = &self.0[1..];
            true
        } else {
            false
        }
    }
    fn num(&mut self) -> Option<u32> {
        let mut n = 0u32;
        let mut count = 0;
        while let Some(&x) = self.0.first() {
            if !x.is_ascii_digit() {
                break;
            }
            n = n.checked_mul(10)?.checked_add(u32::from(x - b'0'))?;
            self.0 = &self.0[1..];
            count += 1;
        }
        (count > 0).then_some(n)
    }
    fn name(&mut self) -> Option<()> {
        if self.byte(b'<') {
            let end = self.0.iter().position(|&x| x == b'>')?;
            if !(3..=7).contains(&end)
                || !self.0[..end]
                    .iter()
                    .all(|x| x.is_ascii_alphanumeric() || matches!(x, b'+' | b'-'))
            {
                return None;
            }
            self.0 = &self.0[end + 1..];
        } else {
            let n = self
                .0
                .iter()
                .take_while(|x| x.is_ascii_alphabetic())
                .count();
            if !(3..=7).contains(&n) {
                return None;
            }
            self.0 = &self.0[n..];
        }
        Some(())
    }
    fn hms(&mut self, max_hour: u32) -> Option<i32> {
        let sign = if self.byte(b'-') {
            -1
        } else {
            self.byte(b'+');
            1
        };
        let h = self.num()?;
        if h > max_hour {
            return None;
        }
        let m = if self.byte(b':') { self.num()? } else { 0 };
        let s = if self.byte(b':') { self.num()? } else { 0 };
        if m >= 60 || s >= 60 {
            return None;
        }
        Some(sign * (h * 3600 + m * 60 + s) as i32)
    }
    fn rule(&mut self, extended: bool) -> Option<Rule> {
        let day = if self.byte(b'M') {
            let month = self.num()?;
            if !self.byte(b'.') {
                return None;
            }
            let week = self.num()?;
            if !self.byte(b'.') {
                return None;
            }
            let weekday = self.num()?;
            if !(1..=12).contains(&month) || !(1..=5).contains(&week) || weekday > 6 {
                return None;
            }
            RuleDay::Weekday {
                month,
                week,
                weekday,
            }
        } else if self.byte(b'J') {
            let n = self.num()?;
            if !(1..=365).contains(&n) {
                return None;
            }
            RuleDay::JulianNoLeap(n)
        } else {
            let n = self.num()?;
            if n > 365 {
                return None;
            }
            RuleDay::Julian(n)
        };
        let time = if self.byte(b'/') {
            if !extended && matches!(self.0.first(), Some(b'+' | b'-')) {
                return None;
            }
            self.hms(if extended { 167 } else { 24 })?
        } else {
            7200
        };
        Some(Rule { day, time })
    }
}
fn parse_posix(s: &[u8], extended: bool) -> Option<Posix> {
    if s.is_empty() {
        return None;
    }
    let mut p = Parser(s);
    p.name()?;
    let standard = -p.hms(24)?;
    if standard.unsigned_abs() >= 86_400 {
        return None;
    }
    if p.0.is_empty() {
        return Some(Posix {
            standard,
            alternate: None,
        });
    }
    p.name()?;
    let daylight = if p.0.first() == Some(&b',') {
        standard.checked_add(3600)?
    } else {
        -p.hms(24)?
    };
    if daylight.unsigned_abs() >= 86_400 || !p.byte(b',') {
        return None;
    }
    let start = p.rule(extended)?;
    if !p.byte(b',') {
        return None;
    }
    let end = p.rule(extended)?;
    if !p.0.is_empty() {
        return None;
    }
    Some(Posix {
        standard,
        alternate: Some(Alternate {
            daylight,
            start,
            end,
        }),
    })
}

struct Zone {
    transitions: Vec<Transition>,
    initial: i32,
    future: Option<Posix>,
    leaps: Vec<(i64, i32)>,
    sorted_local: bool,
}
impl Zone {
    fn fixed(posix: Posix) -> Self {
        Self {
            transitions: Vec::new(),
            initial: posix.standard,
            future: Some(posix),
            leaps: Vec::new(),
            sorted_local: true,
        }
    }
    fn utc(&self, seconds: i64) -> i32 {
        // TZif leap tables store correction changes in leap-time seconds.
        let correction = self
            .leaps
            .iter()
            .rev()
            .find(|&&(t, c)| seconds >= t - i64::from(c))
            .map_or(0, |&(_, c)| c);
        let leap_seconds = seconds + i64::from(correction);
        let i = self.transitions.partition_point(|t| t.utc <= leap_seconds);
        if i == self.transitions.len()
            && let Some(future) = self.future
        {
            return future.utc(seconds);
        }
        if i == 0 {
            self.initial
        } else {
            self.transitions[i - 1].after
        }
    }
    fn local(&self, civil: CivilDateTime) -> Option<i32> {
        let seconds = civil.seconds();
        let next = if self.sorted_local {
            self.transitions
                .get(self.transitions.partition_point(|t| t.high() < seconds))
        } else {
            self.transitions.iter().find(|t| t.high() >= seconds)
        };
        if let Some(&t) = next {
            return t.local(seconds, true);
        }
        if let Some(future) = self.future {
            return future.local(civil);
        }
        Some(self.transitions.last().map_or(self.initial, |t| t.after))
    }
}

fn read_u32(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(i..i + 4)?.try_into().ok()?))
}
fn read_time(b: &[u8], wide: bool) -> Option<i64> {
    if wide {
        Some(i64::from_be_bytes(b.get(..8)?.try_into().ok()?))
    } else {
        Some(i64::from(i32::from_be_bytes(b.get(..4)?.try_into().ok()?)))
    }
}
#[derive(Clone, Copy)]
struct Header {
    gmt: usize,
    std: usize,
    leap: usize,
    time: usize,
    kind: usize,
    chars: usize,
}
impl Header {
    fn parse(b: &[u8]) -> Option<Self> {
        if b.get(..4)? != b"TZif" {
            return None;
        }
        Some(Self {
            gmt: read_u32(b, 20)? as usize,
            std: read_u32(b, 24)? as usize,
            leap: read_u32(b, 28)? as usize,
            time: read_u32(b, 32)? as usize,
            kind: read_u32(b, 36)? as usize,
            chars: read_u32(b, 40)? as usize,
        })
    }
    fn size(self, w: usize) -> Option<usize> {
        self.time
            .checked_mul(w + 1)?
            .checked_add(self.kind.checked_mul(6)?)?
            .checked_add(self.chars)?
            .checked_add(self.leap.checked_mul(w + 4)?)?
            .checked_add(self.std)?
            .checked_add(self.gmt)
    }
}
fn parse_tzif(b: &[u8]) -> Option<Zone> {
    let mut h = Header::parse(b)?;
    let (b, wide) = match b.get(4)? {
        b'2' | b'3' | b'4' => {
            let b = b.get(44usize.checked_add(h.size(4)?)?..)?;
            h = Header::parse(b)?;
            (b, true)
        }
        0 => (b, false),
        _ => return None,
    };
    let w = if wide { 8 } else { 4 };
    let size = h.size(w)?;
    let data = b.get(44..44usize.checked_add(size)?)?;
    if h.kind == 0 || h.kind > 256 {
        return None;
    }
    let times = data.get(..h.time * w)?;
    let indices = data.get(h.time * w..h.time * (w + 1))?;
    let kinds = data.get(h.time * (w + 1)..h.time * (w + 1) + h.kind * 6)?;
    let mut offsets = [0i32; 256];
    for (i, k) in kinds.chunks_exact(6).enumerate() {
        let offset = i32::from_be_bytes(k[..4].try_into().ok()?);
        if offset.unsigned_abs() >= 86_400 {
            return None;
        }
        offsets[i] = offset;
    }
    let mut transitions = Vec::with_capacity(h.time);
    let mut before = offsets[0];
    for (i, t) in times.chunks_exact(w).enumerate() {
        let utc = read_time(t, wide)?;
        let kind = usize::from(indices[i]);
        if kind >= h.kind
            || transitions
                .last()
                .is_some_and(|t: &Transition| t.utc >= utc)
        {
            return None;
        }
        let after = offsets[kind];
        transitions.push(Transition { utc, before, after });
        before = after;
    }
    let leap_start = h.time * (w + 1) + h.kind * 6 + h.chars;
    let mut leaps = Vec::with_capacity(h.leap);
    for rec in data
        .get(leap_start..leap_start + h.leap * (w + 4))?
        .chunks_exact(w + 4)
    {
        let time = read_time(rec, wide)?;
        let correction = i32::from_be_bytes(rec[w..].try_into().ok()?);
        time.checked_sub(i64::from(correction))?;
        if leaps.last().is_some_and(|&(prev, _)| prev >= time) {
            return None;
        }
        leaps.push((time, correction));
    }
    let tail = b.get(44 + size..)?;
    let future = if wide {
        if tail.len() < 2 || tail.first() != Some(&b'\n') || tail.last() != Some(&b'\n') {
            return None;
        }
        if tail.len() == 2 {
            None
        } else {
            Some(parse_posix(&tail[1..tail.len() - 1], b[4] != b'2')?)
        }
    } else {
        None
    };
    let sorted_local = transitions.windows(2).all(|p| p[0].high() <= p[1].high());
    Some(Zone {
        transitions,
        initial: offsets[0],
        future,
        leaps,
        sorted_local,
    })
}
fn load_file(path: &Path) -> Option<Zone> {
    parse_tzif(&fs::read(path).ok()?)
}
fn load_named_zone(name: &str) -> Option<Zone> {
    let path = Path::new(name);
    if path.is_absolute() {
        return load_file(path);
    }
    for directory in [
        "/usr/share/zoneinfo",
        "/share/zoneinfo",
        "/etc/zoneinfo",
        "/usr/share/lib/zoneinfo",
    ] {
        if let Some(zone) = load_file(&Path::new(directory).join(path)) {
            return Some(zone);
        }
    }
    None
}

fn load_zone(tz: Option<&str>) -> Zone {
    if let Some(s) = tz {
        let name = s.strip_prefix(':').unwrap_or(s);
        if s.is_empty() {
            return Zone::fixed(Posix {
                standard: 0,
                alternate: None,
            });
        }
        if let Some(zone) = load_named_zone(name) {
            return zone;
        }
        if !s.starts_with(':')
            && let Some(posix) = parse_posix(
                s.trim_matches(|c: char| c.is_ascii_whitespace()).as_bytes(),
                false,
            )
        {
            return Zone::fixed(posix);
        }
    }
    // Some installations contain only a textual system zone identifier.
    // Keep the same local-zone fallback as the former Linux/FreeBSD provider.
    if let Some(zone) = load_file(Path::new("/etc/localtime")) {
        return zone;
    }
    #[cfg(target_os = "linux")]
    let text_path = "/etc/timezone";
    #[cfg(target_os = "freebsd")]
    let text_path = "/var/db/zoneinfo";
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    if let Ok(name) = fs::read_to_string(text_path)
        && let Some(zone) = load_named_zone(name.trim_end())
    {
        return zone;
    }
    Zone::fixed(Posix {
        standard: 0,
        alternate: None,
    })
}
struct Cache {
    zone: Zone,
    checked: SystemTime,
    tz: Option<String>,
    mtime: Option<SystemTime>,
}
fn mtime() -> Option<SystemTime> {
    fs::symlink_metadata("/etc/localtime").ok()?.modified().ok()
}
impl Cache {
    fn new(now: SystemTime) -> Self {
        let tz = std::env::var("TZ").ok();
        let zone = load_zone(tz.as_deref());
        let mtime = if tz.is_none() { mtime() } else { None };
        Self {
            zone,
            checked: now,
            tz,
            mtime,
        }
    }
    fn refresh(&mut self, now: SystemTime) {
        if now
            .duration_since(self.checked)
            .is_ok_and(|d| d < Duration::from_secs(1))
        {
            return;
        }
        let tz = std::env::var("TZ").ok();
        let mtime = if tz.is_none() { mtime() } else { None };
        if tz != self.tz || mtime != self.mtime {
            self.zone = load_zone(tz.as_deref());
            self.tz = tz;
            self.mtime = mtime;
        }
        self.checked = now;
    }
}
thread_local! {static CACHE:RefCell<Option<Cache>>=const{RefCell::new(None)};}
#[inline]
fn with_zone<T>(f: impl FnOnce(&Zone) -> T) -> T {
    let now = SystemTime::now();
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let c = cache.get_or_insert_with(|| Cache::new(now));
        c.refresh(now);
        f(&c.zone)
    })
}
#[inline]
pub(super) fn offset_at(utc: UtcDateTime) -> Option<i32> {
    Some(with_zone(|z| z.utc(utc.timestamp())))
}
pub(super) fn from_local(civil: CivilDateTime) -> Option<UtcDateTime> {
    let offset = with_zone(|z| z.local(civil))?;
    let seconds = civil.seconds() - i64::from(offset);
    if !(super::MIN_SECONDS..=super::MAX_SECONDS).contains(&seconds) {
        return None;
    }
    Some(UtcDateTime::from_parts(seconds, civil.nanos))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_tzif_data_is_rejected() {
        let mut bytes = vec![0u8; 44];
        bytes[..4].copy_from_slice(b"TZif");
        for n in 0..bytes.len() {
            assert!(parse_tzif(&bytes[..n]).is_none());
        }
        assert!(parse_tzif(&bytes).is_none());
        bytes[32..36].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(parse_tzif(&bytes).is_none());
    }

    #[test]
    fn local_transition_endpoint_contract() {
        let forward = Transition {
            utc: 100_000,
            before: 3600,
            after: 7200,
        };
        assert_eq!(forward.local(103_600, true), Some(3600));
        assert_eq!(forward.local(103_600, false), None);
        assert_eq!(forward.local(103_601, true), None);
        assert_eq!(forward.local(107_200, true), Some(7200));
        let back = Transition {
            utc: 100_000,
            before: 7200,
            after: 3600,
        };
        assert_eq!(back.local(103_599, true), Some(7200));
        assert_eq!(back.local(103_600, true), Some(3600));
        assert_eq!(back.local(107_200, true), Some(3600));
    }

    #[test]
    fn parses_standard_and_extended_zone_rules() {
        let zone = parse_posix(b"EST5EDT,M3.2.0,M11.1.0", false).unwrap();
        let jan = super::super::parse_rfc3339("2026-01-01T00:00:00Z").unwrap();
        let jul = super::super::parse_rfc3339("2026-07-01T00:00:00Z").unwrap();
        assert_eq!(zone.utc(jan.timestamp()), -18_000);
        assert_eq!(zone.utc(jul.timestamp()), -14_400);
        assert!(parse_posix(b"EST5EDT,M3.2.0/25,M11.1.0", false).is_none());
        assert!(parse_posix(b"EST5EDT,M3.2.0/25,M11.1.0", true).is_some());
    }
}
