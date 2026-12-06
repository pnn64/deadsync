use super::{
    Map, Number, OrderedValue, Value, ordered::ObjectBuilder, scan::first_special,
    value::Representation,
};
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    EofValue,
    EofArray,
    EofObject,
    EofString,
    ExpectedValue,
    ExpectedIdent,
    ExpectedColon,
    ExpectedArrayEnd,
    ExpectedObjectEnd,
    ExpectedKey,
    TrailingComma,
    TrailingCharacters,
    InvalidNumber,
    NumberOutOfRange,
    InvalidEscape,
    InvalidUnicode,
    StringControl,
    LoneSurrogate,
    EndHexEscape,
    RecursionLimit,
}

impl Kind {
    const fn message(self) -> &'static str {
        match self {
            Self::EofValue => "EOF while parsing a value",
            Self::EofArray => "EOF while parsing a list",
            Self::EofObject => "EOF while parsing an object",
            Self::EofString => "EOF while parsing a string",
            Self::ExpectedValue => "expected value",
            Self::ExpectedIdent => "expected ident",
            Self::ExpectedColon => "expected `:`",
            Self::ExpectedArrayEnd => "expected `,` or `]`",
            Self::ExpectedObjectEnd => "expected `,` or `}`",
            Self::ExpectedKey => "key must be a string",
            Self::TrailingComma => "trailing comma",
            Self::TrailingCharacters => "trailing characters",
            Self::InvalidNumber => "invalid number",
            Self::NumberOutOfRange => "number out of range",
            Self::InvalidEscape => "invalid escape",
            Self::InvalidUnicode => "invalid unicode code point",
            Self::StringControl => {
                "control character (\\u0000-\\u001F) found while parsing a string"
            }
            Self::LoneSurrogate => "lone leading surrogate in hex escape",
            Self::EndHexEscape => "unexpected end of hex escape",
            Self::RecursionLimit => "recursion limit exceeded",
        }
    }
}

/// A JSON syntax or representation error, including its byte-based line and column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Error {
    kind: Kind,
    line: usize,
    column: usize,
}

impl Error {
    pub const fn line(&self) -> usize {
        self.line
    }
    pub const fn column(&self) -> usize {
        self.column
    }
    pub const fn is_eof(&self) -> bool {
        matches!(
            self.kind,
            Kind::EofValue | Kind::EofArray | Kind::EofObject | Kind::EofString
        )
    }
    pub const fn is_syntax(&self) -> bool {
        !self.is_eof()
    }

    #[cold]
    fn at(kind: Kind, input: &[u8], offset: usize) -> Self {
        let mut line = 1;
        let mut start = 0;
        for (i, &b) in input[..offset].iter().enumerate() {
            if b == b'\n' {
                line += 1;
                start = i + 1;
            }
        }
        Self {
            kind,
            line,
            column: offset - start,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} at line {} column {}",
            self.kind.message(),
            self.line,
            self.column
        )
    }
}
impl std::error::Error for Error {}

/// Parse a complete UTF-8 document into owned JSON values.
#[inline]
pub fn from_str(input: &str) -> Result<Value, Error> {
    Parser::<true>::new(input.as_bytes()).document()
}

/// Parse a complete JSON document from bytes. Invalid UTF-8 is rejected.
#[inline]
pub fn from_slice(input: &[u8]) -> Result<Value, Error> {
    match std::str::from_utf8(input) {
        Ok(text) => from_str(text),
        // Retain the syntax error ordering of byte input: invalid UTF-8 may
        // occur after an earlier, independently invalid JSON token.
        Err(_) => Parser::<false>::new(input).document(),
    }
}

pub(super) struct Parser<'a, const UTF8: bool> {
    full: &'a [u8],
    pub(super) rest: &'a [u8],
}

impl<'a, const UTF8: bool> Parser<'a, UTF8> {
    pub(super) fn new(input: &'a [u8]) -> Self {
        Self {
            full: input,
            rest: input,
        }
    }

    #[inline]
    pub(super) fn peek(&self) -> Option<u8> {
        self.rest.first().copied()
    }

    #[inline]
    pub(super) fn advance(&mut self, n: usize) {
        self.rest = &self.rest[n..];
    }

    #[inline]
    pub(super) fn skip_ws(&mut self) {
        while let [b' ' | b'\n' | b'\r' | b'\t', rest @ ..] = self.rest {
            self.rest = rest;
        }
    }

    #[cold]
    pub(super) fn error(&self, kind: Kind) -> Error {
        Error::at(kind, self.full, self.full.len() - self.rest.len())
    }

    #[cold]
    pub(super) fn unexpected(&self, kind: Kind) -> Error {
        Error::at(
            kind,
            self.full,
            self.full.len() - self.rest.len() + usize::from(!self.rest.is_empty()),
        )
    }

    #[cold]
    pub(super) fn error_after(&self, kind: Kind, n: usize) -> Error {
        Error::at(kind, self.full, self.full.len() - self.rest.len() + n)
    }

    fn document(mut self) -> Result<Value, Error> {
        let value = self.value(0)?;
        self.skip_ws();
        if self.rest.is_empty() {
            Ok(value)
        } else {
            Err(self.unexpected(Kind::TrailingCharacters))
        }
    }

    #[inline]
    pub(super) fn value(&mut self, depth: u8) -> Result<Value, Error> {
        self.skip_ws();
        match self.peek() {
            Some(b'"') => self.string().map(Value::String),
            Some(b'0'..=b'9' | b'-') => self.number().map(Value::Number),
            Some(b'{') if depth < 127 => self.object(depth + 1),
            Some(b'[') if depth < 127 => self.array(depth + 1),
            Some(b'{' | b'[') => Err(self.unexpected(Kind::RecursionLimit)),
            Some(b'n') => {
                self.literal(b"null")?;
                Ok(Value::Null)
            }
            Some(b't') => {
                self.literal(b"true")?;
                Ok(Value::Bool(true))
            }
            Some(b'f') => {
                self.literal(b"false")?;
                Ok(Value::Bool(false))
            }
            Some(_) => Err(self.unexpected(Kind::ExpectedValue)),
            None => Err(self.error(Kind::EofValue)),
        }
    }

    #[inline]
    pub(super) fn ordered_value(&mut self, depth: u8) -> Result<OrderedValue<'a>, Error> {
        self.skip_ws();
        match self.peek() {
            Some(b'"') => self.borrowed_string().map(OrderedValue::String),
            Some(b'0'..=b'9' | b'-') => self.number().map(OrderedValue::Number),
            Some(b'{') if depth < 127 => self.ordered_object(depth + 1),
            Some(b'[') if depth < 127 => self.ordered_array(depth + 1),
            Some(b'{' | b'[') => Err(self.unexpected(Kind::RecursionLimit)),
            Some(b'n') => {
                self.literal(b"null")?;
                Ok(OrderedValue::Null)
            }
            Some(b't') => {
                self.literal(b"true")?;
                Ok(OrderedValue::Bool(true))
            }
            Some(b'f') => {
                self.literal(b"false")?;
                Ok(OrderedValue::Bool(false))
            }
            Some(_) => Err(self.unexpected(Kind::ExpectedValue)),
            None => Err(self.error(Kind::EofValue)),
        }
    }

    #[inline]
    pub(super) fn literal(&mut self, word: &[u8]) -> Result<(), Error> {
        if self.rest.starts_with(word) {
            self.advance(word.len());
            return Ok(());
        }
        for &expected in word {
            match self.peek() {
                Some(actual) if actual == expected => self.advance(1),
                Some(_) => return Err(self.unexpected(Kind::ExpectedIdent)),
                None => return Err(self.error(Kind::EofValue)),
            }
        }
        Ok(())
    }

    #[inline]
    pub(super) fn skip_checked_value(&mut self, depth: u8) -> Result<(), Error> {
        self.skip_ws();
        if UTF8 && self.peek() == Some(b'"') {
            self.skip_string::<true>()
        } else {
            self.value(depth).map(drop)
        }
    }

    // Ignored schema fields require a syntactically valid JSON value, but
    // neither its representation nor its string contents are materialized.
    // A skipped value may be nested more deeply than a decoded value.
    #[inline]
    pub(super) fn skip_value(&mut self) -> Result<(), Error> {
        if let Some(frame) = self.skip_token()? {
            self.skip_ws();
            if self.peek() == Some(frame + 2) {
                self.advance(1);
            } else {
                self.skip_container(frame)?;
            }
        }
        Ok(())
    }

    #[inline]
    fn skip_token(&mut self) -> Result<Option<u8>, Error> {
        self.skip_ws();
        match self.peek() {
            Some(b'n') => self.literal(b"null")?,
            Some(b't') => self.literal(b"true")?,
            Some(b'f') => self.literal(b"false")?,
            Some(b'-' | b'0'..=b'9') => self.skip_number()?,
            Some(b'"') => self.skip_string::<false>()?,
            Some(frame @ (b'[' | b'{')) => {
                self.advance(1);
                return Ok(Some(frame));
            }
            Some(_) => return Err(self.unexpected(Kind::ExpectedValue)),
            None => return Err(self.error(Kind::EofValue)),
        }
        Ok(None)
    }

    #[inline]
    fn skip_string<const CHECKED: bool>(&mut self) -> Result<(), Error> {
        self.advance(1);
        loop {
            let run = first_special(self.rest);
            self.advance(run);
            match self.peek() {
                Some(b'"') => {
                    self.advance(1);
                    return Ok(());
                }
                Some(b'\\') => {
                    self.advance(1);
                    let Some(escape) = self.peek() else {
                        return Err(self.error(Kind::EofString));
                    };
                    self.advance(1);
                    match escape {
                        b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => {}
                        b'u' => {
                            if CHECKED {
                                self.unicode_escape()?;
                            } else {
                                self.hex4()?;
                            }
                        }
                        _ => return Err(self.error(Kind::InvalidEscape)),
                    }
                }
                Some(_) => {
                    return Err(if CHECKED {
                        self.unexpected(Kind::StringControl)
                    } else {
                        self.error(Kind::StringControl)
                    });
                }
                None => return Err(self.error(Kind::EofString)),
            }
        }
    }

    #[inline]
    fn skip_number(&mut self) -> Result<(), Error> {
        let bytes = self.rest;
        let mut i = usize::from(bytes[0] == b'-');
        match bytes.get(i) {
            Some(b'0') => {
                i += 1;
                if bytes.get(i).is_some_and(u8::is_ascii_digit) {
                    return Err(self.error_after(Kind::InvalidNumber, i + 1));
                }
            }
            Some(b'1'..=b'9') => {
                i += 1;
                while bytes.get(i).is_some_and(u8::is_ascii_digit) {
                    i += 1;
                }
            }
            _ => {
                return Err(self.error_after(Kind::InvalidNumber, i + usize::from(i < bytes.len())));
            }
        }
        if bytes.get(i) == Some(&b'.') {
            i += 1;
            if !bytes.get(i).is_some_and(u8::is_ascii_digit) {
                return Err(self.error_after(Kind::InvalidNumber, i + usize::from(i < bytes.len())));
            }
            while bytes.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
        }
        if matches!(bytes.get(i), Some(b'e' | b'E')) {
            i += 1;
            if matches!(bytes.get(i), Some(b'+' | b'-')) {
                i += 1;
            }
            if !bytes.get(i).is_some_and(u8::is_ascii_digit) {
                return Err(self.error_after(Kind::InvalidNumber, i + usize::from(i < bytes.len())));
            }
            while bytes.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
        }
        self.advance(i);
        Ok(())
    }

    // Keep the first 64 parent-container kinds in one register-sized stack.
    // Extremely deep ignored fields spill to the heap instead of overflowing
    // the call stack or imposing a new nesting limit on ignored values.
    #[inline(never)]
    fn skip_container(&mut self, mut frame: u8) -> Result<(), Error> {
        let mut parents = 0_u64;
        let mut depth = 0_usize;
        let mut spill = Vec::new();
        let mut first = true;
        loop {
            self.skip_ws();
            match self.peek() {
                Some(close) if close == frame + 2 => {
                    self.advance(1);
                    if depth == 0 {
                        return Ok(());
                    }
                    depth -= 1;
                    frame = if depth >= 64 {
                        spill.pop().unwrap()
                    } else if (parents >> depth) & 1 != 0 {
                        b'{'
                    } else {
                        b'['
                    };
                    first = false;
                    continue;
                }
                Some(b',') if !first => self.advance(1),
                Some(_) if first => {}
                Some(_) => {
                    return Err(self.unexpected(if frame == b'{' {
                        Kind::ExpectedObjectEnd
                    } else {
                        Kind::ExpectedArrayEnd
                    }));
                }
                None => {
                    return Err(self.error(if frame == b'{' {
                        Kind::EofObject
                    } else {
                        Kind::EofArray
                    }));
                }
            }
            if frame == b'{' {
                self.skip_ws();
                match self.peek() {
                    Some(b'"') => self.skip_string::<false>()?,
                    Some(_) => return Err(self.unexpected(Kind::ExpectedKey)),
                    None => return Err(self.error(Kind::EofObject)),
                }
                self.skip_ws();
                match self.peek() {
                    Some(b':') => self.advance(1),
                    Some(_) => return Err(self.unexpected(Kind::ExpectedColon)),
                    None => return Err(self.error(Kind::EofObject)),
                }
            }
            if let Some(child) = self.skip_token()? {
                if depth < 64 {
                    parents = (parents & !(1_u64 << depth)) | (u64::from(frame == b'{') << depth);
                } else {
                    spill.push(frame);
                }
                depth += 1;
                frame = child;
                first = true;
            } else {
                first = false;
            }
        }
    }

    fn array(&mut self, depth: u8) -> Result<Value, Error> {
        self.advance(1);
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.advance(1);
            return Ok(Value::Array(Vec::new()));
        }
        if self.rest.is_empty() {
            return Err(self.error(Kind::EofArray));
        }
        let mut array = Vec::new();
        loop {
            array.push(self.value(depth)?);
            self.skip_ws();
            match self.peek() {
                Some(b']') => {
                    self.advance(1);
                    return Ok(Value::Array(array));
                }
                Some(b',') => {
                    self.advance(1);
                    self.skip_ws();
                    if self.peek() == Some(b']') {
                        return Err(self.unexpected(Kind::TrailingComma));
                    }
                }
                Some(_) => return Err(self.unexpected(Kind::ExpectedArrayEnd)),
                None => return Err(self.error(Kind::EofArray)),
            }
        }
    }

    fn object(&mut self, depth: u8) -> Result<Value, Error> {
        self.advance(1);
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.advance(1);
            return Ok(Value::Object(Map::new()));
        }
        if self.rest.is_empty() {
            return Err(self.error(Kind::EofObject));
        }
        let mut object = Map::new();
        loop {
            if self.peek() != Some(b'"') {
                return Err(self.unexpected(Kind::ExpectedKey));
            }
            let key = self.string()?;
            self.skip_ws();
            match self.peek() {
                Some(b':') => self.advance(1),
                Some(_) => return Err(self.unexpected(Kind::ExpectedColon)),
                None => return Err(self.error(Kind::EofObject)),
            }
            let value = self.value(depth)?;
            object.insert(key, value);
            self.skip_ws();
            match self.peek() {
                Some(b'}') => {
                    self.advance(1);
                    return Ok(Value::Object(object));
                }
                Some(b',') => {
                    self.advance(1);
                    self.skip_ws();
                    if self.peek() == Some(b'}') {
                        return Err(self.unexpected(Kind::TrailingComma));
                    }
                    if self.rest.is_empty() {
                        return Err(self.error(Kind::EofValue));
                    }
                }
                Some(_) => return Err(self.unexpected(Kind::ExpectedObjectEnd)),
                None => return Err(self.error(Kind::EofObject)),
            }
        }
    }

    // The borrowed ordered tree has different storage. Keep its container
    // loops specialized: sharing them through a generic closure regressed
    // the existing sorted reader's empty-object and numeric-array workloads.
    fn ordered_array(&mut self, depth: u8) -> Result<OrderedValue<'a>, Error> {
        self.advance(1);
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.advance(1);
            return Ok(OrderedValue::Array(Vec::new()));
        }
        if self.rest.is_empty() {
            return Err(self.error(Kind::EofArray));
        }
        let mut array = Vec::new();
        loop {
            array.push(self.ordered_value(depth)?);
            self.skip_ws();
            match self.peek() {
                Some(b']') => {
                    self.advance(1);
                    return Ok(OrderedValue::Array(array));
                }
                Some(b',') => {
                    self.advance(1);
                    self.skip_ws();
                    if self.peek() == Some(b']') {
                        return Err(self.unexpected(Kind::TrailingComma));
                    }
                }
                Some(_) => return Err(self.unexpected(Kind::ExpectedArrayEnd)),
                None => return Err(self.error(Kind::EofArray)),
            }
        }
    }

    fn ordered_object(&mut self, depth: u8) -> Result<OrderedValue<'a>, Error> {
        self.advance(1);
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.advance(1);
            return Ok(OrderedValue::Object(Vec::new()));
        }
        if self.rest.is_empty() {
            return Err(self.error(Kind::EofObject));
        }
        let mut object = ObjectBuilder::default();
        loop {
            if self.peek() != Some(b'"') {
                return Err(self.unexpected(Kind::ExpectedKey));
            }
            let key = self.borrowed_string()?;
            self.skip_ws();
            match self.peek() {
                Some(b':') => self.advance(1),
                Some(_) => return Err(self.unexpected(Kind::ExpectedColon)),
                None => return Err(self.error(Kind::EofObject)),
            }
            let value = self.ordered_value(depth)?;
            object.insert(key, value);
            self.skip_ws();
            match self.peek() {
                Some(b'}') => {
                    self.advance(1);
                    return Ok(OrderedValue::Object(object.finish()));
                }
                Some(b',') => {
                    self.advance(1);
                    self.skip_ws();
                    if self.peek() == Some(b'}') {
                        return Err(self.unexpected(Kind::TrailingComma));
                    }
                    if self.rest.is_empty() {
                        return Err(self.error(Kind::EofValue));
                    }
                }
                Some(_) => return Err(self.unexpected(Kind::ExpectedObjectEnd)),
                None => return Err(self.error(Kind::EofObject)),
            }
        }
    }

    #[inline]
    pub(super) fn string(&mut self) -> Result<String, Error> {
        self.string_impl::<false>()
    }

    #[inline]
    pub(super) fn path_string(&mut self) -> Result<String, Error> {
        self.string_impl::<true>()
    }

    #[inline]
    fn string_impl<const PATH: bool>(&mut self) -> Result<String, Error> {
        self.advance(1);
        let run = first_special(self.rest);
        match self.rest.get(run) {
            Some(b'"') => {
                let text = self.raw_text(run)?.to_owned();
                self.advance(run + 1);
                Ok(text)
            }
            Some(b'\\') if PATH && UTF8 => self.escaped_path_string(run),
            Some(b'\\') => self.escaped_string(run),
            Some(_) => Err(self.error_after(Kind::StringControl, run + 1)),
            None => Err(self.error_after(Kind::EofString, run)),
        }
    }

    // Windows paths frequently contain a sequence of escaped backslashes.
    // Decode the common short path into stack storage, making only the final
    // owned-string allocation. Other escapes and longer paths hand the
    // decoded prefix to the full string decoder without rescanning it.
    #[inline]
    fn escaped_path_string(&mut self, first: usize) -> Result<String, Error> {
        const CAPACITY: usize = 1024;
        let mut input = self.rest;
        let mut scratch = std::mem::MaybeUninit::<[u8; CAPACITY]>::uninit();
        let output = scratch.as_mut_ptr().cast::<u8>();
        let mut length = 0;
        let mut run = first;
        let tail_run = loop {
            if run > CAPACITY - length {
                break run;
            }
            // SAFETY: first_special returned an in-bounds run, the destination
            // has checked spare capacity, and stack scratch cannot alias input.
            unsafe {
                std::ptr::copy_nonoverlapping(input.as_ptr(), output.add(length), run);
            }
            length += run;
            input = &input[run..];
            match input {
                [b'"', rest @ ..] => {
                    self.rest = rest;
                    // SAFETY: this fast path is selected only for validated
                    // UTF-8 and replaces ASCII escape pairs with ASCII bytes;
                    // exactly the prefix up to length has been initialized.
                    let bytes = unsafe { std::slice::from_raw_parts(output, length) };
                    return Ok(unsafe { std::str::from_utf8_unchecked(bytes) }.to_owned());
                }
                [b'\\', c @ (b'\\' | b'"' | b'/'), rest @ ..] if length < CAPACITY => {
                    // SAFETY: length is within the scratch capacity.
                    unsafe { output.add(length).write(*c) };
                    length += 1;
                    input = rest;
                    run = first_special(input);
                }
                _ => break 0,
            }
        };
        let spare = if length > 512 { 2048 } else { 64 };
        let mut out = Vec::with_capacity(length + tail_run + spare);
        // SAFETY: the already-decoded prefix is initialized and valid UTF-8.
        let bytes = unsafe { std::slice::from_raw_parts(output, length) };
        out.extend_from_slice(bytes);
        // Continue large paths on the heap using the same ASCII escape
        // fast path. Only uncommon escapes require the general decoder.
        let mut run = tail_run;
        loop {
            out.extend_from_slice(&input[..run]);
            input = &input[run..];
            match input {
                [b'"', rest @ ..] => {
                    self.rest = rest;
                    // SAFETY: raw runs are UTF-8 and escaped ASCII pairs
                    // preserve UTF-8 validity.
                    return Ok(unsafe { String::from_utf8_unchecked(out) });
                }
                [b'\\', c @ (b'\\' | b'"' | b'/'), rest @ ..] => {
                    out.push(*c);
                    input = rest;
                    run = first_special(input);
                }
                _ => {
                    self.rest = input;
                    // SAFETY: the bytes accumulated so far are valid UTF-8.
                    return self
                        .escaped_string_tail(unsafe { String::from_utf8_unchecked(out) }, 0);
                }
            }
        }
    }

    // Keep projection separate from the existing owned-path kernel: routing
    // the latter through the projection adapter regressed long escaped paths.
    #[inline]
    fn project_escaped_string<T>(
        &mut self,
        first: usize,
        project: impl FnOnce(&str) -> T,
    ) -> Result<T, Error> {
        const CAPACITY: usize = 1024;
        let mut input = self.rest;
        let mut scratch = std::mem::MaybeUninit::<[u8; CAPACITY]>::uninit();
        let output = scratch.as_mut_ptr().cast::<u8>();
        let mut length = 0;
        let mut run = first;
        let tail_run = loop {
            if run > CAPACITY - length {
                break run;
            }
            // SAFETY: first_special returned an in-bounds run, the destination
            // has checked spare capacity, and stack scratch cannot alias input.
            unsafe {
                std::ptr::copy_nonoverlapping(input.as_ptr(), output.add(length), run);
            }
            length += run;
            input = &input[run..];
            match input {
                [b'"', rest @ ..] => {
                    self.rest = rest;
                    // SAFETY: this fast path is selected only for validated
                    // UTF-8 and replaces ASCII escape pairs with ASCII bytes;
                    // exactly the prefix up to length has been initialized.
                    let bytes = unsafe { std::slice::from_raw_parts(output, length) };
                    return Ok(project(unsafe { std::str::from_utf8_unchecked(bytes) }));
                }
                [b'\\', c @ (b'\\' | b'"' | b'/'), rest @ ..] if length < CAPACITY => {
                    // SAFETY: length is within the scratch capacity.
                    unsafe { output.add(length).write(*c) };
                    length += 1;
                    input = rest;
                    run = first_special(input);
                }
                _ => break 0,
            }
        };
        let spare = if length > 512 { 2048 } else { 64 };
        let mut out = Vec::with_capacity(length + tail_run + spare);
        // SAFETY: the already-decoded prefix is initialized and valid UTF-8.
        let bytes = unsafe { std::slice::from_raw_parts(output, length) };
        out.extend_from_slice(bytes);
        // Continue large paths on the heap using the same ASCII escape
        // fast path. Only uncommon escapes require the general decoder.
        let mut run = tail_run;
        loop {
            out.extend_from_slice(&input[..run]);
            input = &input[run..];
            match input {
                [b'"', rest @ ..] => {
                    self.rest = rest;
                    // SAFETY: raw runs are UTF-8 and escaped ASCII pairs
                    // preserve UTF-8 validity.
                    return Ok(project(unsafe { std::str::from_utf8_unchecked(&out) }));
                }
                [b'\\', c @ (b'\\' | b'"' | b'/'), rest @ ..] => {
                    out.push(*c);
                    input = rest;
                    run = first_special(input);
                }
                _ => {
                    self.rest = input;
                    // SAFETY: the bytes accumulated so far are valid UTF-8.
                    return self
                        .escaped_string_tail(unsafe { String::from_utf8_unchecked(out) }, 0)
                        .map(|text| project(&text));
                }
            }
        }
    }

    // Project a string while the source or decoded stack scratch is alive.
    // Materialize only the uncommon long/complex escapes.
    #[inline]
    pub(super) fn project_string<T>(
        &mut self,
        project: impl FnOnce(&str) -> T,
    ) -> Result<T, Error> {
        self.advance(1);
        let run = first_special(self.rest);
        match self.rest.get(run) {
            Some(b'"') => {
                let text = self.raw_text(run)?;
                self.advance(run + 1);
                Ok(project(text))
            }
            Some(b'\\') if UTF8 => self.project_escaped_string(run, project),
            Some(b'\\') => self.escaped_string(run).map(|text| project(&text)),
            Some(_) => Err(self.error_after(Kind::StringControl, run + 1)),
            None => Err(self.error_after(Kind::EofString, run)),
        }
    }

    // Typed field names do not have to allocate when they contain no escapes.
    #[inline]
    pub(super) fn borrowed_string(&mut self) -> Result<std::borrow::Cow<'a, str>, Error> {
        self.advance(1);
        let run = first_special(self.rest);
        match self.rest.get(run) {
            Some(b'"') => {
                let text = self.raw_text(run)?;
                self.advance(run + 1);
                Ok(std::borrow::Cow::Borrowed(text))
            }
            Some(b'\\') => self.escaped_string(run).map(std::borrow::Cow::Owned),
            Some(_) => Err(self.error_after(Kind::StringControl, run + 1)),
            None => Err(self.error_after(Kind::EofString, run)),
        }
    }

    #[inline]
    fn raw_text(&self, n: usize) -> Result<&'a str, Error> {
        let bytes = &self.rest[..n];
        if UTF8 {
            // SAFETY: input UTF-8 was validated once; ASCII delimiters bound
            // every text run on UTF-8 character boundaries.
            Ok(unsafe { std::str::from_utf8_unchecked(bytes) })
        } else {
            std::str::from_utf8(bytes)
                .map_err(|err| self.error_after(Kind::InvalidUnicode, err.valid_up_to() + 1))
        }
    }

    #[cold]
    fn escaped_string(&mut self, first: usize) -> Result<String, Error> {
        if !UTF8 {
            return self.escaped_byte_string(first);
        }
        self.escaped_string_tail(String::with_capacity(first + 16), first)
    }

    #[inline]
    fn escaped_string_tail(&mut self, mut out: String, mut run: usize) -> Result<String, Error> {
        loop {
            out.push_str(self.raw_text(run)?);
            self.advance(run);
            match self.peek() {
                Some(b'"') => {
                    self.advance(1);
                    return Ok(out);
                }
                Some(b'\\') => {
                    self.advance(1);
                    let Some(c) = self.peek() else {
                        return Err(self.error(Kind::EofString));
                    };
                    self.advance(1);
                    out.push(match c {
                        b'"' | b'\\' | b'/' => char::from(c),
                        b'b' => '\x08',
                        b'f' => '\x0c',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => self.unicode_escape()?,
                        _ => return Err(self.error(Kind::InvalidEscape)),
                    });
                }
                Some(_) => return Err(self.unexpected(Kind::StringControl)),
                None => return Err(self.error(Kind::EofString)),
            }
            run = first_special(self.rest);
        }
    }

    // Byte input containing invalid UTF-8 is rare. Validate the decoded
    // string only at its closing quote, preserving the reference's escape
    // error precedence and decoded-byte-based Unicode error column.
    #[cold]
    fn escaped_byte_string(&mut self, first: usize) -> Result<String, Error> {
        let mut out = Vec::with_capacity(first + 16);
        let mut run = first;
        loop {
            out.extend_from_slice(&self.rest[..run]);
            self.advance(run);
            match self.peek() {
                Some(b'"') => {
                    self.advance(1);
                    return String::from_utf8(out).map_err(|err| {
                        let mut position = self.error(Kind::InvalidUnicode);
                        position.column = position
                            .column
                            .saturating_sub(err.as_bytes().len() - err.utf8_error().valid_up_to());
                        position
                    });
                }
                Some(b'\\') => {
                    self.advance(1);
                    let Some(c) = self.peek() else {
                        return Err(self.error(Kind::EofString));
                    };
                    self.advance(1);
                    match c {
                        b'"' | b'\\' | b'/' => out.push(c),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'u' => {
                            let mut buf = [0; 4];
                            out.extend_from_slice(
                                self.unicode_escape()?.encode_utf8(&mut buf).as_bytes(),
                            );
                        }
                        _ => return Err(self.error(Kind::InvalidEscape)),
                    }
                }
                Some(_) => return Err(self.unexpected(Kind::StringControl)),
                None => return Err(self.error(Kind::EofString)),
            }
            run = first_special(self.rest);
        }
    }

    #[cold]
    fn unicode_escape(&mut self) -> Result<char, Error> {
        let first = self.hex4()?;
        if (0xdc00..=0xdfff).contains(&first) {
            return Err(self.error(Kind::LoneSurrogate));
        }
        let code = if (0xd800..=0xdbff).contains(&first) {
            for expected in *b"\\u" {
                let Some(b) = self.peek() else {
                    return Err(self.error(Kind::EofString));
                };
                self.advance(1);
                if b != expected {
                    return Err(self.error(Kind::EndHexEscape));
                }
            }
            let second = self.hex4()?;
            if !(0xdc00..=0xdfff).contains(&second) {
                return Err(self.error(Kind::LoneSurrogate));
            }
            0x1_0000 + ((u32::from(first) - 0xd800) << 10) + (u32::from(second) - 0xdc00)
        } else {
            u32::from(first)
        };
        char::from_u32(code).ok_or_else(|| self.error(Kind::InvalidUnicode))
    }

    fn hex4(&mut self) -> Result<u16, Error> {
        let Some(hex) = self.rest.get(..4) else {
            return Err(self.error_after(Kind::EofString, self.rest.len()));
        };
        let mut value = 0_u16;
        for &b in hex {
            let digit = match b {
                b'0'..=b'9' => b - b'0',
                b'a'..=b'f' => b - b'a' + 10,
                b'A'..=b'F' => b - b'A' + 10,
                _ => return Err(self.error_after(Kind::InvalidEscape, 4)),
            };
            value = value * 16 + u16::from(digit);
        }
        self.advance(4);
        Ok(value)
    }

    // Common compact nonnegative integers in dense typed arrays. Only
    // complete ASCII integer tokens of at most eight digits are committed;
    // every other spelling keeps the original number/error path.
    #[inline]
    pub(super) fn short_unsigned(&mut self) -> Option<u32> {
        #[inline]
        fn end(byte: Option<&u8>) -> bool {
            matches!(
                byte,
                None | Some(b',' | b']' | b'}' | b' ' | b'\t' | b'\r' | b'\n')
            )
        }
        let bytes = self.rest;
        let first = *bytes.first()?;
        if first == b'0' {
            if end(bytes.get(1)) {
                self.advance(1);
                return Some(0);
            }
            return None;
        }
        if !matches!(first, b'1'..=b'9') {
            return None;
        }
        if let Some(block) = bytes.first_chunk::<8>() {
            const ZERO: u64 = 0x3030_3030_3030_3030;
            const HIGH: u64 = 0xf0f0_f0f0_f0f0_f0f0;
            let word = u64::from_le_bytes(*block);
            if word & HIGH == ZERO && word.wrapping_add(0x0606_0606_0606_0606) & HIGH == ZERO {
                if !end(bytes.get(8)) {
                    return None;
                }
                let d = word - ZERO;
                let pairs = d.wrapping_mul(10).wrapping_add(d >> 8) & 0x00ff_00ff_00ff_00ff;
                let quads =
                    pairs.wrapping_mul(100).wrapping_add(pairs >> 16) & 0x0000_ffff_0000_ffff;
                let n = quads.wrapping_mul(10_000).wrapping_add(quads >> 32) as u32;
                self.advance(8);
                return Some(n);
            }
        }
        let mut value = u32::from(first - b'0');
        let mut i = 1;
        while i < 8 {
            match bytes.get(i) {
                Some(b @ b'0'..=b'9') => value = value * 10 + u32::from(*b - b'0'),
                byte if end(byte) => {
                    self.advance(i);
                    return Some(value);
                }
                _ => return None,
            }
            i += 1;
        }
        None
    }

    #[inline]
    pub(super) fn number(&mut self) -> Result<Number, Error> {
        self.number_impl::<false>()
    }

    /// Dense typed floating-point inputs benefit from collecting long
    /// fractional digit runs eight bytes at a time.
    #[inline]
    pub(super) fn float_number(&mut self) -> Result<Number, Error> {
        self.number_impl::<true>()
    }

    #[inline]
    fn number_impl<const FAST_FRACTION: bool>(&mut self) -> Result<Number, Error> {
        let bytes = self.rest;
        let negative = bytes[0] == b'-';
        let mut i = usize::from(negative);
        let first = match bytes.get(i) {
            Some(b @ b'0'..=b'9') => *b - b'0',
            Some(_) => return Err(self.error_after(Kind::InvalidNumber, i + 1)),
            None => return Err(self.error_after(Kind::EofValue, i)),
        };
        i += 1;
        let mut magnitude = u64::from(first);
        let mut overflow = false;
        if first == 0 {
            if bytes.get(i).is_some_and(u8::is_ascii_digit) {
                return Err(self.error_after(Kind::InvalidNumber, i + 1));
            }
        } else {
            digits(bytes, &mut i, &mut magnitude, &mut overflow);
        }
        let mut decimal = false;
        let mut exponent = 0_i32;
        if bytes.get(i) == Some(&b'.') {
            decimal = true;
            i += 1;
            if !bytes.get(i).is_some_and(u8::is_ascii_digit) {
                return Err(self.error_after(
                    if i == bytes.len() {
                        Kind::EofValue
                    } else {
                        Kind::InvalidNumber
                    },
                    i + usize::from(i < bytes.len()),
                ));
            }
            let before = i;
            if FAST_FRACTION {
                digits_chunked(bytes, &mut i, &mut magnitude, &mut overflow);
            } else {
                digits(bytes, &mut i, &mut magnitude, &mut overflow);
            }
            exponent = -((i - before).min(i32::MAX as usize) as i32);
        }
        if matches!(bytes.get(i), Some(b'e' | b'E')) {
            decimal = true;
            i += 1;
            let exp_negative = bytes.get(i) == Some(&b'-');
            if matches!(bytes.get(i), Some(b'+' | b'-')) {
                i += 1;
            }
            if !bytes.get(i).is_some_and(u8::is_ascii_digit) {
                return Err(self.error_after(
                    if i == bytes.len() {
                        Kind::EofValue
                    } else {
                        Kind::InvalidNumber
                    },
                    i + usize::from(i < bytes.len()),
                ));
            }
            let mut exp = 0_i32;
            while let Some(d @ b'0'..=b'9') = bytes.get(i) {
                i += 1;
                if let Some(n) = exp
                    .checked_mul(10)
                    .and_then(|n| n.checked_add(i32::from(*d - b'0')))
                {
                    exp = n;
                } else {
                    if !exp_negative && magnitude != 0 && !overflow {
                        return Err(self.error_after(Kind::NumberOutOfRange, i));
                    }
                    exp = i32::MAX;
                    overflow = true;
                }
            }
            exponent = if exp_negative {
                exponent.saturating_sub(exp)
            } else {
                exponent.saturating_add(exp)
            };
        }

        if !decimal && !overflow {
            if !negative {
                self.advance(i);
                return Ok(Number(Representation::Unsigned(magnitude)));
            }
            if magnitude != 0 && magnitude <= (i64::MAX as u64) + 1 {
                self.advance(i);
                return Ok(Number(Representation::Signed(
                    (magnitude as i64).wrapping_neg(),
                )));
            }
        }
        let value = if !overflow && magnitude <= (1_u64 << 53) && exponent.unsigned_abs() <= 22 {
            // Clinger's exact short-decimal path. Both operands are exactly
            // representable, so the one multiplication/division performs
            // the only rounding. Longer tokens use the standard parser.
            let power = POW10[exponent.unsigned_abs() as usize];
            let value = if exponent < 0 {
                magnitude as f64 / power
            } else {
                magnitude as f64 * power
            };
            if negative { -value } else { value }
        } else {
            let fast = if FAST_FRACTION && !overflow && magnitude > (1_u64 << 53) {
                reciprocal_decimal(magnitude, exponent)
            } else {
                None
            };
            if let Some(value) = fast {
                if negative { -value } else { value }
            } else {
                // SAFETY: the number scanner consumes only ASCII number syntax.
                let text = unsafe { std::str::from_utf8_unchecked(&bytes[..i]) };
                text.parse::<f64>()
                    .map_err(|_| self.error_after(Kind::InvalidNumber, i))?
            }
        };
        if !value.is_finite() {
            return Err(self.error_after(Kind::NumberOutOfRange, i));
        }
        self.advance(i);
        Ok(Number(Representation::Float(value)))
    }
}

#[inline]
fn digits(bytes: &[u8], i: &mut usize, magnitude: &mut u64, overflow: &mut bool) {
    while let Some(b @ b'0'..=b'9') = bytes.get(*i) {
        if !*overflow {
            if let Some(n) = magnitude
                .checked_mul(10)
                .and_then(|n| n.checked_add(u64::from(*b - b'0')))
            {
                *magnitude = n;
            } else {
                *overflow = true;
            }
        }
        *i += 1;
    }
}

#[inline]
fn digits_chunked(bytes: &[u8], i: &mut usize, magnitude: &mut u64, overflow: &mut bool) {
    const ZERO: u64 = 0x3030_3030_3030_3030;
    const HIGH: u64 = 0xf0f0_f0f0_f0f0_f0f0;
    if !*overflow {
        while let Some(block) = bytes.get(*i..*i + 8) {
            let word = u64::from_le_bytes(block.try_into().unwrap());
            // Every lane must have high nibble 3 and low nibble <= 9.
            // The second addition cannot carry between lanes after that check.
            if word & HIGH != ZERO || word.wrapping_add(0x0606_0606_0606_0606) & HIGH != ZERO {
                break;
            }
            let d = word - ZERO;
            // Pack eight decimal digits into two-digit, four-digit and
            // eight-digit groups. Only the selected low lanes are retained.
            let pairs = d.wrapping_mul(10).wrapping_add(d >> 8) & 0x00ff_00ff_00ff_00ff;
            let quads = pairs.wrapping_mul(100).wrapping_add(pairs >> 16) & 0x0000_ffff_0000_ffff;
            let chunk = quads.wrapping_mul(10_000).wrapping_add(quads >> 32) & 0xffff_ffff;
            let Some(n) = magnitude
                .checked_mul(100_000_000)
                .and_then(|n| n.checked_add(chunk))
            else {
                break;
            };
            *magnitude = n;
            *i += 8;
        }
    }
    // Identical scalar overflow and delimiter handling for the remainder.
    digits(bytes, i, magnitude, overflow);
}

// Normalized 64-bit truncated reciprocals of 10^k. The corresponding
// fixed-point scale is 2^(63 + ceil(log2(10^k))).
const RECIPROCAL10: [(u64, i32); 20] = {
    let mut table = [(0, 0); 20];
    let mut denominator = 1u64;
    let mut k = 1;
    while k < table.len() {
        denominator *= 10;
        let width = (64 - denominator.leading_zeros()) as i32;
        let scale = 63 + width;
        table[k] = (((1u128 << scale) / denominator as u128) as u64, scale);
        k += 1;
    }
    table
};

// Convert long but bounded decimals without scanning the token twice. The
// exact scaled value lies in [product, product + magnitude). If this error
// interval approaches a binary64 rounding midpoint, use the full parser.
#[inline]
fn reciprocal_decimal(magnitude: u64, exponent: i32) -> Option<f64> {
    if !(-19..=-1).contains(&exponent) {
        return None;
    }
    let (reciprocal, scale) = RECIPROCAL10[(-exponent) as usize];
    let product = u128::from(magnitude) * u128::from(reciprocal);
    let high = (product >> 64) as u64;
    // Callers have more than 53 significant bits; with a normalized
    // reciprocal the product always has at least 117 bits.
    let shift = 64 + (64 - high.leading_zeros()) - 53;
    let significand = (product >> shift) as u64;
    let half = 1u128 << (shift - 1);
    let remainder = product & ((half << 1) - 1);
    if remainder <= half && remainder + u128::from(magnitude) >= half {
        return None;
    }
    let rounded = significand + u64::from(remainder > half);
    let exponent = shift as i32 + 52 - scale;
    // The full significand includes its leading one; adding it to the
    // exponent-minus-one naturally handles a rounding carry.
    Some(f64::from_bits((((exponent + 1022) as u64) << 52) + rounded))
}

const POW10: [f64; 23] = [
    1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15, 1e16,
    1e17, 1e18, 1e19, 1e20, 1e21, 1e22,
];
