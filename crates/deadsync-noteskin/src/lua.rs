use crate::script::{trimmed, unquoted};

#[must_use]
pub fn itg_parse_lua_quoted(raw: &str) -> Option<String> {
    let trimmed = raw
        .trim()
        .trim_end_matches(',')
        .trim_end_matches(';')
        .trim();
    if trimmed.len() < 2 {
        return None;
    }
    let bytes = trimmed.as_bytes();
    let quote = bytes[0];
    if (quote != b'"' && quote != b'\'') || bytes[trimmed.len() - 1] != quote {
        return None;
    }
    Some(trimmed[1..trimmed.len() - 1].to_string())
}

#[must_use]
pub fn itg_find_matching(content: &str, open_idx: usize, open: char, close: char) -> Option<usize> {
    // Start at the requested byte instead of decoding the preceding source on
    // every call. Off-boundary indices retain the old next-character behavior.
    let mut start = open_idx.min(content.len());
    while !content.is_char_boundary(start) {
        start += 1;
    }
    let mut depth = 0usize;
    for (idx, ch) in content[start..].char_indices() {
        if ch == open {
            depth += 1;
        } else if ch == close {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(start + idx);
            }
        }
    }
    None
}

#[must_use]
pub const fn itg_skip_ws(content: &str, mut idx: usize) -> usize {
    let bytes = content.as_bytes();
    while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
        idx += 1;
    }
    idx
}

#[must_use]
pub fn itg_split_call_args(raw: &str) -> Vec<String> {
    itg_call_args(raw).map(str::to_owned).collect()
}

/// Borrowed, top-level arguments from an ITG Lua method call.
#[derive(Clone, Debug)]
pub struct ItgCallArgs<'a> {
    raw: &'a str,
    start: usize,
    cursor: usize,
    depth: usize,
    quote: u8,
    finished: bool,
}

#[must_use]
pub fn itg_call_args(raw: &str) -> ItgCallArgs<'_> {
    ItgCallArgs {
        raw,
        start: 0,
        cursor: 0,
        depth: 0,
        quote: 0,
        finished: false,
    }
}

impl<'a> Iterator for ItgCallArgs<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<Self::Item> {
        if self.finished {
            return None;
        }
        let bytes = self.raw.as_bytes();
        while self.cursor < bytes.len() {
            let byte = bytes[self.cursor];
            if self.quote != 0 {
                if byte == self.quote {
                    self.quote = 0;
                }
            } else {
                match byte {
                    b'"' | b'\'' => self.quote = byte,
                    b'(' | b'{' | b'[' => self.depth += 1,
                    b')' | b'}' | b']' => self.depth = self.depth.saturating_sub(1),
                    b',' if self.depth == 0 => {
                        let part = self.raw[self.start..self.cursor].trim();
                        self.cursor += 1;
                        self.start = self.cursor;
                        if !part.is_empty() {
                            return Some(part);
                        }
                        continue;
                    }
                    _ => {}
                }
            }
            self.cursor += 1;
        }

        self.finished = true;
        let tail = self.raw[self.start..].trim();
        (!tail.is_empty()).then_some(tail)
    }
}

fn strip_wrapped_parens(raw: &str) -> &str {
    let mut value = trimmed(raw);
    loop {
        if !(value.starts_with('(') && value.ends_with(')')) {
            break;
        }
        let Some(close) = itg_find_matching(value, 0, '(', ')') else {
            break;
        };
        if close + 1 != value.len() {
            break;
        }
        value = value[1..value.len() - 1].trim();
    }
    value
}

#[must_use]
pub fn itg_parse_lua_float_expr(raw: &str) -> Option<f32> {
    if let Some(value) = plain_decimal(raw.as_bytes()) {
        return Some(value as f32);
    }
    parse_float_expr(raw, &mut |_| None).map(|value| value as f32)
}

/// Most arguments are digits with at most one point and a minus. Up to 16 of
/// them make an integer below 2^53 and an exact power of ten (without a point,
/// one conversion), so a single division rounds like `str::parse`.
fn plain_decimal(bytes: &[u8]) -> Option<f64> {
    const POWERS: [f64; 16] = [
        1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15,
    ];
    let digits = bytes.strip_prefix(b"-").unwrap_or(bytes);
    if digits.len() > 16 {
        return None;
    }
    let mut value = 0u64;
    let mut count = 0usize;
    let mut point = None;
    for &b in digits {
        let digit = b.wrapping_sub(b'0');
        if digit < 10 {
            value = value * 10 + u64::from(digit);
            count += 1;
        } else if b == b'.' && point.is_none() {
            point = Some(count);
        } else {
            return None;
        }
    }
    if count == 0 {
        return None;
    }
    let places = point.map_or(0, |point| count - point);
    let value = value as f64 / POWERS[places & 15];
    Some(if digits.len() < bytes.len() {
        -value
    } else {
        value
    })
}

// Lua arithmetic uses doubles, including expressions passed to math.random's
// integer bounds. Round to actor floats only after evaluating the expression.
pub(crate) fn parse_float_expr(
    raw: &str,
    resolve: &mut impl FnMut(&str) -> Option<f64>,
) -> Option<f64> {
    if raw.len() > 4096 {
        return None;
    }
    float_expr_inner(raw, resolve, 0)
}

fn float_expr_inner(
    raw: &str,
    resolve: &mut impl FnMut(&str) -> Option<f64>,
    level: usize,
) -> Option<f64> {
    if level > 32 {
        return None;
    }
    let value = strip_wrapped_parens(trimmed(raw).trim_end_matches(';'));
    if let Some(v) = itg_parse_lua_float_token(value) {
        return Some(v);
    }
    let bytes = value.as_bytes();
    for operators in [b"+-".as_slice(), b"*/"] {
        let mut depth = 0usize;
        for (idx, &b) in bytes.iter().enumerate().rev() {
            match b {
                b')' => depth += 1,
                b'(' => depth = depth.checked_sub(1)?,
                _ if depth == 0 && operators.contains(&b) => {
                    let left = value[..idx].trim_end();
                    let exponent = left.ends_with(['e', 'E'])
                        && left
                            .as_bytes()
                            .get(left.len().saturating_sub(2))
                            .is_some_and(|b| b.is_ascii_digit() || *b == b'.');
                    if left.is_empty()
                        || (matches!(b, b'+' | b'-')
                            && (left.ends_with(['+', '-', '*', '/']) || exponent))
                    {
                        continue;
                    }
                    let lhs = float_expr_inner(left, resolve, level + 1)?;
                    let rhs = float_expr_inner(&value[idx + 1..], resolve, level + 1)?;
                    let result = match b {
                        b'+' => lhs + rhs,
                        b'-' => lhs - rhs,
                        b'*' => lhs * rhs,
                        b'/' if rhs != 0.0 => lhs / rhs,
                        _ => return None,
                    };
                    return result.is_finite().then_some(result);
                }
                _ => {}
            }
        }
    }
    if let Some(rest) = value.strip_prefix('-') {
        return float_expr_inner(rest, resolve, level + 1).map(|v| -v);
    }
    if let Some(rest) = value.strip_prefix('+') {
        return float_expr_inner(rest, resolve, level + 1);
    }
    resolve(value).filter(|v| v.is_finite())
}

#[must_use]
pub fn itg_find_function_end(content: &str, mut cursor: usize) -> Option<usize> {
    let bytes = content.as_bytes();
    let mut depth = 1usize;
    let mut quote = 0u8;
    while cursor < bytes.len() {
        let b = bytes[cursor];
        if quote != 0 {
            if b == quote {
                quote = 0;
            }
            cursor += 1;
            continue;
        }
        if b == b'"' || b == b'\'' {
            quote = b;
            cursor += 1;
            continue;
        }
        if content[cursor..].starts_with("function")
            && itg_token_boundary(bytes, cursor, "function".len())
        {
            depth += 1;
            cursor += "function".len();
            continue;
        }
        if content[cursor..].starts_with("end") && itg_token_boundary(bytes, cursor, "end".len()) {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(cursor);
            }
            cursor += "end".len();
            continue;
        }
        cursor += 1;
    }
    None
}

const fn itg_token_boundary(bytes: &[u8], start: usize, len: usize) -> bool {
    let prev_ok = if start == 0 {
        true
    } else {
        !is_lua_ident(bytes[start - 1])
    };
    let end = start + len;
    let next_ok = if end >= bytes.len() {
        true
    } else {
        !is_lua_ident(bytes[end])
    };
    prev_ok && next_ok
}

const fn is_lua_ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

#[must_use]
pub fn itg_parse_self_chain_commands(body: &str) -> Option<String> {
    let mut out = String::new();
    let mut cursor = 0usize;
    let mut read_aux = false;
    while let Some(rel) = body[cursor..].find("self:") {
        let mut name_start = cursor + rel + 5;
        loop {
            let Some((name, args, next)) = itg_parse_lua_method_call(body, name_start) else {
                cursor = name_start;
                break;
            };
            // Actor::getaux is a scalar read, not an actor command.
            if name.eq_ignore_ascii_case("getaux") {
                read_aux = true;
                cursor = next;
                break;
            }
            if out.capacity() == 0 {
                out.reserve(body.len());
            } else {
                out.push(';');
            }
            out.push_str(name);
            if !args.is_empty() {
                out.push(',');
                out.push_str(args);
            }
            cursor = next;

            let chain = itg_skip_ws(body, next);
            if body.as_bytes().get(chain).is_some_and(|b| *b == b':') {
                name_start = chain + 1;
                continue;
            }
            break;
        }
    }
    (!out.is_empty() || read_aux).then_some(out)
}

fn itg_parse_lua_method_call(body: &str, name_start: usize) -> Option<(&str, &str, usize)> {
    let bytes = body.as_bytes();
    let mut name_end = name_start;
    while name_end < bytes.len() && is_lua_ident(bytes[name_end]) {
        name_end += 1;
    }
    if name_end == name_start {
        return None;
    }
    let open = itg_skip_ws(body, name_end);
    if bytes.get(open).is_none_or(|b| *b != b'(') {
        return None;
    }
    let close = itg_find_matching(body, open, '(', ')')?;
    Some((
        body[name_start..name_end].trim(),
        body[open + 1..close].trim(),
        close + 1,
    ))
}

#[must_use]
pub fn itg_extract_quoted_strings(input: &str) -> Vec<String> {
    itg_quoted_strings(input).map(str::to_owned).collect()
}

/// Borrowed quoted substrings, in source order, using ITG's simple quote rules.
#[derive(Clone, Debug)]
pub struct ItgQuotedStrings<'a> {
    input: &'a str,
    cursor: usize,
}

#[must_use]
pub const fn itg_quoted_strings(input: &str) -> ItgQuotedStrings<'_> {
    ItgQuotedStrings { input, cursor: 0 }
}

impl<'a> Iterator for ItgQuotedStrings<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<Self::Item> {
        let bytes = self.input.as_bytes();
        while self.cursor < bytes.len() && !matches!(bytes[self.cursor], b'"' | b'\'') {
            self.cursor += 1;
        }
        let quote = *bytes.get(self.cursor)?;
        self.cursor += 1;
        let start = self.cursor;
        while self.cursor < bytes.len() && bytes[self.cursor] != quote {
            self.cursor += 1;
        }
        let value = &self.input[start..self.cursor];
        self.cursor = self.cursor.saturating_add(1);
        Some(value)
    }
}

fn itg_parse_lua_float_token(raw: &str) -> Option<f64> {
    let value = unquoted(raw);
    if value.is_empty() {
        return None;
    }
    if let Ok(v) = value.parse::<f64>() {
        return Some(v);
    }
    if value.contains(',') && !value.contains('.') {
        let patched = value.replace(',', ".");
        return patched.parse::<f64>().ok();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_numbers_round_like_str_parse() {
        for raw in [
            "0",
            "-0",
            "7",
            "0.3",
            "-0.05",
            "5.",
            ".5",
            "-.5",
            "00012.500",
            "16777217",
            "9999999999999999",
            "-0.12345678901234",
            "123456789012345.",
            "0.00000000000001",
        ] {
            let expected = raw.parse::<f64>().unwrap();
            let plain = plain_decimal(raw.as_bytes()).unwrap();
            assert_eq!(plain.to_bits(), expected.to_bits(), "{raw}");
            assert_eq!(
                itg_parse_lua_float_expr(raw).map(f32::to_bits),
                Some((expected as f32).to_bits()),
                "{raw}"
            );
        }
        for raw in [
            "",
            "-",
            ".",
            "-.",
            "+5",
            "1.2.3",
            "1e3",
            " 1",
            "1;",
            "\"1\"",
            "12345678901234567",
        ] {
            assert_eq!(plain_decimal(raw.as_bytes()), None, "{raw}");
        }
        assert_eq!(itg_parse_lua_float_expr(" \"+1e3\";"), Some(1000.0));
    }
}
