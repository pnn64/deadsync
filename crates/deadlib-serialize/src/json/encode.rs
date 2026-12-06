//! Statically dispatched typed JSON writing without intermediate Value trees.
use super::{Number, OrderedValue, Value, float, ser};
use std::collections::{BTreeMap, HashMap};

/// A type that can write its own JSON representation directly.
///
/// Struct implementations can use `writer.object(|object| ...)` to emit
/// fields in their existing wire order, including conditional fields, without
/// allocating a temporary map. The format is selected at compile time.
/// Each call to `encode` must emit exactly one complete JSON value.
pub trait Encode {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>);

    #[doc(hidden)]
    fn encode_slice<const PRETTY: bool>(values: &[Self], writer: &mut Writer<'_, PRETTY>)
    where
        Self: Sized,
    {
        encode_slice_default(values, writer);
    }
}

pub struct Writer<'a, const PRETTY: bool> {
    pub(super) output: &'a mut String,
    pub(super) depth: usize,
}

impl<'a, const PRETTY: bool> Writer<'a, PRETTY> {
    pub(super) fn new(output: &'a mut String) -> Self {
        Self { output, depth: 0 }
    }

    #[inline]
    pub fn null(&mut self) {
        self.output.push_str("null");
    }

    #[inline]
    pub fn boolean(&mut self, value: bool) {
        self.output.push_str(if value { "true" } else { "false" });
    }

    #[inline]
    pub fn string(&mut self, value: &str) {
        ser::append_string(self.output, value);
    }

    #[inline]
    pub fn number(&mut self, value: Number) {
        ser::write_number(self.output, value);
    }

    #[inline]
    pub fn float64(&mut self, value: f64) {
        if value.is_finite() {
            self.output.reserve(float::BUFFER_SIZE);
            // SAFETY: the reservation guarantees writable storage for the
            // formatter, which initializes only ASCII bytes. Publish the
            // new length once formatting has completed.
            unsafe {
                let bytes = self.output.as_mut_vec();
                let start = bytes.len();
                let written = float::write_f64(value, bytes.as_mut_ptr().add(start));
                bytes.set_len(start + written);
            }
        } else {
            self.null();
        }
    }

    #[inline]
    pub fn float32(&mut self, value: f32) {
        if value.is_finite() {
            self.output
                .push_str(float::Buffer::new().format_finite(value));
        } else {
            self.null();
        }
    }

    /// Write a map of unsigned decimal ID keys and boolean values in its
    /// existing iteration order. Compact output batches the entries.
    #[inline]
    pub fn u64_bool_map<S>(&mut self, values: &HashMap<u64, bool, S>) {
        if PRETTY {
            self.object(|object| {
                for (&key, value) in values {
                    object.field_u64(key, value);
                }
            });
        } else {
            ser::compact_u64_bool_map(self.output, values);
        }
    }

    #[inline]
    pub fn object(&mut self, fields: impl FnOnce(&mut ObjectWriter<'_, 'a, PRETTY>)) {
        self.output.push('{');
        self.depth += 1;
        let mut object = ObjectWriter {
            writer: self,
            first: true,
        };
        fields(&mut object);
        let empty = object.first;
        self.depth -= 1;
        if PRETTY && !empty {
            ser::indent(self.output, self.depth);
        }
        self.output.push('}');
    }

    #[inline]
    pub fn array(&mut self, elements: impl FnOnce(&mut ArrayWriter<'_, 'a, PRETTY>)) {
        self.output.push('[');
        self.depth += 1;
        let mut array = ArrayWriter {
            writer: self,
            first: true,
        };
        elements(&mut array);
        let empty = array.first;
        self.depth -= 1;
        if PRETTY && !empty {
            ser::indent(self.output, self.depth);
        }
        self.output.push(']');
    }

    /// Write an object whose fields can fail to encode. An error rolls back
    /// this entire container, leaving the enclosing writer at its old depth.
    #[inline]
    pub fn try_object<E>(
        &mut self,
        fields: impl FnOnce(&mut ObjectWriter<'_, 'a, PRETTY>) -> Result<(), E>,
    ) -> Result<(), E> {
        let start = self.output.len();
        self.output.push('{');
        self.depth += 1;
        let mut object = ObjectWriter {
            writer: self,
            first: true,
        };
        let result = fields(&mut object);
        let empty = object.first;
        self.depth -= 1;
        if let Err(error) = result {
            self.output.truncate(start);
            return Err(error);
        }
        if PRETTY && !empty {
            ser::indent(self.output, self.depth);
        }
        self.output.push('}');
        Ok(())
    }

    /// Write an array with fallible elements, rolling back on error.
    #[inline]
    pub fn try_array<E>(
        &mut self,
        elements: impl FnOnce(&mut ArrayWriter<'_, 'a, PRETTY>) -> Result<(), E>,
    ) -> Result<(), E> {
        let start = self.output.len();
        self.output.push('[');
        self.depth += 1;
        let mut array = ArrayWriter {
            writer: self,
            first: true,
        };
        let result = elements(&mut array);
        let empty = array.first;
        self.depth -= 1;
        if let Err(error) = result {
            self.output.truncate(start);
            return Err(error);
        }
        if PRETTY && !empty {
            ser::indent(self.output, self.depth);
        }
        self.output.push(']');
        Ok(())
    }
}

pub struct ObjectWriter<'w, 'a, const PRETTY: bool> {
    writer: &'w mut Writer<'a, PRETTY>,
    first: bool,
}

/// A prevalidated, prequoted static schema field. Use [`crate::json_field!`]
/// for unescaped names or `ObjectWriter::field` for arbitrary names.
#[derive(Clone, Copy)]
pub struct FieldName(&'static str);

impl FieldName {
    #[doc(hidden)]
    pub const fn new(prefix: &'static str) -> Self {
        let bytes = prefix.as_bytes();
        assert!(
            bytes.len() >= 3
                && bytes[0] == b'"'
                && bytes[bytes.len() - 2] == b'"'
                && bytes[bytes.len() - 1] == b':'
        );
        let mut i = 1;
        while i < bytes.len() - 2 {
            assert!(bytes[i] >= 32 && bytes[i] != b'"' && bytes[i] != b'\\');
            i += 1;
        }
        Self(prefix)
    }
}

/// Encode a small pretty object containing only static named string fields
/// into caller-owned storage. Omitted strings do not emit a field.
///
/// Returns `None` if any string requires JSON escaping or the storage is too
/// small. On failure the caller must disregard the partially written bytes
/// and use the general writer. The successful fast path is allocation-free.
#[inline]
pub fn encode_pretty_string_object_into<'a>(
    storage: &'a mut [u8],
    fields: &[(FieldName, Option<&str>)],
) -> Option<&'a [u8]> {
    #[inline]
    fn append(storage: &mut [u8], used: &mut usize, bytes: &[u8]) -> Option<()> {
        let end = used.checked_add(bytes.len())?;
        storage.get_mut(*used..end)?.copy_from_slice(bytes);
        *used = end;
        Some(())
    }

    let mut used = 0;
    append(storage, &mut used, b"{")?;
    let mut first = true;
    for &(key, value) in fields {
        let Some(value) = value else { continue };
        if super::scan::first_special(value.as_bytes()) != value.len() {
            return None;
        }
        append(storage, &mut used, if first { b"\n  " } else { b",\n  " })?;
        append(storage, &mut used, key.0.as_bytes())?;
        append(storage, &mut used, b" \"")?;
        append(storage, &mut used, value.as_bytes())?;
        append(storage, &mut used, b"\"")?;
        first = false;
    }
    append(storage, &mut used, if first { b"}" } else { b"\n}" })?;
    Some(&storage[..used])
}

/// Precompute the unescaped JSON spelling of a static schema field at compile time.
#[macro_export]
macro_rules! json_field {
    ($name:literal) => {
        const { $crate::json::FieldName::new(concat!("\"", $name, "\":")) }
    };
}

impl<const PRETTY: bool> ObjectWriter<'_, '_, PRETTY> {
    #[inline]
    pub fn field<T: Encode + ?Sized>(&mut self, key: &str, value: &T) {
        let writer = &mut self.writer;
        if !self.first {
            writer.output.push(',');
        }
        self.first = false;
        if PRETTY {
            ser::indent(writer.output, writer.depth);
        }
        ser::append_string(writer.output, key);
        writer.output.push_str(if PRETTY { ": " } else { ":" });
        value.encode(writer);
    }

    #[inline]
    pub fn field_name<T: Encode + ?Sized>(&mut self, key: FieldName, value: &T) {
        let writer = &mut self.writer;
        if !self.first {
            writer.output.push(',');
        }
        self.first = false;
        if PRETTY {
            ser::indent(writer.output, writer.depth);
        }
        writer.output.push_str(key.0);
        if PRETTY {
            writer.output.push(' ');
        }
        value.encode(writer);
    }

    /// Encode an unsigned integer map key as its quoted decimal spelling.
    /// This avoids allocating or scanning a temporary string for digits.
    #[inline]
    pub fn field_u64<T: Encode + ?Sized>(&mut self, key: u64, value: &T) {
        let writer = &mut self.writer;
        if !self.first {
            writer.output.push(',');
        }
        self.first = false;
        if PRETTY {
            ser::indent(writer.output, writer.depth);
        }
        writer.output.push('"');
        writer.number(Number::from(key));
        writer.output.push_str(if PRETTY { "\": " } else { "\":" });
        value.encode(writer);
    }

    /// Encode a static named field with a fallible value. An error leaves
    /// the field unwritten; the enclosing object may propagate it.
    #[inline]
    pub fn try_field_name<E>(
        &mut self,
        key: FieldName,
        value: impl FnOnce(&mut Writer<'_, PRETTY>) -> Result<(), E>,
    ) -> Result<(), E> {
        let writer = &mut self.writer;
        let start = writer.output.len();
        if !self.first {
            writer.output.push(',');
        }
        if PRETTY {
            ser::indent(writer.output, writer.depth);
        }
        writer.output.push_str(key.0);
        if PRETTY {
            writer.output.push(' ');
        }
        if let Err(error) = value(writer) {
            writer.output.truncate(start);
            return Err(error);
        }
        self.first = false;
        Ok(())
    }
}

pub struct ArrayWriter<'w, 'a, const PRETTY: bool> {
    writer: &'w mut Writer<'a, PRETTY>,
    first: bool,
}

impl<const PRETTY: bool> ArrayWriter<'_, '_, PRETTY> {
    #[inline]
    pub fn element<T: Encode + ?Sized>(&mut self, value: &T) {
        let writer = &mut self.writer;
        if !self.first {
            writer.output.push(',');
        }
        self.first = false;
        if PRETTY {
            ser::indent(writer.output, writer.depth);
        }
        value.encode(writer);
    }

    /// Encode a fallible array element, rolling back that element on error.
    #[inline]
    pub fn try_element<E>(
        &mut self,
        value: impl FnOnce(&mut Writer<'_, PRETTY>) -> Result<(), E>,
    ) -> Result<(), E> {
        let writer = &mut self.writer;
        let start = writer.output.len();
        if !self.first {
            writer.output.push(',');
        }
        if PRETTY {
            ser::indent(writer.output, writer.depth);
        }
        if let Err(error) = value(writer) {
            writer.output.truncate(start);
            return Err(error);
        }
        self.first = false;
        Ok(())
    }
}

impl Encode for Value {
    #[inline]
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        ser::write_value::<PRETTY>(writer.output, self, writer.depth);
    }
}

impl Encode for OrderedValue<'_> {
    #[inline]
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        ser::write_ordered_value::<PRETTY>(writer.output, self, writer.depth);
    }
}

impl Encode for Number {
    #[inline]
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.number(*self);
    }
}

impl<T: Encode + ?Sized> Encode for &T {
    #[inline]
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        (*self).encode(writer);
    }
}

impl Encode for () {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.null();
    }
}

impl Encode for bool {
    #[inline]
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.boolean(*self);
    }

    #[inline]
    fn encode_slice<const PRETTY: bool>(values: &[Self], writer: &mut Writer<'_, PRETTY>) {
        if PRETTY {
            encode_slice_default(values, writer);
        } else {
            ser::compact_bool_array(writer.output, values);
        }
    }
}

impl Encode for str {
    #[inline]
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.string(self);
    }
}

impl Encode for String {
    #[inline]
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.string(self);
    }
}

impl Encode for char {
    #[inline]
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.string(self.encode_utf8(&mut [0; 4]));
    }
}

macro_rules! integer_encode {
    ($($t:ty),+) => {$ (
        impl Encode for $t {
            #[inline]
            fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) { writer.number((*self).into()); }
        }
    )+};
}
integer_encode!(u8, u32, u64, usize, i8, i16, i32, i64, isize);

impl Encode for u16 {
    #[inline]
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.number((*self).into());
    }
    #[inline]
    fn encode_slice<const PRETTY: bool>(values: &[Self], writer: &mut Writer<'_, PRETTY>) {
        if PRETTY {
            encode_slice_default(values, writer);
        } else {
            ser::compact_u16_array(writer.output, values);
        }
    }
}

impl Encode for f64 {
    #[inline]
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.float64(*self);
    }

    #[inline]
    fn encode_slice<const PRETTY: bool>(values: &[Self], writer: &mut Writer<'_, PRETTY>) {
        if PRETTY {
            encode_slice_default(values, writer);
        } else {
            ser::compact_f64_array(writer.output, values);
        }
    }
}
impl Encode for f32 {
    #[inline]
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.float32(*self);
    }
}

impl<T: Encode> Encode for Option<T> {
    #[inline]
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        if let Some(value) = self {
            value.encode(writer);
        } else {
            writer.null();
        }
    }
}

impl<A: Encode, B: Encode> Encode for (A, B) {
    #[inline]
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.array(|array| {
            array.element(&self.0);
            array.element(&self.1);
        });
    }
}

impl<T: Encode> Encode for [T] {
    #[inline]
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        T::encode_slice(self, writer);
    }
}

#[inline]
fn encode_slice_default<T: Encode, const PRETTY: bool>(
    values: &[T],
    writer: &mut Writer<'_, PRETTY>,
) {
    if values.is_empty() {
        writer.output.push_str("[]");
        return;
    }
    writer.output.push('[');
    if let Some((first, rest)) = values.split_first() {
        writer.depth += 1;
        if PRETTY {
            ser::indent(writer.output, writer.depth);
        }
        first.encode(writer);
        for value in rest {
            writer.output.push(',');
            if PRETTY {
                ser::indent(writer.output, writer.depth);
            }
            value.encode(writer);
        }
        writer.depth -= 1;
        if PRETTY {
            ser::indent(writer.output, writer.depth);
        }
    }
    writer.output.push(']');
}
impl<T: Encode, const N: usize> Encode for [T; N] {
    #[inline]
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        self.as_slice().encode(writer);
    }
}
impl<T: Encode> Encode for Vec<T> {
    #[inline]
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        self.as_slice().encode(writer);
    }
}

impl<K: AsRef<str> + Ord, V: Encode> Encode for BTreeMap<K, V> {
    #[inline]
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        if self.is_empty() {
            writer.output.push_str("{}");
            return;
        }
        writer.object(|object| {
            for (key, value) in self {
                object.field(key.as_ref(), value);
            }
        });
    }
}

impl<K: AsRef<str>, V: Encode, S> Encode for HashMap<K, V, S> {
    #[inline]
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        if self.is_empty() {
            writer.output.push_str("{}");
            return;
        }
        writer.object(|object| {
            for (key, value) in self {
                object.field(key.as_ref(), value);
            }
        });
    }
}
