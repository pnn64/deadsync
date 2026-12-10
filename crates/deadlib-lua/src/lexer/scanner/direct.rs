//! Compact tokens for the parser of small, closed source chunks.

use super::{
    Kind, Lexeme, Scanner, TOKEN_START, Token, WORD_CLASS, ascii_identifier_end_slow,
    decimal_token, keyword, quoted_boundary_slow,
};
use crate::Error;

#[derive(Clone, Copy)]
pub(crate) struct DirectToken {
    pub kind: Kind,
    pub line: u32,
    pub end_line: u32,
    /// Number bits or a pair of source offsets, according to the token kind.
    payload: u64,
}

impl DirectToken {
    pub(crate) fn number(self) -> f64 {
        debug_assert_eq!(self.kind, Kind::Number);
        f64::from_bits(self.payload)
    }
}

fn span(start: u32, end: u32) -> u64 {
    u64::from(start) | (u64::from(end) << 32)
}

impl Default for DirectToken {
    fn default() -> Self {
        Self {
            kind: Kind::Eof,
            line: 1,
            end_line: 1,
            payload: 0,
        }
    }
}

/// The direct parser only needs source coordinates for ordinary spellings.
/// Escape and locale processing continue through the common scanner.
#[derive(Default)]
pub(crate) struct DirectScanner {
    scanner: Scanner,
    slow_token: Token,
}

impl DirectScanner {
    pub(crate) fn position(&self) -> usize {
        self.scanner.position()
    }

    pub(crate) fn take_text(&mut self, token: DirectToken) -> Lexeme {
        debug_assert!(matches!(token.kind, Kind::Name | Kind::String));
        let start = token.payload as u32;
        let end = (token.payload >> 32) as u32;
        if start == u32::MAX {
            std::mem::take(&mut self.slow_token.text)
        } else {
            Lexeme::Source {
                start,
                end,
                string_id: 0,
            }
        }
    }

    pub(crate) fn next(&mut self, input: &[u8], token: &mut DirectToken) -> Result<(), Error> {
        self.next_mode::<false>(input, token)
    }

    /// Complete file chunks encounter longer identifiers, comments and
    /// strings than the tiny dynamic expression path. Keep that scanner
    /// specialization out of the dynamic loader's hot code.
    #[cold]
    #[inline(never)]
    pub(crate) fn next_file(&mut self, input: &[u8], token: &mut DirectToken) -> Result<(), Error> {
        self.next_mode::<true>(input, token)
    }

    #[inline(always)]
    pub(crate) fn next_file_inline(
        &mut self,
        input: &[u8],
        token: &mut DirectToken,
    ) -> Result<(), Error> {
        self.next_mode::<true>(input, token)
    }

    #[cold]
    #[inline(never)]
    fn next_slow(&mut self, input: &[u8], token: &mut DirectToken) -> Result<(), Error> {
        let slow = &mut self.slow_token;
        self.scanner.next_closed(input, slow)?;
        let payload = match (&slow.text, slow.kind) {
            (_, Kind::Number) => slow.number.to_bits(),
            (Lexeme::Source { start, end, .. }, _) => span(*start, *end),
            (Lexeme::Owned(_), _) => span(u32::MAX, 0),
        };
        *token = DirectToken {
            kind: slow.kind,
            line: slow.line,
            end_line: slow.end_line,
            payload,
        };
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn skip_crlf_newline(&mut self, input: &[u8], start: usize) -> Result<usize, Error> {
        self.scanner.pos = start;
        self.scanner.newline(input, true)?;
        let mut rest = &input[self.scanner.pos..];
        while let Some((b"        ", tail)) = rest.split_first_chunk::<8>() {
            rest = tail;
        }
        Ok(input.len() - rest.len())
    }

    #[inline(always)]
    fn next_mode<const FILE: bool>(
        &mut self,
        input: &[u8],
        token: &mut DirectToken,
    ) -> Result<(), Error> {
        debug_assert!(input.len() <= u32::MAX as usize);
        if self.next_ascii::<FILE>(input, token)? {
            return Ok(());
        }
        self.next_slow(input, token)
    }

    #[inline(always)]
    fn next_ascii<const FILE: bool>(
        &mut self,
        input: &[u8],
        token: &mut DirectToken,
    ) -> Result<bool, Error> {
        let mut start = self.scanner.pos;
        let c = loop {
            match input.get(start) {
                Some(b' ' | b'\t' | 11 | 12) => start += 1,
                Some(b'\n')
                    if input.get(start + 1) != Some(&b'\r') && self.scanner.line < u32::MAX =>
                {
                    self.scanner.line += 1;
                    start += 1;
                    while matches!(input.get(start), Some(b' ')) {
                        start += 1;
                    }
                }
                Some(b'\n' | b'\r') => {
                    start = self.skip_crlf_newline(input, start)?;
                }
                Some(b'-')
                    if FILE
                        && input[start..].starts_with(b"--")
                        && input.get(start + 2) != Some(&b'[') =>
                {
                    start += 2;
                    while let Some(&b) = input.get(start) {
                        if b == b'\n' || b == b'\r' {
                            break;
                        }
                        start += 1;
                    }
                }
                Some(&c) => break c,
                None => {
                    self.scanner.pos = start;
                    let line = self.scanner.line;
                    *token = DirectToken {
                        kind: Kind::Eof,
                        line,
                        end_line: line,
                        payload: 0,
                    };
                    return Ok(true);
                }
            }
        };
        self.scanner.pos = start;
        let mut end = start + 1;
        let mut payload = 0;
        let kind = match TOKEN_START[usize::from(c)] {
            Kind::Name => {
                let mut kind = Kind::Name;
                let limit = input.len().min(start + 16);
                while end < limit && WORD_CLASS[usize::from(input[end])] == 1 {
                    end += 1;
                }
                if end == limit
                    && end < input.len()
                    && WORD_CLASS[usize::from(input[end])] == 1
                {
                    end += 1 + ascii_identifier_end_slow(&input[end + 1..]);
                }
                if end < input.len() && WORD_CLASS[usize::from(input[end])] == 2 {
                    return Ok(false);
                }
                if end - start >= 2 {
                    kind = keyword(&input[start..end]);
                }
                payload = span(start as u32, end as u32);
                kind
            }
            Kind::Number => {
                if input
                    .get(end)
                    .is_none_or(|&b| b != 0 && b != b'.' && WORD_CLASS[usize::from(b)] == 0)
                {
                    payload = f64::from(c - b'0').to_bits();
                } else {
                    let Some((value, finish)) = decimal_token(input, start, c) else {
                        return Ok(false);
                    };
                    payload = value.to_bits();
                    end = finish;
                }
                Kind::Number
            }
            Kind::Byte(_) => match c {
                b'=' | b'<' | b'>' | b'~' => {
                    let equal = input.get(end) == Some(&b'=');
                    end += usize::from(equal);
                    match (c, equal) {
                        (b'=', false) => Kind::Assign,
                        (b'=', true) => Kind::Eq,
                        (b'<', false) => Kind::Lt,
                        (b'<', true) => Kind::Le,
                        (b'>', false) => Kind::Gt,
                        (b'>', true) => Kind::Ge,
                        (b'~', true) => Kind::Ne,
                        _ => return Ok(false),
                    }
                }
                b'-' if input.get(end) != Some(&b'-') => Kind::Minus,
                b'\'' | b'"' if FILE => {
                    let rest = &input[end..];
                    let mut width = 0usize;
                    let limit = rest.len().min(16);
                    while width < limit {
                        let b = rest[width];
                        if b == c || b == b'\\' || b == b'\n' || b == b'\r' {
                            break;
                        }
                        width += 1;
                    }
                    if width == limit && limit == 16 {
                        width += quoted_boundary_slow(&rest[16..], c);
                    }
                    if rest.get(width) != Some(&c) {
                        return Ok(false);
                    }
                    payload = span(end as u32, (end + width) as u32);
                    end += width + 1;
                    Kind::String
                }
                b'[' if FILE && !matches!(input.get(end), Some(b'[' | b'=')) => Kind::LBracket,
                b'.' if FILE => match input.get(end).copied() {
                    Some(byte) if byte.is_ascii_digit() || byte >= 128 => return Ok(false),
                    Some(b'.' | 0) if matches!(input.get(end + 1), Some(b'.' | 0)) => {
                        end += 2;
                        Kind::Dots
                    }
                    Some(b'.' | 0) => {
                        end += 1;
                        Kind::Concat
                    }
                    _ => Kind::Dot,
                },
                _ => return Ok(false),
            },
            kind => kind,
        };
        self.scanner.pos = end;
        let line = self.scanner.line;
        *token = DirectToken {
            kind,
            line,
            end_line: line,
            payload,
        };
        Ok(true)
    }
}

#[cfg(test)]
#[test]
fn closed_tokens_keep_spelling_and_line_information() {
    let inputs: &[&[u8]] = &[
        b"\r\n  local a = -1.25e+6; if a>=2 and not false then f(a) end",
        b"\n\r                    local x = 1;\r        \t         return x\n                ",
        b"long_name_12345 = [[long\n string]]\n f('a\\n\\000z')",
        b"--[=[long\r\ncomment]=]\r-- line\nvalue = 0x10",
        b"identifier\0..\0x; 1e-",
        b"+ - * / % ^ # ( ) { } [ ] ; : , = == < <= > >= ~= ~ . .. ...",
        b"f('unterminated",
        b"-- empty\r\n -- x\r--y\n a['one']=b[\"two\"]; r=0.5 .. .3 .. ... -- EOF",
        b"--\n[ [==[x]==] [=  --[comment\n",
        b"a\"abc\0def\"; '.' .. 'a\\n'; .\0\0",
        b"local a_very_long_identifier_92 = [[",
        b"  \t\x0b\x0c",
        b"\n\n\n\n\n\n\n\n\nx~=y",
    ];
    for (input, file) in inputs
        .iter()
        .flat_map(|input| [(input, false), (input, true)])
    {
        let mut reference = Scanner::default();
        let mut direct = DirectScanner::default();
        let mut expected = Token::default();
        let mut actual = DirectToken::default();
        loop {
            let expected_result = reference.next_closed(input, &mut expected);
            let actual_result = if file {
                direct.next_file(input, &mut actual)
            } else {
                direct.next(input, &mut actual)
            };
            assert_eq!(actual_result, expected_result, "{input:?}");
            if expected_result.is_err() {
                break;
            }
            assert_eq!(
                (actual.kind, actual.line, actual.end_line),
                (expected.kind, expected.line, expected.end_line)
            );
            match actual.kind {
                Kind::Eof => break,
                Kind::Name | Kind::String => {
                    assert_eq!(
                        direct.take_text(actual).bytes(input),
                        expected.text.bytes(input)
                    );
                }
                Kind::Number => assert_eq!(actual.number().to_bits(), expected.number.to_bits()),
                _ => {}
            }
        }
    }
}
