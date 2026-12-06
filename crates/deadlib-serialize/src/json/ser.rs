use super::{
    Encode, Number, OrderedValue, Value, Writer, float, scan::first_special, value::Representation,
};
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

/// Append a pretty JSON document to caller-owned output storage.
pub fn append_pretty<T: Encode + ?Sized>(out: &mut String, value: &T) {
    value.encode(&mut Writer::<true>::new(out));
}

/// Append a fallible native value to reusable output storage. Leave the
/// original contents unchanged if conversion fails.
pub fn try_append<E>(
    out: &mut String,
    encode: impl FnOnce(&mut Writer<'_, false>) -> Result<(), E>,
) -> Result<(), E> {
    let start = out.len();
    let result = encode(&mut Writer::new(out));
    if result.is_err() {
        out.truncate(start);
    }
    result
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
        if text.is_empty() {
            return;
        }
        run = first_special(text.as_bytes());
        if run == text.len() {
            out.push_str(text);
            return;
        }
        // Only batch long runs after observing clustered escapes. A sparse
        // long string retains the original wide scan, without a second pass.
        if run <= 32 && text.len() >= run + 256 {
            out.push_str(&text[..run]);
            text = escaped_long(out, &text[run..]);
            if text.is_empty() {
                return;
            }
            run = first_special(text.as_bytes());
            if run == text.len() {
                out.push_str(text);
                return;
            }
        }
    }
}

// Packed escape bytes in little-endian order; the final byte records the
// visible length. The table is indexed only by ASCII escape delimiters.
const ESCAPES: [u64; 128] = {
    let mut table = [0; 128];
    let hex = *b"0123456789abcdef";
    let mut i = 0usize;
    while i < 32 {
        table[i] = u64::from_le_bytes([b'\\', b'u', b'0', b'0', hex[i >> 4], hex[i & 15], 0, 6]);
        i += 1;
    }
    let short = [
        (b'"', b'"'),
        (b'\\', b'\\'),
        (b'\n', b'n'),
        (b'\r', b'r'),
        (b'\t', b't'),
        (8, b'b'),
        (12, b'f'),
    ];
    let mut i = 0;
    while i < short.len() {
        let (byte, suffix) = short[i];
        table[byte as usize] = u64::from_le_bytes([b'\\', suffix, 0, 0, 0, 0, 0, 2]);
        i += 1;
    }
    table
};

// Long escaped runs otherwise repeat a capacity check and a string append
// for every escape. Reserve bounded chunks and commit a single valid UTF-8
// segment at a time. The extra two bytes permit an eight-byte packed store
// even for the final six-byte escape.
#[cold]
fn escaped_long<'a>(out: &mut String, mut text: &'a str) -> &'a str {
    while !text.is_empty() {
        let len = text.floor_char_boundary(text.len().min(512));
        let (chunk, rest) = text.split_at(len);
        let input = chunk.as_bytes();
        let (blocks, tail) = input.as_chunks::<16>();
        let mut masks = [0u16; 32];
        let mut matches = 0usize;
        for (slot, block) in masks.iter_mut().zip(blocks) {
            *slot = super::scan::special_mask16(block);
            matches += slot.count_ones() as usize;
        }
        let tail_mask = tail.iter().enumerate().fold(0u16, |mask, (i, &b)| {
            mask | (u16::from(super::scan::special(b)) << i)
        });
        matches += tail_mask.count_ones() as usize;
        if matches <= 1 {
            // Density has fallen. Return the unconsumed suffix to the
            // ordinary scanner so sparse tails are not scanned per chunk.
            return text;
        }
        // An escaped byte adds at most five bytes to the original length.
        out.reserve(len + matches * 5 + 2);
        // SAFETY: the reservation covers the maximum expansion of every
        // input byte plus the packed store's two-byte padding. Copies read
        // only the current chunk and target disjoint output storage. Every
        // delimiter is ASCII, and replacing it with ASCII preserves UTF-8;
        // chunk ends are code-point boundaries. Only initialized bytes up
        // to the actual output length are published.
        unsafe {
            let output = out.as_mut_vec();
            let base = output.as_mut_ptr().add(output.len());
            let mut dst = base;
            let mut consumed = 0;
            for (block, mut mask) in masks[..blocks.len()]
                .iter()
                .copied()
                .chain(std::iter::once(tail_mask))
                .enumerate()
            {
                while mask != 0 {
                    let i = block * 16 + mask.trailing_zeros() as usize;
                    mask &= mask - 1;
                    let run = i - consumed;
                    std::ptr::copy_nonoverlapping(input.as_ptr().add(consumed), dst, run);
                    dst = dst.add(run);
                    let word = *ESCAPES.get_unchecked(*input.as_ptr().add(i) as usize);
                    dst.cast::<u64>().write_unaligned(word.to_le());
                    dst = dst.add((word >> 56) as usize);
                    consumed = i + 1;
                }
            }
            let tail = len - consumed;
            std::ptr::copy_nonoverlapping(input.as_ptr().add(consumed), dst, tail);
            dst = dst.add(tail);
            output.set_len(output.len() + dst.offset_from(base) as usize);
        }
        text = rest;
        // If a dense section is followed by a long plain run, scan and
        // finish that run once rather than preparing another dense chunk.
        let run = first_special(text.as_bytes());
        if run > 32 || run == text.len() {
            out.push_str(&text[..run]);
            return &text[run..];
        }
    }
    text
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

// Score histories contain dense integer/half-point f64 values. The bounded
// fast path is exactly the reference's fixed-point spelling, including
// negative zero and the required decimal suffix. Other finite values use
// the general shortest-roundtrip formatter.
#[inline]
fn half_point(value: f64) -> Option<u32> {
    let scaled = value.abs() * 2.0;
    if scaled <= 2_000_000_000.0 {
        let n = scaled as u32;
        if f64::from(n) == scaled {
            return Some(n);
        }
    }
    None
}

pub(super) fn compact_f64_array(out: &mut String, values: &[f64]) {
    if values
        .iter()
        .take(8)
        .all(|&value| half_point(value).is_some())
    {
        compact_f64_array_impl::<true>(out, values);
    } else {
        compact_f64_array_impl::<false>(out, values);
    }
}

#[inline]
fn compact_f64_array_impl<const HALF: bool>(out: &mut String, values: &[f64]) {
    if values.is_empty() {
        out.push_str("[]");
        return;
    }
    out.push('[');
    let mut first = true;
    for chunk in values.chunks(32) {
        // Reserve one batch at the formatter's maximum token length. Write
        // directly into the spare capacity instead of copying every formatted
        // value through another temporary buffer.
        // SAFETY: all tokens are ASCII and the length is extended only after
        // the entire initialized batch has been written.
        let bytes = unsafe { out.as_mut_vec() };
        bytes.reserve(chunk.len() * (float::BUFFER_SIZE + 1));
        let start = bytes.len();
        // SAFETY: reserve guarantees enough space for all tokens and commas.
        // The pointer remains valid because no operation below reallocates.
        let output = unsafe { bytes.as_mut_ptr().add(start) };
        let mut offset = 0;
        for &value in chunk {
            if !first {
                // SAFETY: offset is within the reserved batch.
                unsafe { output.add(offset).write(b',') };
                offset += 1;
            }
            first = false;
            if HALF && let Some(n) = half_point(value) {
                if value.is_sign_negative() {
                    // SAFETY: a half-point token fits in BUFFER_SIZE.
                    unsafe { output.add(offset).write(b'-') };
                    offset += 1;
                }
                let mut digits = [0; 20];
                let text = magnitude(&mut digits, u64::from(n >> 1)).as_bytes();
                // SAFETY: the digit source is separate storage and the
                // bounded half-point spelling fits in the token capacity.
                unsafe {
                    std::ptr::copy_nonoverlapping(text.as_ptr(), output.add(offset), text.len());
                }
                offset += text.len();
                // SAFETY: two suffix bytes are included in the token bound.
                unsafe {
                    output.add(offset).write(b'.');
                    output.add(offset + 1).write(b'0' + ((n & 1) as u8) * 5);
                }
                offset += 2;
                continue;
            }
            if value.is_finite() {
                // SAFETY: finite value and at least BUFFER_SIZE spare bytes
                // remain for this token, even on the last batch element.
                offset += unsafe { float::write_f64(value, output.add(offset)) };
            } else {
                // SAFETY: the four-byte null token fits in the reservation.
                unsafe { std::ptr::copy_nonoverlapping(b"null".as_ptr(), output.add(offset), 4) };
                offset += 4;
            }
        }
        // SAFETY: exactly offset bytes of valid ASCII JSON were initialized.
        // Extending the String with them preserves its UTF-8 invariant.
        unsafe { bytes.set_len(start + offset) };
    }
    out.push(']');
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

/// Compact unsigned-ID/boolean map, writing into a single reserved output
/// region. Each entry is at most 29 bytes (quotes, 20 digits, colon,
/// "false", comma), independent of key or value.
#[inline]
pub(super) fn compact_u64_bool_map<S>(
    out: &mut String,
    values: &std::collections::HashMap<u64, bool, S>,
) {
    if values.is_empty() {
        out.push_str("{}");
        return;
    }
    let capacity = values
        .len()
        .checked_mul(29)
        .and_then(|n| n.checked_add(1))
        .expect("JSON map length overflow");
    out.reserve(capacity);
    // SAFETY: the reservation covers the opening brace and the maximum
    // spelling of every entry. All writes are ASCII, and we set the length
    // only after every byte of the new suffix has been initialized.
    unsafe {
        let bytes = out.as_mut_vec();
        let start = bytes.len();
        let len = write_u64_bool_map(bytes.as_mut_ptr().add(start), values);
        bytes.set_len(start + len);
    }
}

/// Encode a compact numeric-key boolean map into caller-owned storage.
/// Returns `None` without writing if the buffer cannot hold the worst-case
/// spelling (2 bytes for an empty map; otherwise 1 + 29 * entry count).
#[inline]
pub fn encode_u64_bool_map_into<'a, S>(
    out: &'a mut [u8],
    values: &std::collections::HashMap<u64, bool, S>,
) -> Option<&'a str> {
    if values.is_empty() {
        out.get_mut(..2)?.copy_from_slice(b"{}");
        return Some("{}");
    }
    let capacity = values.len().checked_mul(29)?.checked_add(1)?;
    if out.len() < capacity {
        return None;
    }
    // SAFETY: capacity covers every possible spelling. The writer
    // initializes exactly len ASCII bytes.
    unsafe {
        let len = write_u64_bool_map(out.as_mut_ptr(), values);
        Some(std::str::from_utf8_unchecked(&out[..len]))
    }
}

// SAFETY: the caller provides a nonempty map and writable storage for
// 1 + 29 * values.len() bytes. All writes are ASCII.
#[inline]
unsafe fn write_u64_bool_map<S>(
    base: *mut u8,
    values: &std::collections::HashMap<u64, bool, S>,
) -> usize {
    unsafe {
        let mut dest = base;
        dest.write(b'{');
        dest = dest.add(1);
        let mut digits = [0; 20];
        for (&key, &value) in values {
            // Pack IDs are generally four or five digits. Write their quote
            // and digit pairs together, keeping the full u64 formatter for
            // every other key.
            if (1_000..100_000).contains(&key) {
                let key = key as u32;
                let low = (key % 10_000) as usize;
                let [a, b] = PAIRS[low / 100];
                let [c, d] = PAIRS[low % 100];
                if key < 10_000 {
                    dest.cast::<[u8; 5]>().write([b'"', a, b, c, d]);
                    dest = dest.add(5);
                } else {
                    dest.cast::<[u8; 6]>()
                        .write([b'"', b'0' + (key / 10_000) as u8, a, b, c, d]);
                    dest = dest.add(6);
                }
            } else if key >= 100_000_000 {
                // Split a wide integer into eight-digit blocks, then emit
                // the padded suffixes with 32-bit digit-pair arithmetic.
                let high = key / 100_000_000;
                let low = (key % 100_000_000) as u32;
                dest.write(b'"');
                dest = dest.add(1);
                let prefix = if high >= 100_000_000 {
                    high / 100_000_000
                } else {
                    high
                };
                let number = magnitude(&mut digits, prefix).as_bytes();
                std::ptr::copy_nonoverlapping(number.as_ptr(), dest, number.len());
                dest = dest.add(number.len());
                if high >= 100_000_000 {
                    dest.cast::<[u8; 8]>()
                        .write(padded_eight((high % 100_000_000) as u32));
                    dest = dest.add(8);
                }
                dest.cast::<[u8; 8]>().write(padded_eight(low));
                dest = dest.add(8);
            } else {
                dest.write(b'"');
                dest = dest.add(1);
                let number = magnitude(&mut digits, key).as_bytes();
                std::ptr::copy_nonoverlapping(number.as_ptr(), dest, number.len());
                dest = dest.add(number.len());
            }
            if value {
                dest.cast::<[u8; 7]>().write(*b"\":true,");
                dest = dest.add(7);
            } else {
                dest.cast::<[u8; 8]>().write(*b"\":false,");
                dest = dest.add(8);
            }
        }
        dest.sub(1).write(b'}');
        dest.offset_from(base) as usize
    }
}

// Zero-padded decimal suffix for a value known to be below 10^8.
#[inline]
fn padded_eight(value: u32) -> [u8; 8] {
    let high = (value / 10_000) as usize;
    let low = (value % 10_000) as usize;
    let [a, b] = PAIRS[high / 100];
    let [c, d] = PAIRS[high % 100];
    let [e, f] = PAIRS[low / 100];
    let [g, h] = PAIRS[low % 100];
    [a, b, c, d, e, f, g, h]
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

pub(super) fn write_ordered_value<const PRETTY: bool>(
    out: &mut String,
    value: &OrderedValue<'_>,
    depth: usize,
) {
    match value {
        OrderedValue::Null => out.push_str("null"),
        OrderedValue::Bool(true) => out.push_str("true"),
        OrderedValue::Bool(false) => out.push_str("false"),
        OrderedValue::Number(n) => write_number(out, *n),
        OrderedValue::String(text) => append_string(out, text),
        OrderedValue::Array(values) => {
            out.push('[');
            if let Some((first, rest)) = values.split_first() {
                if PRETTY {
                    indent(out, depth + 1);
                }
                write_ordered_value::<PRETTY>(out, first, depth + 1);
                for value in rest {
                    out.push(',');
                    if PRETTY {
                        indent(out, depth + 1);
                    }
                    write_ordered_value::<PRETTY>(out, value, depth + 1);
                }
                if PRETTY {
                    indent(out, depth);
                }
            }
            out.push(']');
        }
        OrderedValue::Object(values) => {
            out.push('{');
            if let Some(((key, value), rest)) = values.split_first() {
                if PRETTY {
                    indent(out, depth + 1);
                }
                append_string(out, key);
                out.push_str(if PRETTY { ": " } else { ":" });
                write_ordered_value::<PRETTY>(out, value, depth + 1);
                for (key, value) in rest {
                    out.push(',');
                    if PRETTY {
                        indent(out, depth + 1);
                    }
                    append_string(out, key);
                    out.push_str(if PRETTY { ": " } else { ":" });
                    write_ordered_value::<PRETTY>(out, value, depth + 1);
                }
                if PRETTY {
                    indent(out, depth);
                }
            }
            out.push('}');
        }
    }
}
