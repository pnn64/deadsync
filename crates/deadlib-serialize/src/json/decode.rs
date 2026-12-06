//! Typed reading directly from the JSON input, without a temporary value tree.

use super::{
    Error, Number, OrderedValue, Value,
    de::{Kind, Parser},
    value::Representation,
};
use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap},
    fmt,
    hash::BuildHasher,
    mem::MaybeUninit,
};

/// Syntax errors retain the value reader's diagnostics. Schema errors are
/// allocated only on the error path; the successful reader carries no scratch
/// error storage or dynamically dispatched visitor.
#[derive(Debug)]
pub struct DecodeError(Box<DecodeErrorInner>);

#[derive(Debug)]
enum DecodeErrorInner {
    Syntax(Error),
    Data(DataError),
}

#[derive(Debug)]
struct DataError {
    message: Box<str>,
    line: usize,
    column: usize,
}

pub type DecodeResult<T> = Result<T, DecodeError>;

impl From<Error> for DecodeError {
    #[cold]
    fn from(value: Error) -> Self {
        Self(Box::new(DecodeErrorInner::Syntax(value)))
    }
}

impl DecodeError {
    pub fn line(&self) -> usize {
        match self.0.as_ref() {
            DecodeErrorInner::Syntax(e) => e.line(),
            DecodeErrorInner::Data(e) => e.line,
        }
    }
    pub fn column(&self) -> usize {
        match self.0.as_ref() {
            DecodeErrorInner::Syntax(e) => e.column(),
            DecodeErrorInner::Data(e) => e.column,
        }
    }
    pub fn is_eof(&self) -> bool {
        matches!(self.0.as_ref(), DecodeErrorInner::Syntax(e) if e.is_eof())
    }
    pub fn is_syntax(&self) -> bool {
        matches!(self.0.as_ref(), DecodeErrorInner::Syntax(e) if e.is_syntax())
    }
    pub fn is_data(&self) -> bool {
        matches!(self.0.as_ref(), DecodeErrorInner::Data(_))
    }
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0.as_ref() {
            DecodeErrorInner::Syntax(e) => e.fmt(f),
            DecodeErrorInner::Data(e) if e.line == 0 => f.write_str(&e.message),
            DecodeErrorInner::Data(e) => {
                write!(f, "{} at line {} column {}", e.message, e.line, e.column)
            }
        }
    }
}
impl std::error::Error for DecodeError {}

/// Read one typed value directly, optionally borrowing from the input.
/// `UTF8` selects the fast path for validated
/// input. It is chosen by the top-level reader, not by the `Decode` implementor.
pub trait Decode<'a>: Sized {
    fn decode<const UTF8: bool>(reader: &mut Reader<'a, UTF8>) -> DecodeResult<Self>;

    /// Decode into an existing field, replacing its value on success.
    /// On error the enclosing document is discarded.
    #[inline]
    fn decode_into<const UTF8: bool>(
        reader: &mut Reader<'a, UTF8>,
        slot: &mut Self,
    ) -> DecodeResult<()> {
        *slot = Self::decode(reader)?;
        Ok(())
    }

    /// Decode a known present value directly into an optional field.
    #[doc(hidden)]
    #[inline]
    fn decode_some_into<const UTF8: bool>(
        reader: &mut Reader<'a, UTF8>,
        slot: &mut Option<Self>,
    ) -> DecodeResult<()> {
        *slot = Some(Self::decode(reader)?);
        Ok(())
    }
}

#[inline]
pub fn decode_str<'a, T: Decode<'a>>(input: &'a str) -> DecodeResult<T> {
    Reader::<true>::new(input.as_bytes()).document()
}

#[inline]
pub fn decode_slice<'a, T: Decode<'a>>(input: &'a [u8]) -> DecodeResult<T> {
    match std::str::from_utf8(input) {
        Ok(text) => decode_str(text),
        Err(_) => Reader::<false>::new(input).document(),
    }
}

/// A typed schema reader. `object` and `sequence` borrow this reader until
/// their closure returns; field/element reads consume exactly one value.
/// A returned error aborts the document.
pub struct Reader<'a, const UTF8: bool> {
    parser: Parser<'a, UTF8>,
    depth: u8,
}

impl<'a, const UTF8: bool> Reader<'a, UTF8> {
    fn new(input: &'a [u8]) -> Self {
        Self {
            parser: Parser::new(input),
            depth: 0,
        }
    }

    #[inline]
    fn document<T: Decode<'a>>(mut self) -> DecodeResult<T> {
        let result = T::decode(&mut self)?;
        self.parser.skip_ws();
        if self.parser.rest.is_empty() {
            Ok(result)
        } else {
            Err(self.parser.unexpected(Kind::TrailingCharacters).into())
        }
    }

    /// Remaining input bytes, for bounded schema-specific capacity hints.
    #[inline]
    pub fn remaining_len(&self) -> usize {
        self.parser.rest.len()
    }

    #[inline]
    pub fn read<T: Decode<'a>>(&mut self) -> DecodeResult<T> {
        T::decode(self)
    }

    /// Read an unsigned integer, specializing the common short decimal
    /// tokens in dense numeric schemas. All other forms and diagnostics use
    /// the ordinary typed decoder.
    #[inline]
    pub fn read_u32(&mut self) -> DecodeResult<u32> {
        self.parser.skip_ws();
        if let Some(value) = self.parser.short_unsigned() {
            Ok(value)
        } else {
            u32::decode(self)
        }
    }

    #[inline]
    pub fn read_u64(&mut self) -> DecodeResult<u64> {
        self.parser.skip_ws();
        if let Some(value) = self.parser.short_unsigned() {
            Ok(u64::from(value))
        } else {
            u64::decode(self)
        }
    }

    /// Speculatively decode one value, rewinding the reader's input position
    /// and container depth if its schema fails. Callers must then consume
    /// the value or return an error. External callback side effects are not
    /// rolled back.
    #[inline]
    pub fn attempt<T>(&mut self, decode: impl FnOnce(&mut Self) -> DecodeResult<T>) -> Option<T> {
        let rest = self.parser.rest;
        let depth = self.depth;
        match decode(self) {
            Ok(value) => Some(value),
            Err(_) => {
                self.parser.rest = rest;
                self.depth = depth;
                None
            }
        }
    }

    /// Consume a syntactically valid value without materializing it.
    /// Ignored string contents and numbers do not need to be representable
    /// as the native string/number types.
    #[inline]
    pub fn skip(&mut self) -> DecodeResult<()> {
        Ok(self.parser.skip_value()?)
    }

    /// Discard a value with the same string, number and nesting validation
    /// as a materialized dynamic `Value`, rather than the looser schema skip.
    #[inline]
    pub fn skip_checked(&mut self) -> DecodeResult<()> {
        Ok(self.parser.skip_checked_value(self.depth)?)
    }

    /// Whether the next value, after whitespace, starts with a JSON string.
    #[inline]
    pub fn is_string(&mut self) -> bool {
        self.parser.skip_ws();
        self.parser.peek() == Some(b'"')
    }

    /// Consume a compact empty object without constructing a map visitor.
    /// Whitespace within the braces and every other value use the ordinary
    /// decoder; on a miss only leading whitespace is consumed.
    #[inline]
    pub fn try_empty_object(&mut self) -> DecodeResult<bool> {
        self.parser.skip_ws();
        if !self.parser.rest.starts_with(b"{}") {
            return Ok(false);
        }
        if self.depth >= 127 {
            return Err(self.parser.unexpected(Kind::RecursionLimit).into());
        }
        self.parser.advance(2);
        Ok(true)
    }

    #[inline]
    pub fn is_object(&mut self) -> bool {
        self.parser.skip_ws();
        self.parser.peek() == Some(b'{')
    }

    /// Project a dynamic string value without keeping an owned copy. Other
    /// JSON value types are fully validated and discarded, returning `None`.
    #[inline]
    pub fn project_string<T>(
        &mut self,
        project: impl FnOnce(&str) -> T,
    ) -> DecodeResult<Option<T>> {
        self.parser.skip_ws();
        if self.parser.peek() == Some(b'"') {
            Ok(Some(self.parser.project_string(project)?))
        } else {
            self.skip_checked()?;
            Ok(None)
        }
    }

    #[inline]
    pub fn is_sequence(&mut self) -> bool {
        self.parser.skip_ws();
        self.parser.peek() == Some(b'[')
    }

    #[cold]
    pub fn data_error(&self, message: impl Into<Box<str>>) -> DecodeError {
        self.data_after(message, 0)
    }

    #[cold]
    fn data_after(&self, message: impl Into<Box<str>>, advance: usize) -> DecodeError {
        let position = self.parser.error_after(Kind::ExpectedValue, advance);
        DecodeError(Box::new(DecodeErrorInner::Data(DataError {
            message: message.into(),
            line: position.line(),
            column: position.column(),
        })))
    }

    /// A custom union error has no position until the enclosing visitor
    /// finishes. Match the reference's object/sequence-close error position.
    #[cold]
    pub fn unpositioned_data_error(&self, message: impl Into<Box<str>>) -> DecodeError {
        DecodeError(Box::new(DecodeErrorInner::Data(DataError {
            message: message.into(),
            line: 0,
            column: 0,
        })))
    }

    #[cold]
    fn finish_pending_error(&self, mut error: DecodeError, closing: u8) -> DecodeError {
        let DecodeErrorInner::Data(data) = error.0.as_mut() else {
            return error;
        };
        if data.line != 0 {
            return error;
        }
        let rest = self.parser.rest;
        let whitespace = |bytes: &[u8]| {
            bytes
                .iter()
                .position(|byte| !matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
                .unwrap_or(bytes.len())
        };
        let leading = whitespace(rest);
        let advance = match rest.get(leading) {
            Some(&byte) if byte == closing => leading + 1,
            Some(b',') if closing == b']' => leading + 1 + whitespace(&rest[leading + 1..]),
            _ => leading,
        };
        let position = self.parser.error_after(Kind::ExpectedValue, advance);
        data.line = position.line();
        data.column = position.column();
        error
    }

    #[cold]
    fn invalid_type(&mut self, expected: impl fmt::Display) -> DecodeError {
        let result: Result<String, Error> = match self.parser.peek() {
            Some(b'n') => self.parser.literal(b"null").map(|()| "null".into()),
            Some(b't') => self
                .parser
                .literal(b"true")
                .map(|()| "boolean `true`".into()),
            Some(b'f') => self
                .parser
                .literal(b"false")
                .map(|()| "boolean `false`".into()),
            Some(b'0'..=b'9' | b'-') => self.parser.number().map(number_description),
            Some(b'"') => self
                .parser
                .borrowed_string()
                .map(|value| format!("string {value:?}")),
            Some(b'[') => Ok("sequence".into()),
            Some(b'{') => Ok("map".into()),
            Some(_) => Err(self.parser.unexpected(Kind::ExpectedValue)),
            None => Err(self.parser.error(Kind::EofValue)),
        };
        match result {
            Ok(actual) => self.data_error(format!("invalid type: {actual}, expected {expected}")),
            Err(e) => e.into(),
        }
    }

    #[cold]
    fn invalid_integer(&self, number: Number, expected: &str) -> DecodeError {
        let kind = if number.is_f64() { "type" } else { "value" };
        self.data_error(format!(
            "invalid {kind}: {}, expected {expected}",
            number_description(number)
        ))
    }

    #[inline]
    fn number(&mut self, expected: &str) -> DecodeResult<Number> {
        self.parser.skip_ws();
        if matches!(self.parser.peek(), Some(b'0'..=b'9' | b'-')) {
            Ok(self.parser.number()?)
        } else {
            Err(self.invalid_type(expected))
        }
    }

    #[inline]
    pub fn string(&mut self) -> DecodeResult<Cow<'a, str>> {
        self.parser.skip_ws();
        if self.parser.peek() == Some(b'"') {
            Ok(self.parser.borrowed_string()?)
        } else {
            Err(self.invalid_type("a string"))
        }
    }

    #[inline]
    fn open(&mut self, byte: u8, expected: impl fmt::Display) -> DecodeResult<()> {
        self.parser.skip_ws();
        if self.parser.peek() != Some(byte) {
            return Err(self.invalid_type(expected));
        }
        if self.depth >= 127 {
            return Err(self.parser.unexpected(Kind::RecursionLimit).into());
        }
        self.depth += 1;
        self.parser.advance(1);
        Ok(())
    }

    #[inline]
    pub fn object<T>(
        &mut self,
        expected: impl fmt::Display,
        read: impl FnOnce(&mut ObjectReader<'_, 'a, UTF8>) -> DecodeResult<T>,
    ) -> DecodeResult<T> {
        self.open(b'{', expected)?;
        let mut object = ObjectReader {
            reader: self,
            first: true,
            pending: false,
        };
        let value = match read(&mut object) {
            Ok(value) => value,
            Err(error) => return Err(object.reader.finish_pending_error(error, b'}')),
        };
        assert!(!object.pending, "object field value was not read");
        self.depth -= 1;
        self.parser.skip_ws();
        match self.parser.peek() {
            Some(b'}') => {
                self.parser.advance(1);
                Ok(value)
            }
            Some(b',') => Err(self.parser.unexpected(Kind::TrailingComma).into()),
            Some(_) => Err(self.parser.unexpected(Kind::TrailingCharacters).into()),
            None => Err(self.parser.error(Kind::EofObject).into()),
        }
    }

    #[inline]
    pub fn sequence<T>(
        &mut self,
        expected: impl fmt::Display,
        read: impl FnOnce(&mut ArrayReader<'_, 'a, UTF8>) -> DecodeResult<T>,
    ) -> DecodeResult<T> {
        self.open(b'[', expected)?;
        let mut array = ArrayReader {
            reader: self,
            first: true,
        };
        let value = match read(&mut array) {
            Ok(value) => value,
            Err(error) => return Err(array.reader.finish_pending_error(error, b']')),
        };
        self.depth -= 1;
        self.parser.skip_ws();
        match self.parser.peek() {
            Some(b']') => {
                self.parser.advance(1);
                Ok(value)
            }
            Some(b',') => {
                self.parser.advance(1);
                self.parser.skip_ws();
                Err(self
                    .parser
                    .unexpected(if self.parser.peek() == Some(b']') {
                        Kind::TrailingComma
                    } else {
                        Kind::TrailingCharacters
                    })
                    .into())
            }
            Some(_) => Err(self.parser.unexpected(Kind::TrailingCharacters).into()),
            None => Err(self.parser.error(Kind::EofArray).into()),
        }
    }

    #[inline]
    fn colon(&mut self) -> DecodeResult<()> {
        self.parser.skip_ws();
        match self.parser.peek() {
            Some(b':') => {
                self.parser.advance(1);
                Ok(())
            }
            Some(_) => Err(self.parser.unexpected(Kind::ExpectedColon).into()),
            None => Err(self.parser.error(Kind::EofObject).into()),
        }
    }

    /// Read a unit-valued externally tagged enum, either its string spelling
    /// or the single-field `{"variant":null}` representation.
    #[inline]
    pub fn unit_enum<T>(
        &mut self,
        variants: &'static [&'static str],
        lookup: impl FnOnce(&str) -> Option<T>,
    ) -> DecodeResult<T> {
        self.parser.skip_ws();
        let object = match self.parser.peek() {
            Some(b'"') => false,
            Some(b'{') => {
                self.open(b'{', "an enum")?;
                self.parser.skip_ws();
                match self.parser.peek() {
                    Some(b'"') => true,
                    Some(b'}') => return Err(self.parser.unexpected(Kind::ExpectedValue).into()),
                    Some(_) => return Err(self.parser.unexpected(Kind::ExpectedKey).into()),
                    None => return Err(self.parser.error(Kind::EofObject).into()),
                }
            }
            Some(_) => return Err(self.parser.unexpected(Kind::ExpectedValue).into()),
            None => return Err(self.parser.error(Kind::EofValue).into()),
        };
        let name = self.parser.borrowed_string()?;
        let value = lookup(&name)
            .ok_or_else(|| self.data_error(unknown_name("variant", &name, variants)))?;
        if object {
            self.colon()?;
            <()>::decode(self)?;
            self.parser.skip_ws();
            match self.parser.peek() {
                Some(b'}') => {
                    self.parser.advance(1);
                    self.depth -= 1;
                }
                Some(_) => return Err(self.parser.error(Kind::ExpectedValue).into()),
                None => return Err(self.parser.error(Kind::EofObject).into()),
            }
        }
        Ok(value)
    }
}

#[cold]
pub(super) fn number_description(number: Number) -> String {
    if number.is_f64() {
        format!("floating point `{number}`")
    } else {
        format!("integer `{number}`")
    }
}

#[cold]
fn unknown_name(kind: &str, name: &str, expected: &[&str]) -> String {
    use std::fmt::Write;
    let mut text = format!("unknown {kind} `{name}`, ");
    if expected.is_empty() {
        write!(text, "there are no {kind}s").unwrap();
    } else if expected.len() == 1 {
        write!(text, "expected `{}`", expected[0]).unwrap();
    } else if expected.len() == 2 {
        write!(text, "expected `{}` or `{}`", expected[0], expected[1]).unwrap();
    } else {
        text.push_str("expected one of ");
        for (i, name) in expected.iter().enumerate() {
            if i != 0 {
                text.push_str(", ");
            }
            write!(text, "`{name}`").unwrap();
        }
    }
    text
}

pub struct ObjectReader<'r, 'a, const UTF8: bool> {
    reader: &'r mut Reader<'a, UTF8>,
    first: bool,
    pending: bool,
}

impl<'a, const UTF8: bool> ObjectReader<'_, 'a, UTF8> {
    /// Borrow an unescaped key; escaped keys are decoded into owned storage.
    /// The colon is deliberately consumed by `value`, so duplicate/unknown
    /// fields report their reference position before the colon.
    #[inline]
    pub fn next_key(&mut self) -> DecodeResult<Option<Cow<'a, str>>> {
        if self.next_key_start()? {
            Ok(Some(self.reader.parser.borrowed_string()?))
        } else {
            Ok(None)
        }
    }

    /// Read an owned map key directly, without constructing a temporary Cow.
    #[inline]
    pub fn next_owned_key(&mut self) -> DecodeResult<Option<String>> {
        if self.next_key_start()? {
            Ok(Some(self.reader.parser.string()?))
        } else {
            Ok(None)
        }
    }

    #[inline]
    fn next_key_start(&mut self) -> DecodeResult<bool> {
        assert!(!self.pending, "previous object field was not read");
        let p = &mut self.reader.parser;
        p.skip_ws();
        match p.peek() {
            Some(b'}') => return Ok(false),
            None => return Err(p.error(Kind::EofObject).into()),
            _ => {}
        }
        if !self.first {
            if p.peek() != Some(b',') {
                return Err(p.unexpected(Kind::ExpectedObjectEnd).into());
            }
            p.advance(1);
            p.skip_ws();
            match p.peek() {
                Some(b'}') => return Err(p.unexpected(Kind::TrailingComma).into()),
                None => return Err(p.error(Kind::EofValue).into()),
                _ => {}
            }
        }
        self.first = false;
        if p.peek() != Some(b'"') {
            return Err(p.unexpected(Kind::ExpectedKey).into());
        }
        self.pending = true;
        Ok(true)
    }

    #[inline]
    pub fn value<T: Decode<'a>>(&mut self) -> DecodeResult<T> {
        self.value_with(T::decode::<UTF8>)
    }

    /// Read a field using a schema-specific decoder, including types
    /// owned by a library that cannot implement the native Decode trait.
    #[inline]
    pub fn value_with<T>(
        &mut self,
        read: impl FnOnce(&mut Reader<'a, UTF8>) -> DecodeResult<T>,
    ) -> DecodeResult<T> {
        assert!(self.pending, "read a field key before its value");
        self.pending = false;
        self.reader.colon()?;
        read(self.reader)
    }

    /// Consume an unknown field and its colon without allocating a value tree.
    #[inline]
    pub fn skip_value(&mut self) -> DecodeResult<()> {
        assert!(self.pending, "read a field key before its value");
        self.pending = false;
        self.reader.colon()?;
        self.reader.skip()
    }

    // A field-level schema error is raised before reading the colon. The
    // reference typed visitor still tries to close its object before adding
    // the error position: whitespace and an immediately following closing
    // brace are consumed, but neither a colon nor any other token is.
    #[cold]
    fn field_error(&self, message: impl Into<Box<str>>) -> DecodeError {
        let rest = self.reader.parser.rest;
        let whitespace = rest
            .iter()
            .position(|byte| !matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
            .unwrap_or(rest.len());
        let closing = usize::from(rest.get(whitespace) == Some(&b'}'));
        self.reader.data_after(message, whitespace + closing)
    }

    #[cold]
    pub fn duplicate_field(&self, name: &str) -> DecodeError {
        self.field_error(format!("duplicate field `{name}`"))
    }

    #[cold]
    pub fn unknown_field(&self, name: &str, fields: &'static [&'static str]) -> DecodeError {
        self.field_error(unknown_name("field", name, fields))
    }

    #[cold]
    pub fn missing_field(&self, name: &str) -> DecodeError {
        self.reader.data_after(
            format!("missing field `{name}`"),
            usize::from(self.reader.parser.peek() == Some(b'}')),
        )
    }
}

pub struct ArrayReader<'r, 'a, const UTF8: bool> {
    reader: &'r mut Reader<'a, UTF8>,
    first: bool,
}

impl<'a, const UTF8: bool> ArrayReader<'_, 'a, UTF8> {
    #[inline]
    pub fn next_element<T: Decode<'a>>(&mut self) -> DecodeResult<Option<T>> {
        self.next_element_with(T::decode::<UTF8>)
    }

    /// Read an element using a schema-specific decoder.
    #[inline]
    pub fn next_element_with<T>(
        &mut self,
        read: impl FnOnce(&mut Reader<'a, UTF8>) -> DecodeResult<T>,
    ) -> DecodeResult<Option<T>> {
        let p = &mut self.reader.parser;
        p.skip_ws();
        match p.peek() {
            Some(b']') => return Ok(None),
            None => return Err(p.error(Kind::EofArray).into()),
            _ => {}
        }
        if !self.first {
            if p.peek() != Some(b',') {
                return Err(p.unexpected(Kind::ExpectedArrayEnd).into());
            }
            p.advance(1);
            p.skip_ws();
            match p.peek() {
                Some(b']') => return Err(p.unexpected(Kind::TrailingComma).into()),
                None => return Err(p.error(Kind::EofValue).into()),
                _ => {}
            }
        }
        self.first = false;
        read(self.reader).map(Some)
    }

    #[cold]
    pub fn invalid_length(&self, length: usize, expected: impl fmt::Display) -> DecodeError {
        self.reader.data_after(
            format!("invalid length {length}, expected {expected}"),
            usize::from(self.reader.parser.peek() == Some(b']')),
        )
    }
}

impl<'a> Decode<'a> for Value {
    #[inline]
    fn decode<const UTF8: bool>(reader: &mut Reader<'a, UTF8>) -> DecodeResult<Self> {
        Ok(reader.parser.value(reader.depth)?)
    }
}

impl<'a> Decode<'a> for OrderedValue<'a> {
    #[inline]
    fn decode<const UTF8: bool>(reader: &mut Reader<'a, UTF8>) -> DecodeResult<Self> {
        Ok(reader.parser.ordered_value(reader.depth)?)
    }
}

impl<'a> Decode<'a> for Number {
    #[inline]
    fn decode<const UTF8: bool>(reader: &mut Reader<'a, UTF8>) -> DecodeResult<Self> {
        reader.number("a JSON number")
    }
}

impl<'a> Decode<'a> for () {
    #[inline]
    fn decode<const UTF8: bool>(reader: &mut Reader<'a, UTF8>) -> DecodeResult<Self> {
        reader.parser.skip_ws();
        if reader.parser.peek() == Some(b'n') {
            Ok(reader.parser.literal(b"null")?)
        } else {
            Err(reader.invalid_type("unit"))
        }
    }
}

impl<'a> Decode<'a> for bool {
    #[inline]
    fn decode<const UTF8: bool>(reader: &mut Reader<'a, UTF8>) -> DecodeResult<Self> {
        reader.parser.skip_ws();
        match reader.parser.peek() {
            Some(b't') => {
                reader.parser.literal(b"true")?;
                Ok(true)
            }
            Some(b'f') => {
                reader.parser.literal(b"false")?;
                Ok(false)
            }
            _ => Err(reader.invalid_type("a boolean")),
        }
    }
}

impl<'a> Decode<'a> for String {
    #[inline]
    fn decode<const UTF8: bool>(reader: &mut Reader<'a, UTF8>) -> DecodeResult<Self> {
        reader.parser.skip_ws();
        if reader.parser.peek() == Some(b'"') {
            Ok(reader.parser.string()?)
        } else {
            Err(reader.invalid_type("a string"))
        }
    }
}

impl<'a> Decode<'a> for std::path::PathBuf {
    #[inline]
    fn decode<const UTF8: bool>(reader: &mut Reader<'a, UTF8>) -> DecodeResult<Self> {
        reader.parser.skip_ws();
        if reader.parser.peek() == Some(b'"') {
            Ok(reader.parser.path_string()?.into())
        } else {
            Err(reader.invalid_type("path string"))
        }
    }
}

// Borrow ordinary strings and own only those that require unescaping.
impl<'a> Decode<'a> for Cow<'a, str> {
    #[inline]
    fn decode<const UTF8: bool>(reader: &mut Reader<'a, UTF8>) -> DecodeResult<Self> {
        reader.string()
    }
}

impl<'a> Decode<'a> for &'a str {
    #[inline]
    fn decode<const UTF8: bool>(reader: &mut Reader<'a, UTF8>) -> DecodeResult<Self> {
        reader.parser.skip_ws();
        if reader.parser.peek() != Some(b'"') {
            return Err(reader.invalid_type("a borrowed string"));
        }
        match reader.parser.borrowed_string()? {
            Cow::Borrowed(value) => Ok(value),
            Cow::Owned(value) => Err(reader.data_error(format!(
                "invalid type: string {value:?}, expected a borrowed string"
            ))),
        }
    }
}

macro_rules! integer_decode {
    ($access:ident; $($t:ty),+) => {$(
        impl<'a> Decode<'a> for $t {
            #[inline]
            fn decode<const UTF8: bool>(reader: &mut Reader<'a,UTF8>) -> DecodeResult<Self> {
                let number = reader.number(stringify!($t))?;
                number.$access().and_then(|n| Self::try_from(n).ok())
                    .ok_or_else(|| reader.invalid_integer(number, stringify!($t)))
            }
        }
    )+};
}
integer_decode!(as_u64; u8,u16,u32,u64,usize);
integer_decode!(as_i64; i8,i16,i32,i64,isize);

impl<'a> Decode<'a> for f64 {
    #[inline]
    fn decode<const UTF8: bool>(reader: &mut Reader<'a, UTF8>) -> DecodeResult<Self> {
        reader.parser.skip_ws();
        if matches!(reader.parser.peek(), Some(b'0'..=b'9' | b'-')) {
            Ok(reader.parser.float_number()?.as_f64().unwrap())
        } else {
            Err(reader.invalid_type("f64"))
        }
    }
}

impl<'a> Decode<'a> for f32 {
    #[inline]
    fn decode<const UTF8: bool>(reader: &mut Reader<'a, UTF8>) -> DecodeResult<Self> {
        reader.parser.skip_ws();
        let start = reader.parser.rest;
        let number = reader.number("f32")?;
        match number.0 {
            Representation::Unsigned(n) => Ok(n as f32),
            Representation::Signed(n) => Ok(n as f32),
            Representation::Float(_) => {
                // Parse the original decimal directly at f32 precision rather
                // than round a previously rounded f64 a second time.
                let len = start.len() - reader.parser.rest.len();
                // SAFETY: successful numeric scanning accepts ASCII only.
                let token = unsafe { std::str::from_utf8_unchecked(&start[..len]) };
                let value = token
                    .parse::<f32>()
                    .map_err(|_| reader.parser.error(Kind::InvalidNumber))?;
                if value.is_finite() {
                    Ok(value)
                } else {
                    Err(reader.parser.error(Kind::NumberOutOfRange).into())
                }
            }
        }
    }
}

impl<'a, T: Decode<'a>> Decode<'a> for Option<T> {
    #[inline]
    fn decode<const UTF8: bool>(reader: &mut Reader<'a, UTF8>) -> DecodeResult<Self> {
        reader.parser.skip_ws();
        if reader.parser.peek() == Some(b'n') {
            reader.parser.literal(b"null")?;
            Ok(None)
        } else {
            reader.read().map(Some)
        }
    }
    #[inline]
    fn decode_into<const UTF8: bool>(
        reader: &mut Reader<'a, UTF8>,
        slot: &mut Self,
    ) -> DecodeResult<()> {
        reader.parser.skip_ws();
        if reader.parser.peek() == Some(b'n') {
            reader.parser.literal(b"null")?;
            *slot = None;
            Ok(())
        } else {
            T::decode_some_into(reader, slot)
        }
    }
}

impl<'a, T: Decode<'a>> Decode<'a> for Vec<T> {
    #[inline]
    fn decode<const UTF8: bool>(reader: &mut Reader<'a, UTF8>) -> DecodeResult<Self> {
        reader.sequence("a sequence", |array| {
            let mut values = Vec::new();
            while let Some(value) = array.next_element()? {
                values.push(value);
            }
            Ok(values)
        })
    }
}

struct ExpectedArray<const N: usize>;
impl<const N: usize> fmt::Display for ExpectedArray<N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if N == 0 {
            f.write_str("an empty array")
        } else {
            write!(f, "an array of length {N}")
        }
    }
}

// Fixed arrays are initialized in their final stack storage. The guard drops
// exactly the initialized prefix on both malformed-input errors and unwind.
struct ArrayInit<T, const N: usize> {
    values: [MaybeUninit<T>; N],
    initialized: usize,
}
impl<T, const N: usize> Drop for ArrayInit<T, N> {
    fn drop(&mut self) {
        for value in &mut self.values[..self.initialized] {
            // SAFETY: the prefix is initialized, the suffix is untouched.
            unsafe {
                value.assume_init_drop();
            }
        }
    }
}

impl<'a, T: Decode<'a>, const N: usize> Decode<'a> for [T; N] {
    #[inline]
    fn decode<const UTF8: bool>(reader: &mut Reader<'a, UTF8>) -> DecodeResult<Self> {
        reader.sequence(ExpectedArray::<N>, |array| {
            let mut guard = ArrayInit {
                values: [const { MaybeUninit::uninit() }; N],
                initialized: 0,
            };
            while guard.initialized < N {
                let Some(value) = array.next_element::<T>()? else {
                    return Err(array.invalid_length(guard.initialized, ExpectedArray::<N>));
                };
                guard.values[guard.initialized].write(value);
                guard.initialized += 1;
            }
            // SAFETY: every element is initialized, MaybeUninit has the same
            // layout as T, and disarming the guard transfers ownership.
            let values = unsafe {
                (&guard.values as *const [MaybeUninit<T>; N])
                    .cast::<[T; N]>()
                    .read()
            };
            guard.initialized = 0;
            Ok(values)
        })
    }
}

impl<'a, V: Decode<'a>> Decode<'a> for BTreeMap<String, V> {
    #[inline]
    fn decode<const UTF8: bool>(reader: &mut Reader<'a, UTF8>) -> DecodeResult<Self> {
        reader.object("a map", |object| {
            let mut map = BTreeMap::new();
            while let Some(key) = object.next_owned_key()? {
                map.insert(key, object.value()?);
            }
            Ok(map)
        })
    }
}

impl<'a, V: Decode<'a>, S: BuildHasher + Default> Decode<'a> for HashMap<String, V, S> {
    #[inline]
    fn decode<const UTF8: bool>(reader: &mut Reader<'a, UTF8>) -> DecodeResult<Self> {
        reader.object("a map", |object| {
            let mut map = HashMap::with_hasher(S::default());
            while let Some(key) = object.next_owned_key()? {
                map.insert(key, object.value()?);
            }
            Ok(map)
        })
    }
}

/// Implement direct decoding for a defaulted struct with a fixed schema and
/// unknown-field rejection. The field order also defines the legacy sequence
/// form; missing trailing sequence elements and absent object fields use Default.
#[macro_export]
macro_rules! json_decode_default {
    ($ty:ty, $name:literal, { $($field:ident => $wire:literal),+ $(,)? }) => {
        impl<'a> $crate::json::Decode<'a> for $ty {
            fn decode<const UTF8: bool>(reader: &mut $crate::json::Reader<'a,UTF8>) -> $crate::json::DecodeResult<Self> {
                if reader.is_sequence() {
                    reader.sequence(concat!("struct ", $name), |sequence| {
                        let mut result = Self::default();
                        $(if let Some(value) = sequence.next_element()? { result.$field = value; } else { return Ok(result); })+
                        Ok(result)
                    })
                } else {
                    reader.object(concat!("struct ", $name), |object| {
                        let mut result = Self::default();
                        $(let mut $field = false;)+
                        while let Some(key) = object.next_key()? {
                            match key.as_ref() {
                                $($wire => {
                                    if $field { return Err(object.duplicate_field($wire)); }
                                    $field = true;
                                    result.$field = object.value()?;
                                })+
                                _ => return Err(object.unknown_field(&key, &[$($wire),+])),
                            }
                        }
                        Ok(result)
                    })
                }
            }
        }
    };
}

/// Decode a struct with a mixed required/optional/defaulted schema. Unknown
/// object fields are skipped and duplicate known fields remain errors.
/// Prefix the implementation with `deny_unknown` for a strict schema.
///
/// - `required`: missing object fields and positional elements are errors.
/// - `optional`: an omitted object field uses `Default` (typically `None`),
///   but a positional element must be present.
/// - `default`: omitted object fields and positional elements use `Default`.
///
/// The explicit lifetime allows the resulting type to borrow input strings.
/// Append `with decoder_function` to a field to use a custom decoder instead
/// of its type's `Decode` implementation; missing-field defaults still apply.
/// Additional spellings separated by `|` are aliases of the same field.
/// Prefix with `empty_object` to return `Self::default()` for a compact
/// empty object when every object field is optional or defaulted. The
/// struct's `Default` must produce the same values as its field defaults.
/// `in_place` has the same empty-object shortcut and uses one initialized
/// result and a bitset (up to 64 fields) rather than staging each object
/// field in an additional `Option`. Useful for large, defaultable structs.
#[macro_export]
macro_rules! json_decode_struct {
    (impl<$input:lifetime> $ty:ty, $name:literal, {
        $($field:ident : $mode:ident => $wire:literal $(| $alias:literal)* $(with $decoder:path)?),+ $(,)?
    }) => {
        $crate::json_decode_struct!(@schema ignore normal, impl<$input> $ty, $name, {
            $($field : $mode => $wire $(| $alias)* $(with $decoder)?),+
        });
    };
    (deny_unknown impl<$input:lifetime> $ty:ty, $name:literal, {
        $($field:ident : $mode:ident => $wire:literal $(| $alias:literal)* $(with $decoder:path)?),+ $(,)?
    }) => {
        $crate::json_decode_struct!(@schema reject normal, impl<$input> $ty, $name, {
            $($field : $mode => $wire $(| $alias)* $(with $decoder)?),+
        });
    };
    (empty_object impl<$input:lifetime> $ty:ty, $name:literal, {
        $($field:ident : $mode:ident => $wire:literal $(| $alias:literal)* $(with $decoder:path)?),+ $(,)?
    }) => {
        $($crate::json_decode_struct!(@empty_field $mode);)+
        $crate::json_decode_struct!(@schema ignore empty, impl<$input> $ty, $name, {
            $($field : $mode => $wire $(| $alias)* $(with $decoder)?),+
        });
    };
    (in_place impl<$input:lifetime> $ty:ty, $name:literal, {
        $($field:ident : $mode:ident => $wire:literal $(| $alias:literal)* $(with $decoder:path)?),+ $(,)?
    }) => {
        $($crate::json_decode_struct!(@empty_field $mode);)+
        $crate::json_decode_struct!(@schema ignore inplace, impl<$input> $ty, $name, {
            $($field : $mode => $wire $(| $alias)* $(with $decoder)?),+
        });
    };
    (@schema $policy:ident $empty:ident, impl<$input:lifetime> $ty:ty, $name:literal, {
        $($field:ident : $mode:ident => $wire:literal $(| $alias:literal)* $(with $decoder:path)?),+
    }) => {
        impl<$input> $crate::json::Decode<$input> for $ty {
            fn decode<const UTF8: bool>(reader: &mut $crate::json::Reader<$input, UTF8>) -> $crate::json::DecodeResult<Self> {
                $crate::json_decode_struct!(@empty $empty, reader);
                if reader.is_sequence() {
                    reader.sequence(concat!("struct ", $name), |sequence| {
                        const COUNT: usize = [$($wire),+].len();
                        let mut index = 0;
                        let result = Self {
                            $($field: {
                                let value = $crate::json_decode_struct!(@read_element sequence $(, $decoder)?)?;
                                let field = $crate::json_decode_struct!(@element $mode, value, sequence, index, $name, COUNT);
                                index += 1;
                                field
                            }),+
                        };
                        let _ = index;
                        Ok(result)
                    })
                } else {
                    $crate::json_decode_struct!(@object $empty, $policy, reader, $name, {
                        $($field : $mode => $wire $(| $alias)* $(with $decoder)?),+
                    })
                }
            }
            $crate::json_decode_struct!(@extra $empty, $policy, $input, $name, {
                $($field : $mode => $wire $(| $alias)* $(with $decoder)?),+
            });
        }
    };
    (@extra inplace, $policy:ident, $input:lifetime, $name:literal, {
        $($field:ident : $mode:ident => $wire:literal $(| $alias:literal)* $(with $decoder:path)?),+
    }) => {
        #[inline]
        fn decode_some_into<const UTF8: bool>(reader: &mut $crate::json::Reader<$input, UTF8>, slot: &mut Option<Self>) -> $crate::json::DecodeResult<()> {
            if reader.is_sequence() {
                *slot = Some(Self::decode(reader)?);
                return Ok(());
            }
            let result = slot.insert(Self::default());
            if reader.try_empty_object()? {
                return Ok(());
            }
            $crate::json_decode_struct!(@fields_into $policy, reader, result, $name, {
                $($field : $mode => $wire $(| $alias)* $(with $decoder)?),+
            })
        }
    };
    (@extra $empty:ident, $policy:ident, $input:lifetime, $name:literal, {$($fields:tt)*}) => {};
    (@object inplace, $policy:ident, $reader:ident, $name:literal, {
        $($field:ident : $mode:ident => $wire:literal $(| $alias:literal)* $(with $decoder:path)?),+
    }) => {{
        let mut result = Self::default();
        $crate::json_decode_struct!(@fields_into $policy, $reader, result, $name, {
            $($field : $mode => $wire $(| $alias)* $(with $decoder)?),+
        })?;
        Ok(result)
    }};
    (@fields_into $policy:ident, $reader:ident, $result:ident, $name:literal, {
        $($field:ident : $mode:ident => $wire:literal $(| $alias:literal)* $(with $decoder:path)?),+
    }) => {
        $reader.object(concat!("struct ", $name), |object| {
            #[allow(non_camel_case_types)]
            enum Field { $($field),+ }
            const _: () = assert!([$($wire),+].len() <= 64);
            let mut seen = 0u64;
            while let Some(key) = object.next_key()? {
                match key.as_ref() {
                    $($wire $(| $alias)* => {
                        let bit = 1u64 << (Field::$field as u32);
                        if seen & bit != 0 {
                            return Err(object.duplicate_field($wire));
                        }
                        seen |= bit;
                        $crate::json_decode_struct!(@read_into object, $result, $field $(, $decoder)?);
                    })+
                    _ => $crate::json_decode_struct!(@unknown $policy, object, key, [$($wire $(, $alias)*),+]),
                }
            }
            Ok(())
        })
    };
    (@read_into $object:ident, $result:ident, $field:ident) => {
        $object.value_with(|reader| $crate::json::Decode::decode_into(reader, &mut $result.$field))?
    };
    (@read_into $object:ident, $result:ident, $field:ident, $decoder:path) => {
        $result.$field = $object.value_with(|reader| $decoder(reader))?
    };
    (@object $empty:ident, $policy:ident, $reader:ident, $name:literal, {
        $($field:ident : $mode:ident => $wire:literal $(| $alias:literal)* $(with $decoder:path)?),+
    }) => {
        $reader.object(concat!("struct ", $name), |object| {
            $(let mut $field = None;)+
            while let Some(key) = object.next_key()? {
                match key.as_ref() {
                    $($wire $(| $alias)* => {
                        if $field.is_some() {
                            return Err(object.duplicate_field($wire));
                        }
                        $field = Some($crate::json_decode_struct!(@read_field object $(, $decoder)?)?);
                    })+
                    _ => $crate::json_decode_struct!(@unknown $policy, object, key, [$($wire $(, $alias)*),+]),
                }
            }
            Ok(Self {
                $($field: $crate::json_decode_struct!(@field $mode, $field, object, $wire)),+
            })
        })
    };
    (@empty inplace, $reader:ident) => { $crate::json_decode_struct!(@empty empty, $reader); };
    (@empty normal, $reader:ident) => {};
    (@empty empty, $reader:ident) => {
        if $reader.try_empty_object()? {
            return Ok(Self::default());
        }
    };
    (@empty_field optional) => {};
    (@empty_field default) => {};
    (@empty_field required) => { compile_error!("empty_object cannot be used with required fields"); };
    (@read_element $array:ident) => { $array.next_element() };
    (@read_element $array:ident, $decoder:path) => { $array.next_element_with(|reader| $decoder(reader)) };
    (@read_field $object:ident) => { $object.value() };
    (@read_field $object:ident, $decoder:path) => { $object.value_with(|reader| $decoder(reader)) };
    (@unknown ignore, $object:ident, $key:ident, [$($wire:literal),+]) => {
        $object.skip_value()?
    };
    (@unknown reject, $object:ident, $key:ident, [$($wire:literal),+]) => {
        return Err($object.unknown_field(&$key, &[$($wire),+]))
    };
    (@field required, $value:ident, $object:ident, $wire:literal) => {
        $value.ok_or_else(|| $object.missing_field($wire))?
    };
    (@field optional, $value:ident, $object:ident, $wire:literal) => {
        $value.unwrap_or_default()
    };
    (@field default, $value:ident, $object:ident, $wire:literal) => {
        $value.unwrap_or_default()
    };
    (@element required, $value:ident, $array:ident, $index:ident, $name:literal, $count:ident) => {
        $value.ok_or_else(|| $array.invalid_length(
            $index, format_args!("struct {} with {} element{}", $name, $count, if $count == 1 { "" } else { "s" })
        ))?
    };
    (@element optional, $value:ident, $array:ident, $index:ident, $name:literal, $count:ident) => {
        $crate::json_decode_struct!(@element required, $value, $array, $index, $name, $count)
    };
    (@element default, $value:ident, $array:ident, $index:ident, $name:literal, $count:ident) => {
        $value.unwrap_or_default()
    };
}
