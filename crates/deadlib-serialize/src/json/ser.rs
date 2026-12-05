use super::{Encode, Number, Value, Writer, float, scan::first_special, value::Representation};
use std::{fmt, io};

/// Serialize a value as compact JSON. Every `Value` is representable as JSON.
pub fn to_string<T: Encode + ?Sized>(value: &T) -> String {
    let mut out = String::with_capacity(128);
    value.encode(&mut Writer::<false>::new(&mut out));
    out
}

/// Serialize a value with two-space indentation.
pub fn to_string_pretty<T: Encode + ?Sized>(value: &T) -> String {
    let mut out = String::with_capacity(128);
    value.encode(&mut Writer::<true>::new(&mut out));
    out
}

pub fn to_vec<T: Encode + ?Sized>(value: &T) -> Vec<u8> {
    to_string(value).into_bytes()
}
pub fn to_vec_pretty<T: Encode + ?Sized>(value: &T) -> Vec<u8> {
    to_string_pretty(value).into_bytes()
}

/// Write a compact document whose native values may fail conversion.
pub fn try_to_vec<E>(
    encode: impl FnOnce(&mut Writer<'_, false>) -> Result<(), E>,
) -> Result<Vec<u8>, E> {
    let mut out = String::with_capacity(128);
    encode(&mut Writer::new(&mut out))?;
    Ok(out.into_bytes())
}

/// Write a pretty document whose native values may fail conversion.
pub fn try_to_vec_pretty<E>(
    encode: impl FnOnce(&mut Writer<'_, true>) -> Result<(), E>,
) -> Result<Vec<u8>, E> {
    let mut out = String::with_capacity(128);
    encode(&mut Writer::new(&mut out))?;
    Ok(out.into_bytes())
}
pub fn to_writer<T: Encode + ?Sized>(mut writer: impl io::Write, value: &T) -> io::Result<()> {
    writer.write_all(to_string(value).as_bytes())
}
pub fn to_writer_pretty<T: Encode + ?Sized>(
    mut writer: impl io::Write,
    value: &T,
) -> io::Result<()> {
    writer.write_all(to_string_pretty(value).as_bytes())
}

/// Append a value to reusable caller-owned output storage.
pub fn append<T: Encode + ?Sized>(out: &mut String, value: &T) {
    value.encode(&mut Writer::<false>::new(out));
}

/// Append a JSON string, including the surrounding quotes and escapes.
#[inline]
pub fn append_string(out: &mut String, text: &str) {
    out.push('"');
    let run = first_special(text.as_bytes());
    if run == text.len() {
        out.push_str(text);
    } else {
        escaped(out, text, run);
    }
    out.push('"');
}

#[cold]
fn escaped(out: &mut String, mut text: &str, mut run: usize) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    loop {
        out.push_str(&text[..run]);
        let Some(&byte) = text.as_bytes().get(run) else {
            break;
        };
        match byte {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            0x08 => out.push_str("\\b"),
            0x0c => out.push_str("\\f"),
            _ => {
                let escape = [
                    b'\\',
                    b'u',
                    b'0',
                    b'0',
                    HEX[(byte >> 4) as usize],
                    HEX[(byte & 15) as usize],
                ];
                // SAFETY: all six bytes are ASCII.
                out.push_str(unsafe { std::str::from_utf8_unchecked(&escape) });
            }
        }
        text = &text[run + 1..];
        run = first_special(text.as_bytes());
    }
}

// The integer fast path avoids fmt dispatch and writes small numbers without
// allocating. Larger integers are emitted in four-digit groups.
const PAIRS: [[u8; 2]; 100] = {
    let mut pairs = [[0; 2]; 100];
    let mut i = 0;
    while i < 100 {
        pairs[i] = [b'0' + (i / 10) as u8, b'0' + (i % 10) as u8];
        i += 1;
    }
    pairs
};

// Compact fixed-width device arrays are frequent in persisted configuration.
// Batch up to 32 tokens in stack storage so separators and numbers go into
// the heap output with one capacity check per batch, not per token.
pub(super) fn compact_u16_array(out: &mut String, values: &[u16]) {
    compact_small_array(out, values, |buffer, n| {
        let n = usize::from(n);
        if n < 10 {
            buffer[0] = b'0' + n as u8;
            return 1;
        }
        if n < 100 {
            buffer[..2].copy_from_slice(&PAIRS[n]);
            return 2;
        }
        if n < 1000 {
            buffer[0] = b'0' + (n / 100) as u8;
            buffer[1..3].copy_from_slice(&PAIRS[n % 100]);
            return 3;
        }
        if n < 10_000 {
            buffer[..2].copy_from_slice(&PAIRS[n / 100]);
            buffer[2..4].copy_from_slice(&PAIRS[n % 100]);
            return 4;
        }
        buffer[0] = b'0' + (n / 10_000) as u8;
        buffer[1..3].copy_from_slice(&PAIRS[(n / 100) % 100]);
        buffer[3..5].copy_from_slice(&PAIRS[n % 100]);
        5
    });
}

pub(super) fn compact_bool_array(out: &mut String, values: &[bool]) {
    compact_small_array(out, values, |buffer, value| {
        let text = if value {
            b"true".as_slice()
        } else {
            b"false".as_slice()
        };
        buffer[..text.len()].copy_from_slice(text);
        text.len()
    });
}

#[inline]
fn compact_small_array<T: Copy>(
    out: &mut String,
    values: &[T],
    encode: impl Fn(&mut [u8], T) -> usize,
) {
    if values.is_empty() {
        out.push_str("[]");
        return;
    }
    out.push('[');
    let mut first = true;
    let mut buffer = [0_u8; 32 * 6];
    for chunk in values.chunks(32) {
        let mut offset = 0;
        for &value in chunk {
            if !first {
                buffer[offset] = b',';
                offset += 1;
            }
            first = false;
            offset += encode(&mut buffer[offset..], value);
        }
        // SAFETY: each token writes only ASCII digits/boolean text and commas.
        out.push_str(unsafe { std::str::from_utf8_unchecked(&buffer[..offset]) });
    }
    out.push(']');
}

#[inline]
fn magnitude(buffer: &mut [u8; 20], mut value: u64) -> &str {
    if value < 100 {
        let pair = &PAIRS[value as usize];
        // SAFETY: the table contains ASCII digits exclusively.
        return unsafe { std::str::from_utf8_unchecked(&pair[usize::from(value < 10)..]) };
    }
    let mut end = 20;
    while value >= 10_000 {
        let n = (value % 10_000) as usize;
        value /= 10_000;
        buffer[end - 4..end - 2].copy_from_slice(&PAIRS[n / 100]);
        buffer[end - 2..end].copy_from_slice(&PAIRS[n % 100]);
        end -= 4;
    }
    let mut n = value as usize;
    if n >= 100 {
        buffer[end - 2..end].copy_from_slice(&PAIRS[n % 100]);
        n /= 100;
        end -= 2;
    }
    let len = if n < 10 { 1 } else { 2 };
    buffer[end - len..end].copy_from_slice(&PAIRS[n][2 - len..]);
    // SAFETY: the populated suffix is made of decimal ASCII digits only.
    unsafe { std::str::from_utf8_unchecked(&buffer[end - len..]) }
}

#[inline]
pub(super) fn write_number(out: &mut String, number: Number) {
    match number.0 {
        Representation::Unsigned(n) => out.push_str(magnitude(&mut [0; 20], n)),
        Representation::Signed(n) => {
            out.push('-');
            out.push_str(magnitude(&mut [0; 20], n.unsigned_abs()));
        }
        Representation::Float(n) => out.push_str(float::Buffer::new().format_finite(n)),
    }
}

pub(super) fn format_number(number: Number, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match number.0 {
        Representation::Unsigned(n) => f.write_str(magnitude(&mut [0; 20], n)),
        Representation::Signed(n) => {
            f.write_str("-")?;
            f.write_str(magnitude(&mut [0; 20], n.unsigned_abs()))
        }
        Representation::Float(n) => f.write_str(float::Buffer::new().format_finite(n)),
    }
}

#[inline]
pub(super) fn indent(out: &mut String, depth: usize) {
    const SPACES: &str = "                                                                ";
    out.push('\n');
    let mut n = depth * 2;
    while n > SPACES.len() {
        out.push_str(SPACES);
        n -= SPACES.len();
    }
    out.push_str(&SPACES[..n]);
}

pub(super) fn write_value<const PRETTY: bool>(out: &mut String, value: &Value, depth: usize) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Number(n) => write_number(out, *n),
        Value::String(text) => append_string(out, text),
        Value::Array(values) => {
            out.push('[');
            if let Some((first, rest)) = values.split_first() {
                if PRETTY {
                    indent(out, depth + 1);
                }
                write_value::<PRETTY>(out, first, depth + 1);
                for value in rest {
                    out.push(',');
                    if PRETTY {
                        indent(out, depth + 1);
                    }
                    write_value::<PRETTY>(out, value, depth + 1);
                }
                if PRETTY {
                    indent(out, depth);
                }
            }
            out.push(']');
        }
        Value::Object(values) => {
            out.push('{');
            let mut iter = values.iter();
            if let Some((key, value)) = iter.next() {
                if PRETTY {
                    indent(out, depth + 1);
                }
                append_string(out, key);
                out.push_str(if PRETTY { ": " } else { ":" });
                write_value::<PRETTY>(out, value, depth + 1);
                for (key, value) in iter {
                    out.push(',');
                    if PRETTY {
                        indent(out, depth + 1);
                    }
                    append_string(out, key);
                    out.push_str(if PRETTY { ": " } else { ":" });
                    write_value::<PRETTY>(out, value, depth + 1);
                }
                if PRETTY {
                    indent(out, depth);
                }
            }
            out.push('}');
        }
    }
}
