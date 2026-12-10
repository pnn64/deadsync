//! Resumable lexical state over append-only input.
use super::{Kind, Lexeme, Token, parse_number};
use crate::memory::fallible::{self, SliceExt, VecExt};
use crate::pattern::{ascii_alphanumeric_lanes, byte_run, scan_boundary};
use crate::{Error, ErrorKind};

#[derive(Clone, Copy, Debug)]
enum State {
    Deprecated,
    Skip,
    Comment,
    LineComment,
    Word,
    Number,
    Exponent,
    NumberTail,
    Bracket {
        comment: bool,
        equals: usize,
    },
    LongStart {
        comment: bool,
        equals: usize,
    },
    Long {
        comment: bool,
        equals: usize,
    },
    LongClose {
        comment: bool,
        equals: usize,
        seen: usize,
    },
    Quoted(u8),
    Escape(u8),
    Decimal {
        quote: u8,
        value: u16,
        count: u8,
    },
    Emit,
}

// A collision-free table for the reserved spellings. First and last
// fixed-size chunks overlap for short names and cover every byte.
#[derive(Clone, Copy)]
struct Keyword {
    spelling: u64,
    len: u8,
    kind: Kind,
}
impl Keyword {
    const fn new(word: &[u8], kind: Kind) -> Self {
        let n = word.len();
        let spelling = if n >= 4 {
            let head = u32::from_le_bytes([word[0], word[1], word[2], word[3]]);
            let tail = u32::from_le_bytes([word[n - 4], word[n - 3], word[n - 2], word[n - 1]]);
            head as u64 | ((tail as u64) << 32)
        } else if n >= 2 {
            let head = u16::from_le_bytes([word[0], word[1]]);
            let tail = u16::from_le_bytes([word[n - 2], word[n - 1]]);
            head as u64 | ((tail as u64) << 32)
        } else {
            0
        };
        Self {
            spelling,
            len: n as u8,
            kind,
        }
    }
}
const KEYWORDS: [Keyword; 64] = {
    let mut table = [Keyword::new(b"", Kind::Name); 64];
    table[0] = Keyword::new(b"repeat", Kind::Repeat);
    table[1] = Keyword::new(b"true", Kind::True);
    table[5] = Keyword::new(b"local", Kind::Local);
    table[6] = Keyword::new(b"end", Kind::End);
    table[9] = Keyword::new(b"nil", Kind::Nil);
    table[11] = Keyword::new(b"while", Kind::While);
    table[16] = Keyword::new(b"function", Kind::Function);
    table[17] = Keyword::new(b"do", Kind::Do);
    table[19] = Keyword::new(b"in", Kind::In);
    table[20] = Keyword::new(b"else", Kind::Else);
    table[24] = Keyword::new(b"false", Kind::False);
    table[25] = Keyword::new(b"or", Kind::Or);
    table[26] = Keyword::new(b"break", Kind::Break);
    table[32] = Keyword::new(b"until", Kind::Until);
    table[35] = Keyword::new(b"elseif", Kind::ElseIf);
    table[43] = Keyword::new(b"if", Kind::If);
    table[49] = Keyword::new(b"not", Kind::Not);
    table[50] = Keyword::new(b"return", Kind::Return);
    table[54] = Keyword::new(b"then", Kind::Then);
    table[58] = Keyword::new(b"and", Kind::And);
    table[63] = Keyword::new(b"for", Kind::For);
    table
};

#[inline]
pub(crate) fn keyword(text: &[u8]) -> Kind {
    let len = text.len();
    if !(2..=8).contains(&len) {
        return Kind::Name;
    }
    let index = (len + 3 * usize::from(text[0]) + 13 * usize::from(text[len - 1])) & 63;
    let entry = KEYWORDS[index];
    if usize::from(entry.len) != len {
        return Kind::Name;
    }
    let spelling = if len >= 4 {
        let head = u32::from_le_bytes(*text.first_chunk::<4>().unwrap());
        let tail = u32::from_le_bytes(*text.last_chunk::<4>().unwrap());
        u64::from(head) | (u64::from(tail) << 32)
    } else {
        let head = u16::from_le_bytes(*text.first_chunk::<2>().unwrap());
        let tail = u16::from_le_bytes(*text.last_chunk::<2>().unwrap());
        u64::from(head) | (u64::from(tail) << 32)
    };
    if spelling == entry.spelling {
        entry.kind
    } else {
        Kind::Name
    }
}

fn empty(line: u32) -> Token {
    Token {
        kind: Kind::Eof,
        line,
        end_line: line,
        symbol: 0,
        text: Lexeme::default(),
        number: 0.0,
    }
}

fn scan_token_boundary(bytes: &[u8], boundary: impl Fn(u8) -> bool) -> usize {
    let (prefix, rest) = bytes.split_at(bytes.len().min(8));
    prefix
        .iter()
        .position(|&byte| boundary(byte))
        .unwrap_or_else(|| prefix.len() + scan_boundary(rest, boundary))
}

fn scan_token_delimiters<const N: usize>(bytes: &[u8], needles: [u8; N]) -> usize {
    let (prefix, rest) = bytes.split_at(bytes.len().min(8));
    prefix
        .iter()
        .position(|b| needles.contains(b))
        .unwrap_or_else(|| prefix.len() + crate::pattern::scan_delimiters(rest, needles))
}

// 0 = ASCII non-word, 1 = ASCII identifier/digit/underscore, 2 = non-ASCII (>= 128).
const WORD_CLASS: [u8; 256] = {
    let mut table = [0u8; 256];
    let mut index = 0;
    while index < 256 {
        let byte = index as u8;
        table[index] = if byte >= 128 {
            2
        } else if byte.is_ascii_alphanumeric() || byte == b'_' {
            1
        } else {
            0
        };
        index += 1;
    }
    table
};

fn word_boundary(byte: u8) -> bool {
    !(byte.is_ascii_alphanumeric() | (byte == b'_'))
}

#[cold]
#[inline(never)]
fn ascii_identifier_end_slow(bytes: &[u8]) -> usize {
    ascii_identifier_end(bytes)
}

fn ascii_identifier_end(bytes: &[u8]) -> usize {
    const LOW: u64 = 0x7f7f_7f7f_7f7f_7f7f;
    const HIGH: u64 = !LOW;
    const UNDERSCORES: u64 = u64::from_le_bytes([b'_'; 8]);
    let (chunks, tail) = bytes.as_chunks::<8>();
    for (index, &chunk) in chunks.iter().enumerate() {
        let word = u64::from_le_bytes(chunk);
        let different = word ^ UNDERSCORES;
        // The low seven bits plus 127 fit in one byte. This marks every
        // underscore exactly, even next to a non-ASCII byte.
        let underscores = !(((different & LOW) + LOW) | different) & HIGH;
        let boundary = !(ascii_alphanumeric_lanes(word) | underscores) & HIGH;
        if boundary != 0 {
            return index * 8 + (boundary.trailing_zeros() / 8) as usize;
        }
    }
    bytes.len() - tail.len()
        + tail
            .iter()
            .position(|&byte| word_boundary(byte))
            .unwrap_or(tail.len())
}

fn number_boundary(byte: u8) -> bool {
    !(byte.is_ascii_digit() | (byte == b'.'))
}

// Punctuation that needs neither lookahead nor locale handling is complete
// after one byte. Name, Number, and Byte select the multi-byte scanners.
const TOKEN_START: [Kind; 256] = {
    let mut kinds = [Kind::Eof; 256];
    let mut index = 0;
    while index < kinds.len() {
        let byte = index as u8;
        kinds[index] = match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => Kind::Name,
            b'0'..=b'9' => Kind::Number,
            b'+' => Kind::Plus,
            b'*' => Kind::Star,
            b'/' => Kind::Slash,
            b'%' => Kind::Percent,
            b'^' => Kind::Caret,
            b'#' => Kind::Hash,
            b'(' => Kind::LParen,
            b')' => Kind::RParen,
            b'{' => Kind::LBrace,
            b'}' => Kind::RBrace,
            b']' => Kind::RBracket,
            b';' => Kind::Semi,
            b':' => Kind::Colon,
            b',' => Kind::Comma,
            _ => Kind::Byte(byte),
        };
        index += 1;
    }
    kinds
};

#[inline]
fn decimal_token(input: &[u8], start: usize, first: u8) -> Option<(f64, usize)> {
    let next_pos = start + 1;
    let mut value = u64::from(first - b'0');
    let Some(&b) = input.get(next_pos) else {
        return Some((value as f64, next_pos));
    };
    let d = b.wrapping_sub(b'0');
    if d > 9 {
        if b == b'.' {
            let (number, width) = decimal_fraction(&input[next_pos + 1..], value, 14)?;
            return Some((number, next_pos + 1 + width));
        }
        return (b != 0 && WORD_CLASS[usize::from(b)] == 0).then_some((value as f64, next_pos));
    }
    value = value * 10 + u64::from(d);
    decimal_token_tail(input, start + 2, value)
}

#[inline]
fn decimal_token_tail(input: &[u8], start: usize, mut value: u64) -> Option<(f64, usize)> {
    let tail = &input[start..];
    // Short integers are exact in f64. Leave other numeric forms and
    // ambiguous boundaries to the ordinary scanner.
    for (offset, &byte) in tail.iter().take(14).enumerate() {
        let digit = byte.wrapping_sub(b'0');
        if digit > 9 {
            let end = start + offset;
            if byte == b'.' {
                let (number, width) = decimal_fraction(&input[end + 1..], value, 13 - offset)?;
                return Some((number, end + 1 + width));
            }
            return (byte != 0 && WORD_CLASS[usize::from(byte)] == 0)
                .then_some((value as f64, end));
        }
        value = value * 10 + u64::from(digit);
    }
    (tail.len() < 14).then_some((value as f64, input.len()))
}

#[inline(never)]
fn decimal_fraction(tail: &[u8], mut value: u64, remaining_digits: usize) -> Option<(f64, usize)> {
    let mut divisor = 1u64;
    let mut width = 0;
    for &byte in tail {
        let digit = byte.wrapping_sub(b'0');
        if digit > 9 {
            if byte == 0 || !byte.is_ascii() || byte == b'.' || !word_boundary(byte) {
                return None;
            }
            break;
        }
        if width == remaining_digits {
            return None;
        }
        value = value * 10 + u64::from(digit);
        divisor *= 10;
        width += 1;
    }
    // Both operands are exact in binary64, so division rounds once.
    Some((value as f64 / divisor as f64, width))
}

fn locale_token_end(
    bytes: &[u8],
    ascii_boundary: impl Fn(u8) -> bool,
    non_ascii: impl Fn(u8) -> bool,
) -> usize {
    let mut end = scan_token_boundary(bytes, &ascii_boundary);
    while bytes
        .get(end)
        .is_some_and(|&byte| byte >= 128 && non_ascii(byte))
    {
        end += 1;
        end += scan_token_boundary(&bytes[end..], &ascii_boundary);
    }
    end
}

fn quoted_boundary(bytes: &[u8], quote: u8) -> usize {
    scan_token_delimiters(bytes, [quote, b'\\', b'\n', b'\r'])
}

#[cold]
#[inline(never)]
fn quoted_boundary_slow(bytes: &[u8], quote: u8) -> usize {
    quoted_boundary(bytes, quote)
}

#[derive(Clone, Copy, Debug, Default)]
enum Buffer {
    #[default]
    Empty,
    Raw(usize, usize),
    String(usize, usize),
}

/// Input retains its prefix between calls. `None` requests more bytes; an EOF
/// token is emitted only after `closed` is true. Partial tokens retain their
/// cursor and decoded string bytes rather than rescanning earlier input.
#[derive(Debug)]
pub(crate) struct Scanner {
    pos: usize,
    start: usize,
    line: u32,
    state: State,
    token: Token,
    text: Vec<u8>,
    buffer: Buffer,
    closed: ClosedTokens,
}

mod direct;
mod replay;
pub(crate) use direct::{DirectScanner, DirectToken};
pub(crate) use replay::ClosedTokens;

impl Default for Scanner {
    fn default() -> Self {
        Self {
            pos: 0,
            start: 0,
            line: 1,
            state: State::Skip,
            token: empty(1),
            text: Vec::new(),
            buffer: Buffer::Empty,
            closed: ClosedTokens::default(),
        }
    }
}

impl Scanner {
    pub(crate) fn with_closed_tokens(state: ClosedTokens) -> Self {
        Self {
            closed: state,
            ..Self::default()
        }
    }

    pub(crate) fn into_closed_tokens(mut self) -> ClosedTokens {
        self.closed.end();
        self.closed
    }

    pub(crate) fn restart(&mut self) {
        self.closed.end();
        *self = Self::with_closed_tokens(std::mem::take(&mut self.closed));
    }

    pub(crate) fn begin_closed(&mut self, input: &[u8]) {
        self.closed.begin(input);
    }

    #[inline]
    pub(crate) fn closed_history_idle(&self) -> bool {
        self.closed.idle()
    }

    pub(crate) fn position(&self) -> usize {
        self.pos
    }
    pub(crate) fn skip_closed_bytes(&mut self, pos: usize, line: u32) {
        debug_assert!(matches!(self.state, State::Skip) && pos >= self.pos);
        self.pos = pos;
        self.line = line;
    }

    pub(crate) fn name_span(&self) -> (usize, usize) {
        match self.buffer {
            Buffer::Raw(start, end) => (start, end),
            _ => unreachable!("completed name token has a source span"),
        }
    }
    pub(crate) fn line(&self) -> u32 {
        self.line
    }
    pub(crate) fn near_buffer(&self, input: &[u8]) -> Result<Vec<u8>, Error> {
        Ok(match self.buffer {
            Buffer::Empty => Vec::new(),
            Buffer::Raw(start, end) => input[start..end].try_to_vec()?,
            Buffer::String(start, end) => {
                // Decode only a failed diagnostic's completed string token.
                // Successful scans keep no duplicate lexical byte buffer.
                let raw = &input[start..end];
                let token = Self::default()
                    .next(raw, true)?
                    .expect("closed string input");
                let prefix = if matches!(raw[0], b'\'' | b'"') {
                    1
                } else {
                    raw[1..]
                        .iter()
                        .position(|&b| b == b'[')
                        .expect("long string delimiter")
                        + 2
                };
                let text = token.text.bytes(raw);
                let mut out = fallible::with_capacity(prefix * 2 + text.len())?;
                out.try_extend_from_slice(&raw[..prefix])?;
                out.try_extend_from_slice(text)?;
                out.try_extend(
                    raw[..prefix]
                        .iter()
                        .map(|&b| if b == b'[' { b']' } else { b }),
                )?;
                out
            }
        })
    }
    fn diagnostic(&self, message: &str, near: &[u8]) -> Error {
        let build = || -> Result<Error, Error> {
            let mut bytes = message.as_bytes().try_to_vec()?;
            bytes.try_extend_from_slice(b" near '")?;
            bytes.try_extend_from_slice(
                &near[..near.iter().position(|&b| b == 0).unwrap_or(near.len())],
            )?;
            bytes.try_push(b'\'')?;
            Ok(Error::try_from_bytes(ErrorKind::Syntax, self.line, bytes))
        };
        build().unwrap_or_else(|error| error)
    }
    fn string_error(&self, message: &str, input: &[u8]) -> Error {
        let build = || -> Result<Error, Error> {
            let mut near = fallible::vec([input[self.start]])?;
            near.try_extend_from_slice(&self.text)?;
            Ok(self.diagnostic(message, &near))
        };
        build().unwrap_or_else(|error| error)
    }
    pub(crate) fn heap_bytes(&self) -> usize {
        self.text.capacity() + self.token.text.heap_bytes() + self.closed.heap_bytes()
    }
    fn skip_horizontal_space(&mut self, input: &[u8]) {
        let tail = &input[self.pos + 1..];
        self.pos += 1 + scan_token_boundary(tail, |byte| {
            !((byte == b' ') | (byte == b'\t') | (byte.wrapping_sub(11) <= 1))
        });
    }
    fn skip_line_comment(&mut self, input: &[u8]) {
        self.pos += crate::pattern::scan_delimiters(&input[self.pos..], [b'\n', b'\r']);
    }
    fn skip_bracket_equals(&mut self, input: &[u8]) -> usize {
        if input.get(self.pos) != Some(&b'=') {
            return 0;
        }
        let count = byte_run(&input[self.pos..], b'=');
        self.pos += count;
        count
    }
    fn newline(&mut self, input: &[u8], closed: bool) -> Result<bool, Error> {
        if self.pos + 1 == input.len() && !closed {
            return Ok(false);
        }
        let first = input[self.pos];
        self.pos += 1;
        if matches!(
            (first, input.get(self.pos)),
            (b'\r', Some(b'\n')) | (b'\n', Some(b'\r'))
        ) {
            self.pos += 1;
        }
        self.line = self.line.checked_add(1).ok_or_else(|| {
            Error::new_static(ErrorKind::Limit, self.line, "too many source lines")
        })?;
        Ok(true)
    }

    fn emit(&mut self, kind: Kind) {
        self.buffer = match kind {
            Kind::Name
            | Kind::Number
            | Kind::And
            | Kind::Break
            | Kind::Do
            | Kind::Else
            | Kind::ElseIf
            | Kind::End
            | Kind::False
            | Kind::For
            | Kind::Function
            | Kind::If
            | Kind::In
            | Kind::Local
            | Kind::Nil
            | Kind::Not
            | Kind::Or
            | Kind::Repeat
            | Kind::Return
            | Kind::Then
            | Kind::True
            | Kind::Until
            | Kind::While => Buffer::Raw(self.start, self.pos),
            Kind::String => Buffer::String(self.start, self.pos),
            Kind::Dot | Kind::Concat | Kind::Dots | Kind::LBracket => {
                Buffer::Raw(self.start, self.start + 1)
            }
            _ => Buffer::Empty,
        };
        self.token.end_line = self.line;
        self.token.kind = kind;
        self.state = State::Emit;
    }

    fn string(&mut self) -> Result<(), Error> {
        self.token.text = Lexeme::Owned(
            std::mem::take(&mut self.text)
                .try_into_boxed_slice()?
                .into(),
        );
        self.emit(Kind::String);
        Ok(())
    }

    /// Borrow an unmodified long string from complete input.
    #[inline(never)]
    fn closed_bracket(&mut self, input: &[u8], out: &mut Token) -> Result<bool, Error> {
        let start = self.pos;
        let delimiter = &input[start + 1..];
        let equals = if delimiter.first() == Some(&b'=') {
            byte_run(delimiter, b'=')
        } else {
            0
        };
        let opening = start + 1 + equals;
        let line = self.line;
        if input.get(opening) != Some(&b'[') {
            if equals != 0 {
                return Ok(false);
            }
            self.pos = opening;
            *out = Token {
                kind: Kind::LBracket,
                ..empty(line)
            };
            return Ok(true);
        }

        let mut first = opening + 1;
        let mut end_line = line;
        if let Some(&newline @ (b'\r' | b'\n')) = input.get(first) {
            first += 1;
            if matches!(
                (newline, input.get(first)),
                (b'\r', Some(b'\n')) | (b'\n', Some(b'\r'))
            ) {
                first += 1;
            }
            let Some(next_line) = end_line.checked_add(1) else {
                return Ok(false);
            };
            end_line = next_line;
        }

        let mut end = first;
        let nested = if equals == 0 { b'[' } else { b']' };
        loop {
            end += scan_token_delimiters(&input[end..], [b']', b'\n', b'\r', nested]);
            match input.get(end) {
                Some(b']') => {
                    let tail = &input[end + 1..];
                    let seen = if tail.first() == Some(&b'=') {
                        byte_run(tail, b'=')
                    } else {
                        0
                    };
                    if seen == equals && tail.get(seen) == Some(&b']') {
                        let text = Lexeme::source(input, first, end)?;
                        self.pos = end + 2 + seen;
                        self.line = end_line;
                        *out = Token {
                            kind: Kind::String,
                            line,
                            end_line,
                            text,
                            ..empty(line)
                        };
                        return Ok(true);
                    }
                    end += 1 + seen;
                }
                Some(b'\n') => {
                    let Some(next_line) = end_line.checked_add(1) else {
                        return Ok(false);
                    };
                    end_line = next_line;
                    end += 1;
                }
                Some(b'[') if input.get(end + 1) != Some(&b'[') => end += 1,
                Some(b'\r') => {
                    return self.closed_short_bracket(input, first, end, equals, end_line, out);
                }
                // Longer normalized strings and nested [[ use the resumable scanner.
                _ => return Ok(false),
            }
        }
    }

    /// A short complete literal can normalize its newlines in inline storage.
    /// An unfinished or oversized literal restarts through the resumable scanner.
    #[inline(never)]
    fn closed_short_bracket(
        &mut self,
        input: &[u8],
        first: usize,
        mut position: usize,
        equals: usize,
        mut end_line: u32,
        out: &mut Token,
    ) -> Result<bool, Error> {
        use crate::memory::text::Text;
        if crate::memory::compilation::active() {
            return Ok(false);
        }
        let mut bytes = [0; Text::INLINE_CAPACITY];
        let prefix = &input[first..position];
        let mut len = prefix.len();
        let Some(initial) = bytes.get_mut(..len) else {
            return Ok(false);
        };
        initial.copy_from_slice(prefix);
        // The complete scanner has already counted the LF in an LFCR pair.
        if prefix.last() == Some(&b'\n') {
            position += 1;
        }
        while let Some(&byte) = input.get(position) {
            if byte == b']' {
                let delimiter = &input[position + 1..];
                if delimiter.get(equals) == Some(&b']')
                    && delimiter[..equals].iter().all(|&b| b == b'=')
                {
                    let text = Lexeme::Owned(Text::new(&bytes[..len])?);
                    *out = Token {
                        kind: Kind::String,
                        line: self.line,
                        end_line,
                        text,
                        ..empty(self.line)
                    };
                    self.pos = position + 2 + equals;
                    self.line = end_line;
                    return Ok(true);
                }
            }
            let Some(output) = bytes.get_mut(len) else {
                return Ok(false);
            };
            position += 1;
            if equals == 0 && byte == b'[' && input.get(position) == Some(&b'[') {
                return Ok(false);
            }
            if matches!(byte, b'\r' | b'\n') {
                let Some(line) = end_line.checked_add(1) else {
                    return Ok(false);
                };
                end_line = line;
                let other = if byte == b'\n' { b'\r' } else { b'\n' };
                if input.get(position) == Some(&other) {
                    position += 1;
                }
                *output = b'\n';
            } else {
                *output = byte;
            }
            len += 1;
        }
        Ok(false)
    }

    /// Decode short escaped literals directly from complete input. A token
    /// which needs diagnostics, more storage, or a compilation budget uses
    /// the unchanged resumable decoder from the original opening quote.
    #[inline(never)]
    fn closed_short_quote(
        &mut self,
        input: &[u8],
        start: usize,
        prefix: usize,
        quote: u8,
        out: &mut Token,
    ) -> Result<bool, Error> {
        use crate::memory::text::Text;
        if crate::memory::compilation::active() || self.closed.recording() {
            return Ok(false);
        }
        let mut decoded = [0; Text::INLINE_CAPACITY];
        let Some(head) = decoded.get_mut(..prefix) else {
            return Ok(false);
        };
        let first = start + 1;
        head.copy_from_slice(&input[first..first + prefix]);
        let mut len = prefix;
        let mut pos = first + prefix;
        let mut line = self.line;
        while let Some(&byte) = input.get(pos) {
            if byte == quote {
                let text = Lexeme::Owned(Text::new(&decoded[..len])?);
                *out = Token {
                    kind: Kind::String,
                    line: self.line,
                    end_line: line,
                    text,
                    ..empty(self.line)
                };
                self.pos = pos + 1;
                self.line = line;
                return Ok(true);
            }
            let Some(slot) = decoded.get_mut(len) else {
                return Ok(false);
            };
            pos += 1;
            if byte == b'\n' || byte == b'\r' {
                return Ok(false);
            }
            let value = if byte != b'\\' {
                byte
            } else {
                let Some(&escape) = input.get(pos) else {
                    return Ok(false);
                };
                if matches!(escape, b'\r' | b'\n') {
                    pos += 1;
                    if matches!(
                        (escape, input.get(pos)),
                        (b'\r', Some(b'\n')) | (b'\n', Some(b'\r'))
                    ) {
                        pos += 1;
                    }
                    let Some(next) = line.checked_add(1) else {
                        return Ok(false);
                    };
                    line = next;
                    b'\n'
                } else if escape.is_ascii_digit() {
                    let mut value = 0u16;
                    for _ in 0..3 {
                        let Some(&digit) = input.get(pos) else {
                            break;
                        };
                        if !digit.is_ascii_digit() {
                            // A locale-specific non-ASCII decimal digit belongs
                            // to the resumable diagnostic path.
                            if digit >= 128 && crate::locale::is_digit(digit) {
                                return Ok(false);
                            }
                            break;
                        }
                        value = value * 10 + u16::from(digit - b'0');
                        pos += 1;
                    }
                    let Ok(value) = u8::try_from(value) else {
                        return Ok(false);
                    };
                    value
                } else {
                    if escape >= 128 && crate::locale::is_digit(escape) {
                        return Ok(false);
                    }
                    pos += 1;
                    match escape {
                        b'a' => 7,
                        b'b' => 8,
                        b'f' => 12,
                        b'n' => 10,
                        b'r' => 13,
                        b't' => 9,
                        b'v' => 11,
                        c => c,
                    }
                }
            };
            *slot = value;
            len += 1;
        }
        Ok(false)
    }

    /// Scan one common token before the next possible reader boundary.
    /// Reader boundaries and uncommon tokens fall through to the resumable
    /// scanner. The parser that restarts on errors only needs scanner spans
    /// for names too large to borrow.
    fn fast<const CLOSED: bool, const DIAGNOSTICS: bool>(
        &mut self,
        input: &[u8],
        out: &mut Token,
    ) -> Result<bool, Error> {
        if self.pos == 0 && input.len() >= 64 {
            let first = input[0];
            if matches!(first, b'\n' | b'\r') && input[..8] == [first; 8] {
                // Leave the last newline for pairing and overflow checks.
                let count = (byte_run(input, first) - 1).min((u32::MAX - self.line) as usize);
                self.pos = count;
                self.line += count as u32;
            }
        }
        let c = loop {
            let Some(&byte) = input.get(self.pos) else {
                if !CLOSED {
                    return Ok(false);
                }
                if DIAGNOSTICS {
                    self.buffer = Buffer::Empty;
                }
                *out = empty(self.line);
                return Ok(true);
            };
            match byte {
                b' ' | b'\t' | 11 | 12 => {
                    self.skip_horizontal_space(input);
                }
                b'\n' | b'\r' => {
                    if !self.newline(input, CLOSED)? {
                        return Ok(false);
                    }
                }
                b'-' if input[self.pos..].starts_with(b"--")
                    && (CLOSED || self.pos + 2 < input.len())
                    && input.get(self.pos + 2) != Some(&b'[') =>
                {
                    self.pos += 2;
                    self.skip_line_comment(input);
                    if !CLOSED && self.pos == input.len() {
                        self.state = State::LineComment;
                        return Ok(false);
                    }
                }
                _ => break byte,
            }
        };
        let start = self.pos;
        let mut text = Lexeme::default();
        let mut number = 0.0;
        let (kind, end) = match TOKEN_START[usize::from(c)] {
            Kind::Name => {
                let tail = &input[start + 1..];
                let end = start + 1 + ascii_identifier_end(tail);
                if input.get(end).is_some_and(|&b| b >= 128) {
                    return Ok(false);
                }
                let word = &input[start..end];
                let kind = keyword(word);
                if kind == Kind::Name {
                    text = Lexeme::source(input, start, end)?;
                }
                (kind, end)
            }
            Kind::Number => {
                if let Some((value, end)) = decimal_token(input, start, c) {
                    number = value;
                    (Kind::Number, end)
                } else {
                    let tail = &input[start + 1..];
                    let mut end = start + 1 + scan_token_boundary(tail, number_boundary);
                    if matches!(input.get(end), Some(b'e' | b'E' | 0)) {
                        end += 1;
                        if matches!(input.get(end), Some(b'+' | b'-' | 0)) {
                            end += 1;
                        }
                    }
                    end += scan_token_boundary(&input[end..], word_boundary);
                    if input.get(end).is_some_and(|&b| b >= 128) {
                        return Ok(false);
                    }
                    let Some(value) = parse_number(&input[start..end]) else {
                        return Ok(false);
                    };
                    number = value;
                    (Kind::Number, end)
                }
            }
            Kind::Byte(_) => match c {
                b'\'' | b'"' => {
                    let rest = &input[start + 1..];
                    let len = quoted_boundary(rest, c);
                    if rest.get(len) != Some(&c) {
                        if CLOSED && !DIAGNOSTICS && rest.get(len) == Some(&b'\\') {
                            return self.closed_short_quote(input, start, len, c, out);
                        }
                        return Ok(false);
                    }
                    text = Lexeme::source(input, start + 1, start + 1 + len)?;
                    (Kind::String, start + len + 2)
                }
                b'[' if CLOSED && !DIAGNOSTICS => return self.closed_bracket(input, out),
                b'-' if input.get(start + 1) != Some(&b'-') => (Kind::Minus, start + 1),
                b'.' => match input.get(start + 1).copied() {
                    Some(byte) if crate::locale::is_digit(byte) => return Ok(false),
                    Some(b'.' | 0) if matches!(input.get(start + 2), Some(b'.' | 0)) => {
                        (Kind::Dots, start + 3)
                    }
                    Some(b'.' | 0) => (Kind::Concat, start + 2),
                    _ => (Kind::Dot, start + 1),
                },
                b'=' | b'<' | b'>' | b'~' => {
                    let equal = input.get(start + 1) == Some(&b'=');
                    let kind = match (c, equal) {
                        (b'=', true) => Kind::Eq,
                        (b'=', false) => Kind::Assign,
                        (b'<', true) => Kind::Le,
                        (b'<', false) => Kind::Lt,
                        (b'>', true) => Kind::Ge,
                        (b'>', false) => Kind::Gt,
                        (b'~', true) => Kind::Ne,
                        _ => Kind::Byte(c),
                    };
                    (kind, start + 1 + usize::from(equal))
                }
                _ => return Ok(false),
            },
            kind => (kind, start + 1),
        };
        // Lua fetches the following byte before publishing a token.
        if !CLOSED && end == input.len() {
            return Ok(false);
        }
        self.pos = end;
        if DIAGNOSTICS {
            self.buffer = match kind {
                Kind::String => Buffer::String(start, end),
                Kind::Dot | Kind::Concat | Kind::Dots => Buffer::Raw(start, start + 1),
                Kind::Name | Kind::Number => Buffer::Raw(start, end),
                _ if c.is_ascii_alphabetic() => Buffer::Raw(start, end),
                _ => Buffer::Empty,
            };
        } else if kind == Kind::Name && matches!(text, Lexeme::Owned(_)) {
            self.buffer = Buffer::Raw(start, end);
        }
        out.kind = kind;
        out.line = self.line;
        out.end_line = self.line;
        out.text = text;
        out.number = number;
        Ok(true)
    }

    /// Scan complete input for the parser that restarts on a syntax error.
    pub(crate) fn next_closed(&mut self, input: &[u8], out: &mut Token) -> Result<(), Error> {
        if matches!(self.state, State::Skip) {
            if self.closed.next(&mut self.pos, &mut self.line, out) {
                return Ok(());
            }
            let before = self.pos;
            let line = self.line;
            if self.fast::<true, false>(input, out)? {
                if self.closed.recording() && out.kind != Kind::Eof {
                    self.closed.record(before, self.pos, self.line - line, out);
                }
                return Ok(());
            }
        }
        *out = self
            .slow(input, true)?
            .expect("complete input always yields a token");
        Ok(())
    }

    pub(crate) fn next(&mut self, input: &[u8], closed: bool) -> Result<Option<Token>, Error> {
        if matches!(self.state, State::Skip) && (closed || input.len() - self.pos > 3) {
            let mut token = Token::default();
            let complete = if closed {
                self.fast::<true, true>(input, &mut token)?
            } else {
                self.fast::<false, true>(input, &mut token)?
            };
            if complete {
                return Ok(Some(token));
            }
        }
        self.slow(input, closed)
    }

    fn slow(&mut self, input: &[u8], closed: bool) -> Result<Option<Token>, Error> {
        loop {
            let current = input.get(self.pos).copied();
            // Lua's character reader fetches the next current byte before a
            // token is returned, including after a final quote or punctuation.
            if current.is_none() && !closed {
                return Ok(None);
            }
            match self.state {
                State::Deprecated => {
                    return Err(self.diagnostic("nesting of [[...]] is deprecated", b"["));
                }
                State::Emit => {
                    self.state = State::Skip;
                    return Ok(Some(std::mem::replace(&mut self.token, empty(self.line))));
                }
                State::Skip => {
                    self.start = self.pos;
                    self.buffer = Buffer::Empty;
                    self.token.line = self.line;
                    let Some(c) = current else {
                        self.emit(Kind::Eof);
                        continue;
                    };
                    match c {
                        b' ' | b'\t' | 11 | 12 => {
                            self.skip_horizontal_space(input);
                            self.start = self.pos - 1;
                        }
                        b'\n' | b'\r' => {
                            if !self.newline(input, closed)? {
                                return Ok(None);
                            }
                        }
                        b'-' => {
                            if self.pos + 1 == input.len() && !closed {
                                return Ok(None);
                            }
                            self.pos += 1;
                            if input.get(self.pos) == Some(&b'-') {
                                self.pos += 1;
                                self.state = State::Comment;
                            } else {
                                self.emit(Kind::Minus);
                            }
                        }
                        b'\'' | b'"' => {
                            self.pos += 1;
                            self.state = State::Quoted(c);
                        }
                        b'[' => {
                            self.pos += 1;
                            self.state = State::Bracket {
                                comment: false,
                                equals: 0,
                            };
                        }
                        b'0'..=b'9' => {
                            self.start = self.pos;
                            self.pos += 1;
                            self.state = State::Number;
                        }
                        b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                            self.start = self.pos;
                            self.pos += 1;
                            self.state = State::Word;
                        }
                        b'.' => {
                            if self.pos + 1 == input.len() && !closed {
                                return Ok(None);
                            }
                            if input
                                .get(self.pos + 1)
                                .is_some_and(|b| crate::locale::is_digit(*b))
                            {
                                self.start = self.pos;
                                self.pos += 1;
                                self.state = State::Number;
                            } else if matches!(input.get(self.pos + 1), Some(b'.' | 0)) {
                                if self.pos + 2 == input.len() && !closed {
                                    return Ok(None);
                                }
                                if matches!(input.get(self.pos + 2), Some(b'.' | 0)) {
                                    self.pos += 3;
                                    self.emit(Kind::Dots);
                                } else {
                                    self.pos += 2;
                                    self.emit(Kind::Concat);
                                }
                            } else {
                                self.pos += 1;
                                self.emit(Kind::Dot);
                            }
                        }
                        b'=' | b'<' | b'>' | b'~' => {
                            if self.pos + 1 == input.len() && !closed {
                                return Ok(None);
                            }
                            self.pos += 1;
                            let equal = input.get(self.pos) == Some(&b'=');
                            if equal {
                                self.pos += 1;
                            }
                            self.emit(match (c, equal) {
                                (b'=', true) => Kind::Eq,
                                (b'=', false) => Kind::Assign,
                                (b'<', true) => Kind::Le,
                                (b'<', false) => Kind::Lt,
                                (b'>', true) => Kind::Ge,
                                (b'>', false) => Kind::Gt,
                                (b'~', true) => Kind::Ne,
                                _ => Kind::Byte(c),
                            });
                        }
                        _ if crate::locale::is_space(c) => self.pos += 1,
                        _ if crate::locale::is_digit(c) => {
                            self.pos += 1;
                            self.state = State::Number;
                        }
                        _ if crate::locale::is_alpha(c) => {
                            self.pos += 1;
                            self.state = State::Word;
                        }
                        _ => {
                            self.pos += 1;
                            self.emit(match c {
                                b'+' => Kind::Plus,
                                b'*' => Kind::Star,
                                b'/' => Kind::Slash,
                                b'%' => Kind::Percent,
                                b'^' => Kind::Caret,
                                b'#' => Kind::Hash,
                                b'(' => Kind::LParen,
                                b')' => Kind::RParen,
                                b'{' => Kind::LBrace,
                                b'}' => Kind::RBrace,
                                b']' => Kind::RBracket,
                                b';' => Kind::Semi,
                                b':' => Kind::Colon,
                                b',' => Kind::Comma,
                                _ => Kind::Byte(c),
                            });
                        }
                    }
                }
                State::Comment => {
                    if current == Some(b'[') {
                        self.pos += 1;
                        self.state = State::Bracket {
                            comment: true,
                            equals: 0,
                        };
                    } else {
                        self.state = State::LineComment;
                    }
                }
                State::LineComment => {
                    self.skip_line_comment(input);
                    if self.pos < input.len() || closed {
                        self.state = State::Skip;
                    }
                }
                State::Word => {
                    self.pos += locale_token_end(
                        &input[self.pos..],
                        word_boundary,
                        crate::locale::is_alnum,
                    );
                    if self.pos == input.len() && !closed {
                        return Ok(None);
                    }
                    let text = &input[self.start..self.pos];
                    let kind = keyword(text);
                    if kind == Kind::Name {
                        self.token.text = Lexeme::source(input, self.start, self.pos)?;
                    }
                    self.emit(kind);
                }
                State::Number => {
                    self.pos += locale_token_end(
                        &input[self.pos..],
                        number_boundary,
                        crate::locale::is_digit,
                    );
                    if self.pos == input.len() && !closed {
                        return Ok(None);
                    }
                    if matches!(input.get(self.pos), Some(b'e' | b'E' | 0)) {
                        self.pos += 1;
                        self.state = State::Exponent;
                    } else {
                        self.state = State::NumberTail;
                    }
                }
                State::Exponent => {
                    if matches!(current, Some(b'+' | b'-' | 0)) {
                        self.pos += 1;
                    }
                    self.state = State::NumberTail;
                }
                State::NumberTail => {
                    self.pos += locale_token_end(
                        &input[self.pos..],
                        word_boundary,
                        crate::locale::is_alnum,
                    );
                    if self.pos == input.len() && !closed {
                        return Ok(None);
                    }
                    self.token.number =
                        parse_number(&input[self.start..self.pos]).ok_or_else(|| {
                            self.diagnostic("malformed number", &input[self.start..self.pos])
                        })?;
                    self.emit(Kind::Number);
                }
                State::Bracket { comment, equals } => {
                    let equals = equals + self.skip_bracket_equals(input);
                    self.state = State::Bracket { comment, equals };
                    if self.pos == input.len() && !closed {
                        return Ok(None);
                    }
                    if input.get(self.pos) == Some(&b'[') {
                        self.pos += 1;
                        self.state = State::LongStart { comment, equals };
                    } else if comment {
                        self.state = State::LineComment;
                    } else if equals == 0 {
                        self.emit(Kind::LBracket);
                    } else {
                        return Err(self.diagnostic(
                            "invalid long string delimiter",
                            &input[self.start..self.pos],
                        ));
                    }
                }
                State::LongStart { comment, equals } => {
                    if matches!(current, Some(b'\n' | b'\r')) && !self.newline(input, closed)? {
                        return Ok(None);
                    }
                    self.state = State::Long { comment, equals };
                }
                State::Long { comment, equals } => match current {
                    None => {
                        return Err(self.diagnostic(
                            if comment {
                                "unfinished long comment"
                            } else {
                                "unfinished long string"
                            },
                            b"<eof>",
                        ));
                    }
                    Some(b'[') if equals == 0 => {
                        if self.pos + 1 == input.len() && !closed {
                            return Ok(None);
                        }
                        self.pos += 1;
                        if input.get(self.pos) == Some(&b'[') {
                            self.pos += 1;
                            self.state = State::Deprecated;
                            continue;
                        }
                        if !comment {
                            self.text.try_push(b'[')?;
                        }
                    }
                    Some(b']') => {
                        self.pos += 1;
                        self.state = State::LongClose {
                            comment,
                            equals,
                            seen: 0,
                        };
                    }
                    Some(b'\n' | b'\r') => {
                        if !self.newline(input, closed)? {
                            return Ok(None);
                        }
                        if !comment {
                            self.text.try_push(b'\n')?;
                        }
                    }
                    Some(_) => {
                        let rest = &input[self.pos..];
                        let opening = if equals == 0 { b'[' } else { b']' };
                        let count =
                            crate::pattern::scan_delimiters(rest, [b']', b'\n', b'\r', opening]);
                        if !comment {
                            self.text.try_extend_from_slice(&rest[..count])?;
                        }
                        self.pos += count;
                    }
                },
                State::LongClose {
                    comment,
                    equals,
                    mut seen,
                } => {
                    seen += self.skip_bracket_equals(input);
                    self.state = State::LongClose {
                        comment,
                        equals,
                        seen,
                    };
                    if self.pos == input.len() && !closed {
                        return Ok(None);
                    }
                    if seen == equals && input.get(self.pos) == Some(&b']') {
                        self.pos += 1;
                        if comment {
                            self.state = State::Skip;
                        } else {
                            self.string()?;
                        }
                    } else {
                        if !comment {
                            self.text.try_push(b']')?;
                            while seen != 0 {
                                // Grow at the same byte as an individual push.
                                fallible::reserve(&mut self.text, 1)?;
                                let count = seen.min(self.text.capacity() - self.text.len());
                                self.text.resize(self.text.len() + count, b'=');
                                seen -= count;
                            }
                        }
                        self.state = State::Long { comment, equals };
                    }
                }
                State::Quoted(quote) => match current {
                    None => return Err(self.diagnostic("unfinished string", b"<eof>")),
                    Some(b'\n' | b'\r') => {
                        return Err(self.string_error("unfinished string", input));
                    }
                    Some(c) if c == quote => {
                        self.pos += 1;
                        // Every escape shortens the spelling by at least one
                        // byte. An equal length still denotes the source bytes.
                        if self.text.len() == self.pos - self.start - 2 {
                            self.token.text = Lexeme::source(input, self.start + 1, self.pos - 1)?;
                            self.text.clear();
                            self.emit(Kind::String);
                        } else {
                            self.string()?;
                        }
                    }
                    Some(b'\\') => {
                        self.pos += 1;
                        self.state = State::Escape(quote);
                    }
                    Some(_) => {
                        let rest = &input[self.pos..];
                        let count = quoted_boundary(rest, quote);
                        self.text.try_extend_from_slice(&rest[..count])?;
                        self.pos += count;
                    }
                },
                State::Escape(quote) => match current {
                    None => return Err(self.diagnostic("unfinished string", b"<eof>")),
                    Some(b'\n' | b'\r') => {
                        if !self.newline(input, closed)? {
                            return Ok(None);
                        }
                        self.text.try_push(b'\n')?;
                        self.state = State::Quoted(quote);
                    }
                    Some(c) if crate::locale::is_digit(c) => {
                        self.state = State::Decimal {
                            quote,
                            value: 0,
                            count: 0,
                        }
                    }
                    Some(c) => {
                        self.text.try_push(match c {
                            b'a' => 7,
                            b'b' => 8,
                            b'f' => 12,
                            b'n' => 10,
                            b'r' => 13,
                            b't' => 9,
                            b'v' => 11,
                            c => c,
                        })?;
                        self.pos += 1;
                        self.state = State::Quoted(quote);
                    }
                },
                State::Decimal {
                    quote,
                    mut value,
                    mut count,
                } => {
                    while count < 3
                        && input
                            .get(self.pos)
                            .is_some_and(|b| crate::locale::is_digit(*b))
                    {
                        value = value * 10 + u16::from(input[self.pos] - b'0');
                        count += 1;
                        self.pos += 1;
                    }
                    self.state = State::Decimal {
                        quote,
                        value,
                        count,
                    };
                    if self.pos == input.len() && !closed {
                        return Ok(None);
                    }
                    self.text
                        .try_push(u8::try_from(value).map_err(|_| {
                            self.string_error("escape sequence too large", input)
                        })?)?;
                    self.state = State::Quoted(quote);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    type Observed = (Kind, u32, u32, Vec<u8>, u64);
    type Outcome = Result<Vec<Observed>, (ErrorKind, u32, String)>;

    #[test]
    fn identifier_boundary_matches_scalar_classification_at_each_byte() {
        let words = *b"a_0BCd3__e4F5gH_6I7__j8K9z";
        for index in 0..words.len() {
            for byte in 0..=u8::MAX {
                let mut input = words;
                input[index] = byte;
                let expected = if word_boundary(byte) {
                    index
                } else {
                    input.len()
                };
                assert_eq!(ascii_identifier_end(&input), expected, "{index} {byte}");
            }
        }
    }

    fn tokens(source: &[u8], ends: &[usize]) -> Outcome {
        let mut scanner = Scanner::default();
        let mut result = Vec::new();
        for &end in ends {
            loop {
                let token = scanner
                    .next(&source[..end], end == source.len())
                    .map_err(|e| (e.kind(), e.line(), e.message().into()))?;
                let Some(token) = token else {
                    break;
                };
                let done = token.kind == Kind::Eof;
                result.push((
                    token.kind,
                    token.line,
                    token.end_line,
                    token.text.bytes(source).to_vec(),
                    token.number.to_bits(),
                ));
                if done {
                    return Ok(result);
                }
            }
        }
        Ok(result)
    }

    #[test]
    fn closed_decimal_tokens_match_the_streaming_scanner() {
        for width in 1..=18 {
            let integer = &b"123456789012345678"[..width];
            for suffix in [
                b",42".as_slice(),
                b"-42",
                b".42",
                b".42;",
                b".42e2",
                b".42e-2",
                b"..42",
                b".0000000000000001234",
                b".",
                b"e42",
                b"x42",
                b"\0",
                b"\xff",
            ] {
                let input = [integer, suffix].concat();
                let mut streamed = Scanner::default();
                let mut closed = Scanner::default();
                let mut token = Token::default();
                let expected = streamed.next(&input, true);
                let result = closed.next_closed(&input, &mut token);
                match (expected, result) {
                    (Ok(Some(expected)), Ok(())) => {
                        assert_eq!(token.kind, expected.kind, "{input:?}");
                        assert_eq!(
                            token.number.to_bits(),
                            expected.number.to_bits(),
                            "{input:?}"
                        );
                        assert_eq!(closed.position(), streamed.position(), "{input:?}");
                    }
                    (Err(expected), Err(actual)) => {
                        assert_eq!(
                            actual.message_bytes(),
                            expected.message_bytes(),
                            "{input:?}"
                        );
                    }
                    _ => panic!("different scanner outcomes for {input:?}"),
                }
            }
        }
    }

    #[test]
    fn chunk_boundaries_preserve_tokens_and_failures() {
        let corpus: &[&[u8]] = &[
            b"local Identifier_With_0123456789_And_Enough_Bytes_For_Multiple_Blocks_Name = 42",
            b"and break do else elseif end false for function if in local nil not or repeat return then true until while",
            b"-- comment\r\nlocal a,b=0xff,1.25e-3;return a..'x',a~=b,a<=b,a>=b,...",
            b"'a\\000\\25\\255z\\q\\a\\b\\f\\n\\r\\t\\v\\\\\\\"\\\'' \"x\\\r\ny\"",
            b"[==[\r\nlong]=]one]==] --[=[hello\r\nworld]=]\nname [ key ]",
            b"--[=invalid is a line comment\nreturn -- eof",
            b". .. ... .25 1e+10 0XABC + - * / % ^ # == ~= <= >= ( ) { } [ ] ; : ,",
            b"[=bad", b"'unfinished", b"'\\999'", b"1.2.3", b"--[=[unfinished", b"'newline\r\n'", b"@ next", b"\0", b"~",
        ];
        for &source in corpus {
            let expected = tokens(source, &[source.len()]);
            for split in 0..=source.len() {
                assert_eq!(
                    tokens(source, &[split, source.len()]),
                    expected,
                    "split={split}: {source:?}"
                );
            }
            assert_eq!(
                tokens(source, &(0..=source.len()).collect::<Vec<_>>()),
                expected,
                "one-byte input: {source:?}"
            );
        }
    }

    #[test]
    fn horizontal_whitespace_preserves_newlines_across_blocks_and_reader_splits() {
        for len in [0, 1, 8, 9, 39, 40, 41, 72] {
            let whitespace: Vec<_> = b" \t\x0b\x0c".iter().copied().cycle().take(len).collect();
            let mut source = whitespace.clone();
            source.extend_from_slice(b"local\r\n");
            source.extend_from_slice(&whitespace);
            source.extend_from_slice(b"return\n\r");
            source.extend_from_slice(&whitespace);
            let expected = vec![
                (Kind::Local, 1, 1, Vec::new(), 0),
                (Kind::Return, 2, 2, Vec::new(), 0),
                (Kind::Eof, 3, 3, Vec::new(), 0),
            ];
            assert_eq!(tokens(&source, &[source.len()]), Ok(expected.clone()));
            let ends = (0..=source.len()).collect::<Vec<_>>();
            assert_eq!(tokens(&source, &ends), Ok(expected));
        }
    }

    #[test]
    fn long_numerals_match_streamed_tokens_and_diagnostics() {
        for len in [7, 8, 9, 31, 32, 33, 39, 40, 41, 63, 64, 65] {
            let zeroes = vec![b'0'; len];
            for (prefix, suffix) in [
                (b"".as_slice(), b"42.25".as_slice()),
                (b"42e+", b"1"),
                (b"0x", b"2a"),
                (b"0x", b"z"),
                (b"", b"42\0+1"),
                (b"", b"42\xff"),
            ] {
                let source = [prefix, &zeroes, suffix, b"; return"].concat();
                let closed = tokens(&source, &[source.len()]);
                let ends = (0..=source.len()).collect::<Vec<_>>();
                assert_eq!(tokens(&source, &ends), closed, "{source:?}");
            }
        }
    }

    #[test]
    fn leading_blank_lines_preserve_pairing_at_the_line_limit() {
        let source = [&[b'\n'; 64][..], b"\rreturn"].concat();
        for (remaining, position) in [(62, 63), (63, 65)] {
            let mut scanner = Scanner {
                line: u32::MAX - remaining,
                ..Scanner::default()
            };
            let error = scanner
                .next_closed(&source, &mut Token::default())
                .unwrap_err();
            assert_eq!(error.kind(), ErrorKind::Limit);
            assert_eq!(error.line(), u32::MAX);
            assert_eq!(scanner.pos, position);
        }
    }

    #[test]
    fn line_comments_stop_at_the_first_newline_across_blocks() {
        for len in [31, 32, 33, 63, 64, 65] {
            for newline in [b"\n".as_slice(), b"\r", b"\r\n", b"\n\r"] {
                let mut source = b"--".to_vec();
                source.extend((0..len).map(|i| if i % 2 == 0 { 0 } else { 255 }));
                source.extend_from_slice(newline);
                source.extend_from_slice(b"return");
                let expected = vec![
                    (Kind::Return, 2, 2, Vec::new(), 0),
                    (Kind::Eof, 2, 2, Vec::new(), 0),
                ];
                assert_eq!(tokens(&source, &[source.len()]), Ok(expected.clone()));
                let ends = (0..=source.len()).collect::<Vec<_>>();
                assert_eq!(tokens(&source, &ends), Ok(expected));
            }
        }
    }

    #[test]
    fn unescaped_literals_borrow_source_and_escaped_literals_preserve_bytes() {
        for (source, decoded, resumable_heap_bytes) in [
            (b"''".as_slice(), b"".as_slice(), 0),
            (b"\"abcdefg\"", b"abcdefg", 0),
            (b"'abcdefgh'", b"abcdefgh", 0),
            (b"'\xff'", b"\xff", 0),
            (b"\"a\\nb\"", b"a\nb", 3),
        ] {
            let mut scanner = Scanner::default();
            let mut token = Token::default();
            scanner.next_closed(source, &mut token).unwrap();
            assert_eq!(token.kind, Kind::String, "{source:?}");
            assert_eq!(token.text.bytes(source), decoded, "{source:?}");
            assert_eq!(token.text.heap_bytes(), 0, "{source:?}");

            let slow = Scanner::default().slow(source, true).unwrap().unwrap();
            assert_eq!(slow.kind, token.kind, "{source:?}");
            assert_eq!(slow.text.heap_bytes(), resumable_heap_bytes, "{source:?}");
            assert_eq!(
                slow.text.bytes(source),
                token.text.bytes(source),
                "{source:?}"
            );
            assert_eq!((slow.line, slow.end_line), (token.line, token.end_line));
        }
    }

    #[test]
    fn quoted_literals_stop_at_escapes_and_closing_quotes_across_blocks() {
        for quote in [b'\'', b'"'] {
            for len in [7, 8, 39, 40, 41, 72] {
                let mut decoded = vec![b'a'; len];
                decoded[0] = if quote == b'"' { b'\'' } else { b'"' };
                decoded[1] = 0;
                for escape in [false, true] {
                    let mut source = vec![quote];
                    source.extend_from_slice(&decoded);
                    let mut expected = decoded.clone();
                    if escape {
                        source.extend_from_slice(b"\\n");
                        expected.push(b'\n');
                    }
                    source.push(quote);
                    let expected = vec![
                        (Kind::String, 1, 1, expected, 0),
                        (Kind::Eof, 1, 1, Vec::new(), 0),
                    ];
                    assert_eq!(tokens(&source, &[source.len()]), Ok(expected.clone()));
                    assert_eq!(tokens(&source, &[len / 2, source.len()]), Ok(expected));
                }
            }
        }
    }

    #[test]
    fn token_completion_fetches_the_next_current_character() {
        for source in [b"+".as_slice(), b"'abc'", b"return", b"[=[x]=]"] {
            let mut scan = Scanner::default();
            assert!(scan.next(source, false).unwrap().is_none());
            let mut extended = source.to_vec();
            extended.push(b' ');
            assert!(scan.next(&extended, false).unwrap().is_some());
            assert!(scan.next(&extended, false).unwrap().is_none());
            assert_eq!(scan.next(&extended, true).unwrap().unwrap().kind, Kind::Eof);
        }
        let mut scan = Scanner::default();
        assert!(scan.next(b"@", false).unwrap().is_none());
        assert_eq!(
            scan.next(b"@x", false).unwrap().unwrap().kind,
            Kind::Byte(b'@')
        );
    }

    #[test]
    fn large_tokens_resume_without_replaying_partial_input() {
        let cases = [
            format!("'{}'", "x".repeat(100_000)),
            format!("[=[{}]=]", "x".repeat(100_000)),
            format!("--[=[{}]=]\nreturn", "x".repeat(100_000)),
            "name".repeat(25_000),
        ];
        for source in cases {
            let input = source.as_bytes();
            assert_eq!(
                tokens(input, &(0..=input.len()).collect::<Vec<_>>()),
                tokens(input, &[input.len()])
            );
        }
    }

    #[test]
    fn rejected_long_closer_keeps_equals_across_reader_splits() {
        let equals = "=".repeat(96);
        let source = format!("[{equals}[before]{equals}xafter]{equals}]");
        let input = source.as_bytes();
        let complete = tokens(input, &[input.len()]).unwrap();
        assert_eq!(complete[0].0, Kind::String);
        assert_eq!(complete[0].3, format!("before]{equals}xafter").into_bytes());
        for split in 0..=input.len() {
            assert_eq!(tokens(input, &[split, input.len()]).unwrap(), complete);
        }
    }

    #[test]
    fn next_character_requests_match_the_lua51_reader_boundary() {
        let mut vm = crate::Vm::new();
        let program = crate::compile(
            br#"
                local text=...;local tag={};local n=0
                local ok,f,e=pcall(load,function()n=n+1;if n==1 then return text end;error(tag)end)
                return n,ok,f==nil,e==tag
            "#,
        )
        .unwrap();
        for fragment in [
            b")".as_slice(),
            b"@",
            b"+",
            b"'abc'",
            b"return",
            b"[=[x]=]",
            b"'\\999",
        ] {
            let fragment_value = vm.intern(fragment);
            let observed = vm.execute_with_args(&program, &[fragment_value]).unwrap();
            assert_eq!(
                observed,
                &[
                    crate::Value::Number(2.),
                    crate::Value::Boolean(true),
                    crate::Value::Boolean(true),
                    crate::Value::Boolean(true),
                ],
                "{fragment:?}"
            );
            assert!(
                Scanner::default().next(fragment, false).unwrap().is_none(),
                "{fragment:?}"
            );
        }
    }

    #[test]
    fn generated_binary_input_is_independent_of_chunk_size() {
        let mut random = 0x41c6_4e6du32;
        for case in 0..2000 {
            let mut source = Vec::new();
            for _ in 0..case % 65 {
                random = random.wrapping_mul(1664525).wrapping_add(1013904223);
                source.push((random >> 24) as u8);
            }
            let expected = tokens(&source, &[source.len()]);
            let ends = (0..=source.len()).collect::<Vec<_>>();
            assert_eq!(tokens(&source, &ends), expected, "{source:?}");
        }
    }
}

#[cfg(test)]
#[test]
fn closed_long_strings_preserve_tokens_and_borrow_unchanged_bytes() {
    let inputs: &[(&[u8], bool)] = &[
        (b" \r\n [==[\nfirst\n\0last]=]]==] next", true),
        (b"[=[\r\npoint\nlast]=];", true),
        (b"[[a[b]]", true),
        (b"[==[a\n\rchange]==]", false),
        (b"[==[a\r\nchange]==]", false),
        (b"[==[x]=\r\nz]==]", false),
        (b"[==[\r\nx\n\rz]==]", false),
        (b"[==[x\r\n\rz]==]", false),
        (b"[[x\r[[nested]]", false),
        (b"[[x\r]] next", false),
        (b"[[x\r", false),
        (b"[[a[[nested]]", false),
        (b"[=[unfinished", false),
        (b"[=wrong", false),
        (b"[1]", false),
    ];
    for &(input, borrowed) in inputs {
        let mut reference = Scanner::default();
        let mut scanner = Scanner::default();
        let mut actual = Token::default();
        let expected = reference.next(input, true).map(|token| token.unwrap());
        let result = scanner.next_closed(input, &mut actual);
        match expected {
            Ok(expected) => {
                result.unwrap();
                assert_eq!(actual.kind, expected.kind);
                assert_eq!(actual.line, expected.line);
                assert_eq!(actual.end_line, expected.end_line);
                assert_eq!(actual.text.bytes(input), expected.text.bytes(input));
                assert_eq!(scanner.pos, reference.pos);
                if actual.kind == Kind::String {
                    assert_eq!(matches!(actual.text, Lexeme::Source { .. }), borrowed);
                }
            }
            Err(error) => assert_eq!(result, Err(error)),
        }
    }
}

#[cfg(test)]
#[test]
fn closed_short_escape_decoder_matches_resumable_scanner() {
    let escapes: &[&[u8]] = &[
        b"\\a", b"\\b", b"\\f", b"\\n", b"\\r", b"\\t", b"\\v", b"\\\\", b"\\'", b"\\\"", b"\\0",
        b"\\000", b"\\255", b"\\256", b"\\999", b"\\1234", b"\\q", b"\\\n", b"\\\r", b"\\\n\r",
        b"\\\r\n", b"\\",
    ];
    for quote in [b'\'', b'"'] {
        for head in 0..10 {
            for tail in 0..10 {
                for escape in escapes {
                    let mut input = vec![quote];
                    input.extend(std::iter::repeat_n(b'x', head));
                    input.extend_from_slice(escape);
                    input.extend(std::iter::repeat_n(b'y', tail));
                    input.push(quote);
                    let mut reference = Scanner::default();
                    let expected = reference.next(&input, true);
                    let mut closed = Scanner::default();
                    let mut actual = Token::default();
                    let result = closed.next_closed(&input, &mut actual);
                    match expected {
                        Ok(Some(token)) => {
                            result.unwrap();
                            assert_eq!(actual.kind, token.kind, "{input:?}");
                            assert_eq!(actual.line, token.line);
                            assert_eq!(actual.end_line, token.end_line);
                            assert_eq!(
                                actual.text.bytes(&input),
                                token.text.bytes(&input),
                                "{input:?}"
                            );
                            assert_eq!(closed.pos, reference.pos);
                            assert_eq!(closed.line, reference.line);
                        }
                        Err(error) => assert_eq!(result, Err(error), "{input:?}"),
                        _ => panic!("complete input yielded no token"),
                    }
                }
            }
        }
    }
}

#[cfg(test)]
#[test]
fn packed_keyword_index_requires_exact_spelling() {
    for (word, kind) in [
        (b"and".as_slice(), Kind::And),
        (b"break".as_slice(), Kind::Break),
        (b"do".as_slice(), Kind::Do),
        (b"else".as_slice(), Kind::Else),
        (b"elseif".as_slice(), Kind::ElseIf),
        (b"end".as_slice(), Kind::End),
        (b"false".as_slice(), Kind::False),
        (b"for".as_slice(), Kind::For),
        (b"function".as_slice(), Kind::Function),
        (b"if".as_slice(), Kind::If),
        (b"in".as_slice(), Kind::In),
        (b"local".as_slice(), Kind::Local),
        (b"nil".as_slice(), Kind::Nil),
        (b"not".as_slice(), Kind::Not),
        (b"or".as_slice(), Kind::Or),
        (b"repeat".as_slice(), Kind::Repeat),
        (b"return".as_slice(), Kind::Return),
        (b"then".as_slice(), Kind::Then),
        (b"true".as_slice(), Kind::True),
        (b"until".as_slice(), Kind::Until),
        (b"while".as_slice(), Kind::While),
    ] {
        assert_eq!(keyword(word), kind);
        for at in 0..word.len() {
            let mut spelling = word.to_vec();
            spelling[at] = b'_';
            assert_eq!(keyword(&spelling), Kind::Name);
        }
    }
    assert_eq!(keyword(b""), Kind::Name);
    assert_eq!(keyword(b"a"), Kind::Name);
    assert_eq!(keyword(b"functionx"), Kind::Name);
}
