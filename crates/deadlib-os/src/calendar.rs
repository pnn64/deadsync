//! Civil dates and wall-clock timestamps. Never use these for gameplay timing;
//! monotonic timestamps belong to `host_time`.
//!
//! Gregorian calendar arithmetic is independent of the operating system.
//! The native timezone provider supplies local offsets (including historical
//! DST rules). UTC timestamps retain nanoseconds, including leap seconds.

use std::fmt;
use std::num::NonZeroU32;
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(unix)]
#[path = "calendar/unix.rs"]
mod zone;
#[cfg(windows)]
#[path = "calendar/windows.rs"]
mod zone;

// Match the supported civil-date range of the previous implementation, so
// corrupt persisted timestamps still fail instead of becoming far-future dates.
const MIN_YEAR: i32 = -262_143;
const MAX_YEAR: i32 = 262_142;
const DAY: i64 = 86_400;
const NS: u32 = 1_000_000_000;
const MIN_SECONDS: i64 = days_from_civil(MIN_YEAR, 1, 1) as i64 * DAY;
const MAX_SECONDS: i64 = days_from_civil(MAX_YEAR, 12, 31) as i64 * DAY + DAY - 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Date {
    year: i32,
    month: u8,
    day: u8,
}

#[inline]
const fn leap(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

#[inline]
const fn month_days(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => 28 + leap(year) as u32,
        _ => 0,
    }
}

// March-based Gregorian eras, as described by Howard Hinnant's civil calendar
// algorithms. Each 400-year era has exactly 146097 days. Keeping the validated
// year and day arithmetic in i32 avoids wide divisions on 32-bit targets.
#[inline]
const fn days_from_civil(year: i32, month: u32, day: u32) -> i32 {
    let year = year - (month <= 2) as i32;
    let era = year.div_euclid(400);
    let y = year.rem_euclid(400);
    let m = if month > 2 {
        month as i32 - 3
    } else {
        month as i32 + 9
    };
    let doy = (153 * m + 2) / 5 + day as i32 - 1;
    era * 146_097 + y * 365 + y / 4 - y / 100 + doy - 719_468
}

const YEAR_STARTS: [i32; 400] = {
    let mut table = [0; 400];
    let mut y = 0;
    while y < table.len() {
        let n = y as i32;
        table[y] = 365 * n + n / 4 - n / 100;
        y += 1;
    }
    table
};

const MONTH_DAYS: [u16; 366] = {
    let mut table = [0; 366];
    let mut doy = 0;
    while doy < table.len() {
        let m = (5 * doy + 2) / 153;
        let day = doy - (153 * m + 2) / 5 + 1;
        let month = if m < 10 { m + 3 } else { m - 9 };
        table[doy] = (month as u16) << 8 | day as u16;
        doy += 1;
    }
    table
};

#[inline]
const fn civil_from_days(days: i32) -> Date {
    let z = days + 719_468;
    // Most wall-clock queries are in the present Gregorian era. The small
    // tables also replace the dependent divisions for distant dates. In an
    // era, accumulated leap days total less than 365, so dividing by 365
    // estimates the year at most one too high.
    let (era, doe) = if z >= 730_485 && z < 876_582 {
        (5, z - 730_485)
    } else {
        (z.div_euclid(146_097), z.rem_euclid(146_097))
    };
    let guess = (doe / 365) as usize;
    let guess = if guess > 399 { 399 } else { guess };
    let y = guess - (YEAR_STARTS[guess] > doe) as usize;
    let doy = (doe - YEAR_STARTS[y]) as usize;
    let packed = MONTH_DAYS[doy];
    let month = (packed >> 8) as u8;
    Date {
        year: y as i32 + era * 400 + (month <= 2) as i32,
        month,
        day: packed as u8,
    }
}

impl Date {
    /// Today's UTC date, without constructing an intermediate timestamp.
    #[inline]
    #[must_use]
    pub fn utc_today() -> Self {
        let (seconds, _) = system_parts(SystemTime::now());
        assert!(
            (MIN_SECONDS..=MAX_SECONDS).contains(&seconds),
            "wall clock outside supported calendar range"
        );
        civil_from_days(seconds.div_euclid(DAY) as i32)
    }
    #[inline]
    #[must_use]
    pub const fn new(year: i32, month: u32, day: u32) -> Option<Self> {
        if year < MIN_YEAR || year > MAX_YEAR || day == 0 || day > month_days(year, month) {
            return None;
        }
        Some(Self {
            year,
            month: month as u8,
            day: day as u8,
        })
    }
    #[inline(always)]
    pub const fn year(self) -> i32 {
        self.year
    }
    #[inline(always)]
    pub const fn month(self) -> u32 {
        self.month as u32
    }
    #[inline(always)]
    pub const fn month0(self) -> u32 {
        self.month as u32 - 1
    }
    #[inline(always)]
    pub const fn day(self) -> u32 {
        self.day as u32
    }
    #[inline]
    pub const fn ordinal0(self) -> u32 {
        const BEFORE: [u16; 12] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
        BEFORE[self.month0() as usize] as u32 + self.day() - 1
            + (self.month > 2 && leap(self.year)) as u32
    }
    #[inline]
    const fn days(self) -> i32 {
        days_from_civil(self.year, self.month(), self.day())
    }
}

impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&DateText::new(*self, 0, 0, 0, DateFormat::Date), f)
    }
}

/// A timezone-free civil time; seconds may be a leap second (60).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct CivilDateTime {
    date: Date,
    second_of_day: u32,
    nanos: u32,
}

impl CivilDateTime {
    /// Current local civil fields for presentation, logging and calendar
    /// queries. These callers need no epoch timestamp. Windows can read the
    /// already-resolved civil clock directly instead of re-querying DST
    /// rules and performing two date conversions.
    #[inline]
    #[must_use]
    pub fn local_now() -> Self {
        #[cfg(windows)]
        if let Some(civil) = zone::current_civil() {
            return civil;
        }
        LocalDateTime::now().civil
    }

    #[inline]
    #[must_use]
    pub const fn new(date: Date, hour: u32, minute: u32, second: u32, nanos: u32) -> Option<Self> {
        if date.year < MIN_YEAR
            || date.year > MAX_YEAR
            || hour >= 24
            || minute >= 60
            || second > 60
            || nanos >= NS
        {
            return None;
        }
        let leap = second == 60;
        Some(Self {
            date,
            second_of_day: hour * 3600 + minute * 60 + if leap { 59 } else { second },
            nanos: nanos + if leap { NS } else { 0 },
        })
    }
    #[inline]
    const fn from_seconds_unchecked(seconds: i64, nanos: u32) -> Self {
        Self {
            date: civil_from_days(seconds.div_euclid(DAY) as i32),
            second_of_day: seconds.rem_euclid(DAY) as u32,
            nanos,
        }
    }
    #[inline]
    const fn seconds(self) -> i64 {
        self.date.days() as i64 * DAY + self.second_of_day as i64
    }
    #[inline]
    pub const fn date(self) -> Date {
        self.date
    }
    #[inline(always)]
    pub const fn year(self) -> i32 {
        self.date.year()
    }
    #[inline(always)]
    pub const fn month(self) -> u32 {
        self.date.month()
    }
    #[inline(always)]
    pub const fn month0(self) -> u32 {
        self.date.month0()
    }
    #[inline(always)]
    pub const fn day(self) -> u32 {
        self.date.day()
    }
    #[inline]
    pub const fn hour(self) -> u32 {
        self.second_of_day / 3600
    }
    #[inline]
    pub const fn minute(self) -> u32 {
        self.second_of_day / 60 % 60
    }
    #[inline]
    pub const fn second(self) -> u32 {
        self.second_of_day % 60 + (self.nanos >= NS) as u32
    }
    #[inline]
    #[must_use]
    pub const fn utc(self) -> UtcDateTime {
        UtcDateTime::from_parts(self.seconds(), self.nanos)
    }
    #[inline]
    #[must_use]
    /// Resolve an imported local timestamp using the existing platform's
    /// gap/fold convention. The Unix and Windows conventions differ, so
    /// this is deliberately not a generic "earliest instant" operation.
    pub fn resolve_local(self) -> Option<UtcDateTime> {
        zone::from_local(self)
    }
    #[inline]
    #[must_use]
    pub fn format(self, style: DateFormat) -> DateText {
        DateText::new(self.date, self.hour(), self.minute(), self.second(), style)
    }
}

/// Seconds since the Unix epoch with a subsecond component. A leap second is
/// stored as the preceding second plus 1_000_000_000 additional nanoseconds.
// Three 32-bit fields preserve a compact cache entry, including the Option
// used in every ArrowCloud score. Nonzero fraction encoding reserves a niche
// without resorting to an unaligned packed i64.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UtcDateTime {
    seconds_high: i32,
    seconds_low: u32,
    fraction: NonZeroU32,
}

#[inline]
fn system_parts(time: SystemTime) -> (i64, u32) {
    match time.duration_since(UNIX_EPOCH) {
        Ok(d) => (
            i64::try_from(d.as_secs()).unwrap_or(i64::MAX),
            d.subsec_nanos(),
        ),
        Err(e) => {
            let d = e.duration();
            let secs = i64::try_from(d.as_secs()).unwrap_or(i64::MAX);
            let nanos = d.subsec_nanos();
            if nanos == 0 {
                (-secs, 0)
            } else {
                (-secs - 1, NS - nanos)
            }
        }
    }
}

impl UtcDateTime {
    #[inline(always)]
    const fn from_parts(seconds: i64, nanos: u32) -> Self {
        Self {
            seconds_high: (seconds >> 32) as i32,
            seconds_low: seconds as u32,
            fraction: NonZeroU32::new(nanos + 1).expect("bounded subsecond value"),
        }
    }
    #[inline]
    #[must_use]
    pub const fn from_timestamp(seconds: i64, nanos: u32) -> Option<Self> {
        if seconds < MIN_SECONDS
            || seconds > MAX_SECONDS
            || nanos >= 2 * NS
            || (nanos >= NS && seconds.rem_euclid(60) != 59)
        {
            return None;
        }
        Some(Self::from_parts(seconds, nanos))
    }
    #[inline]
    #[must_use]
    pub const fn from_millis(ms: i64) -> Option<Self> {
        Self::from_timestamp(
            ms.div_euclid(1000),
            (ms.rem_euclid(1000) as u32) * 1_000_000,
        )
    }
    #[inline]
    #[must_use]
    pub fn from_system_time(time: SystemTime) -> Option<Self> {
        let (seconds, nanos) = system_parts(time);
        Self::from_timestamp(seconds, nanos)
    }
    #[inline]
    #[must_use]
    pub fn now() -> Self {
        Self::from_system_time(SystemTime::now())
            .expect("wall clock outside supported calendar range")
    }
    #[inline(always)]
    pub const fn timestamp(self) -> i64 {
        (self.seconds_high as i64) << 32 | self.seconds_low as i64
    }
    #[inline(always)]
    pub const fn timestamp_millis(self) -> i64 {
        self.timestamp() * 1000 + (self.subsec_nanos() / 1_000_000) as i64
    }
    #[inline(always)]
    pub const fn subsec_nanos(self) -> u32 {
        self.fraction.get() - 1
    }
    #[inline]
    pub const fn date(self) -> Date {
        civil_from_days(self.timestamp().div_euclid(DAY) as i32)
    }
    #[inline]
    pub const fn civil(self) -> CivilDateTime {
        CivilDateTime::from_seconds_unchecked(self.timestamp(), self.subsec_nanos())
    }
    #[inline]
    #[must_use]
    pub fn local(self) -> Option<LocalDateTime> {
        let offset = zone::offset_at(self)?;
        Some(LocalDateTime {
            utc: self,
            civil: CivilDateTime::from_seconds_unchecked(
                self.timestamp() + i64::from(offset),
                self.subsec_nanos(),
            ),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalDateTime {
    utc: UtcDateTime,
    civil: CivilDateTime,
}

impl LocalDateTime {
    #[inline]
    #[must_use]
    pub fn now() -> Self {
        UtcDateTime::now()
            .local()
            .expect("local timezone unavailable")
    }
    #[inline]
    #[must_use]
    pub fn from_system_time(time: SystemTime) -> Option<Self> {
        UtcDateTime::from_system_time(time)?.local()
    }
    #[inline]
    #[must_use]
    pub fn from_timestamp(seconds: i64, nanos: u32) -> Option<Self> {
        UtcDateTime::from_timestamp(seconds, nanos)?.local()
    }
    #[inline]
    #[must_use]
    pub fn from_millis(ms: i64) -> Option<Self> {
        UtcDateTime::from_millis(ms)?.local()
    }
    #[inline(always)]
    pub const fn date(self) -> Date {
        self.civil.date()
    }
    #[inline(always)]
    pub const fn year(self) -> i32 {
        self.date().year()
    }
    #[inline(always)]
    pub const fn month(self) -> u32 {
        self.date().month()
    }
    #[inline(always)]
    pub const fn month0(self) -> u32 {
        self.date().month0()
    }
    #[inline(always)]
    pub const fn day(self) -> u32 {
        self.date().day()
    }
    #[inline(always)]
    pub const fn hour(self) -> u32 {
        self.civil.hour()
    }
    #[inline(always)]
    pub const fn minute(self) -> u32 {
        self.civil.minute()
    }
    #[inline(always)]
    pub const fn second(self) -> u32 {
        self.civil.second()
    }
    #[inline(always)]
    pub const fn timestamp(self) -> i64 {
        self.utc.timestamp()
    }
    #[inline(always)]
    pub const fn timestamp_millis(self) -> i64 {
        self.utc.timestamp_millis()
    }
    #[inline]
    pub fn format(self, style: DateFormat) -> DateText {
        self.civil.format(style)
    }
}

#[derive(Debug, Clone, Copy)]
pub enum DateFormat {
    Date,
    Timestamp,
    FileStamp,
    Footer,
}

/// Stack-backed ASCII text for the four formats used by the application.
/// No format-string parsing, intermediate allocations or repeated formatting
/// calls are needed; render it directly or allocate the result once.
#[derive(Clone, Copy)]
pub struct DateText {
    bytes: [u8; 24],
    len: u8,
}

impl DateText {
    #[inline]
    fn new(date: Date, hour: u32, minute: u32, second: u32, style: DateFormat) -> Self {
        let mut bytes = [0; 24];
        let mut n = 0;
        if date.year < 0 {
            bytes[0] = b'-';
            n = 1;
        } else if date.year > 9999 {
            bytes[0] = b'+';
            n = 1;
        }
        let y = date.year.unsigned_abs();
        if y >= 100_000 {
            bytes[n] = b'0' + (y / 100_000) as u8;
            n += 1;
        }
        if y >= 10_000 {
            bytes[n] = b'0' + (y / 10_000 % 10) as u8;
            n += 1;
        }
        fn two(out: &mut [u8], v: u32) {
            out[0] = b'0' + (v / 10) as u8;
            out[1] = b'0' + (v % 10) as u8;
        }
        two(&mut bytes[n..], y / 100 % 100);
        two(&mut bytes[n + 2..], y % 100);
        let sep = if matches!(style, DateFormat::Footer) {
            b'/'
        } else {
            b'-'
        };
        bytes[n + 4] = sep;
        two(&mut bytes[n + 5..], date.month());
        bytes[n + 7] = sep;
        two(&mut bytes[n + 8..], date.day());
        n += 10;
        match style {
            DateFormat::Date => {}
            DateFormat::FileStamp => {
                bytes[n] = b'_';
                two(&mut bytes[n + 1..], hour);
                two(&mut bytes[n + 3..], minute);
                two(&mut bytes[n + 5..], second);
                n += 7;
            }
            DateFormat::Timestamp | DateFormat::Footer => {
                bytes[n] = b' ';
                two(&mut bytes[n + 1..], hour);
                bytes[n + 3] = b':';
                two(&mut bytes[n + 4..], minute);
                n += 6;
                if matches!(style, DateFormat::Timestamp) {
                    bytes[n] = b':';
                    two(&mut bytes[n + 1..], second);
                    n += 3;
                }
            }
        }
        Self {
            bytes,
            len: n as u8,
        }
    }
    #[inline]
    pub fn as_str(&self) -> &str {
        // SAFETY: every byte written above is ASCII and len bounds the initialized prefix.
        unsafe { std::str::from_utf8_unchecked(&self.bytes[..self.len as usize]) }
    }
}
impl fmt::Display for DateText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.as_str())
    }
}

#[inline]
fn two_digits(b: &[u8]) -> Option<u32> {
    let a = b[0].wrapping_sub(b'0');
    let c = b[1].wrapping_sub(b'0');
    (a <= 9 && c <= 9).then_some(u32::from(a) * 10 + u32::from(c))
}
#[inline]
fn fixed_fields(b: &[u8]) -> Option<(Date, u32, u32, u32)> {
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let year = two_digits(b)? * 100 + two_digits(&b[2..])?;
    let date = Date::new(year as i32, two_digits(&b[5..])?, two_digits(&b[8..])?)?;
    Some((
        date,
        two_digits(&b[11..])?,
        two_digits(&b[14..])?,
        two_digits(&b[17..])?,
    ))
}

/// RFC 3339 timestamps as previously accepted by the score API, including
/// lowercase separators, offsets, fractional precision and leap seconds.
#[inline]
#[must_use]
pub fn parse_rfc3339(input: &str) -> Option<UtcDateTime> {
    let b = input.as_bytes();
    let (date, h, m, s) = fixed_fields(b)?;
    if !matches!(b[10], b'T' | b't' | b' ') {
        return None;
    }
    let mut i = 19;
    let mut nanos = 0;
    if b.get(i) == Some(&b'.') {
        i += 1;
        let start = i;
        while let Some(&c) = b.get(i) {
            let digit = c.wrapping_sub(b'0');
            if digit > 9 {
                break;
            }
            if i - start < 9 {
                nanos = nanos * 10 + u32::from(digit);
            }
            i += 1;
        }
        let count = i - start;
        if count == 0 {
            return None;
        }
        if count < 9 {
            nanos *= 10u32.pow((9 - count) as u32);
        }
    }
    let tail = &b[i..];
    let offset = match tail {
        [b'Z' | b'z'] => 0,
        [sign @ (b'+' | b'-'), a, x, b':', c, d] => {
            let h = two_digits(&[*a, *x])?;
            let m = two_digits(&[*c, *d])?;
            if h >= 24 || m >= 60 {
                return None;
            }
            let v = (h * 3600 + m * 60) as i64;
            if *sign == b'-' { -v } else { v }
        }
        [0xe2, 0x88, 0x92, a, b, b':', c, d] => {
            let h = two_digits(&[*a, *b])?;
            let m = two_digits(&[*c, *d])?;
            if h >= 24 || m >= 60 {
                return None;
            }
            -((h * 3600 + m * 60) as i64)
        }
        _ => return None,
    };
    let dt = CivilDateTime::new(date, h, m, s, nanos)?;
    UtcDateTime::from_timestamp(dt.seconds() - offset, dt.nanos)
}

fn number(input: &mut &str, max: usize) -> Option<u32> {
    *input = input.trim_start();
    let end = input
        .as_bytes()
        .iter()
        .take(max)
        .take_while(|b| b.is_ascii_digit())
        .count();
    if end == 0 {
        return None;
    }
    let mut result = 0u32;
    for b in input.as_bytes()[..end].iter() {
        result = result.checked_mul(10)?.checked_add(u32::from(*b - b'0'))?;
    }
    *input = &input[end..];
    Some(result)
}
fn literal(input: &mut &str, c: char) -> Option<()> {
    *input = input.strip_prefix(c)?;
    Some(())
}

/// ITGmania's local date format. The common fixed-width input has no generic
/// parsing overhead; preserve relaxed-width/signed years and whitespace too.
#[inline]
#[must_use]
pub fn parse_civil(input: &str) -> Option<CivilDateTime> {
    let mut input = input.trim();
    if input.len() == 19 && input.as_bytes()[10] == b' ' {
        if let Some((date, h, m, s)) = fixed_fields(input.as_bytes()) {
            return CivilDateTime::new(date, h, m, s, 0);
        }
    }
    let sign = match input.as_bytes().first() {
        Some(b'-') => -1,
        Some(b'+') => 1,
        _ => 0,
    };
    if sign != 0 {
        input = &input[1..];
        if !input.as_bytes().first().is_some_and(u8::is_ascii_digit) {
            return None;
        }
    }
    let year = i32::try_from(number(&mut input, if sign == 0 { 4 } else { usize::MAX })?).ok()?
        * if sign < 0 { -1 } else { 1 };
    literal(&mut input, '-')?;
    let month = number(&mut input, 2)?;
    literal(&mut input, '-')?;
    let day = number(&mut input, 2)?;
    let hour = number(&mut input, 2)?;
    literal(&mut input, ':')?;
    let minute = number(&mut input, 2)?;
    literal(&mut input, ':')?;
    let second = number(&mut input, 2)?;
    if !input.is_empty() {
        return None;
    }
    CivilDateTime::new(Date::new(year, month, day)?, hour, minute, second, 0)
}

#[inline]
#[must_use]
pub fn parse_local_millis(input: &str) -> Option<i64> {
    parse_civil(input)?
        .resolve_local()
        .map(UtcDateTime::timestamp_millis)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gregorian_boundaries_and_epoch_arithmetic() {
        assert_eq!(std::mem::size_of::<UtcDateTime>(), 12);
        assert_eq!(std::mem::size_of::<Option<UtcDateTime>>(), 12);
        for (year, month, day, days, ordinal) in [
            (1969, 12, 31, -1, 364),
            (1970, 1, 1, 0, 0),
            (1970, 1, 2, 1, 1),
            (2000, 2, 29, 11016, 59),
            (1900, 3, 1, -25508, 59),
        ] {
            let date = Date::new(year, month, day).unwrap();
            assert_eq!(date.days(), days);
            assert_eq!(date.ordinal0(), ordinal);
            assert_eq!(civil_from_days(days), date);
        }
        for year in [
            MIN_YEAR, -400, -100, -1, 0, 4, 100, 400, 1600, 1900, 2000, MAX_YEAR,
        ] {
            for month in 1..=12 {
                for day in 1..=month_days(year, month) {
                    let date = Date::new(year, month, day).unwrap();
                    assert_eq!(civil_from_days(date.days()), date);
                }
            }
        }
        assert!(Date::new(1900, 2, 29).is_none());
        assert!(Date::new(2000, 2, 29).is_some());
        assert!(Date::new(2026, 0, 1).is_none());
        assert!(Date::new(2026, 4, 31).is_none());
        assert!(UtcDateTime::from_timestamp(MIN_SECONDS - 1, 0).is_none());
        assert!(UtcDateTime::from_timestamp(MAX_SECONDS + 1, 0).is_none());
        let negative = UtcDateTime::from_millis(-1).unwrap();
        assert_eq!(
            (
                negative.timestamp(),
                negative.subsec_nanos(),
                negative.timestamp_millis()
            ),
            (-1, 999_000_000, -1)
        );
        assert_eq!(UtcDateTime::from_millis(i64::MIN), None);
        assert_eq!(UtcDateTime::from_millis(i64::MAX), None);
    }

    #[test]
    fn fixed_output_and_parsers() {
        let utc = parse_rfc3339("2026-12-07T13:45:02.504+01:30").unwrap();
        assert_eq!(
            utc.civil().format(DateFormat::Timestamp).as_str(),
            "2026-12-07 12:15:02"
        );
        assert_eq!(utc.subsec_nanos(), 504_000_000);
        assert_eq!(
            utc.civil().format(DateFormat::FileStamp).as_str(),
            "2026-12-07_121502"
        );
        assert_eq!(
            utc.civil().format(DateFormat::Footer).as_str(),
            "2026/12/07 12:15"
        );
        assert_eq!(Date::new(-1, 1, 2).unwrap().to_string(), "-0001-01-02");
        assert_eq!(Date::new(10000, 1, 2).unwrap().to_string(), "+10000-01-02");
        let leap = parse_rfc3339("2016-12-31T23:59:60.123456789123Z").unwrap();
        assert_eq!(leap.timestamp(), 1_483_228_799);
        assert_eq!(leap.subsec_nanos(), 1_123_456_789);
        assert_eq!(
            leap.civil().format(DateFormat::Timestamp).as_str(),
            "2016-12-31 23:59:60"
        );
        assert_eq!(
            parse_civil(" 2026-1-2  3:4:5 ")
                .unwrap()
                .format(DateFormat::Timestamp)
                .as_str(),
            "2026-01-02 03:04:05"
        );
        assert_eq!(
            parse_civil("+0000000002026-1-2 3:4:5")
                .unwrap()
                .format(DateFormat::Timestamp)
                .as_str(),
            "2026-01-02 03:04:05"
        );
        for invalid in [
            "2026-02-29T00:00:00Z",
            "2026-01-01T25:00:00Z",
            "2026-01-01T00:00:61Z",
            "2026-01-01T00:00:00.Z",
            "2026-01-01T00:00:00+24:00",
            "2026-01-01T00:00:00Z ",
            "2026-01-01T00:00:00+0000",
        ] {
            assert!(parse_rfc3339(invalid).is_none(), "{invalid}");
        }
    }
}
