use std::collections::BTreeMap;
use std::fmt;
use std::ops::Index;

/// JSON object storage. Sorted keys preserve deterministic output and iteration.
pub type Map = BTreeMap<String, Value>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Representation {
    Unsigned(u64),
    Signed(i64),
    Float(f64),
}

/// A finite JSON number, retaining integer precision independently of `f64`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Number(pub(super) Representation);

impl Number {
    #[inline]
    pub fn from_f64(value: f64) -> Option<Self> {
        value
            .is_finite()
            .then_some(Self(Representation::Float(value)))
    }

    #[inline]
    pub const fn as_f64(&self) -> Option<f64> {
        Some(match self.0 {
            Representation::Unsigned(n) => n as f64,
            Representation::Signed(n) => n as f64,
            Representation::Float(n) => n,
        })
    }

    #[inline]
    pub const fn as_i64(&self) -> Option<i64> {
        match self.0 {
            Representation::Unsigned(n) if n <= i64::MAX as u64 => Some(n as i64),
            Representation::Signed(n) => Some(n),
            _ => None,
        }
    }

    #[inline]
    pub const fn as_u64(&self) -> Option<u64> {
        match self.0 {
            Representation::Unsigned(n) => Some(n),
            _ => None,
        }
    }

    #[inline]
    pub const fn is_f64(&self) -> bool {
        matches!(self.0, Representation::Float(_))
    }

    #[inline]
    pub const fn is_i64(&self) -> bool {
        self.as_i64().is_some()
    }

    #[inline]
    pub const fn is_u64(&self) -> bool {
        self.as_u64().is_some()
    }
}

impl Eq for Number {}

impl fmt::Display for Number {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        super::ser::format_number(*self, f)
    }
}

macro_rules! integer_from {
    ($variant:ident, $wide:ty; $($ty:ty),+) => {$ (
        impl From<$ty> for Number {
            #[inline]
            fn from(value: $ty) -> Self {
                let value = value as $wide;
                if value >= 0 {
                    Self(Representation::Unsigned(value as u64))
                } else {
                    Self(Representation::$variant(value))
                }
            }
        }
        impl From<$ty> for Value {
            #[inline]
            fn from(value: $ty) -> Self { Self::Number(value.into()) }
        }
    )+};
}
integer_from!(Signed, i64; i8, i16, i32, i64, isize);

macro_rules! unsigned_from {
    ($($ty:ty),+) => {$ (
        impl From<$ty> for Number {
            #[inline]
            fn from(value: $ty) -> Self { Self(Representation::Unsigned(value as u64)) }
        }
        impl From<$ty> for Value {
            #[inline]
            fn from(value: $ty) -> Self { Self::Number(value.into()) }
        }
    )+};
}
unsigned_from!(u8, u16, u32, u64, usize);

/// An owned JSON tree.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Value {
    #[default]
    Null,
    Bool(bool),
    Number(Number),
    String(String),
    Array(Vec<Value>),
    Object(Map),
}

impl Value {
    #[inline]
    pub const fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }
    #[inline]
    pub const fn is_number(&self) -> bool {
        matches!(self, Self::Number(_))
    }
    #[inline]
    pub const fn is_string(&self) -> bool {
        matches!(self, Self::String(_))
    }
    #[inline]
    pub const fn is_object(&self) -> bool {
        matches!(self, Self::Object(_))
    }
    #[inline]
    pub const fn is_array(&self) -> bool {
        matches!(self, Self::Array(_))
    }
    #[inline]
    pub const fn is_boolean(&self) -> bool {
        matches!(self, Self::Bool(_))
    }
    #[inline]
    pub const fn as_bool(&self) -> Option<bool> {
        if let Self::Bool(value) = self {
            Some(*value)
        } else {
            None
        }
    }
    #[inline]
    pub fn as_str(&self) -> Option<&str> {
        if let Self::String(value) = self {
            Some(value)
        } else {
            None
        }
    }
    #[inline]
    pub const fn as_f64(&self) -> Option<f64> {
        if let Self::Number(value) = self {
            value.as_f64()
        } else {
            None
        }
    }
    #[inline]
    pub const fn as_i64(&self) -> Option<i64> {
        if let Self::Number(value) = self {
            value.as_i64()
        } else {
            None
        }
    }
    #[inline]
    pub const fn as_u64(&self) -> Option<u64> {
        if let Self::Number(value) = self {
            value.as_u64()
        } else {
            None
        }
    }
    #[inline]
    pub const fn as_array(&self) -> Option<&Vec<Value>> {
        if let Self::Array(value) = self {
            Some(value)
        } else {
            None
        }
    }
    #[inline]
    pub fn as_array_mut(&mut self) -> Option<&mut Vec<Value>> {
        if let Self::Array(value) = self {
            Some(value)
        } else {
            None
        }
    }
    #[inline]
    pub const fn as_object(&self) -> Option<&Map> {
        if let Self::Object(value) = self {
            Some(value)
        } else {
            None
        }
    }
    #[inline]
    pub fn as_object_mut(&mut self) -> Option<&mut Map> {
        if let Self::Object(value) = self {
            Some(value)
        } else {
            None
        }
    }
    #[inline]
    pub fn get(&self, key: &str) -> Option<&Self> {
        self.as_object()?.get(key)
    }
    #[inline]
    pub fn get_mut(&mut self, key: &str) -> Option<&mut Self> {
        self.as_object_mut()?.get_mut(key)
    }
    #[inline]
    pub fn get_index(&self, index: usize) -> Option<&Self> {
        self.as_array()?.get(index)
    }
    #[inline]
    pub fn take(&mut self) -> Self {
        std::mem::take(self)
    }
}

impl Index<&str> for Value {
    type Output = Value;
    fn index(&self, key: &str) -> &Value {
        self.get(key).unwrap_or(&Self::Null)
    }
}

impl Index<usize> for Value {
    type Output = Value;
    fn index(&self, index: usize) -> &Value {
        self.get_index(index).unwrap_or(&Self::Null)
    }
}

impl From<bool> for Value {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}
impl From<String> for Value {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}
impl From<&str> for Value {
    fn from(value: &str) -> Self {
        Self::String(value.to_owned())
    }
}
impl From<Number> for Value {
    fn from(value: Number) -> Self {
        Self::Number(value)
    }
}
impl From<f64> for Value {
    fn from(value: f64) -> Self {
        Number::from_f64(value).map_or(Self::Null, Self::Number)
    }
}
impl From<f32> for Value {
    fn from(value: f32) -> Self {
        Self::from(value as f64)
    }
}
impl From<Vec<Value>> for Value {
    fn from(value: Vec<Value>) -> Self {
        Self::Array(value)
    }
}
impl From<Map> for Value {
    fn from(value: Map) -> Self {
        Self::Object(value)
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if f.alternate() {
            f.write_str(&super::to_string_pretty(self))
        } else {
            f.write_str(&super::to_string(self))
        }
    }
}
