//! Borrowed or owned insertion-ordered JSON values and typed conversion.
//!
//! Use this representation when the wire contract requires materializing a
//! value before interpreting its schema (notably last-wins duplicate fields
//! and errors in original object order). Ordinary typed input should prefer
//! the direct Decode reader. Construct or own a tree when an arbitrary
//! ordered payload must survive beyond the input document.
use super::{Number, decode::number_description, value::Representation};
use std::{borrow::Cow, collections::HashMap, fmt};

/// Unescaped strings borrow the document; escaped strings own their decoded
/// text. Parsed objects preserve first insertion order and replace repeated
/// keys with their last value.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum OrderedValue<'a> {
    #[default]
    Null,
    Bool(bool),
    Number(Number),
    String(Cow<'a, str>),
    Array(Vec<Self>),
    /// Entries in first-insertion order. Use `Self::object` to construct a
    /// tree from entries that may repeat keys; this raw variant expects
    /// unique keys.
    Object(Vec<(Cow<'a, str>, Self)>),
}

type Entry<'a> = (Cow<'a, str>, OrderedValue<'a>);

impl<'a> OrderedValue<'a> {
    #[inline]
    pub const fn empty_object() -> Self {
        Self::Object(Vec::new())
    }

    /// Construct an ordered object, keeping the last value for each key.
    #[inline]
    pub fn object<K: Into<Cow<'a, str>>>(entries: impl IntoIterator<Item = (K, Self)>) -> Self {
        let entries = entries.into_iter();
        let capacity = entries.size_hint().0;
        let mut object = ObjectBuilder {
            entries: Vec::with_capacity(capacity),
            index: (capacity > 16).then(|| HashMap::with_capacity(capacity)),
        };
        for (key, value) in entries {
            object.insert(key.into(), value);
        }
        Self::Object(object.finish())
    }

    /// Detach strings and keys from a borrowed input document. Already-owned
    /// strings are moved, and the established object order is preserved.
    pub fn into_owned(self) -> OrderedValue<'static> {
        match self {
            Self::Null => OrderedValue::Null,
            Self::Bool(value) => OrderedValue::Bool(value),
            Self::Number(value) => OrderedValue::Number(value),
            Self::String(value) => OrderedValue::String(Cow::Owned(value.into_owned())),
            Self::Array(values) => {
                OrderedValue::Array(values.into_iter().map(Self::into_owned).collect())
            }
            Self::Object(fields) => OrderedValue::Object(
                fields
                    .into_iter()
                    .map(|(key, value)| (Cow::Owned(key.into_owned()), value.into_owned()))
                    .collect(),
            ),
        }
    }
}

impl From<bool> for OrderedValue<'_> {
    #[inline]
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}
impl From<String> for OrderedValue<'_> {
    #[inline]
    fn from(value: String) -> Self {
        Self::String(Cow::Owned(value))
    }
}
impl<'a> From<&'a str> for OrderedValue<'a> {
    #[inline]
    fn from(value: &'a str) -> Self {
        Self::String(Cow::Borrowed(value))
    }
}
impl<'a> From<Cow<'a, str>> for OrderedValue<'a> {
    #[inline]
    fn from(value: Cow<'a, str>) -> Self {
        Self::String(value)
    }
}
impl From<Number> for OrderedValue<'_> {
    #[inline]
    fn from(value: Number) -> Self {
        Self::Number(value)
    }
}
impl From<f64> for OrderedValue<'_> {
    #[inline]
    fn from(value: f64) -> Self {
        Number::from_f64(value).map_or(Self::Null, Self::Number)
    }
}
impl From<f32> for OrderedValue<'_> {
    #[inline]
    fn from(value: f32) -> Self {
        Self::from(f64::from(value))
    }
}
impl<'a> From<Vec<OrderedValue<'a>>> for OrderedValue<'a> {
    #[inline]
    fn from(values: Vec<OrderedValue<'a>>) -> Self {
        Self::Array(values)
    }
}
macro_rules! integer_from {
    ($($ty:ty),+ $(,)?) => {$(
        impl From<$ty> for OrderedValue<'_> {
            #[inline]
            fn from(value: $ty) -> Self { Self::Number(Number::from(value)) }
        }
    )+};
}
integer_from!(u8, u16, u32, u64, usize, i8, i16, i32, i64, isize);

// Small schema objects do not need a hash table; wider arbitrary objects
// switch to an index to bound repeated lookup work.
#[derive(Default)]
pub(super) struct ObjectBuilder<'a> {
    entries: Vec<Entry<'a>>,
    index: Option<HashMap<Cow<'a, str>, usize>>,
}

impl<'a> ObjectBuilder<'a> {
    #[inline]
    pub(super) fn insert(&mut self, key: Cow<'a, str>, value: OrderedValue<'a>) {
        if let Some(index) = &mut self.index {
            match index.entry(key.clone()) {
                std::collections::hash_map::Entry::Occupied(slot) => {
                    self.entries[*slot.get()].1 = value;
                }
                std::collections::hash_map::Entry::Vacant(slot) => {
                    slot.insert(self.entries.len());
                    self.entries.push((key, value));
                }
            }
        } else if let Some(entry) = self.entries.iter_mut().find(|entry| entry.0 == key) {
            entry.1 = value;
        } else {
            self.entries.push((key, value));
            if self.entries.len() == 17 {
                self.index = Some(
                    self.entries
                        .iter()
                        .enumerate()
                        .map(|(i, (key, _))| (key.clone(), i))
                        .collect(),
                );
            }
        }
    }

    #[inline]
    pub(super) fn finish(self) -> Vec<Entry<'a>> {
        self.entries
    }
}

/// Schema error from an already parsed JSON tree. It has no source position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValueDecodeError(String);

impl ValueDecodeError {
    #[cold]
    pub fn missing_field(field: &str) -> Self {
        Self(format!("missing field `{field}`"))
    }

    #[cold]
    pub fn invalid_length(len: usize, expected: impl fmt::Display) -> Self {
        Self(format!("invalid length {len}, expected {expected}"))
    }
}

impl fmt::Display for ValueDecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for ValueDecodeError {}

impl OrderedValue<'_> {
    #[cold]
    pub fn invalid_type(&self, expected: impl fmt::Display) -> ValueDecodeError {
        ValueDecodeError(format!(
            "invalid type: {}, expected {expected}",
            self.description()
        ))
    }

    #[cold]
    fn description(&self) -> String {
        match self {
            Self::Null => "null".into(),
            Self::Bool(value) => format!("boolean `{value}`"),
            Self::Number(value) => number_description(*value),
            Self::String(value) => format!("string {value:?}"),
            Self::Array(_) => "sequence".into(),
            Self::Object(_) => "map".into(),
        }
    }
}

/// Convert an already parsed insertion-ordered tree to an owned schema.
pub trait ValueDecode: Sized {
    fn decode_value(value: OrderedValue<'_>) -> Result<Self, ValueDecodeError>;
}

impl ValueDecode for String {
    #[inline]
    fn decode_value(value: OrderedValue<'_>) -> Result<Self, ValueDecodeError> {
        match value {
            OrderedValue::String(text) => Ok(text.into_owned()),
            other => Err(other.invalid_type("a string")),
        }
    }
}

impl ValueDecode for bool {
    #[inline]
    fn decode_value(value: OrderedValue<'_>) -> Result<Self, ValueDecodeError> {
        match value {
            OrderedValue::Bool(value) => Ok(value),
            other => Err(other.invalid_type("a boolean")),
        }
    }
}

macro_rules! unsigned_decode {
    ($($ty:ty),+ $(,)?) => {$(
        impl ValueDecode for $ty {
            #[inline]
            fn decode_value(value: OrderedValue<'_>) -> Result<Self, ValueDecodeError> {
                match value {
                    OrderedValue::Number(number) => match number.0 {
                        Representation::Unsigned(n) => Self::try_from(n).map_err(|_| ValueDecodeError(
                            format!("invalid value: integer `{n}`, expected {}", stringify!($ty)))),
                        Representation::Signed(n) => Err(ValueDecodeError(
                            format!("invalid value: integer `{n}`, expected {}", stringify!($ty)))),
                        Representation::Float(_) => Err(value.invalid_type(stringify!($ty))),
                    },
                    other => Err(other.invalid_type(stringify!($ty))),
                }
            }
        }
    )+};
}
// `i64` is for timestamps, which are never negative.
unsigned_decode!(u32, usize, u64, i64);

impl ValueDecode for f32 {
    #[inline]
    fn decode_value(value: OrderedValue<'_>) -> Result<Self, ValueDecodeError> {
        match value {
            // Convert the stored representation, not the source decimal:
            // the two-stage contract includes rounding through f64.
            OrderedValue::Number(number) => Ok(match number.0 {
                Representation::Unsigned(n) => n as f32,
                Representation::Signed(n) => n as f32,
                Representation::Float(n) => n as f32,
            }),
            other => Err(other.invalid_type("f32")),
        }
    }
}

impl<T: ValueDecode> ValueDecode for Option<T> {
    #[inline]
    fn decode_value(value: OrderedValue<'_>) -> Result<Self, ValueDecodeError> {
        match value {
            OrderedValue::Null => Ok(None),
            other => T::decode_value(other).map(Some),
        }
    }
}

impl<T: ValueDecode> ValueDecode for Vec<T> {
    #[inline]
    fn decode_value(value: OrderedValue<'_>) -> Result<Self, ValueDecodeError> {
        match value {
            OrderedValue::Array(values) => values.into_iter().map(T::decode_value).collect(),
            other => Err(other.invalid_type("a sequence")),
        }
    }
}

/// Decode an ordered value into a struct. Unknown fields are ignored after
/// validation by the tree reader. Object fields are interpreted in insertion
/// order; arrays use declaration order. Optional fields are required in the
/// positional form unless declared default.
#[macro_export]
macro_rules! json_decode_value_struct {
    (impl<$input:lifetime> $ty:ty, $name:literal, {
        $($field:ident : $mode:ident => $wire:literal),+ $(,)?
    }) => {
        $crate::json_decode_struct!(impl<$input> $ty, $name, {
            $($field : $mode => $wire),+
        });
        $crate::json_decode_value_struct!($ty, $name, {
            $($field : $mode => $wire),+
        });
    };
    ($ty:ty, $name:literal, {
        $($field:ident : $mode:ident => $wire:literal),+ $(,)?
    }) => {
        impl $crate::json::ValueDecode for $ty {
            fn decode_value(value: $crate::json::OrderedValue<'_>) -> Result<Self, $crate::json::ValueDecodeError> {
                use $crate::json::{OrderedValue, ValueDecode, ValueDecodeError};
                match value {
                    OrderedValue::Object(fields) => {
                        $(let mut $field = None;)+
                        for (key, value) in fields {
                            match key.as_ref() {
                                $($wire => $field = Some(ValueDecode::decode_value(value)?),)+
                                _ => {}
                            }
                        }
                        Ok(Self {
                            $($field: $crate::json_decode_value_struct!(@field $mode, $field, $wire)),+
                        })
                    }
                    OrderedValue::Array(values) => {
                        const COUNT: usize = [$($wire),+].len();
                        let len = values.len();
                        let mut values = values.into_iter();
                        let mut index = 0;
                        let result = Self {
                            $($field: {
                                let value = values.next().map(ValueDecode::decode_value).transpose()?;
                                let field = $crate::json_decode_value_struct!(@element $mode, value, index, $name, COUNT);
                                index += 1;
                                field
                            }),+
                        };
                        let _ = index;
                        if values.len() != 0 {
                            return Err(ValueDecodeError::invalid_length(len, "fewer elements in array"));
                        }
                        Ok(result)
                    }
                    other => Err(other.invalid_type(concat!("struct ", $name))),
                }
            }
        }
    };
    (@field required, $value:ident, $name:literal) => {
        $value.ok_or_else(|| $crate::json::ValueDecodeError::missing_field($name))?
    };
    (@field default, $value:ident, $name:literal) => { $value.unwrap_or_default() };
    (@field optional, $value:ident, $name:literal) => { $value.unwrap_or_default() };
    (@element default, $value:ident, $index:ident, $name:literal, $count:ident) => { $value.unwrap_or_default() };
    (@element $mode:ident, $value:ident, $index:ident, $name:literal, $count:ident) => {
        $value.ok_or_else(|| $crate::json::ValueDecodeError::invalid_length(
            $index, format_args!("struct {} with {} element{}", $name, $count, if $count == 1 { "" } else { "s" })))?
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::{decode_slice, decode_str};

    #[test]
    fn ordered_objects_borrow_and_preserve_first_key_position() {
        let text = r#"{"z":"borrowed","a":"\u00e9","z":"last","b":[1,null]}"#;
        let OrderedValue::Object(fields) = decode_str(text).unwrap() else {
            panic!("expected an object");
        };
        assert_eq!(fields.len(), 3);
        assert!(matches!(
            fields[0],
            (
                Cow::Borrowed("z"),
                OrderedValue::String(Cow::Borrowed("last"))
            )
        ));
        assert!(
            matches!(fields[1], (Cow::Borrowed("a"), OrderedValue::String(Cow::Owned(ref s))) if s == "\u{e9}")
        );
        assert_eq!(fields[2].0, "b");
    }

    #[test]
    fn wide_objects_replace_semantically_equal_keys_after_index_spill() {
        let mut text = String::from("{\"key0\":0");
        for i in 1..100 {
            use std::fmt::Write;
            write!(text, ",\"key{i}\":{i}").unwrap();
        }
        text.push_str(r#","key\u0030":42,"key99":false}"#);
        let OrderedValue::Object(fields) = decode_str(&text).unwrap() else {
            panic!("expected an object");
        };
        assert_eq!(fields.len(), 100);
        assert_eq!(
            fields[0],
            (Cow::Borrowed("key0"), OrderedValue::Number(42u32.into()))
        );
        assert_eq!(
            fields[99],
            (Cow::Borrowed("key99"), OrderedValue::Bool(false))
        );
        for (i, (key, _)) in fields.iter().enumerate() {
            assert_eq!(key, &format!("key{i}"));
        }
    }

    #[test]
    fn ordered_tree_matches_strict_document_validation() {
        for bytes in [
            &b"{\"key\":\"\xff\"}"[..],
            &b"{\"\xff\":false}"[..],
            &br#"{"key":"\uD800"}"#[..],
            &br#"{"key":1e999}"#[..],
            &b"[0,]"[..],
            &b"{\"key\":false,}"[..],
            &b"{\"key\":false,\"key\":1e999}"[..],
        ] {
            let ordered = decode_slice::<OrderedValue<'_>>(bytes)
                .unwrap_err()
                .to_string();
            let sorted = decode_slice::<crate::json::Value>(bytes)
                .unwrap_err()
                .to_string();
            assert_eq!(ordered, sorted);
        }
    }

    #[test]
    fn constructed_objects_keep_first_position_and_encode_exact_order() {
        use crate::json::{to_string, to_string_pretty};
        let value = OrderedValue::object([
            ("z", 1u32.into()),
            ("a", "text".into()),
            ("z", (-0.0f64).into()),
            ("number", 99.15f32.into()),
            ("nonfinite", f32::INFINITY.into()),
        ]);
        assert_eq!(
            to_string(&value),
            r#"{"z":-0.0,"a":"text","number":99.1500015258789,"nonfinite":null}"#
        );
        assert_eq!(
            to_string_pretty(&value),
            "{\n  \"z\": -0.0,\n  \"a\": \"text\",\n  \"number\": 99.1500015258789,\n  \"nonfinite\": null\n}"
        );
        let fields = (0..100).map(|i| (format!("key{i}"), i.into())).chain([
            ("key0".into(), true.into()),
            ("key99".into(), OrderedValue::Null),
        ]);
        let OrderedValue::Object(fields) = OrderedValue::object(fields) else {
            panic!("expected object")
        };
        assert_eq!(fields.len(), 100);
        assert_eq!(fields[0].0, "key0");
        assert_eq!(fields[0].1, OrderedValue::Bool(true));
        assert_eq!(fields[99].0, "key99");
        assert_eq!(fields[99].1, OrderedValue::Null);
    }

    #[test]
    fn owning_a_borrowed_tree_preserves_bytes_after_input_is_dropped() {
        let owned = {
            let input = String::from(r#"{"z":[1,{"a":"borrowed","b":"\u00e9"}],"y":-0.0}"#);
            let value: OrderedValue<'_> = decode_str(&input).unwrap();
            let expected = crate::json::to_string(&value);
            let owned = value.into_owned();
            assert_eq!(crate::json::to_string(&owned), expected);
            owned
        };
        assert_eq!(
            crate::json::to_string(&owned),
            "{\"z\":[1,{\"a\":\"borrowed\",\"b\":\"\u{e9}\"}],\"y\":-0.0}"
        );
        assert_eq!(
            crate::json::to_string(&owned.clone()),
            crate::json::to_string(&owned)
        );
    }
}
