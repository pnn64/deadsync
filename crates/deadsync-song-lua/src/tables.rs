use deadlib_text::{Decimal, decimal_pair};

#[must_use]
pub fn scale_value(value: f32, from_low: f32, from_high: f32, to_low: f32, to_high: f32) -> f32 {
    let span = from_high - from_low;
    if span.abs() <= f32::EPSILON {
        to_low
    } else {
        (value - from_low) * (to_high - to_low) / span + to_low
    }
}

fn seconds_to_time_parts(seconds: f64) -> (i64, i64, i64) {
    let minutes = (seconds / 60.0).trunc() as i64;
    let secs = (seconds % 60.0).trunc() as i64;
    let centis = ((seconds - (minutes * 60 + secs) as f64) * 100.0).trunc() as i64;
    let centis = centis.clamp(0, 99);
    (minutes, secs, centis)
}

// Callers supply two or three parts, a first width of one or two, and
// centiseconds already clamped by seconds_to_time_parts.
fn format_clock<const N: usize>(
    parts: [i64; N],
    first_width: usize,
    centis: Option<i64>,
) -> String {
    if parts.iter().all(|&part| (part as u64) < 100) {
        let mut clock = [0; 11];
        for (index, value) in parts.into_iter().enumerate() {
            let start = 3 * index;
            clock[start..start + 2].copy_from_slice(&decimal_pair(value as u8));
            clock[start + 2] = b':';
        }
        let start = usize::from(first_width == 1 && parts[0] < 10);
        let mut end = 3 * N - 1;
        if let Some(centis) = centis {
            clock[end] = b'.';
            clock[end + 1..end + 3].copy_from_slice(&decimal_pair(centis as u8));
            end += 3;
        }
        // SAFETY: The selected range contains digits and separators only.
        return unsafe { std::str::from_utf8_unchecked(&clock[start..end]) }.to_owned();
    }
    format_clock_wide(parts, first_width, centis)
}

#[cold]
fn format_clock_wide<const N: usize>(
    parts: [i64; N],
    first_width: usize,
    centis: Option<i64>,
) -> String {
    let mut clock = [0; 65];
    let mut end = 0;
    let mut decimal = Decimal::new();
    for (index, value) in parts.into_iter().enumerate() {
        if index != 0 {
            clock[end] = b':';
            end += 1;
        }
        let digits = decimal.signed(value).as_bytes();
        let width = if index == 0 { first_width } else { 2 };
        if digits.len() < width {
            clock[end] = b'0';
            end += 1;
        }
        clock[end..end + digits.len()].copy_from_slice(digits);
        end += digits.len();
    }
    if let Some(centis) = centis {
        clock[end] = b'.';
        clock[end + 1..end + 3].copy_from_slice(&decimal_pair(centis as u8));
        end += 3;
    }
    // SAFETY: The written range contains only the formatted parts and separators.
    unsafe { std::str::from_utf8_unchecked(&clock[..end]) }.to_owned()
}

#[must_use]
pub fn seconds_to_hhmmss(seconds: f64) -> String {
    let (minutes, seconds, _) = seconds_to_time_parts(seconds);
    format_clock([minutes / 60, minutes % 60, seconds], 2, None)
}

#[must_use]
pub fn seconds_to_mss(seconds: f64) -> String {
    let (minutes, seconds, _) = seconds_to_time_parts(seconds);
    format_clock([minutes, seconds], 1, None)
}

#[must_use]
pub fn seconds_to_mmss(seconds: f64) -> String {
    let (minutes, seconds, _) = seconds_to_time_parts(seconds);
    format_clock([minutes, seconds], 2, None)
}

#[must_use]
pub fn seconds_to_mss_ms_ms(seconds: f64) -> String {
    let (minutes, seconds, centis) = seconds_to_time_parts(seconds);
    format_clock([minutes, seconds], 1, Some(centis))
}

#[must_use]
pub fn seconds_to_mmss_ms_ms(seconds: f64) -> String {
    let (minutes, seconds, centis) = seconds_to_time_parts(seconds);
    format_clock([minutes, seconds], 2, Some(centis))
}

#[must_use]
pub fn format_number_and_suffix(value: i64) -> String {
    let mut buffer = Decimal::new();
    let digits = buffer.signed(value).as_bytes();
    let suffix = match digits {
        [b'-', ..] | [.., b'1', _] => b"th",
        [.., b'1'] => b"st",
        [.., b'2'] => b"nd",
        [.., b'3'] => b"rd",
        _ => b"th",
    };
    let mut text = [0; 22];
    text[..digits.len()].copy_from_slice(digits);
    text[digits.len()..digits.len() + 2].copy_from_slice(suffix);
    // SAFETY: Both the decimal text and the suffix are valid ASCII.
    unsafe { std::str::from_utf8_unchecked(&text[..digits.len() + 2]) }.to_owned()
}
