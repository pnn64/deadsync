//! UTC whole-second timestamps in the existing RFC3339 log format.
use std::time::{SystemTime, UNIX_EPOCH};

const MIN_SECONDS: i64 = -377_705_116_800 + 93_599;
const MAX_SECONDS: i64 = 253_402_300_799 - 93_599;

#[derive(Default)]
pub(crate) struct TimestampCache {
    second: Option<i64>,
    bytes: [u8; 23],
    len: usize,
}
impl TimestampCache {
    pub(crate) const fn new() -> Self {
        Self {
            second: None,
            bytes: [0; 23],
            len: 0,
        }
    }
    #[inline]
    pub(crate) fn get(&mut self, now: SystemTime) -> Option<&[u8]> {
        let second = unix_seconds(now)?;
        if self.second != Some(second) {
            self.len = format_second(second, &mut self.bytes)?;
            self.second = Some(second);
        }
        Some(&self.bytes[..self.len])
    }
}

fn unix_seconds(now: SystemTime) -> Option<i64> {
    match now.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_secs()).ok(),
        Err(e) => {
            let d = e.duration();
            i64::try_from(d.as_secs())
                .ok()?
                .checked_neg()?
                .checked_sub(i64::from(d.subsec_nanos() != 0))
        }
    }
}

// Gregorian calendar conversion on 400-year eras, with the year beginning
// in March so leap days are at the end. Euclidean division handles dates
// before the Unix epoch as well.
fn date(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day = z - era * 146_097;
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let y = year + era * 400;
    let doy = day - (365 * year + year / 4 - year / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    (y + i64::from(m <= 2), m as u32, d as u32)
}

#[inline]
fn two(out: &mut [u8], value: u32) {
    out[0] = b'0' + (value / 10) as u8;
    out[1] = b'0' + (value % 10) as u8;
}
fn format_second(second: i64, out: &mut [u8; 23]) -> Option<usize> {
    if !(MIN_SECONDS..=MAX_SECONDS).contains(&second) {
        return None;
    }
    let (year, month, day) = date(second.div_euclid(86_400));
    let tod = second.rem_euclid(86_400) as u32;
    let offset = if year < 0 {
        // RFC3339 expanded negative year spelling.
        out[0] = b'-';
        out[1..3].copy_from_slice(b"00");
        let y = year.unsigned_abs() as u32;
        two(&mut out[3..5], y / 100);
        two(&mut out[5..7], y % 100);
        3
    } else {
        let y = year as u32;
        two(&mut out[..2], y / 100);
        two(&mut out[2..4], y % 100);
        0
    };
    let out = &mut out[offset..offset + 20];
    out[4..20].copy_from_slice(b"-00-00T00:00:00Z");
    two(&mut out[5..7], month);
    two(&mut out[8..10], day);
    two(&mut out[11..13], tod / 3600);
    two(&mut out[14..16], tod / 60 % 60);
    two(&mut out[17..19], tod % 60);
    Some(offset + 20)
}
