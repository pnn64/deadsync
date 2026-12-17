//! Array storage and indexed hash entries with deletion-safe linear iteration.

mod fractions;
mod native51;
pub(crate) mod sort;
use crate::memory::fallible::SliceExt;
use crate::memory::{Buffer, HashSlots, Memory, Unique};
use crate::{
    Error, ErrorKind, FunctionId, ParserPrototypeId, StringId, TableId, ThreadId, UserdataId, Value,
};
use fractions::Fractions;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

#[derive(Clone, Copy, Debug)]
enum Key {
    Vacant,
    Boolean(bool),
    Number(u64),
    String(StringId),
    Table(TableId),
    Function(FunctionId),
    Native(u64),
    Thread(ThreadId),
    Userdata(UserdataId),
    LightUserdata(u64),
    ParserPrototype(ParserPrototypeId),
    DeadString(StringId),
    DeadTable(TableId),
    DeadFunction(FunctionId),
    DeadNative(u64),
    DeadThread(ThreadId),
    DeadUserdata(UserdataId),
    DeadParserPrototype(ParserPrototypeId),
}
impl PartialEq for Key {
    fn eq(&self, other: &Self) -> bool {
        match (*self, *other) {
            (Self::Vacant, Self::Vacant) => true,
            (Self::Boolean(a), Self::Boolean(b)) => a == b,
            (Self::Number(a), Self::Number(b)) => a == b || (a << 1 == 0 && b << 1 == 0),
            (Self::String(a), Self::String(b)) => a == b,
            (Self::Table(a), Self::Table(b)) => a == b,
            (Self::Function(a), Self::Function(b)) => a == b,
            (Self::Native(a), Self::Native(b)) => a == b,
            (Self::Thread(a), Self::Thread(b)) => a == b,
            (Self::Userdata(a), Self::Userdata(b)) => a == b,
            (Self::LightUserdata(a), Self::LightUserdata(b)) => a == b,
            (Self::ParserPrototype(a), Self::ParserPrototype(b)) => a == b,
            (Self::DeadString(a), Self::DeadString(b)) => a == b,
            (Self::DeadTable(a), Self::DeadTable(b)) => a == b,
            (Self::DeadFunction(a), Self::DeadFunction(b)) => a == b,
            (Self::DeadNative(a), Self::DeadNative(b)) => a == b,
            (Self::DeadThread(a), Self::DeadThread(b)) => a == b,
            (Self::DeadUserdata(a), Self::DeadUserdata(b)) => a == b,
            (Self::DeadParserPrototype(a), Self::DeadParserPrototype(b)) => a == b,
            _ => false,
        }
    }
}
impl Eq for Key {}

impl Key {
    fn from_value(value: Value) -> Option<Self> {
        Some(match value {
            Value::Nil => return None,
            Value::Boolean(v) => Self::Boolean(v),
            Value::Number(v) if v.is_nan() => return None,
            Value::Number(v) => Self::Number(v.to_bits()),
            Value::String(v) => Self::String(v),
            Value::Table(v) => Self::Table(v),
            Value::Function(v) => Self::Function(v),
            Value::Native(v) => Self::Native(v),
            Value::Thread(v) => Self::Thread(v),
            Value::Userdata(v) => Self::Userdata(v),
            Value::LightUserdata(v) => Self::LightUserdata(v),
            Value::ParserPrototype(v) => Self::ParserPrototype(v),
        })
    }
    fn value(self) -> Value {
        match self {
            Self::Vacant
            | Self::DeadString(_)
            | Self::DeadTable(_)
            | Self::DeadFunction(_)
            | Self::DeadNative(_)
            | Self::DeadThread(_)
            | Self::DeadUserdata(_)
            | Self::DeadParserPrototype(_) => Value::Nil,
            Self::Boolean(v) => Value::Boolean(v),
            Self::Number(v) => Value::Number(f64::from_bits(v)),
            Self::String(v) => Value::String(v),
            Self::Table(v) => Value::Table(v),
            Self::Function(v) => Value::Function(v),
            Self::Native(v) => Value::Native(v),
            Self::Thread(v) => Value::Thread(v),
            Self::Userdata(v) => Value::Userdata(v),
            Self::LightUserdata(v) => Value::LightUserdata(v),
            Self::ParserPrototype(v) => Value::ParserPrototype(v),
        }
    }
    // Keep the payload unchanged so iteration can recover every key bit.
    // The high bit of the five-bit kind marks a deleted collectable key.
    #[inline]
    fn identity(self) -> (u64, u32) {
        match self {
            Self::Vacant => (0, 0),
            Self::Boolean(v) => (u64::from(v), 1),
            Self::Number(v) => (v, 2),
            Self::String(v) => (v.0, 3),
            Self::Table(v) => (v.0, 4),
            Self::Function(v) => (v.0, 5),
            Self::Native(v) => (v, 6),
            Self::Thread(v) => (v.0, 7),
            Self::Userdata(v) => (v.0, 8),
            Self::LightUserdata(v) => (v, 9),
            Self::ParserPrototype(v) => (v.0, 10),
            Self::DeadString(v) => (v.0, 0x13),
            Self::DeadTable(v) => (v.0, 0x14),
            Self::DeadFunction(v) => (v.0, 0x15),
            Self::DeadNative(v) => (v, 0x16),
            Self::DeadThread(v) => (v.0, 0x17),
            Self::DeadUserdata(v) => (v.0, 0x18),
            Self::DeadParserPrototype(v) => (v.0, 0x1a),
        }
    }
    fn dead(self) -> Option<Self> {
        Some(match self {
            Self::String(v) => Self::DeadString(v),
            Self::Table(v) => Self::DeadTable(v),
            Self::Function(v) => Self::DeadFunction(v),
            Self::Native(v) => Self::DeadNative(v),
            Self::Thread(v) => Self::DeadThread(v),
            Self::Userdata(v) => Self::DeadUserdata(v),
            Self::ParserPrototype(v) => Self::DeadParserPrototype(v),
            _ => return None,
        })
    }
    /// A multiplication carries bits only upward, so the high half is first
    /// folded into the low half: a number's varying bits sit near the top of
    /// its word, and without the fold small integers and simple fractions all
    /// leave the same low bits. The product's upper half, folded down again,
    /// then depends on every identity bit. Slot order is never observable:
    /// traversal follows insertion order.
    #[inline]
    fn hash(self) -> usize {
        let (bits, kind) = self.identity();
        Self::hash_identity(bits, kind)
    }

    #[inline]
    fn hash_identity(bits: u64, kind: u32) -> usize {
        let bits = if kind == 2 && bits << 1 == 0 { 0 } else { bits };
        let kind = u64::from(kind);
        // Keep the same hash tags used by the identity index.
        let tag = (kind & 0x0f) | (kind & 0x10) << 3;
        let bits = bits ^ tag.rotate_left(59);
        let h = (bits ^ (bits >> 32)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        (h ^ (h >> 32)) as usize
    }
}

pub(crate) fn array_index(value: Value) -> Option<usize> {
    let Value::Number(n) = value else {
        return None;
    };
    let index = n as u32;
    (index != 0 && f64::from(index) == n).then_some(index.wrapping_sub(1) as usize)
}

fn array_range(first: i64, last: i64) -> Option<std::ops::Range<usize>> {
    let start = u32::try_from(first).ok()?.checked_sub(1)? as usize;
    let end = u32::try_from(last).ok()? as usize;
    Some(start..end)
}

fn array_scalar(value: Value) -> bool {
    matches!(
        value,
        Value::Nil | Value::Boolean(_) | Value::Number(_) | Value::LightUserdata(_)
    )
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Entry {
    pub(crate) value: Value,
    key_bits: u64,
    // Lua 5.1 collision chains are separate from the identity lookup index.
    native_hash: u32,
    // Native tables have at most 2^26 nodes and use one-based links. Ordinary
    // tables do not use links. The five high bits hold the key kind.
    next_and_kind: u32,
}
#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<Entry>() == 32);
const _: () = assert!(LUA51_MAX_RECORDS <= Entry::LINK_MASK as usize);

impl Entry {
    const LINK_BITS: u32 = 27;
    const LINK_MASK: u32 = (1 << Self::LINK_BITS) - 1;
    const EMPTY: Self = Self {
        value: Value::Nil,
        key_bits: 0,
        native_hash: 0,
        next_and_kind: 0,
    };

    fn new(key: Key, value: Value) -> Self {
        let mut entry = Self {
            value,
            ..Self::EMPTY
        };
        entry.set_key(key);
        entry
    }

    fn kind(&self) -> u32 {
        self.next_and_kind >> Self::LINK_BITS
    }

    fn set_key(&mut self, key: Key) {
        let (bits, kind) = key.identity();
        self.key_bits = bits;
        self.next_and_kind = self.next() | (kind << Self::LINK_BITS);
    }

    fn key(&self) -> Key {
        let bits = self.key_bits;
        match self.kind() {
            0 => Key::Vacant,
            1 => Key::Boolean(bits != 0),
            2 => Key::Number(bits),
            3 => Key::String(StringId(bits)),
            4 => Key::Table(TableId(bits)),
            5 => Key::Function(FunctionId(bits)),
            6 => Key::Native(bits),
            7 => Key::Thread(ThreadId(bits)),
            8 => Key::Userdata(UserdataId(bits)),
            9 => Key::LightUserdata(bits),
            10 => Key::ParserPrototype(ParserPrototypeId(bits)),
            0x13 => Key::DeadString(StringId(bits)),
            0x14 => Key::DeadTable(TableId(bits)),
            0x15 => Key::DeadFunction(FunctionId(bits)),
            0x16 => Key::DeadNative(bits),
            0x17 => Key::DeadThread(ThreadId(bits)),
            0x18 => Key::DeadUserdata(UserdataId(bits)),
            0x1a => Key::DeadParserPrototype(ParserPrototypeId(bits)),
            _ => unreachable!("stored table key kind"),
        }
    }

    #[inline]
    fn matches_key(&self, bits: u64, kind: u32) -> bool {
        self.kind() == kind
            && (self.key_bits == bits || kind == 2 && (self.key_bits | bits) << 1 == 0)
    }

    fn matches_next(&self, bits: u64, kind: u32) -> bool {
        self.matches_key(bits, kind)
            || matches!(kind, 3..=8 | 10) && self.matches_key(bits, kind | 0x10)
    }

    fn hash(&self) -> usize {
        Key::hash_identity(self.key_bits, self.kind())
    }

    fn next(&self) -> u32 {
        self.next_and_kind & Self::LINK_MASK
    }

    fn set_next(&mut self, next: u32) {
        debug_assert!(next <= Self::LINK_MASK);
        self.next_and_kind = (self.next_and_kind & !Self::LINK_MASK) | next;
    }

    pub(crate) fn key_value(&self) -> Value {
        self.key().value()
    }

    pub(crate) fn string_key(&self) -> Option<StringId> {
        (self.kind() == 3).then_some(StringId(self.key_bits))
    }

    /// Decode only keys that can contribute to tracing or weak cleanup.
    #[inline]
    pub(crate) fn trace_key(&self, weak: bool) -> Value {
        match self.kind() {
            3 => Value::String(StringId(self.key_bits)),
            4..=8 | 10 if !weak => self.key_value(),
            _ => Value::Nil,
        }
    }
}

// A slot word holds a one-based entry index. While the slot array is small
// enough for that index to fit in `INDEX_BITS`, the bits above it hold part of
// the key's hash, so a probe passes most other keys without loading their
// entries. Larger tables use the whole word for the index.
const INDEX_BITS: u32 = if cfg!(test) { 10 } else { 24 };
const INDEX_MASK: u32 = (1 << INDEX_BITS) - 1;
const TAGGED_SLOTS: usize = 1 << INDEX_BITS;

pub(crate) const ARRAY_WATCH_BLOCK: usize = 32;
pub(crate) const ARRAY_WATCH_LIMIT: usize = (u8::MAX as usize - 1) * ARRAY_WATCH_BLOCK;
pub(crate) const ARRAY_WATCH_BLOCKS: usize = 2;
pub(crate) const LUA51_MAX_ARRAY: usize = 1 << 26;
const LUA51_MAX_RECORDS: usize = 1 << 26;
const COMPACT_ARRAY_THRESHOLD: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ArrayChange {
    Unwatched,
    Clean,
    Dirty {
        blocks: [usize; ARRAY_WATCH_BLOCKS],
        len: usize,
    },
}

#[derive(Debug)]
pub(crate) struct InvalidNextKey;

enum ArrayStorage {
    Heap {
        values: Buffer<Value>,
        // Every slot equals its one-based index. Any writable view clears it.
        is_sequence: bool,
    },
    Scalars(ScalarArray),
    // A fresh ordinary constructor with one record and no list fields can
    // keep its string-keyed entry in the existing array-storage footprint.
    // The first other live key materializes the ordinary split layout.
    Record(Option<Entry>),
    // An ordinary fresh dense fill of one interned string owns one strong
    // reference regardless of its length. Numeric mutation materializes it.
    RepeatedString {
        value: Value,
        len: usize,
    },
    // Only the default unbounded domain uses inline triplets. Custom and
    // bounded domains keep their allocation owner in the heap array.
    Single {
        values: [Value; 1],
    },
    Pair {
        values: [Value; 2],
    },
    Triplet {
        values: [Value; 3],
    },
    SharedScalars {
        memory: Memory,
        values: &'static [Value],
        sorted: bool,
    },
}

enum ScalarArray {
    Values(Buffer<Scalar>),
    Fractions(Fractions),
}

// Most IEEE numbers leave room for these three scalar tags. A number with
// any of the reserved NaN bit patterns stays in the full Value representation.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(transparent)]
struct Scalar(u64);

impl Scalar {
    const NIL: Self = Self(0x7ff8_0000_0000_0001);
    const FALSE: Self = Self(0x7ff8_0000_0000_0002);
    const TRUE: Self = Self(0x7ff8_0000_0000_0003);

    fn new(value: Value) -> Option<Self> {
        Some(match value {
            Value::Nil => Self::NIL,
            Value::Boolean(false) => Self::FALSE,
            Value::Boolean(true) => Self::TRUE,
            Value::Number(number) => {
                let bits = Self(number.to_bits());
                if matches!(bits, Self::NIL | Self::FALSE | Self::TRUE) {
                    return None;
                }
                bits
            }
            _ => return None,
        })
    }

    fn value(self) -> Value {
        match self {
            Self::NIL => Value::Nil,
            Self::FALSE => Value::Boolean(false),
            Self::TRUE => Value::Boolean(true),
            _ => Value::Number(f64::from_bits(self.0)),
        }
    }

    fn number(self) -> bool {
        !matches!(self, Self::NIL | Self::FALSE | Self::TRUE)
    }
}

// Bound the process-wide backing to 64 KiB.
const SEQUENCE_LIMIT: usize = 64 * 1024 / size_of::<Value>();
static ARRAY_SEQUENCE: [Value; SEQUENCE_LIMIT] = {
    let mut values = [Value::Nil; SEQUENCE_LIMIT];
    let mut index = 0;
    while index < values.len() {
        values[index] = Value::Number((index + 1) as f64);
        index += 1;
    }
    values
};

impl std::fmt::Debug for ArrayStorage {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Self::Record(entry) = self {
            return formatter.debug_tuple("Record").field(entry).finish();
        }
        formatter.debug_list().entries(self.iter()).finish()
    }
}

impl Default for ArrayStorage {
    fn default() -> Self {
        Self::heap(Buffer::default())
    }
}

impl ScalarArray {
    #[inline]
    fn get(&self, index: usize) -> Option<Value> {
        match self {
            Self::Values(values) => values.get(index).copied().map(Scalar::value),
            Self::Fractions(array) => array.get(index),
        }
    }
}

static GLOBAL_ARRAY_MEMORY: Memory = Memory::GLOBAL;

impl ArrayStorage {
    fn heap(values: Buffer<Value>) -> Self {
        Self::Heap {
            values,
            is_sequence: false,
        }
    }

    fn memory(&self) -> &Memory {
        match self {
            Self::Heap { values, .. } => values.memory(),
            Self::Scalars(ScalarArray::Values(values)) => values.memory(),
            Self::Scalars(ScalarArray::Fractions(array)) => array.values.memory(),
            Self::Single { .. }
            | Self::Pair { .. }
            | Self::Triplet { .. }
            | Self::Record(_)
            | Self::RepeatedString { .. } => &GLOBAL_ARRAY_MEMORY,
            Self::SharedScalars { memory, .. } => memory,
        }
    }

    fn is_inline_list(&self) -> bool {
        matches!(
            self,
            Self::Single { .. } | Self::Pair { .. } | Self::Triplet { .. }
        )
    }

    fn len(&self) -> usize {
        match self {
            Self::Scalars(ScalarArray::Values(values)) => values.len(),
            Self::Scalars(ScalarArray::Fractions(array)) => array.values.len(),
            Self::RepeatedString { len, .. } => *len,
            _ => self.wide().len(),
        }
    }

    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn get(&self, index: usize) -> Option<Value> {
        match self {
            Self::Scalars(array) => array.get(index),
            Self::RepeatedString { value, len } => (index < *len).then_some(*value),
            _ => self.wide().get(index).copied(),
        }
    }

    fn iter(&self) -> impl DoubleEndedIterator<Item = Value> + '_ {
        let (values, scalars, fractions, divisor) = match self {
            Self::Scalars(ScalarArray::Values(values)) => (&[][..], &values[..], &[][..], 1),
            Self::Scalars(ScalarArray::Fractions(array)) => {
                (&[][..], &[][..], &array.values[..], array.divisor)
            }
            Self::RepeatedString { .. } => (&[][..], &[][..], &[][..], 1),
            _ => (self.wide(), &[][..], &[][..], 1),
        };
        let repeated = match self {
            Self::RepeatedString { value, len } => std::iter::repeat_n(*value, *len),
            _ => std::iter::repeat_n(Value::Nil, 0),
        };
        values
            .iter()
            .copied()
            .chain(scalars.iter().copied().map(Scalar::value))
            .chain(
                fractions
                    .iter()
                    .map(move |&code| Fractions::value(code, divisor)),
            )
            .chain(repeated)
    }

    fn as_values(&self) -> Option<&[Value]> {
        match self {
            Self::Heap { values, .. } => Some(values),
            Self::Single { values } => Some(values),
            Self::Pair { values } => Some(values),
            Self::Triplet { values, .. } => Some(values),
            Self::Record(_) => Some(&[]),
            Self::SharedScalars { values, .. } => Some(values),
            Self::Scalars(_) | Self::RepeatedString { .. } => None,
        }
    }

    fn wide(&self) -> &[Value] {
        self.as_values().expect("full table array")
    }

    fn wide_mut(&mut self) -> &mut [Value] {
        match self {
            Self::Heap {
                values,
                is_sequence,
            } => {
                *is_sequence = false;
                values
            }
            Self::Single { values } => values,
            Self::Pair { values } => values,
            Self::Triplet { values, .. } => values,
            Self::Record(_) => &mut [],
            _ => unreachable!("array must be made writable first"),
        }
    }

    fn heap_mut(&mut self) -> &mut Buffer<Value> {
        let Self::Heap {
            values,
            is_sequence,
        } = self
        else {
            unreachable!("array must have writable heap storage");
        };
        *is_sequence = false;
        values
    }

    fn allocated_capacity(&self) -> usize {
        match self {
            Self::Heap { values, .. } => values.capacity(),
            Self::Scalars(ScalarArray::Values(values)) => values.capacity(),
            Self::Scalars(ScalarArray::Fractions(array)) => array.values.capacity(),
            Self::Single { .. }
            | Self::Pair { .. }
            | Self::Triplet { .. }
            | Self::SharedScalars { .. }
            | Self::Record(_)
            | Self::RepeatedString { .. } => 0,
        }
    }

    fn heap_bytes(&self) -> usize {
        match self {
            Self::Heap { values, .. } => values.capacity() * size_of::<Value>(),
            Self::Scalars(ScalarArray::Values(values)) => values.capacity() * size_of::<Scalar>(),
            Self::Scalars(ScalarArray::Fractions(array)) => {
                array.values.capacity() * size_of::<u16>()
            }
            Self::Single { .. }
            | Self::Pair { .. }
            | Self::Triplet { .. }
            | Self::SharedScalars { .. }
            | Self::Record(_)
            | Self::RepeatedString { .. } => 0,
        }
    }

    fn try_make_writable(&mut self, capacity: usize) -> Result<(), Error> {
        if matches!(
            self,
            Self::SharedScalars { .. } | Self::Scalars(_) | Self::RepeatedString { .. }
        ) {
            return self.expand(capacity);
        }
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn expand(&mut self, capacity: usize) -> Result<(), Error> {
        debug_assert!(!matches!(self, Self::Record(_)));
        let mut copy = Buffer::new_in(self.memory().clone());
        copy.try_reserve_exact(self.len().max(capacity))?;
        match self {
            Self::Scalars(ScalarArray::Values(values)) => {
                copy.extend_with(values.len(), |index| values[index].value())
            }
            Self::Scalars(ScalarArray::Fractions(array)) => copy
                .extend_with(array.values.len(), |index| {
                    Fractions::value(array.values[index], array.divisor)
                }),
            Self::RepeatedString { value, len } => copy.extend_with(*len, |_| *value),
            _ => copy.extend_from_slice(self.wide()),
        }
        *self = Self::heap(copy);
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn try_compact_append(&mut self, value: Value) -> Result<bool, Error> {
        let values = self.wide();
        let Some(last) = Scalar::new(value) else {
            return Ok(false);
        };
        if !values.iter().all(|&value| Scalar::new(value).is_some()) {
            return Ok(false);
        }
        if let Some(array) = Fractions::try_appending(values, value, self.memory())? {
            *self = Self::Scalars(ScalarArray::Fractions(array));
            return Ok(true);
        }
        let mut compact = Buffer::new_in(self.memory().clone());
        compact.try_reserve_exact(values.len().saturating_mul(2))?;
        compact.extend_with(values.len(), |i| {
            Scalar::new(values[i]).expect("validated scalar")
        });
        compact.push(last);
        *self = Self::Scalars(ScalarArray::Values(compact));
        Ok(true)
    }

    #[cold]
    fn widen_fraction_write(&mut self, index: usize, value: Scalar) -> Result<(), Error> {
        let Self::Scalars(ScalarArray::Fractions(array)) = self else {
            unreachable!("fraction array")
        };
        let mut scalars = Buffer::new_in(array.values.memory().clone());
        let len = array.values.len();
        scalars.try_reserve_exact(len.max(index + 1))?;
        scalars.extend_with(len, |i| {
            Scalar::new(Fractions::value(array.values[i], array.divisor))
                .expect("a fraction is a scalar")
        });
        if index == len {
            scalars.push(value);
        } else {
            scalars[index] = value;
        }
        *self = Self::Scalars(ScalarArray::Values(scalars));
        Ok(())
    }
}

#[inline]
pub(crate) fn same_value_bits(a: Value, b: Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.to_bits() == y.to_bits(),
        _ => a == b,
    }
}

#[derive(Debug)]
struct UnpublishedRows {
    key: StringId,
    root: TableId,
    observed: AtomicBool,
    version: u64,
}

impl UnpublishedRows {
    fn unread(&self) -> bool {
        !self.observed.load(Ordering::Relaxed)
    }
}

#[derive(Clone, Copy)]
pub(crate) enum NumberRows {
    Triplets,
    Nested,
}

#[derive(Debug, Default)]
struct UnpublishedFields {
    triplets: Option<UnpublishedRows>,
    nested: Option<UnpublishedRows>,
}

const INLINE_HASH_ENTRIES: usize = 2;
const HASH_STORAGE_WORDS: usize =
    HashSlots::INITIAL + INLINE_HASH_ENTRIES * size_of::<Entry>() / size_of::<u32>();
const _: () = {
    assert!(align_of::<Entry>() <= align_of::<HashPart>());
    assert!(size_of::<Entry>() % size_of::<u32>() == 0);
    assert!(HashSlots::INITIAL * size_of::<u32>() % align_of::<Entry>() == 0);
};

/// A contiguous run of nonpositive integer keys whose values equal their keys.
/// The first and last keys retain insertion order. Additional ordinary keyed
/// entries follow this run, and changing a member materializes it.
#[derive(Clone, Copy, Debug)]
struct IdentityRange {
    first: i64,
    last: i64,
}
impl IdentityRange {
    fn contains(self, number: i64) -> bool {
        (self.first.min(self.last)..=self.first.max(self.last)).contains(&number)
    }
    fn key(self, key: Key) -> Option<i64> {
        let Key::Number(bits) = key else {
            return None;
        };
        let number = f64::from_bits(bits);
        let integer = number as i64;
        (integer as f64 == number && self.contains(integer)).then_some(integer)
    }
    fn len(self) -> usize {
        self.first.abs_diff(self.last) as usize + 1
    }
    fn step(self) -> i64 {
        if self.first <= self.last { 1 } else { -1 }
    }
    fn number_at(self, index: usize) -> i64 {
        self.first + index as i64 * self.step()
    }
    fn pair(number: i64) -> (Value, Value) {
        let value = Value::Number(number as f64);
        (value, value)
    }
    fn pairs(self) -> impl Iterator<Item = (Value, Value)> {
        (0..self.len()).map(move |index| Self::pair(self.number_at(index)))
    }
}

#[derive(Debug)]
struct HashPart {
    entries: Buffer<Entry, true>,
    slots: HashSlots,
    // Native tables use these for the dead-key count and descending free
    // position. Ordinary tables can instead encode an implicit range; the
    // tag bit is above the maximum representable native node index.
    native_dead_keys: u32,
    last_free: u32,
    // In ordinary tables, a positive integer in the hash can migrate during
    // an array append. Deletions leave this hint conservative until rebuild.
    may_have_array_keys: bool,
    // Two one-based indices. Keys are checked before using either hint.
    next_hash_hint: AtomicU64,
    unpublished_rows: Option<Unique<UnpublishedFields>>,
}

impl HashPart {
    const IDENTITY_RANGE: u32 = 1 << 31;

    #[inline]
    fn identity_range(&self) -> Option<IdentityRange> {
        if self.native_dead_keys & Self::IDENTITY_RANGE == 0 {
            return None;
        }
        Some(IdentityRange {
            first: -i64::from(self.native_dead_keys & !Self::IDENTITY_RANGE),
            last: -i64::from(self.last_free),
        })
    }

    #[inline]
    fn has_native_dead_keys(&self) -> bool {
        (self.native_dead_keys as i32) > 0
    }

    #[inline]
    fn needs_rebuild(&self, entries: usize) -> bool {
        entries * 4 >= self.slots.len() * 3
    }

    #[cold]
    #[inline(never)]
    fn grow_records(&mut self, needed: usize, slots: usize) -> Result<(), Error> {
        let capacity = self.entries.capacity();
        if (1024..16384).contains(&capacity) && self.entries.memory().uses_global_allocator() {
            // Use one intermediary between powers of two to limit slack in
            // the medium record buffers. Large buffers return to doubling.
            let next = if capacity.is_power_of_two() {
                if capacity < 4096 {
                    // This index must rebuild before it can address more records.
                    (slots / 4 * 3 - 1).clamp(capacity + capacity / 4, capacity * 2)
                } else {
                    capacity + capacity / 4
                }
            } else {
                capacity.next_power_of_two()
            };
            return self
                .entries
                .try_reserve_exact(next.max(needed) - self.entries.len());
        }
        self.entries.try_reserve(needed - self.entries.len())
    }

    #[allow(unsafe_code)]
    fn allocate(self, memory: Memory) -> Result<Unique<Self, HASH_STORAGE_WORDS>, Error> {
        let mut part = Unique::try_new_with_storage_in(self, memory)?;
        if let Some(words) = part.suffix_words() {
            // SAFETY: the two uninitialized, aligned spans are disjoint from
            // each other and the stable hash header. They outlive both buffers.
            unsafe {
                if part.slots.is_empty() {
                    part.slots.attach(words);
                }
                let entries = words.add(HashSlots::INITIAL).cast::<Entry>();
                part.entries.attach(entries, INLINE_HASH_ENTRIES);
            }
        }
        Ok(part)
    }

    fn array_key(entry: &Entry) -> bool {
        entry.kind() == 2 && array_index(Value::Number(f64::from_bits(entry.key_bits))).is_some()
    }

    #[inline]
    fn read_value(&self, entry: &Entry) -> Value {
        if let Value::Table(root) = entry.value
            && let Some(fields) = &self.unpublished_rows
            && let Some(key) = entry.string_key()
        {
            for watch in [fields.triplets.as_ref(), fields.nested.as_ref()]
                .into_iter()
                .flatten()
            {
                if key == watch.key && root == watch.root {
                    watch.observed.store(true, Ordering::Relaxed);
                }
            }
        }
        entry.value
    }
}

/// Retain only the smallest keyed allocations from completed collections.
/// Their initialized lengths are empty, so the spare owns no Lua references.
#[derive(Debug)]
pub(crate) struct RecycledHashes {
    entries: [Option<Unique<HashPart, HASH_STORAGE_WORDS>>; 16],
    len: usize,
}

impl Default for RecycledHashes {
    fn default() -> Self {
        Self {
            entries: [const { None }; 16],
            len: 0,
        }
    }
}

impl RecycledHashes {
    #[inline]
    fn attach(&mut self, table: &mut Table) {
        if self.len != 0
            && table.hash.is_none()
            && !table.native51
            && table.array.memory().uses_global_allocator()
        {
            self.len -= 1;
            table.hash = self.entries[self.len].take();
        }
    }

    pub(crate) fn recycle(&mut self, table: &mut Table) {
        if self.len == self.entries.len()
            || table.native51
            || !table.array.memory().uses_global_allocator()
            || !table.hash.as_ref().is_some_and(|part| {
                part.entries.allocated_capacity() == 0
                    && part.slots.heap_bytes() == 0
                    && part.unpublished_rows.is_none()
            })
        {
            return;
        }
        let mut part = table.hash.take().expect("eligible keyed allocation");
        part.entries.clear();
        part.slots.clear();
        part.native_dead_keys = 0;
        part.last_free = 0;
        part.may_have_array_keys = false;
        part.next_hash_hint.store(0, Ordering::Relaxed);
        self.entries[self.len] = Some(part);
        self.len += 1;
    }

    pub(crate) fn heap_bytes(&self) -> usize {
        self.len * Unique::<HashPart, HASH_STORAGE_WORDS>::allocation_bytes(&Memory::default())
    }
}

static EMPTY_HASH: HashPart = HashPart {
    entries: Buffer::empty_embeddable_global(),
    slots: HashSlots::empty_global(),
    native_dead_keys: 0,
    last_free: 0,
    may_have_array_keys: false,
    next_hash_hint: AtomicU64::new(0),
    unpublished_rows: None,
};

/// The physical table layout at a parser replay boundary. The VM validates
/// string identities before publishing it in another table.
#[derive(Debug)]
pub(crate) struct ParserTableLayout {
    array: Box<[Value]>,
    entries: Box<[Entry]>,
    slots: Box<[u32]>,
    last_free: u32,
    fields_version: u32,
}

impl ParserTableLayout {
    pub(crate) fn heap_bytes(&self) -> usize {
        std::mem::size_of_val(&*self.array)
            + std::mem::size_of_val(&*self.entries)
            + std::mem::size_of_val(&*self.slots)
    }

    pub(crate) fn string_ids(&self) -> impl Iterator<Item = StringId> + Clone + '_ {
        self.entries.iter().filter_map(Entry::string_key)
    }
}

#[derive(Debug, Default)]
pub(crate) struct Table {
    array: ArrayStorage,
    hash: Option<Unique<HashPart, HASH_STORAGE_WORDS>>,
    native51: bool,
    // Arena identities have a nonzero generation; zero denotes no metatable.
    // The private attachment below uses the same optional-identity encoding.
    metatable: u64,
    // Private embedding state, traced independently of Lua weak-table modes.
    host_state: u64,
    // Counts changes to keyed entries; see `fields_version`.
    fields_version: u32,
    // A raw absence can only be invalidated by making a string key live.
    string_keys_added: u32,
    // Zero invalidates the watch, one is clean, and higher values identify
    // the first dirty block plus two.
    array_watch: u8,
    pub trace: TableTrace,
    // The second block is meaningful only while the first block is dirty.
    array_watch_second: u8,
    // A reader replay can restore this after applying its own events.
    // Mutations between reader boundaries clear it.
    parser_pristine: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum TableTrace {
    #[default]
    Idle,
    Pending(bool, bool),
    Restart,
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<Table>() <= 88);

impl Table {
    pub(crate) fn new_in(memory: Memory) -> Self {
        Self {
            array: ArrayStorage::heap(Buffer::new_in(memory)),
            hash: None,
            native51: false,
            metatable: 0,
            host_state: 0,
            fields_version: 0,
            string_keys_added: 0,
            array_watch: 0,
            trace: TableTrace::Idle,
            array_watch_second: 0,
            parser_pristine: false,
        }
    }
    /// A fresh compatibility argument table whose live values form a
    /// consecutive prefix. Reserve only its actual array extent; the caller
    /// adds the count field after publication through the normal barrier.
    pub(crate) fn with_argument_prefix(values: &[Value]) -> Result<Self, Error> {
        debug_assert!(values.iter().all(|value| *value != Value::Nil));
        if values.is_empty() {
            return Ok(Self::with_inline_record());
        }
        let small = match values {
            [a] => Some(ArrayStorage::Single { values: [*a] }),
            [a, b] => Some(ArrayStorage::Pair { values: [*a, *b] }),
            [a, b, c] => Some(ArrayStorage::Triplet {
                values: [*a, *b, *c],
            }),
            _ => None,
        };
        if let Some(array) = small {
            return Ok(Self {
                array,
                ..Self::default()
            });
        }
        let mut array = Buffer::default();
        array.try_reserve_exact(values.len())?;
        array.extend_from_slice(values);
        Ok(Self::from_literal_array(array, false))
    }

    pub(crate) fn with_inline_record() -> Self {
        Self {
            array: ArrayStorage::Record(None),
            ..Self::default()
        }
    }

    // Used by the batched strong-link constructor. The general empty-table
    // path is kept separate, so no ordinary table creation is changed.
    #[inline(never)]
    pub(crate) fn with_inline_string_field(key: StringId, value: Value) -> Self {
        let present = !matches!(value, Value::Nil);
        Self {
            array: ArrayStorage::Record(present.then(|| Entry::new(Key::String(key), value))),
            hash: None,
            native51: false,
            metatable: 0,
            host_state: 0,
            fields_version: u32::from(present),
            string_keys_added: u32::from(present),
            array_watch: 0,
            trace: TableTrace::Idle,
            array_watch_second: 0,
            parser_pristine: false,
        }
    }

    #[inline]
    fn inline_record(&self) -> Option<&Entry> {
        match &self.array {
            ArrayStorage::Record(entry) => entry.as_ref(),
            _ => None,
        }
    }

    // Exactly one outgoing strong table edge and one interned string key.
    // No weak mode, host state, hash storage or separate array can exist.
    #[inline]
    pub(crate) fn strong_inline_link(&self) -> Option<(StringId, TableId)> {
        if self.metatable != 0 || self.host_state != 0 {
            return None;
        }
        let entry = self.inline_record()?;
        let Value::Table(next) = entry.value else {
            return None;
        };
        Some((StringId(entry.key_bits), next))
    }

    #[inline]
    fn keyed_entries(&self) -> &[Entry] {
        if let Some(part) = &self.hash {
            &part.entries
        } else if let Some(entry) = self.inline_record() {
            std::slice::from_ref(entry)
        } else {
            &[]
        }
    }

    #[inline]
    fn inline_string(&self, key: StringId) -> Value {
        self.inline_record()
            .filter(|entry| entry.key_bits == key.0)
            .map_or(Value::Nil, |entry| entry.value)
    }

    #[cfg(test)]
    pub fn with_capacity(array: usize, records: usize) -> Result<Self, Error> {
        Self::with_capacity_in(array, records, Memory::default())
    }
    pub fn with_capacity_in(array: usize, records: usize, memory: Memory) -> Result<Self, Error> {
        Self::with_capacity_pool(array, records, memory, None)
    }

    pub(crate) fn with_recycled_capacity(
        array: usize,
        records: usize,
        memory: Memory,
        spare: &mut RecycledHashes,
    ) -> Result<Self, Error> {
        Self::with_capacity_pool(array, records, memory, Some(spare))
    }

    fn with_capacity_pool(
        array: usize,
        records: usize,
        memory: Memory,
        spare: Option<&mut RecycledHashes>,
    ) -> Result<Self, Error> {
        let failed = Error::memory;
        let mut table = Self::new_in(memory);
        table
            .array
            .heap_mut()
            .try_reserve_exact(array)
            .map_err(|_| failed())?;
        table.array.heap_mut().resize(array, Value::Nil);
        if records > LUA51_MAX_RECORDS {
            return Err(Error::new(ErrorKind::Runtime, 0, "table overflow"));
        }
        if records != 0 {
            let slots = Self::record_slots(records).ok_or_else(failed)?;
            if let Some(spare) = spare {
                spare.attach(&mut table);
            }
            let part = table.ensure_hash_part()?;
            part.entries
                .try_reserve_exact(records)
                .map_err(|_| failed())?;
            part.slots.try_reserve_exact(slots).map_err(|_| failed())?;
            part.slots.resize(slots, 0);
        }
        Ok(table)
    }

    /// Build an unpublished ordinary table from distinct, non-nil string
    /// fields. Its caller traces the completed table at arena insertion.
    pub(crate) fn with_string_fields(
        fields: &[(StringId, Value)],
        memory: Memory,
        spare: &mut RecycledHashes,
    ) -> Result<Self, Error> {
        let mut table = Self::with_recycled_capacity(0, fields.len(), memory, spare)?;
        for (index, &(name, value)) in fields.iter().enumerate() {
            debug_assert_ne!(value, Value::Nil);
            let key = Key::String(name);
            let hash = key.hash();
            let (slot, existing) = table.slot_hashed(key, hash).expect("reserved hash");
            debug_assert!(existing.is_none());
            table.append_hash_entry(key, value, slot, (index + 1) as u32, hash);
        }
        Ok(table)
    }

    fn record_slots(records: usize) -> Option<usize> {
        (records.checked_mul(4)? / 3 + 1)
            .max(HashSlots::INITIAL)
            .checked_next_power_of_two()
    }

    pub(crate) fn reserve_literal_record_tail(&mut self, key: Value, remaining: usize) {
        let Value::String(key) = key else {
            return;
        };
        let entries = &self.hash_part().entries;
        // Keep some room for writes after the constructor finishes.
        const GRANULARITY: usize = 256;
        let additional = remaining.next_multiple_of(GRANULARITY) + GRANULARITY;
        if !self.native51
            && entries.len() == entries.capacity()
            && additional < entries.len()
            && self
                .slot(Key::String(key))
                .is_some_and(|(_, occupied)| occupied.is_none())
        {
            // Only reserve records. The hash index still grows and rebuilds
            // in the same order as during ordinary field insertion.
            let _ = self.hash_part_mut().entries.try_reserve_exact(additional);
        }
    }

    pub(crate) fn can_reserve_fresh_numeric_hash(&self) -> bool {
        !self.native51
            && self.metatable == 0
            && self.hash.is_none()
            && !matches!(self.array, ArrayStorage::Record(_))
    }

    /// Reserve a fresh hash for a run of distinct keys that cannot enter the
    /// array. Publish the part only after both allocations succeed.
    #[inline(never)]
    pub(crate) fn reserve_fresh_numeric_hash(&mut self, mut records: usize, growth: usize) -> bool {
        debug_assert!(self.can_reserve_fresh_numeric_hash());
        let memory = self.array.memory();
        let header = Unique::<HashPart, HASH_STORAGE_WORDS>::allocation_bytes(memory);
        loop {
            let Some(slots) = Self::record_slots(records) else {
                return false;
            };
            let bytes = header + records * size_of::<Entry>() + slots * size_of::<u32>();
            if bytes <= growth {
                break;
            }
            // A partial reservation resumes the ordinary power-of-two growth.
            records = records.next_power_of_two() / 2;
            if records < 32 {
                return false;
            }
        }
        let Ok(prepared) = Self::with_capacity_in(0, records, memory.clone()) else {
            return false;
        };
        self.hash = prepared.hash;
        true
    }
    pub(crate) fn with_scalar_array(
        scalars: &[Value],
        array: usize,
        native51: bool,
        memory: Memory,
    ) -> Result<Self, Error> {
        let mut table = Self::new_in(memory);
        let slots = table.array.heap_mut();
        slots.try_reserve_exact(array.max(scalars.len()))?;
        slots.extend_from_slice(scalars);
        slots.resize(array.max(scalars.len()), Value::Nil);
        table.native51 = native51;
        table.fields_version = u32::from(native51);
        Ok(table)
    }
    /// Copy the storage of a fresh table built entirely from bound constants.
    pub(crate) fn copy_literal(&self) -> Result<Self, Error> {
        fn copy<T: Copy>(values: &[T], memory: &Memory) -> Result<Buffer<T>, Error> {
            let mut buffer = Buffer::new_in(memory.clone());
            buffer.try_reserve_exact(values.len())?;
            buffer.extend_from_slice(values);
            Ok(buffer)
        }

        debug_assert!(self.metatable().is_none() && self.host_state().is_none());
        let memory = self.array.memory();
        let array = match &self.array {
            ArrayStorage::Record(entry) => ArrayStorage::Record(*entry),
            ArrayStorage::Single { values } => ArrayStorage::Single { values: *values },
            ArrayStorage::Pair { values } => ArrayStorage::Pair { values: *values },
            ArrayStorage::RepeatedString { value, len } => ArrayStorage::RepeatedString {
                value: *value,
                len: *len,
            },
            ArrayStorage::Scalars(ScalarArray::Values(values)) => {
                ArrayStorage::Scalars(ScalarArray::Values(copy(values, memory)?))
            }
            ArrayStorage::Scalars(ScalarArray::Fractions(array)) => {
                ArrayStorage::Scalars(ScalarArray::Fractions(Fractions {
                    values: copy(&array.values, memory)?,
                    divisor: array.divisor,
                }))
            }
            _ => ArrayStorage::heap(copy(self.array.wide(), memory)?),
        };
        let hash = if let Some(part) = &self.hash {
            debug_assert!(part.unpublished_rows.is_none());
            let mut copy_slots = HashSlots::new_in(memory.clone());
            let inline = memory.uses_global_allocator() && part.slots.len() <= HashSlots::INITIAL;
            if !inline {
                copy_slots.try_reserve_exact(part.slots.len())?;
                copy_slots.extend_from_slice(&part.slots);
            }
            let mut copy = HashPart {
                entries: Buffer::new_embeddable_in(memory.clone()),
                slots: copy_slots,
                native_dead_keys: part.native_dead_keys,
                last_free: part.last_free,
                may_have_array_keys: part.may_have_array_keys,
                next_hash_hint: AtomicU64::new(part.next_hash_hint.load(Ordering::Relaxed)),
                unpublished_rows: None,
            }
            .allocate(memory.clone())?;
            copy.entries.try_reserve_exact(part.entries.len())?;
            copy.entries.extend_from_slice(&part.entries);
            if inline {
                copy.slots.extend_from_slice(&part.slots);
            }
            Some(copy)
        } else {
            None
        };
        Ok(Self {
            array,
            hash,
            native51: self.native51,
            fields_version: self.fields_version,
            string_keys_added: self.string_keys_added,
            ..Self::default()
        })
    }

    pub(crate) fn from_literal_array(values: Buffer<Value>, native51: bool) -> Self {
        Self {
            array: ArrayStorage::heap(values),
            native51,
            fields_version: u32::from(native51),
            ..Self::default()
        }
    }

    pub(crate) fn with_dense_sequence(len: usize, native51: bool, memory: Memory) -> Option<Self> {
        Some(Self {
            array: ArrayStorage::SharedScalars {
                memory,
                values: ARRAY_SEQUENCE.get(..len)?,
                sorted: true,
            },
            native51,
            fields_version: u32::from(native51),
            ..Self::default()
        })
    }
    // Fresh native tables retain distinct identities while their common
    // scalar values can share immutable storage until the first write.
    pub(crate) fn with_shared_number_array(numbers: &[f64], memory: &Memory) -> Option<Self> {
        const ZERO: u64 = 0.0f64.to_bits();
        const ONE: u64 = 1.0f64.to_bits();
        static ZEROS: [Value; 4] = [Value::Number(0.); 4];
        static ONES: [Value; 4] = [Value::Number(1.); 4];
        static QUATERNION: [Value; 4] = [ZEROS[0], ZEROS[0], ZEROS[0], ONES[0]];
        static TRANSPARENT_WHITE: [Value; 4] = [ONES[0], ONES[0], ONES[0], ZEROS[0]];
        let numbers: &[f64; 4] = numbers.try_into().ok()?;
        let (values, sorted) = match numbers.map(f64::to_bits) {
            [ZERO, ZERO, ZERO, ZERO] => (&ZEROS, true),
            [ONE, ONE, ONE, ONE] => (&ONES, true),
            [ZERO, ZERO, ZERO, ONE] => (&QUATERNION, true),
            [ONE, ONE, ONE, ZERO] => (&TRANSPARENT_WHITE, false),
            _ => return None,
        };
        Some(Self {
            array: ArrayStorage::SharedScalars {
                memory: memory.clone(),
                values,
                sorted,
            },
            native51: true,
            fields_version: 1,
            ..Self::default()
        })
    }

    #[inline]
    fn hash_part(&self) -> &HashPart {
        self.hash.as_deref().unwrap_or(&EMPTY_HASH)
    }

    #[inline]
    fn hash_part_mut(&mut self) -> &mut HashPart {
        self.hash.as_deref_mut().expect("keyed table storage")
    }

    // Do not publish the split layout until its entry and index are ready.
    // The original entry, including a deleted key used as a next() cursor,
    // retains its position when a second key or an array is introduced.
    #[cold]
    #[inline(never)]
    fn materialize_inline_record(&mut self) -> Result<(), Error> {
        let ArrayStorage::Record(entry) = self.array else {
            return Ok(());
        };
        debug_assert!(self.hash.is_none() && !self.native51);
        if let Some(entry) = entry {
            let memory = Memory::default();
            let mut part = HashPart {
                entries: Buffer::new_embeddable_in(memory.clone()),
                slots: HashSlots::new_in(memory.clone()),
                native_dead_keys: 0,
                last_free: 0,
                may_have_array_keys: false,
                next_hash_hint: AtomicU64::new(1),
                unpublished_rows: None,
            }
            .allocate(memory)?;
            part.entries.try_reserve_exact(1)?;
            part.slots.try_reserve_exact(HashSlots::INITIAL)?;
            part.slots.resize(HashSlots::INITIAL, 0);
            let hash = entry.hash();
            part.slots[hash & (HashSlots::INITIAL - 1)] =
                1 | Self::slot_tag(HashSlots::INITIAL, hash).0;
            part.entries.push(entry);
            self.hash = Some(part);
        }
        self.array = ArrayStorage::default();
        Ok(())
    }

    fn ensure_hash_part(&mut self) -> Result<&mut HashPart, Error> {
        if matches!(self.array, ArrayStorage::Record(_)) {
            self.materialize_inline_record()?;
        }
        if self.hash.is_none() {
            let memory = self.array.memory().clone();
            let part = HashPart {
                entries: Buffer::new_embeddable_in(memory.clone()),
                slots: HashSlots::new_in(memory.clone()),
                native_dead_keys: 0,
                last_free: 0,
                may_have_array_keys: false,
                next_hash_hint: AtomicU64::new(0),
                unpublished_rows: None,
            };
            self.hash = Some(part.allocate(memory)?);
        }
        Ok(self.hash_part_mut())
    }

    // Only the VM's fresh number-row constructor may register a root. A
    // Lua-visible read freezes that graph even when the script drops its alias.
    pub(crate) fn register_unpublished_rows(
        &mut self,
        key: StringId,
        root: TableId,
        kind: NumberRows,
        version: u64,
    ) -> Result<(), Error> {
        let watch = UnpublishedRows {
            key,
            root,
            observed: AtomicBool::new(false),
            version,
        };
        let memory = self.array.memory().clone();
        let part = self.ensure_hash_part()?;
        if part.unpublished_rows.is_none() {
            part.unpublished_rows = Some(Unique::try_new_in(UnpublishedFields::default(), memory)?);
        }
        let fields = part.unpublished_rows.as_mut().unwrap();
        match kind {
            NumberRows::Triplets => fields.triplets = Some(watch),
            NumberRows::Nested => fields.nested = Some(watch),
        }
        Ok(())
    }

    pub(crate) fn unpublished_rows_version(
        &self,
        key: StringId,
        kind: NumberRows,
    ) -> Option<(TableId, u64)> {
        let fields = self.hash.as_ref()?.unpublished_rows.as_ref()?;
        let watch = match kind {
            NumberRows::Triplets => fields.triplets.as_ref(),
            NumberRows::Nested => fields.nested.as_ref(),
        }?;
        if key != watch.key || !watch.unread() || self.metatable().is_some() {
            return None;
        }
        let (_, index) = self.slot(Key::String(key))?;
        let entry = &self.hash_part().entries[index?];
        (entry.value == Value::Table(watch.root)).then_some((watch.root, watch.version))
    }

    pub(crate) fn unpublished_rows(&self, key: StringId, kind: NumberRows) -> Option<TableId> {
        self.unpublished_rows_version(key, kind)
            .map(|(root, _)| root)
    }

    pub(crate) fn set_unpublished_rows_version(&mut self, kind: NumberRows, version: u64) {
        let Some(fields) = self
            .hash
            .as_mut()
            .and_then(|part| part.unpublished_rows.as_mut())
        else {
            return;
        };
        let watch = match kind {
            NumberRows::Triplets => fields.triplets.as_mut(),
            NumberRows::Nested => fields.nested.as_mut(),
        };
        if let Some(watch) = watch {
            watch.version = version;
        }
    }

    pub(crate) fn unread_unpublished_rows(
        &self,
        kind: NumberRows,
    ) -> Option<(StringId, TableId, u64)> {
        let fields = self.hash.as_ref()?.unpublished_rows.as_ref()?;
        let watch = match kind {
            NumberRows::Triplets => fields.triplets.as_ref(),
            NumberRows::Nested => fields.nested.as_ref(),
        }?;
        if !watch.unread() || self.metatable().is_some() {
            return None;
        }
        let (_, index) = self.slot(Key::String(watch.key))?;
        let entry = &self.hash_part().entries[index?];
        (entry.value == Value::Table(watch.root)).then_some((watch.key, watch.root, watch.version))
    }

    #[inline]
    pub(crate) fn array_len_raw(&self) -> usize {
        self.array.len()
    }

    pub(crate) fn visit_live_entries_skipping(
        &self,
        skip_a: Option<StringId>,
        skip_b: Option<StringId>,
        mut visit: impl FnMut(Value, Value),
    ) -> usize {
        let mut array_entries = 0usize;
        if let ArrayStorage::Record(entry) = &self.array {
            if let Some(entry) = entry
                && entry.value != Value::Nil
            {
                let key = entry.string_key();
                if key.is_none() || (key != skip_a && key != skip_b) {
                    visit(entry.key_value(), entry.value);
                }
            }
        } else if let Some(values) = self.array_values() {
            for (index, &value) in values.iter().enumerate() {
                if value != Value::Nil {
                    array_entries += 1;
                    visit(Value::Number((index + 1) as f64), value);
                }
            }
        } else {
            for index in 0..self.array.len() {
                if let Some(value) = self.array.get(index)
                    && value != Value::Nil
                {
                    array_entries += 1;
                    visit(Value::Number((index + 1) as f64), value);
                }
            }
        }
        if let Some(part) = &self.hash {
            if let Some(range) = part.identity_range() {
                for (k, v) in range.pairs() {
                    visit(k, v);
                }
            }
            for entry in part.entries.iter() {
                if entry.value != Value::Nil {
                    let key = entry.string_key();
                    if key.is_some() && (key == skip_a || key == skip_b) {
                        continue;
                    }
                    visit(entry.key_value(), entry.value);
                }
            }
        }
        array_entries
    }

    pub(crate) fn live_entry_count_skipping(
        &self,
        skip_a: Option<StringId>,
        skip_b: Option<StringId>,
    ) -> usize {
        let mut count = 0usize;
        if let ArrayStorage::Record(entry) = &self.array {
            if let Some(entry) = entry
                && entry.value != Value::Nil
            {
                let key = entry.string_key();
                if key.is_none() || (key != skip_a && key != skip_b) {
                    count += 1;
                }
            }
        } else if let Some(values) = self.array_values() {
            for &value in values {
                if value != Value::Nil {
                    count += 1;
                }
            }
        } else {
            for index in 0..self.array.len() {
                if let Some(value) = self.array.get(index)
                    && value != Value::Nil
                {
                    count += 1;
                }
            }
        }
        if let Some(part) = &self.hash {
            if let Some(range) = part.identity_range() {
                count += range.len();
            }
            for entry in part.entries.iter() {
                if entry.value != Value::Nil {
                    let key = entry.string_key();
                    if key.is_some() && (key == skip_a || key == skip_b) {
                        continue;
                    }
                    count += 1;
                }
            }
        }
        count
    }

    pub(crate) fn array_matches_prefix(&self, expected: &[(Value, Value)]) -> bool {
        let mut pos = 0usize;
        if let Some(values) = self.array_values() {
            for (index, &value) in values.iter().enumerate() {
                if value == Value::Nil {
                    continue;
                }
                let Some(&(exp_k, exp_v)) = expected.get(pos) else {
                    return false;
                };
                if !same_value_bits(exp_k, Value::Number((index + 1) as f64))
                    || !same_value_bits(exp_v, value)
                {
                    return false;
                }
                pos += 1;
            }
        } else {
            for index in 0..self.array.len() {
                let Some(value) = self.array.get(index) else {
                    continue;
                };
                if value == Value::Nil {
                    continue;
                }
                let Some(&(exp_k, exp_v)) = expected.get(pos) else {
                    return false;
                };
                if !same_value_bits(exp_k, Value::Number((index + 1) as f64))
                    || !same_value_bits(exp_v, value)
                {
                    return false;
                }
                pos += 1;
            }
        }
        pos == expected.len()
    }

    pub(crate) fn try_extend_dense_array(
        &mut self,
        start_index: usize,
        values: &[Value],
    ) -> Result<bool, Error> {
        if values.is_empty() {
            return Ok(true);
        }
        if self.hash.is_some() || matches!(self.array, ArrayStorage::Record(_)) {
            return Ok(false);
        }
        let Some(start) = start_index.checked_sub(1) else {
            return Ok(false);
        };
        let Some(end) = start.checked_add(values.len()) else {
            return Ok(false);
        };
        if end > LUA51_MAX_ARRAY {
            return Ok(false);
        }
        if !matches!(self.array, ArrayStorage::Heap { .. }) {
            self.array.expand(end)?;
        }
        let arr = self.array.heap_mut();
        let grew = arr.len() < end;
        if grew {
            if arr.capacity() < end {
                arr.try_reserve_exact(end - arr.len())
                    .map_err(|_| Error::memory())?;
            }
            arr.resize(end, Value::Nil);
        }
        arr[start..end].copy_from_slice(values);
        self.invalidate_trace();
        self.touch_array();
        if grew {
            self.touch_fields();
        }
        Ok(true)
    }

    pub(crate) fn visit_live_positive_u32_entries(&self, mut visit: impl FnMut(u32, Value)) {
        if let Some(values) = self.array_values() {
            for (index, &value) in values.iter().enumerate() {
                if value != Value::Nil {
                    visit((index + 1) as u32, value);
                }
            }
        } else {
            for index in 0..self.array.len() {
                if let Some(value) = self.array.get(index)
                    && value != Value::Nil
                {
                    visit((index + 1) as u32, value);
                }
            }
        }
        if let Some(part) = &self.hash {
            for entry in part.entries.iter() {
                if entry.value != Value::Nil
                    && let Value::Number(number) = entry.key_value()
                {
                    let index = number as u32;
                    if f64::from(index) == number && index >= 1 {
                        visit(index, entry.value);
                    }
                }
            }
        }
    }

    pub fn metatable(&self) -> Option<TableId> {
        (self.metatable != 0).then_some(TableId(self.metatable))
    }
    pub fn set_metatable(&mut self, table: Option<TableId>) {
        self.parser_pristine = false;
        self.metatable = table.map_or(0, |id| id.0);
    }
    pub fn host_state(&self) -> Option<TableId> {
        (self.host_state != 0).then_some(TableId(self.host_state))
    }
    pub fn set_host_state(&mut self, table: Option<TableId>) {
        self.parser_pristine = false;
        self.host_state = table.map_or(0, |id| id.0);
    }
    /// A counter that changes whenever an entry outside the array part is
    /// added, replaced or removed. While it is unchanged, a raw read of any
    /// string key returns what it returned before.
    #[inline]
    pub fn fields_version(&self) -> u32 {
        self.fields_version
    }
    pub(crate) fn string_keys_added(&self) -> u32 {
        self.string_keys_added
    }
    #[inline]
    fn note_string_key_added(&mut self) {
        self.string_keys_added = self.string_keys_added.saturating_add(1);
    }
    #[inline]
    fn touch_fields(&mut self) {
        self.advance_fields_version(1);
    }
    pub(crate) fn advance_fields_version(&mut self, writes: u32) {
        self.parser_pristine = false;
        self.fields_version = self.fields_version.wrapping_add(writes);
    }
    pub(crate) fn array_change(&self) -> ArrayChange {
        match self.array_watch {
            0 => ArrayChange::Unwatched,
            1 => ArrayChange::Clean,
            first => {
                let second = self.array_watch_second;
                ArrayChange::Dirty {
                    blocks: [
                        usize::from(first - 2),
                        usize::from(second.saturating_sub(2)),
                    ],
                    len: 1 + usize::from(second != 0),
                }
            }
        }
    }
    pub(crate) fn watch_array(&mut self) {
        self.array_watch = 1;
        self.array_watch_second = 0;
    }
    #[inline]
    fn touch_array(&mut self) {
        self.parser_pristine = false;
        self.array_watch = 0;
    }
    #[inline]
    fn touch_array_at(&mut self, index: usize) {
        self.parser_pristine = false;
        let first = self.array_watch;
        if first != 0 {
            let Ok(block) = u8::try_from(index / ARRAY_WATCH_BLOCK + 2) else {
                self.touch_array();
                return;
            };
            if first == 1 {
                self.array_watch = block;
            } else if first != block {
                let second = self.array_watch_second;
                if second == 0 {
                    self.array_watch_second = block;
                } else if second != block {
                    self.touch_array();
                }
            }
        }
    }
    pub fn heap_bytes(&self) -> usize {
        self.array.heap_bytes()
            + self.hash.as_ref().map_or(0, |part| {
                part.heap_bytes()
                    + part.entries.allocated_capacity() * size_of::<Entry>()
                    + part.slots.heap_bytes()
                    + usize::from(part.unpublished_rows.is_some()) * size_of::<UnpublishedFields>()
            })
    }
    pub(crate) fn parser_pristine(&self) -> bool {
        self.parser_pristine
    }

    pub(crate) fn mark_parser_pristine(&mut self) {
        self.parser_pristine = true;
    }

    pub(crate) fn clear_parser_pristine(&mut self) {
        self.parser_pristine = false;
    }

    pub(crate) fn capture_parser_layout(&self, limit: usize) -> Option<ParserTableLayout> {
        let part = self.hash_part();
        if part.identity_range().is_some() || matches!(self.array, ArrayStorage::Record(_)) {
            return None;
        }
        let array = self.array.as_values()?;
        let bytes = size_of_val(array) + size_of_val(&*part.entries) + size_of_val(&*part.slots);
        if bytes > limit
            || !array.iter().copied().all(array_scalar)
            || !part.entries.iter().all(|entry| {
                matches!(
                    entry.key(),
                    Key::Vacant | Key::Boolean(_) | Key::Number(_) | Key::String(_)
                ) && array_scalar(entry.value)
            })
        {
            return None;
        }
        Some(ParserTableLayout {
            array: array.try_boxed().ok()?,
            entries: part.entries.try_boxed().ok()?,
            slots: part.slots.try_boxed().ok()?,
            last_free: part.last_free,
            fields_version: self.fields_version,
        })
    }

    pub(crate) fn install_parser_layout(
        &mut self,
        layout: &ParserTableLayout,
    ) -> Result<(), Error> {
        debug_assert!(self.parser_pristine);
        self.materialize_inline_record()?;
        if self.array.is_inline_list() || matches!(self.array, ArrayStorage::RepeatedString { .. })
        {
            self.array.expand(layout.array.len())?;
        }
        // If a reservation fails, the original contents remain available
        // for ordinary replay. Commit only after all storage is ready.
        let array = self.array.heap_mut();
        array.try_reserve(layout.array.len().saturating_sub(array.len()))?;
        if !layout.slots.is_empty() {
            let part = self.ensure_hash_part()?;
            part.entries
                .try_reserve(layout.entries.len().saturating_sub(part.entries.len()))?;
            part.slots
                .try_reserve(layout.slots.len().saturating_sub(part.slots.len()))?;
            part.entries.clear();
            part.entries.extend_from_slice(&layout.entries);
            part.may_have_array_keys = part.entries.iter().any(HashPart::array_key);
            part.slots.clear();
            part.slots.extend_from_slice(&layout.slots);
            part.last_free = layout.last_free;
            part.native_dead_keys = 0;
            part.next_hash_hint.store(0, Ordering::Relaxed);
        } else {
            self.hash = None;
        }
        let array = self.array.heap_mut();
        array.clear();
        array.extend_from_slice(&layout.array);
        self.fields_version = layout.fields_version;
        self.note_string_key_added();
        self.invalidate_trace();
        self.touch_array();
        self.mark_parser_pristine();
        Ok(())
    }
    pub fn pairs(&self) -> impl Iterator<Item = (Value, Value)> + '_ {
        self.array
            .iter()
            .enumerate()
            .filter(|(_, v)| *v != Value::Nil)
            .map(|(i, v)| (Value::Number((i + 1) as f64), v))
            .chain(
                self.hash_part()
                    .identity_range()
                    .into_iter()
                    .flat_map(|range| range.pairs()),
            )
            .chain(
                self.keyed_entries()
                    .iter()
                    .filter(|e| e.value != Value::Nil)
                    .map(|e| (e.key_value(), e.value)),
            )
    }
    pub(crate) fn small_strong_trace(&self, budget: usize) -> Option<(&[Value], &[Entry])> {
        let hash = self.hash_part();
        let entries = self.keyed_entries();
        let (array, trace_len) = match &self.array {
            ArrayStorage::RepeatedString { value, .. } => (std::slice::from_ref(value), 1),
            _ => (self.array.as_values().unwrap_or(&[]), self.array.len()),
        };
        (self.metatable == 0
            && self.host_state == 0
            && !hash.has_native_dead_keys()
            && trace_len + entries.len() <= budget)
            .then_some((array, entries))
    }

    /// Return array values and hash entries at their physical offsets.
    /// Holes and tombstones still count toward the budget.
    /// The low cursor bit selects array/hash storage; the other bits are an index.
    pub fn trace_slice(&self, cursor: usize, budget: usize) -> (Option<usize>, &[Value], &[Entry]) {
        let keyed = self.keyed_entries();
        let start = cursor >> 1;
        let (array, entries, next) = if cursor & 1 == 0 {
            let end = start.saturating_add(budget).min(self.array.len());
            let hash_end = if end == self.array.len() {
                budget.saturating_sub(end - start).min(keyed.len())
            } else {
                0
            };
            let next = if end < self.array.len() {
                Some(end << 1)
            } else {
                (hash_end < keyed.len()).then_some((hash_end << 1) | 1)
            };
            (
                match &self.array {
                    ArrayStorage::RepeatedString { value, .. } if start < end => {
                        std::slice::from_ref(value)
                    }
                    _ => self
                        .array
                        .as_values()
                        .map_or(&[][..], |array| &array[start..end]),
                },
                &keyed[..hash_end],
                next,
            )
        } else {
            let end = start.saturating_add(budget).min(keyed.len());
            (
                &[][..],
                &keyed[start..end],
                (end < keyed.len()).then_some((end << 1) | 1),
            )
        };
        (next, array, entries)
    }
    fn invalidate_trace(&mut self) {
        if self.trace != TableTrace::Idle {
            self.trace = TableTrace::Restart;
        }
    }
    // The tag an entry of this hash carries in its slot word, and the mask
    // that selects the entry index from a word.
    #[inline]
    fn slot_tag(slots: usize, hash: usize) -> (u32, u32) {
        if slots <= TAGGED_SLOTS {
            // Slot selection uses fewer than `INDEX_BITS` low hash bits here,
            // so the bits from `INDEX_BITS` up are independent of the slot.
            (((hash >> INDEX_BITS) as u32) << INDEX_BITS, INDEX_MASK)
        } else {
            (0, u32::MAX)
        }
    }
    fn slot(&self, key: Key) -> Option<(usize, Option<usize>)> {
        if self.hash_part().slots.is_empty() {
            return None;
        }
        self.slot_hashed(key, key.hash())
    }
    fn slot_hashed(&self, key: Key, hash: usize) -> Option<(usize, Option<usize>)> {
        let Some(part) = &self.hash else {
            return None;
        };
        let mask = part.slots.len().checked_sub(1)?;
        let (tag, index) = Self::slot_tag(part.slots.len(), hash);
        let (bits, kind) = key.identity();
        let mut slot = hash & mask;
        loop {
            let word = part.slots[slot];
            if word == 0 {
                return Some((slot, None));
            }
            if word & !index == tag {
                let entry = (word & index) as usize - 1;
                if part.entries[entry].matches_key(bits, kind) {
                    return Some((slot, Some(entry)));
                }
            }
            slot = (slot + 1) & mask;
        }
    }
    // All storage was reserved before tombstones or traversal positions change.
    #[cold]
    #[inline(never)]
    fn rebuild(&mut self, slots: usize, live: usize) {
        if live < self.hash_part().entries.len() {
            self.hash_part_mut()
                .entries
                .retain(|entry| entry.value != Value::Nil);
            self.invalidate_trace();
        }
        let part = self.hash_part_mut();
        part.slots.resize(slots, 0);
        part.slots.fill(0);
        part.may_have_array_keys = false;
        for (i, entry) in part.entries.iter().enumerate() {
            part.may_have_array_keys |= HashPart::array_key(entry);
            let hash = entry.hash();
            let mut slot = hash & (part.slots.len() - 1);
            while part.slots[slot] != 0 {
                slot = (slot + 1) & (part.slots.len() - 1);
            }
            let index = u32::try_from(i + 1).expect("Lua table exhausted addressable entries");
            part.slots[slot] = index | Self::slot_tag(slots, hash).0;
        }
    }
    pub(crate) fn is_scalar_array_only(&self) -> bool {
        self.keyed_entries().is_empty()
            && (matches!(self.array, ArrayStorage::SharedScalars { .. })
                || (self.array.len() <= 4 && self.array.iter().all(array_scalar)))
    }

    pub(crate) fn array_values(&self) -> Option<&[Value]> {
        self.array.as_values()
    }

    pub(crate) fn copy_array_values(&self) -> Result<Buffer<Value>, Error> {
        let mut values = Buffer::new_in(self.array.memory().clone());
        values.try_reserve_exact(self.array.len())?;
        values.extend_with(self.array.len(), |index| {
            self.array.get(index).expect("live array slot")
        });
        Ok(values)
    }

    // Callers only use this with fresh or unread scalar arrays.
    pub(crate) fn initialize_number_array(&mut self, values: &[f64]) {
        debug_assert_eq!(self.array.len(), values.len());
        for (slot, &number) in self.array.wide_mut().iter_mut().zip(values) {
            *slot = Value::Number(number);
        }
    }

    // The caller proved that Lua has never received the row or its owner array.
    pub(crate) fn overwrite_private_triplet(&mut self, numbers: [f64; 3]) -> bool {
        let ArrayStorage::Triplet { values, .. } = &mut self.array else {
            return false;
        };
        *values = numbers.map(Value::Number);
        true
    }

    fn take_hash(&mut self, key: Key) -> Option<Value> {
        let (_, Some(i)) = self.slot(key)? else {
            return None;
        };
        let old = std::mem::replace(&mut self.hash_part_mut().entries[i].value, Value::Nil);
        if old != Value::Nil {
            self.invalidate_trace();
            self.touch_fields();
        }
        (old != Value::Nil).then_some(old)
    }
    // Equal finite numbers have identical bits after excluding negative zero,
    // so an unstable numeric sort cannot expose a changed tie permutation.
    pub(crate) fn can_sort_scalars(&self, len: usize, numbers: bool) -> bool {
        if self.metatable().is_some()
            || matches!(
                self.array,
                ArrayStorage::SharedScalars { .. } | ArrayStorage::RepeatedString { .. }
            )
        {
            return false;
        }
        if let ArrayStorage::Scalars(ScalarArray::Values(values)) = &self.array {
            return values
                .get(..len)
                .is_some_and(|values| !numbers || values.iter().all(|value| value.number()));
        }
        if let ArrayStorage::Scalars(ScalarArray::Fractions(array)) = &self.array {
            return array
                .values
                .get(..len)
                .is_some_and(|values| !numbers || values.iter().copied().all(Fractions::number));
        }
        self.array.wide().get(..len).is_some_and(|values| {
            values.iter().all(|value| match value {
                Value::Number(_) => true,
                Value::Boolean(_) | Value::Nil => !numbers,
                _ => false,
            })
        })
    }

    pub(crate) fn sort_scalars(
        &mut self,
        len: usize,
        after: Value,
        before: Value,
        identical_is_noop: bool,
        less: impl FnMut(Value, Value) -> bool,
    ) -> Result<(), sort::Failure> {
        self.touch_array();
        if let ArrayStorage::Scalars(ScalarArray::Values(values)) = &mut self.array {
            let values = &mut values[..len];
            if identical_is_noop
                && values
                    .split_first()
                    .is_none_or(|(first, rest)| rest.iter().all(|value| value == first))
            {
                return Ok(());
            }
            return sort::scalar_with(values, after, before, Scalar::value, less);
        }
        if let ArrayStorage::Scalars(ScalarArray::Fractions(array)) = &mut self.array {
            let values = &mut array.values[..len];
            if identical_is_noop
                && values
                    .split_first()
                    .is_none_or(|(first, rest)| rest.iter().all(|value| value == first))
            {
                return Ok(());
            }
            let divisor = array.divisor;
            return sort::scalar_with(
                values,
                after,
                before,
                |code| Fractions::value(code, divisor),
                less,
            );
        }
        let values = &mut self.array.wide_mut()[..len];
        if identical_is_noop
            && values.split_first().is_none_or(|(first, rest)| {
                rest.iter().all(|value| match (*first, *value) {
                    (Value::Number(a), Value::Number(b)) => a.to_bits() == b.to_bits(),
                    (a, b) => a == b,
                })
            })
        {
            return Ok(());
        }
        sort::scalar(values, after, before, less)
    }
    pub(crate) fn sort_finite_numbers(&mut self, len: usize) -> bool {
        if matches!(self.array, ArrayStorage::RepeatedString { .. }) {
            return false;
        }
        if let ArrayStorage::SharedScalars { values, sorted, .. } = &self.array {
            return *sorted && len <= values.len();
        }
        if let ArrayStorage::Scalars(ScalarArray::Fractions(array)) = &mut self.array {
            let Some(values) = array.values.get_mut(..len) else {
                return false;
            };
            if !values.iter().copied().all(Fractions::number) {
                return false;
            }
            // Every value has the same positive divisor, so numerator order
            // is value order and equal numerators have identical Lua bits.
            values.sort_unstable();
            self.touch_array();
            return true;
        }
        if let ArrayStorage::Scalars(ScalarArray::Values(values)) = &self.array {
            let Some(values) = values.get(..len) else {
                return false;
            };
            if !values
                .iter()
                .all(|value| f64::from_bits(value.0).is_finite() && value.0 != (-0.0_f64).to_bits())
            {
                return false;
            }
            self.touch_array();
            let ArrayStorage::Scalars(ScalarArray::Values(values)) = &mut self.array else {
                unreachable!("validated compact array");
            };
            values[..len]
                .sort_unstable_by(|a, b| f64::from_bits(a.0).total_cmp(&f64::from_bits(b.0)));
            return true;
        }
        let Some(values) = self.array.wide().get(..len) else {
            return false;
        };
        if !values.iter().all(|value| {
            matches!(value, Value::Number(n)
            if n.is_finite() && (*n != 0.0 || !n.is_sign_negative()))
        }) {
            return false;
        }
        self.touch_array();
        self.array.wide_mut()[..len].sort_unstable_by(|left, right| {
            let (Value::Number(a), Value::Number(b)) = (*left, *right) else {
                unreachable!("validated numeric array")
            };
            a.partial_cmp(&b).unwrap_or(std::cmp::Ordering::Equal)
        });
        true
    }
    pub fn get(&self, key: Value) -> Value {
        if let Some(i) = array_index(key)
            && let Some(value) = self.array.get(i)
        {
            return value;
        }
        let Some(key) = Key::from_value(key) else {
            return Value::Nil;
        };
        self.get_key(key)
    }
    #[inline]
    pub(crate) fn get_integer(&self, index: i64) -> Value {
        // Array keys use the same one-based u32 range as array_index.
        let offset = (index as u64).wrapping_sub(1);
        if offset < u64::from(u32::MAX)
            && let Some(value) = self.array.get(offset as usize)
        {
            return value;
        }
        self.get_key(Key::Number((index as f64).to_bits()))
    }

    /// Check an exact integer run against the shared array and adjacent hash
    /// records. The caller can use ordinary lookups if the run has other storage.
    #[inline(never)]
    pub(crate) fn matches_integer_identity(
        &self,
        mut first: i64,
        step: i64,
        mut count: usize,
    ) -> bool {
        debug_assert!(step != 0 && count != 0);
        if first > 0 {
            let len = match &self.array {
                ArrayStorage::SharedScalars { values, .. }
                    if values.as_ptr() == ARRAY_SEQUENCE.as_ptr() =>
                {
                    values.len()
                }
                ArrayStorage::Heap {
                    values,
                    is_sequence: true,
                } => values.len(),
                _ => return false,
            } as i64;
            if first > len {
                return false;
            }
            let steps_in_array = if step > 0 {
                (len - first) / step
            } else {
                (first - 1) / -step
            };
            let covered = count.min(steps_in_array as usize + 1);
            if covered == count {
                return true;
            }
            first += (covered as i64) * step;
            count -= covered;
        }
        if first > 0 || first + (count as i64 - 1) * step > 0 {
            return false;
        }
        let Some(part) = &self.hash else {
            return false;
        };
        if let Some(range) = part.identity_range()
            && range.contains(first)
            && range.contains(first + (count as i64 - 1) * step)
        {
            return true;
        }
        let Some((_, Some(index))) = self.slot(Key::Number((first as f64).to_bits())) else {
            return false;
        };
        let Some(entries) = part.entries.get(index..).and_then(|tail| tail.get(..count)) else {
            return false;
        };
        for entry in entries {
            let number = first as f64;
            if !entry.matches_key(number.to_bits(), 2) || entry.value != Value::Number(number) {
                return false;
            }
            first += step;
        }
        true
    }

    /// Return the inclusive range of one-based indices when it fits in the array.
    pub(crate) fn array_slice(&self, first: i64, last: i64) -> Option<&[Value]> {
        self.array.as_values()?.get(array_range(first, last)?)
    }

    pub(crate) fn clear_array_slots(&mut self, start: usize, mut mask: u64) {
        self.touch_array();
        if mask == 0 {
            return;
        }
        let array = self.array.wide_mut();
        if mask == u64::MAX {
            array[start..start + 64].fill(Value::Nil);
            return;
        }
        while mask != 0 {
            let index = start + mask.trailing_zeros() as usize;
            array[index] = Value::Nil;
            mask &= mask - 1;
        }
    }
    /// Insert at the start of a scalar array range or remove its first value.
    /// Existing scalar slots can be overwritten without allocation or GC work.
    pub(crate) fn shift_scalar_array(
        &mut self,
        first: i64,
        last: i64,
        insert: Option<Value>,
    ) -> Option<Value> {
        if matches!(
            self.array,
            ArrayStorage::SharedScalars { .. }
                | ArrayStorage::Scalars(_)
                | ArrayStorage::RepeatedString { .. }
        ) {
            return None;
        }
        let array = self.array.wide_mut().get_mut(array_range(first, last)?)?;
        let previous = *array.first()?;
        if insert.is_some_and(|value| !array_scalar(value))
            || !array.iter().copied().all(array_scalar)
        {
            return None;
        }
        let end = array.len() - 1;
        if let Some(value) = insert {
            array.copy_within(..end, 1);
            array[0] = value;
        } else {
            array.copy_within(1.., 0);
            array[end] = Value::Nil;
        }
        self.touch_array();
        Some(previous)
    }
    /// String keys are already interned; field access need not classify them
    /// as a possible array index or reconstruct a generic Lua table key.
    #[inline]
    pub(crate) fn get_string(&self, key: StringId) -> Value {
        let Some(part) = &self.hash else {
            return self.inline_string(key);
        };
        Self::string_index(part, key)
            .map_or(Value::Nil, |index| part.read_value(&part.entries[index]))
    }

    // Interned string fields never belong to the numeric identity range.
    // Their fixed key kind also avoids generic key normalization and permits
    // a cached miss to share the same exact, generation-aware probe.
    #[inline]
    fn string_index(part: &HashPart, key: StringId) -> Option<usize> {
        let mask = part.slots.len().checked_sub(1)?;
        let hash = Key::hash_identity(key.0, 3);
        let (tag, index) = Self::slot_tag(part.slots.len(), hash);
        let mut slot = hash & mask;
        loop {
            let word = part.slots[slot];
            if word == 0 {
                return None;
            }
            if word & !index == tag {
                let at = (word & index) as usize - 1;
                let entry = &part.entries[at];
                if entry.kind() == 3 && entry.key_bits == key.0 {
                    return Some(at);
                }
            }
            slot = (slot + 1) & mask;
        }
    }

    /// A remembered entry is only a position hint. Check the key again and
    /// load the current value so overwrites, removal and compaction remain visible.
    #[inline]
    pub(crate) fn get_string_cached(&self, key: StringId, hint: &mut u32) -> Value {
        let part = self.hash_part();
        if part.entries.is_empty() {
            let value = self.inline_string(key);
            if value != Value::Nil {
                *hint = 1;
            }
            return value;
        }
        if let Some(entry) = part.entries.get(hint.wrapping_sub(1) as usize)
            && entry.string_key() == Some(key)
            && entry.value != Value::Nil
        {
            return part.read_value(entry);
        }
        Self::find_string_entry(part, key, hint)
    }

    #[cold]
    fn find_string_entry(part: &HashPart, key: StringId, hint: &mut u32) -> Value {
        if let Some(index) = Self::string_index(part, key) {
            let value = part.read_value(&part.entries[index]);
            if value != Value::Nil {
                *hint = (index + 1) as u32;
            }
            value
        } else {
            Value::Nil
        }
    }
    #[inline]
    fn get_key(&self, key: Key) -> Value {
        let Some(part) = &self.hash else {
            return match key {
                Key::String(id) => self.inline_string(id),
                _ => Value::Nil,
            };
        };
        if let Some(range) = part.identity_range()
            && let Some(number) = range.key(key)
        {
            return Value::Number(number as f64);
        }
        if part.slots.is_empty() {
            return Value::Nil;
        }
        let mask = part.slots.len() - 1;
        let (bits, kind) = key.identity();
        let hash = Key::hash_identity(bits, kind);
        let (tag, index) = Self::slot_tag(part.slots.len(), hash);
        let mut slot = hash & mask;
        loop {
            let word = part.slots[slot];
            if word == 0 {
                return Value::Nil;
            }
            if word & !index == tag {
                let entry = &part.entries[(word & index) as usize - 1];
                if entry.matches_key(bits, kind) {
                    return part.read_value(entry);
                }
            }
            slot = (slot + 1) & mask;
        }
    }
    fn checked_key(key: Value) -> Result<Key, Error> {
        Key::from_value(key).ok_or_else(|| {
            Error::new(
                ErrorKind::Runtime,
                0,
                if key == Value::Nil {
                    "table index is nil"
                } else {
                    "table index is NaN"
                },
            )
        })
    }
    pub fn validate_set_key(key: Value) -> Result<(), Error> {
        Self::checked_key(key).map(|_| ())
    }
    /// Write a scalar to the array without allocation or new collector edges.
    #[inline]
    pub(crate) fn set_array_scalar_in_place(&mut self, key: Value, value: Value) -> bool {
        if !array_scalar(value) {
            return false;
        }
        let Some(index) = array_index(key) else {
            return false;
        };
        self.set_array_scalar_at(index, value)
    }

    #[inline]
    fn set_array_scalar_at(&mut self, index: usize, value: Value) -> bool {
        if self.replace_array_value(index, value) {
            true
        } else if index == self.array.len()
            && index < self.array.allocated_capacity()
            && !self.native51
            && !self.hash_part().may_have_array_keys
            && value != Value::Nil
        {
            if let ArrayStorage::Scalars(ScalarArray::Values(values)) = &mut self.array {
                let Some(value) = Scalar::new(value) else {
                    return false;
                };
                values.push(value);
            } else if let ArrayStorage::Scalars(ScalarArray::Fractions(array)) = &mut self.array {
                let Some(code) = Fractions::encode(value, array.divisor) else {
                    return false;
                };
                array.values.push(code);
            } else {
                self.array.heap_mut().push(value);
            }
            self.touch_array();
            true
        } else {
            false
        }
    }

    /// Write a non-reference key and value once the caller resolves metamethods.
    #[inline]
    pub(crate) fn set_scalar_in_place(&mut self, key: Value, value: Value) -> bool {
        if !array_scalar(value) {
            return false;
        }
        let array = array_index(key);
        if let Some(index) = array {
            if self.set_array_scalar_at(index, value) {
                return true;
            }
            // Growing or materializing the array can move existing hash keys.
            if index <= self.array.len() {
                return false;
            }
        }
        if self.native51 {
            return false;
        }
        let key = match key {
            Value::Number(n) if !n.is_nan() => Key::Number(n.to_bits()),
            Value::Boolean(b) => Key::Boolean(b),
            Value::LightUserdata(p) => Key::LightUserdata(p),
            _ => return false,
        };
        self.set_reserved_scalar_hash(key, value, array.is_some())
    }

    #[inline(never)]
    fn set_reserved_scalar_hash(&mut self, key: Key, value: Value, array_key: bool) -> bool {
        if let Some(range) = self.hash_part().identity_range()
            && let Some(number) = range.key(key)
        {
            if matches!(value, Value::Number(v) if v.to_bits() == (number as f64).to_bits()) {
                self.touch_fields();
                return true;
            }
            return false;
        }
        let hash = key.hash();
        let Some((slot, entry)) = self.slot_hashed(key, hash) else {
            return value == Value::Nil;
        };
        if let Some(entry) = entry {
            self.hash_part_mut().entries[entry].value = value;
            self.touch_fields();
            return true;
        }
        if value == Value::Nil {
            return true;
        }
        let part = self.hash_part_mut();
        let next = part.entries.len() + 1;
        if next > part.entries.capacity() || part.needs_rebuild(next) {
            return false;
        }
        let Ok(index) = u32::try_from(next) else {
            return false;
        };
        part.may_have_array_keys |= array_key;
        self.append_hash_entry(key, value, slot, index, hash);
        true
    }

    /// Record a new contiguous identity sequence without individual hash nodes.
    /// The reservation is a bounded allocation, just like a fresh hash reserve.
    pub(crate) fn install_identity_range(
        &mut self,
        first: i64,
        step: i64,
        count: usize,
        growth: usize,
    ) -> bool {
        if !self.can_reserve_fresh_numeric_hash()
            || !matches!(step, -1 | 1)
            || !(32..=1 << 18).contains(&count)
        {
            return false;
        }
        let Some(last) = first.checked_add((count as i64 - 1) * step) else {
            return false;
        };
        // Two spare native counters hold magnitudes up to i32::MAX.
        // Larger or nonintegral keys retain the ordinary hash path.
        if first > 0 || last > 0 || first < -i64::from(i32::MAX) || last < -i64::from(i32::MAX) {
            return false;
        }
        let memory = self.array.memory().clone();
        if !memory.uses_global_allocator() {
            return false;
        }
        let bytes = Unique::<HashPart, HASH_STORAGE_WORDS>::allocation_bytes(&memory);
        if bytes > growth {
            return false;
        }
        let Ok(part) = self.ensure_hash_part() else {
            return false;
        };
        part.native_dead_keys = HashPart::IDENTITY_RANGE | (-first) as u32;
        part.last_free = (-last) as u32;
        self.advance_fields_version(count as u32);
        true
    }

    #[cold]
    #[inline(never)]
    fn materialize_identity_range(&mut self) -> Result<(), Error> {
        let part = self.hash_part_mut();
        let range = part.identity_range().expect("identity range");
        let count = range.len();
        let old = part.entries.len();
        let total = old.checked_add(count).ok_or_else(Error::memory)?;
        let slots = Self::record_slots(total).ok_or_else(Error::memory)?;
        // Preserve existing records and the implicit prefix until both
        // reservations succeed; a failed write leaves their values unchanged.
        part.entries.try_reserve_exact(count)?;
        part.slots
            .try_reserve_exact(slots.saturating_sub(part.slots.len()))?;
        part.entries.resize(total, Entry::EMPTY);
        part.entries.copy_within(0..old, count);
        for index in 0..count {
            let number = range.number_at(index) as f64;
            part.entries[index] = Entry::new(Key::Number(number.to_bits()), Value::Number(number));
        }
        part.native_dead_keys = 0;
        part.last_free = 0;
        part.next_hash_hint.store(0, Ordering::Relaxed);
        self.invalidate_trace();
        self.rebuild(slots, total);
        Ok(())
    }

    /// Fill a just-reserved hash with distinct, nonpositive integer keys.
    /// Stop at the same load factor and entry capacity as an ordinary store.
    pub(crate) fn fill_reserved_numeric_hash(
        &mut self,
        mut index: i64,
        step: i64,
        count: usize,
        repeated: Option<Value>,
    ) -> u64 {
        debug_assert!(step != 0 && index <= 0);
        let part = self.hash_part_mut();
        debug_assert!(part.entries.is_empty() && !part.slots.is_empty());
        let slots = part.slots.len();
        let count = count.min(part.entries.capacity()).min((slots * 3 - 1) / 4);
        for entry in 1..=count {
            let number = index as f64;
            let key = Key::Number(number.to_bits());
            let hash = key.hash();
            let mask = slots - 1;
            let mut slot = hash & mask;
            while part.slots[slot] != 0 {
                slot = (slot + 1) & mask;
            }
            part.slots[slot] = entry as u32 | Self::slot_tag(slots, hash).0;
            part.entries
                .push(Entry::new(key, repeated.unwrap_or(Value::Number(number))));
            index += step;
        }
        if count != 0 {
            self.advance_fields_version(count as u32);
        }
        count as u64
    }

    /// Apply scalar writes in order, stopping before the first one that needs
    /// storage, a rehash, or array migration.
    pub(crate) fn write_reserved_number_span(
        &mut self,
        mut index: i64,
        step: i64,
        count: u64,
        repeated: Option<Value>,
    ) -> Option<u64> {
        if self.native51
            || self.metatable != 0
            || repeated.is_some_and(|value| !array_scalar(value))
        {
            return None;
        }
        if step == 1
            && let Some(value) = repeated
            && let Some(start) = index.checked_sub(1).and_then(|i| usize::try_from(i).ok())
            && let Ok(count) = usize::try_from(count)
            && let Some(end) = start.checked_add(count)
        {
            let filled = match &mut self.array {
                ArrayStorage::Scalars(ScalarArray::Values(values)) => values
                    .get_mut(start..end)
                    .zip(Scalar::new(value))
                    .map(|(slots, scalar)| slots.fill(scalar)),
                ArrayStorage::Scalars(ScalarArray::Fractions(array)) => array
                    .values
                    .get_mut(start..end)
                    .zip(Fractions::encode(value, array.divisor))
                    .map(|(slots, code)| slots.fill(code)),
                _ => None,
            };
            if filled.is_some() {
                if count != 0 {
                    self.touch_array();
                }
                return Some(count as u64);
            }
        }
        for written in 0..count {
            let number = index as f64;
            let value = repeated.unwrap_or(Value::Number(number));
            let offset = (index as u64).wrapping_sub(1);
            let array_key = offset < u64::from(u32::MAX);
            index += step;
            if array_key {
                let slot = offset as usize;
                if self.set_array_scalar_at(slot, value) {
                    continue;
                }
                if slot <= self.array.len() {
                    return Some(written);
                }
            }
            if !self.set_reserved_scalar_hash(Key::Number(number.to_bits()), value, array_key) {
                return Some(written);
            }
        }
        Some(count)
    }

    pub(crate) fn can_replace_array_value(&self, index: usize) -> bool {
        !matches!(
            self.array,
            ArrayStorage::SharedScalars { .. }
                | ArrayStorage::Scalars(_)
                | ArrayStorage::RepeatedString { .. }
        ) && index < self.array.len()
    }

    #[inline]
    pub(crate) fn replace_array_value(&mut self, index: usize, value: Value) -> bool {
        if let ArrayStorage::RepeatedString { value: old, len } = self.array {
            return index < len && value == old;
        }
        if matches!(self.array, ArrayStorage::SharedScalars { .. }) {
            return matches!(
                (self.array.get(index), value),
                (Some(Value::Number(old)), Value::Number(new))
                    if old.to_bits() == new.to_bits()
            );
        }
        if let ArrayStorage::Scalars(ScalarArray::Values(values)) = &mut self.array {
            let (Some(slot), Some(value)) = (values.get_mut(index), Scalar::new(value)) else {
                return false;
            };
            *slot = value;
            self.touch_array_at(index);
            return true;
        }
        if let ArrayStorage::Scalars(ScalarArray::Fractions(array)) = &mut self.array {
            if array.replace(index, value) {
                self.touch_array_at(index);
                return true;
            }
            return false;
        }
        let Some(slot) = self.array.wide_mut().get_mut(index) else {
            return false;
        };
        *slot = value;
        self.touch_array_at(index);
        true
    }
    /// Give a fresh array its own table identity and immutable scalar storage.
    pub(crate) fn share_dense_sequence(&mut self, end: usize) -> bool {
        let Some(values) = ARRAY_SEQUENCE.get(..end) else {
            return false;
        };
        if self.native51 || !self.can_share_dense_sequence() {
            return false;
        }
        self.store_dense_sequence(values);
        true
    }

    #[cfg(test)]
    pub(crate) fn share_repeated_string_array(&mut self, len: usize, value: Value) -> bool {
        self.share_repeated_string_prefix(0, len, value)
    }

    // A checkpoint at loop entry can defer the bulk fill until a few ordinary
    // stores have executed. The identical short dense prefix remains safe to
    // compress: there are no holes, external aliases to storage or hash keys.
    pub(crate) fn share_repeated_string_prefix(
        &mut self,
        start: usize,
        len: usize,
        value: Value,
    ) -> bool {
        if self.native51
            || !(32..=LUA51_MAX_ARRAY).contains(&len)
            || !matches!(value, Value::String(_))
            || !self.array.memory().uses_global_allocator()
            || self.metatable != 0
            || self.hash.is_some()
            || start != self.array.len()
            || start > 16
            || start >= len
            || matches!(self.array, ArrayStorage::Record(_))
            || !self.array.iter().all(|entry| entry == value)
        {
            return false;
        }
        self.array = ArrayStorage::RepeatedString { value, len };
        self.invalidate_trace();
        self.touch_array();
        true
    }

    pub(crate) fn repeated_string_range(&self, first: i64, last: i64) -> Option<(StringId, usize)> {
        let ArrayStorage::RepeatedString {
            value: Value::String(id),
            len,
        } = self.array
        else {
            return None;
        };
        let range = array_range(first, last)?;
        (range.start <= range.end && range.end <= len).then_some((id, range.len()))
    }

    fn can_share_dense_sequence(&self) -> bool {
        self.metatable == 0
            && self.hash.is_none()
            && !matches!(self.array, ArrayStorage::Record(_))
            && self.array.allocated_capacity() == 0
            && self.array.is_empty()
    }

    fn store_dense_sequence(&mut self, values: &'static [Value]) {
        self.array = ArrayStorage::SharedScalars {
            memory: self.array.memory().clone(),
            values,
            sorted: true,
        };
        self.touch_array();
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn share_open_list_sequence(&mut self, list: &[Value]) -> bool {
        let Some(values) = ARRAY_SEQUENCE.get(..list.len()) else {
            return false;
        };
        if list.len() < COMPACT_ARRAY_THRESHOLD
            || !self.can_share_dense_sequence()
            || !self.array.memory().uses_global_allocator()
            || list != values
        {
            return false;
        }
        self.invalidate_trace();
        self.store_dense_sequence(values);
        if self.native51 {
            self.touch_fields();
        }
        true
    }
    /// Plan a contiguous write using the same capacities as successive pushes.
    /// End the run before the first allocation that would start a GC step.
    pub(crate) fn dense_write_span(
        &self,
        start: usize,
        end: usize,
        growth_bytes: usize,
    ) -> Option<(usize, usize)> {
        if self.metatable != 0
            || matches!(
                self.array,
                ArrayStorage::SharedScalars { .. }
                    | ArrayStorage::Scalars(_)
                    | ArrayStorage::Record(_)
                    | ArrayStorage::RepeatedString { .. }
            )
            || start > self.array.len()
        {
            return None;
        }
        let hash = self.hash_part();
        if !hash.slots.is_empty()
            && (self.native51 || (end > self.array.len() && hash.may_have_array_keys))
        {
            // A numeric hash key can migrate into the newly extended array.
            return None;
        }
        let capacity = self.array.allocated_capacity();
        if end <= self.array.len() {
            return Some((end, capacity));
        }
        if self.array.is_inline_list() {
            return None;
        }
        let max_capacity = capacity.saturating_add(growth_bytes / size_of::<Value>());
        if self.native51 {
            // With no hash part and a filled prefix, each first key outside
            // the array makes the next power-of-two extent over half full.
            // The ordinary rehash would keep every key in the array.
            if self.hash.is_some()
                || !matches!(self.array, ArrayStorage::Heap { .. })
                || self.array.wide()[..start].contains(&Value::Nil)
            {
                return None;
            }
            let mut extent = self.array.len();
            while extent < end {
                let next = (extent + 1).next_power_of_two();
                if next > max_capacity.min(LUA51_MAX_ARRAY) {
                    break;
                }
                extent = next;
            }
            return Some((end.min(extent), capacity.max(extent)));
        }
        let mut reserved = capacity;
        while reserved < end {
            let next = if reserved == 4 && self.array.memory().uses_global_allocator() {
                16
            } else {
                reserved.saturating_mul(2).max(4)
            };
            if next > max_capacity {
                break;
            }
            reserved = next;
        }
        Some((end.min(reserved), reserved))
    }

    pub(crate) fn dense_scalar_write_span(
        &self,
        start: usize,
        end: usize,
        growth: usize,
    ) -> Option<(usize, usize)> {
        // Ordinary scalar stores may replace a full wide array with compact
        // storage. Leave that boundary to the dispatch path so its allocation
        // and collector checkpoint see the same layout.
        let end = if self.native51 {
            end
        } else {
            end.min(self.array.allocated_capacity().max(COMPACT_ARRAY_THRESHOLD))
        };
        self.dense_write_span(start, end, growth)
    }
    pub(crate) fn write_dense_span(
        &mut self,
        start: usize,
        end: usize,
        capacity: usize,
        value_at: impl Fn(usize) -> Value,
    ) -> Result<(), Error> {
        if matches!(self.array, ArrayStorage::RepeatedString { .. }) {
            self.array.expand(capacity)?;
        }
        if let Some(slots) = self.array.wide_mut().get_mut(start..end) {
            for (offset, slot) in slots.iter_mut().enumerate() {
                *slot = value_at(start + offset);
            }
            self.touch_array();
            return Ok(());
        }
        self.materialize_inline_record()?;
        let old_extent = self.array.len();
        let array = self.array.heap_mut();
        array.try_reserve_exact(capacity - array.len())?;
        let overwrite_end = array.len().min(end);
        for (offset, slot) in array[start..overwrite_end].iter_mut().enumerate() {
            *slot = value_at(start + offset);
        }
        array.extend_with(end, value_at);
        if self.native51 {
            // Native array extent includes the unfilled tail.
            array.resize(capacity, Value::Nil);
            self.invalidate_trace();
            let resizes = old_extent.leading_zeros() - capacity.leading_zeros();
            self.advance_fields_version(resizes);
        }
        self.touch_array();
        Ok(())
    }
    pub(crate) fn write_dense_indices(
        &mut self,
        start: usize,
        end: usize,
        capacity: usize,
    ) -> Result<(), Error> {
        if let ArrayStorage::Heap {
            values,
            is_sequence,
        } = &mut self.array
            && let Some(template) = ARRAY_SEQUENCE.get(start..end)
            && let Some(slots) = values.get_mut(start..end)
        {
            if *is_sequence {
                return Ok(());
            }
            slots.copy_from_slice(template);
            *is_sequence = start == 0 && end == values.len();
            self.touch_array();
            return Ok(());
        }
        self.write_dense_span(start, end, capacity, |slot| {
            Value::Number((slot as i64 + 1) as f64)
        })
    }

    pub(crate) fn dense_write_growth(&self, capacity: usize) -> usize {
        capacity.saturating_sub(self.array.allocated_capacity()) * size_of::<Value>()
    }
    #[inline]
    fn overwrite_inline_scalar(&mut self, key: StringId, value: Value) -> bool {
        let ArrayStorage::Record(Some(entry)) = &mut self.array else {
            return false;
        };
        if entry.key_bits != key.0 || entry.value == Value::Nil {
            return false;
        }
        entry.value = value;
        self.touch_fields();
        true
    }

    /// A live string-keyed hash entry already owns its key. Replacing its
    /// scalar value cannot allocate, add a GC edge or change traversal order.
    #[inline]
    pub(crate) fn set_existing_string_scalar(&mut self, key: StringId, value: Value) -> bool {
        if !matches!(
            value,
            Value::Boolean(_) | Value::Number(_) | Value::LightUserdata(_)
        ) {
            return false;
        }
        let Some(part) = self.hash.as_deref_mut() else {
            return self.overwrite_inline_scalar(key, value);
        };
        let hints = part.next_hash_hint.load(Ordering::Relaxed);
        for hint in [hints as u32, (hints >> 32) as u32] {
            if let Some(entry) = hint
                .checked_sub(1)
                .and_then(|index| part.entries.get_mut(index as usize))
                && entry.string_key() == Some(key)
                && entry.value != Value::Nil
            {
                entry.value = value;
                self.touch_fields();
                return true;
            }
        }
        if let Some((_, Some(index))) = self.slot(Key::String(key))
            && self.hash_part().entries[index].value != Value::Nil
        {
            self.hash_part_mut().entries[index].value = value;
            self.touch_fields();
            self.remember_hash_entry((index + 1) as u32);
            return true;
        }
        false
    }

    #[inline]
    // A warm field layout can be used on any matching table. An insertion,
    // deletion or rehash is detected by validating each physical entry.
    pub(crate) fn overwrite_cached_number_prefix(
        &mut self,
        keys: &[StringId],
        numbers: &[f64],
        hints: &[u32],
    ) -> usize {
        let Some(part) = &mut self.hash else {
            let ArrayStorage::Record(Some(entry)) = &mut self.array else {
                return 0;
            };
            let mut written = 0;
            for ((&key, &number), &hint) in keys.iter().zip(numbers).zip(hints) {
                if hint != 1 || entry.key_bits != key.0 || entry.value == Value::Nil {
                    break;
                }
                entry.value = Value::Number(number);
                written += 1;
            }
            if written != 0 {
                self.advance_fields_version(written as u32);
            }
            return written;
        };
        let mut written = 0;
        for ((&key, &number), &hint) in keys.iter().zip(numbers).zip(hints) {
            let Some(entry) = part.entries.get_mut(hint.wrapping_sub(1) as usize) else {
                break;
            };
            if entry.string_key() != Some(key) || entry.value == Value::Nil {
                break;
            }
            entry.value = Value::Number(number);
            written += 1;
        }
        if written != 0 {
            // Preserve the same version increments as the individual writes.
            self.advance_fields_version(written as u32);
        }
        written
    }

    pub(crate) fn set_string_scalar_cached(
        &mut self,
        key: StringId,
        value: Value,
        hint: &mut u32,
    ) -> bool {
        self.set_string_scalar_in_place(key, value, hint, false)
    }

    /// Use an already-reserved hash slot. Callers permitting new keys must
    /// have established that the collector needs no write barrier.
    pub(crate) fn set_string_scalar_in_place(
        &mut self,
        key: StringId,
        value: Value,
        hint: &mut u32,
        allow_new: bool,
    ) -> bool {
        if !matches!(
            value,
            Value::Boolean(_) | Value::Number(_) | Value::LightUserdata(_)
        ) {
            return false;
        }
        let Some(part) = self.hash.as_deref_mut() else {
            if self.overwrite_inline_scalar(key, value) {
                *hint = 1;
                return true;
            }
            return false;
        };
        if let Some(entry) = part.entries.get_mut(hint.wrapping_sub(1) as usize)
            && entry.string_key() == Some(key)
            && entry.value != Value::Nil
        {
            entry.value = value;
            self.touch_fields();
            return true;
        }
        self.find_and_set_string_scalar(key, value, hint, allow_new)
    }

    #[cold]
    fn find_and_set_string_scalar(
        &mut self,
        key: StringId,
        value: Value,
        hint: &mut u32,
        allow_new: bool,
    ) -> bool {
        let key = Key::String(key);
        let hash = key.hash();
        let Some((slot, index)) = self.slot_hashed(key, hash) else {
            return false;
        };
        if let Some(index) = index {
            if self.hash_part().entries[index].value == Value::Nil {
                return false;
            }
            self.hash_part_mut().entries[index].value = value;
            self.touch_fields();
            *hint = (index + 1) as u32;
            return true;
        }
        let part = self.hash_part();
        let next = part.entries.len() + 1;
        if !allow_new
            || self.native51
            || self.metatable != 0
            || next > part.entries.capacity()
            || part.needs_rebuild(next)
        {
            return false;
        }
        let Ok(index) = u32::try_from(next) else {
            return false;
        };
        self.append_hash_entry(key, value, slot, index, hash);
        *hint = index;
        true
    }

    /// Update a validated string slot without growing the hash part.
    /// The caller must handle the key write barrier during propagation.
    #[inline]
    /// A scalar overwrite of this already allocated key requires neither
    /// insertion nor a metamethod. The caller keeps the table unchanged
    /// between validation and the transaction's commit.
    pub(crate) fn existing_scalar_global_slot(&self, key: StringId) -> Option<u32> {
        if self.metatable().is_some() {
            return None;
        }
        if self.hash.is_none() {
            return self
                .inline_record()
                .filter(|entry| entry.key_bits == key.0)
                .map(|_| 1);
        }
        let (_, Some(index)) = self.slot(Key::String(key))? else {
            return None;
        };
        u32::try_from(index).ok()?.checked_add(1)
    }

    pub(crate) fn set_cached_global_scalar(
        &mut self,
        key: StringId,
        value: Value,
        hint: &mut u32,
        can_change_liveness: bool,
    ) -> bool {
        if !matches!(
            value,
            Value::Nil | Value::Boolean(_) | Value::Number(_) | Value::LightUserdata(_)
        ) {
            return false;
        }
        if self.hash.is_none() {
            let ArrayStorage::Record(Some(entry)) = &mut self.array else {
                return false;
            };
            if entry.key_bits != key.0 {
                return false;
            }
            let was_nil = entry.value == Value::Nil;
            let now_nil = value == Value::Nil;
            if (was_nil || now_nil) && (!can_change_liveness || (was_nil && self.metatable != 0)) {
                return false;
            }
            entry.value = value;
            if was_nil && !now_nil {
                self.note_string_key_added();
            }
            self.touch_fields();
            *hint = 1;
            return true;
        }
        let hinted = hint.wrapping_sub(1) as usize;
        let index = if self
            .hash_part()
            .entries
            .get(hinted)
            .is_some_and(|entry| entry.string_key() == Some(key))
        {
            hinted
        } else if let Some((_, Some(index))) = self.slot(Key::String(key)) {
            index
        } else {
            return false;
        };
        let was_nil = self.hash_part().entries[index].value == Value::Nil;
        let now_nil = value == Value::Nil;
        if was_nil || now_nil {
            if !can_change_liveness || (was_nil && self.metatable().is_some()) {
                return false;
            }
            if was_nil && !now_nil {
                self.note_string_key_added();
            }
        }
        let native = self.native51;
        let part = self.hash_part_mut();
        if native && was_nil != now_nil {
            if now_nil {
                part.native_dead_keys += 1;
            } else if part.native_dead_keys != 0 {
                part.native_dead_keys -= 1;
            }
        }
        part.entries[index].value = value;
        self.touch_fields();
        *hint = (index + 1) as u32;
        if was_nil || now_nil {
            self.remember_hash_entry(*hint);
        }
        true
    }

    #[inline]
    fn remember_hash_entry(&self, index: u32) {
        let hints = &self
            .hash
            .as_deref()
            .expect("keyed table storage")
            .next_hash_hint;
        let previous = hints.load(Ordering::Relaxed) as u32;
        hints.store(
            (u64::from(previous) << 32) | u64::from(index),
            Ordering::Relaxed,
        );
    }
    pub fn set(&mut self, key: Value, value: Value) -> Result<(), Error> {
        self.set_with_native_hash(key, value, |_| {
            panic!("new Lua 5.1 string key needs its byte hash")
        })
    }
    pub(crate) fn set_with_native_hash(
        &mut self,
        key: Value,
        value: Value,
        string_hash: impl FnOnce(StringId) -> u32,
    ) -> Result<(), Error> {
        self.set_with_hash_pool(key, value, string_hash, None)
    }

    pub(crate) fn set_with_recycled_hash(
        &mut self,
        key: Value,
        value: Value,
        string_hash: impl FnOnce(StringId) -> u32,
        spare: &mut RecycledHashes,
    ) -> Result<(), Error> {
        self.set_with_hash_pool(key, value, string_hash, Some(spare))
    }

    fn set_with_hash_pool(
        &mut self,
        key: Value,
        value: Value,
        string_hash: impl FnOnce(StringId) -> u32,
        spare: Option<&mut RecycledHashes>,
    ) -> Result<(), Error> {
        let k = Self::checked_key(key)?;
        if let ArrayStorage::Record(entry) = &mut self.array {
            if let Some(old) = entry
                && old.key() == k
            {
                let added = old.value == Value::Nil && value != Value::Nil;
                old.value = value;
                if added {
                    self.note_string_key_added();
                }
                self.touch_fields();
                return Ok(());
            }
            // A missing nil key never occupied a hash position.
            if value == Value::Nil {
                return Ok(());
            }
            if entry.is_none() && matches!(k, Key::String(_)) {
                *entry = Some(Entry::new(k, value));
                self.note_string_key_added();
                self.touch_fields();
                return Ok(());
            }
            self.materialize_inline_record()?;
        }
        if self.native51 {
            return self.native_set(k, value, string_hash);
        }
        if let Some(range) = self.hash_part().identity_range()
            && let Some(number) = range.key(k)
        {
            if matches!(value, Value::Number(v) if v.to_bits() == (number as f64).to_bits()) {
                self.touch_fields();
                return Ok(());
            }
            self.materialize_identity_range()?;
        }
        let array = array_index(key);
        if let Some(i) = array {
            let migrate = i == self.array.len() && self.hash_part().may_have_array_keys;
            if let ArrayStorage::Scalars(ScalarArray::Values(values)) = &mut self.array
                && let Some(scalar) = Scalar::new(value)
            {
                if let Some(slot) = values.get_mut(i) {
                    *slot = scalar;
                    self.touch_array_at(i);
                    return Ok(());
                }
                if i == values.len() && value != Value::Nil && !migrate {
                    values.try_push(scalar)?;
                    self.touch_array();
                    return Ok(());
                }
            }
            if matches!(self.array, ArrayStorage::Scalars(ScalarArray::Fractions(_)))
                && self.try_set_fraction(i, value, migrate)?
            {
                return Ok(());
            }
            if i < self.array.len() || (i == self.array.len() && value != Value::Nil) {
                self.array.try_make_writable(i + 1)?;
            }
            if i < self.array.len() {
                self.array.wide_mut()[i] = value;
                self.touch_array_at(i);
                return Ok(());
            }
            if i == self.array.len() && value != Value::Nil {
                if self.array.is_inline_list() {
                    self.array.expand(i + 1)?;
                }
                if !migrate {
                    // Skip small arrays, where full slots cost little and keep
                    // later writes to mixed arrays from allocating twice.
                    if i >= COMPACT_ARRAY_THRESHOLD
                        && i == self.array.allocated_capacity()
                        && self.array.memory().uses_global_allocator()
                        && self.array.try_compact_append(value)?
                    {
                        self.touch_array();
                        return Ok(());
                    }
                    let values = self.array.heap_mut();
                    // Leave tiny tables at their existing allocation size.
                    // A fifth consecutive slot justifies skipping the next
                    // allocation size for arrays that continue to grow.
                    if i == 4 && values.capacity() == 4 && values.memory().uses_global_allocator() {
                        values.try_reserve_exact(16 - i)?;
                    }
                    values.try_push(value)?;
                    self.touch_array();
                    return Ok(());
                }
                // Include every consecutive hash value that this insertion
                // will migrate. Reserve before changing any value or trace.
                let mut end = self.array.len() + 1;
                while self
                    .slot(Key::Number(((end + 1) as f64).to_bits()))
                    .and_then(|(_, i)| i)
                    .is_some_and(|i| self.hash_part().entries[i].value != Value::Nil)
                {
                    end += 1;
                }
                let additional = end - self.array.len();
                self.array
                    .heap_mut()
                    .try_reserve(additional)
                    .map_err(|_| Error::memory())?;
                self.array.heap_mut().push(value);
                self.take_hash(k);
                while let Some(v) =
                    self.take_hash(Key::Number(((self.array.len() + 1) as f64).to_bits()))
                {
                    self.array.heap_mut().push(v);
                }
                self.touch_array();
                return Ok(());
            }
        }
        let hash = k.hash();
        let vacant = match self.slot_hashed(k, hash) {
            Some((_, Some(i))) => {
                if matches!(k, Key::String(_))
                    && value != Value::Nil
                    && self.hash_part().entries[i].value == Value::Nil
                {
                    self.note_string_key_added();
                }
                self.hash_part_mut().entries[i].value = value;
                self.touch_fields();
                if matches!(k, Key::String(_)) {
                    self.remember_hash_entry((i + 1) as u32);
                }
                return Ok(());
            }
            Some((slot, None)) => Some(slot),
            None => None,
        };
        if value == Value::Nil {
            return Ok(());
        }
        let rebuild = self
            .hash_part()
            .needs_rebuild(self.hash_part().entries.len() + 1);
        let live = if rebuild {
            self.hash_part()
                .entries
                .iter()
                .filter(|e| e.value != Value::Nil)
                .count()
        } else {
            self.hash_part().entries.len()
        };
        let index = u32::try_from(live + 1)
            .map_err(|_| Error::new(ErrorKind::Runtime, 0, "table overflow"))?;
        let slots = if rebuild && self.hash_part().needs_rebuild(live + 1) {
            self.hash_part()
                .slots
                .len()
                .checked_mul(2)
                .ok_or_else(Error::memory)?
                .max(8)
        } else {
            self.hash_part().slots.len()
        };
        if self.hash.is_none()
            && let Some(spare) = spare
        {
            spare.attach(self);
        }
        let part = self.ensure_hash_part()?;
        if live + 1 > part.entries.capacity() {
            part.grow_records(live + 1, slots)?;
        }
        part.slots
            .try_reserve(slots.saturating_sub(part.slots.len()))
            .map_err(|_| Error::memory())?;
        if rebuild {
            self.rebuild(slots, live);
        }
        let slot = if rebuild {
            self.slot_hashed(k, hash)
                .expect("table rebuild creates slots")
                .0
        } else {
            vacant.expect("nonempty table has a vacant hash slot")
        };
        self.hash_part_mut().may_have_array_keys |= array.is_some();
        self.append_hash_entry(k, value, slot, index, hash);
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn try_set_fraction(
        &mut self,
        index: usize,
        value: Value,
        migrate: bool,
    ) -> Result<bool, Error> {
        let ArrayStorage::Scalars(ScalarArray::Fractions(array)) = &mut self.array else {
            unreachable!("fraction array")
        };
        let len = array.values.len();
        if index > len || (index == len && (value == Value::Nil || migrate)) {
            return Ok(false);
        }
        if let Some(code) = Fractions::encode(value, array.divisor) {
            if index < len {
                array.values[index] = code;
            } else {
                array.values.try_push(code)?;
            }
        } else if let Some(scalar) = Scalar::new(value) {
            self.array.widen_fraction_write(index, scalar)?;
        } else {
            return Ok(false);
        }
        if index < len {
            self.touch_array_at(index);
        } else {
            self.touch_array();
        }
        Ok(true)
    }

    fn append_hash_entry(&mut self, key: Key, value: Value, slot: usize, index: u32, hash: usize) {
        let part = self.hash_part_mut();
        part.slots[slot] = index | Self::slot_tag(part.slots.len(), hash).0;
        part.entries.push(Entry::new(key, value));
        self.touch_fields();
        if matches!(key, Key::String(_)) {
            self.note_string_key_added();
            self.remember_hash_entry(index);
        }
    }
    #[inline]
    pub(crate) fn set_grown_list(&mut self, index: usize, value: Value) {
        self.array.wide_mut()[index] = value;
        self.touch_array();
    }
    // All values must be scalar. Otherwise the caller applies write barriers
    // in SETLIST order. A same-size copy leaves the array's shape intact.
    #[inline]
    pub(crate) fn set_scalar_list_in_place(&mut self, start: usize, values: &[Value]) -> bool {
        if matches!(
            self.array,
            ArrayStorage::SharedScalars { .. }
                | ArrayStorage::Scalars(_)
                | ArrayStorage::RepeatedString { .. }
        ) {
            return false;
        }
        let Some(slots) = self.array.wide_mut().get_mut(start..start + values.len()) else {
            return false;
        };
        if !values.iter().copied().all(array_scalar) {
            return false;
        }
        slots.copy_from_slice(values);
        if !values.is_empty() {
            self.touch_array();
        }
        true
    }
    pub fn grow_list_array(&mut self, end: usize) -> Result<(), Error> {
        if end != 0 && matches!(self.array, ArrayStorage::Record(_)) {
            self.materialize_inline_record()?;
        }
        self.array.try_make_writable(end)?;
        let first = self.array.len();
        if end <= first {
            return Ok(());
        }
        if self.native51 {
            return self.native_resize(end, self.hash_part().entries.len());
        }
        if first == 0
            && (1..=3).contains(&end)
            && self.hash.is_none()
            && self.array.allocated_capacity() == 0
            && self.array.memory().uses_global_allocator()
        {
            // The one- and two-element layouts need no more table storage
            // than the existing three-value inline array representation.
            self.array = match end {
                1 => ArrayStorage::Single {
                    values: [Value::Nil; 1],
                },
                2 => ArrayStorage::Pair {
                    values: [Value::Nil; 2],
                },
                3 => ArrayStorage::Triplet {
                    values: [Value::Nil; 3],
                },
                _ => unreachable!("small list extent"),
            };
            self.invalidate_trace();
            self.touch_array();
            return Ok(());
        }
        if self.array.is_inline_list() {
            self.array.expand(end)?;
        }
        // SETLIST includes nil fields in its array extent. Reserve before
        // changing traversal positions or moving any existing hash values.
        self.array
            .heap_mut()
            .try_reserve(end - first)
            .map_err(|_| Error::memory())?;
        self.invalidate_trace();
        self.array.heap_mut().resize(end, Value::Nil);
        self.touch_array();
        if !self.hash_part().entries.is_empty() {
            for index in first..end {
                if let Some(value) = self.take_hash(Key::Number(((index + 1) as f64).to_bits())) {
                    self.array.wide_mut()[index] = value;
                }
            }
        }
        Ok(())
    }
    pub fn len(&self) -> usize {
        let mut hi = self.array.len();
        if hi > 0 && self.array.get(hi - 1) == Some(Value::Nil) {
            let mut lo = 0;
            while hi - lo > 1 {
                let mid = (hi + lo) / 2;
                if self.array.get(mid - 1) == Some(Value::Nil) {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            return lo;
        }
        if self.native51 && !self.hash_part().entries.is_empty() {
            // luaH_getn searches past the array part when its last slot is live.
            let mut upper = hi + 1;
            while self.get_key(Key::Number((upper as f64).to_bits())) != Value::Nil {
                hi = upper;
                if upper > i32::MAX as usize / 2 {
                    let mut index = 1;
                    while self.get(Value::Number(index as f64)) != Value::Nil {
                        index += 1;
                    }
                    return index - 1;
                }
                upper *= 2;
            }
            while upper - hi > 1 {
                let middle = (hi + upper) / 2;
                if self.get_key(Key::Number((middle as f64).to_bits())) == Value::Nil {
                    upper = middle;
                } else {
                    hi = middle;
                }
            }
        }
        hi
    }
    pub(crate) fn max_numeric_key(&self) -> f64 {
        let mut maximum = if let ArrayStorage::Scalars(ScalarArray::Values(values)) = &self.array {
            values
                .iter()
                .rposition(|value| *value != Scalar::NIL)
                .map_or(0.0, |index| (index + 1) as f64)
        } else if let ArrayStorage::Scalars(ScalarArray::Fractions(array)) = &self.array {
            array
                .values
                .iter()
                .rposition(|&code| code != Fractions::NIL)
                .map_or(0.0, |index| (index + 1) as f64)
        } else if let ArrayStorage::RepeatedString { len, .. } = self.array {
            len as f64
        } else if let Some((Value::Nil, rest)) = self.array.wide().split_last() {
            let live = |value: &Value| !matches!(value, Value::Nil);
            if rest.len() >= 63 && !rest[rest.len() - 7..].iter().any(live) {
                Self::last_array_key(&rest[..rest.len() - 7]) as f64
            } else {
                rest.iter()
                    .rposition(live)
                    .map_or(0.0, |index| (index + 1) as f64)
            }
        } else {
            self.array.len() as f64
        };
        for entry in &self.hash_part().entries {
            if let Key::Number(bits) = entry.key()
                && entry.value != Value::Nil
            {
                maximum = maximum.max(f64::from_bits(bits));
            }
        }
        maximum
    }

    #[inline(never)]
    fn last_array_key(array: &[Value]) -> usize {
        let live = |value: &Value| !matches!(value, Value::Nil);
        let (head, blocks) = array.as_rchunks::<16>();
        // Check every tag in a block before finding its last live slot.
        let (start, values) = match blocks
            .iter()
            .rposition(|block| block.iter().fold(false, |found, value| found | live(value)))
        {
            Some(index) => (head.len() + index * 16, blocks[index].as_slice()),
            None => (0, head),
        };
        values
            .iter()
            .rposition(live)
            .map_or(0, |index| start + index + 1)
    }
    #[inline(never)]
    fn first_live_slot<T>(slots: &[T], live: impl Fn(&T) -> bool) -> Option<(usize, &T)> {
        let (head, tail) = slots.split_at(slots.len().min(8));
        if let Some(index) = head.iter().position(&live) {
            return Some((index, &head[index]));
        }
        let (blocks, rest) = tail.as_chunks::<16>();
        // Skip empty blocks before finding the first live slot in order.
        let (start, values) = match blocks
            .iter()
            .position(|block| block.iter().fold(false, |found, value| found | live(value)))
        {
            Some(index) => (head.len() + index * 16, blocks[index].as_slice()),
            None => (slots.len() - rest.len(), rest),
        };
        let index = values.iter().position(live)?;
        Some((start + index, &values[index]))
    }
    pub fn next(&self, key: Value) -> Result<Option<(Value, Value)>, Error> {
        self.next_entry(key)
            .map_err(|_| Error::new(ErrorKind::Runtime, 0, "invalid key to 'next'"))
    }
    pub(crate) fn next_entry(&self, key: Value) -> Result<Option<(Value, Value)>, InvalidNextKey> {
        if let ArrayStorage::Record(entry) = &self.array {
            if key == Value::Nil {
                return Ok(entry
                    .filter(|entry| entry.value != Value::Nil)
                    .map(|entry| (entry.key_value(), entry.value)));
            }
            if entry.is_some_and(|entry| entry.key_value() == key) {
                return Ok(None);
            }
            return Err(InvalidNextKey);
        }
        let (array, hash, begin_identity) = if key == Value::Nil {
            (0, 0, true)
        } else if let Some(i) = array_index(key).filter(|&i| i < self.array.len()) {
            (i + 1, 0, true)
        } else {
            let key = Key::from_value(key).ok_or(InvalidNextKey)?;
            if let Some(range) = self.hash_part().identity_range()
                && let Some(number) = range.key(key)
            {
                if number != range.last {
                    return Ok(Some(IdentityRange::pair(number + range.step())));
                }
                (self.array.len(), 0, false)
            } else {
                let (bits, kind) = key.identity();
                let hints = self.hash_part().next_hash_hint.load(Ordering::Relaxed);
                let first = hints as u32 as usize;
                let second = (hints >> 32) as u32 as usize;
                let index = if first != 0
                    && self
                        .hash_part()
                        .entries
                        .get(first - 1)
                        .is_some_and(|entry| entry.matches_next(bits, kind))
                {
                    first - 1
                } else if second != 0
                    && self
                        .hash_part()
                        .entries
                        .get(second - 1)
                        .is_some_and(|entry| entry.matches_next(bits, kind))
                {
                    second - 1
                } else {
                    self.slot(key)
                        .and_then(|(_, index)| index)
                        .or_else(|| {
                            self.native51
                                .then(|| {
                                    self.hash_part()
                                        .entries
                                        .iter()
                                        .position(|entry| entry.matches_next(bits, kind))
                                })
                                .flatten()
                        })
                        .ok_or(InvalidNextKey)?
                };
                (self.array.len(), index + 1, false)
            }
        };
        if let ArrayStorage::Scalars(ScalarArray::Values(values)) = &self.array {
            if let Some(offset) = values[array..]
                .iter()
                .position(|value| *value != Scalar::NIL)
            {
                let index = array + offset;
                return Ok(Some((
                    Value::Number((index + 1) as f64),
                    values[index].value(),
                )));
            }
        } else if let ArrayStorage::Scalars(ScalarArray::Fractions(fractions)) = &self.array {
            if let Some(offset) = fractions.values[array..]
                .iter()
                .position(|&code| code != Fractions::NIL)
            {
                let index = array + offset;
                return Ok(Some((
                    Value::Number((index + 1) as f64),
                    Fractions::value(fractions.values[index], fractions.divisor),
                )));
            }
        } else if let ArrayStorage::RepeatedString { value, len } = self.array {
            if array < len {
                return Ok(Some((Value::Number((array + 1) as f64), value)));
            }
        } else if let Some((&value, rest)) = self.array.wide()[array..].split_first() {
            if !matches!(value, Value::Nil) {
                return Ok(Some((Value::Number((array + 1) as f64), value)));
            }
            if let Some((index, &value)) =
                Self::first_live_slot(rest, |value| !matches!(value, Value::Nil))
            {
                return Ok(Some((Value::Number((array + index + 2) as f64), value)));
            }
        }
        let Some(part) = &self.hash else {
            return Ok(None);
        };
        if begin_identity && let Some(range) = part.identity_range() {
            return Ok(Some(IdentityRange::pair(range.first)));
        }
        let Some(entry) = part.entries.get(hash) else {
            return Ok(None);
        };
        let (index, entry) = if matches!(entry.value, Value::Nil) {
            let tail = &part.entries[hash + 1..];
            let Some((index, entry)) =
                Self::first_live_slot(tail, |entry| !matches!(entry.value, Value::Nil))
            else {
                return Ok(None);
            };
            (hash + 1 + index, entry)
        } else {
            (hash, entry)
        };
        // A sequential cursor uses the primary hint. Discarding the secondary
        // avoids a read-modify-write on each key.
        part.next_hash_hint
            .store((index + 1) as u64, Ordering::Relaxed);
        Ok(Some((entry.key_value(), part.read_value(entry))))
    }
}
#[cfg(test)]
mod allocation_tests {
    use super::*;
    use crate::allocation_probe::probe;
    fn hash_key(n: i32) -> Value {
        Value::Number(-f64::from(n))
    }

    #[test]
    fn repeated_string_storage_preserves_reads_trace_and_materializes_mutation() {
        let id = StringId(0x100000001);
        let value = Value::String(id);
        let mut table = Table::default();
        assert!(table.share_repeated_string_array(1024, value));
        assert_eq!(table.heap_bytes(), 0);
        assert_eq!(table.len(), 1024);
        assert_eq!(table.max_numeric_key(), 1024.);
        assert_eq!(table.get_integer(1), value);
        assert_eq!(table.get_integer(1024), value);
        assert_eq!(table.get_integer(1025), Value::Nil);
        assert_eq!(table.repeated_string_range(2, 100), Some((id, 99)));
        assert_eq!(table.pairs().count(), 1024);
        assert_eq!(
            table.next(Value::Number(1023.)).unwrap(),
            Some((Value::Number(1024.), value))
        );
        assert_eq!(table.next(Value::Number(1024.)).unwrap(), None);
        assert_eq!(table.small_strong_trace(1).unwrap().0, &[value]);
        assert_eq!(table.trace_slice(0, 64).1, &[value]);
        assert_eq!(table.copy_literal().unwrap().get_integer(512), value);
        table
            .set(Value::Number(512.), Value::Boolean(true))
            .unwrap();
        assert_eq!(table.get_integer(512), Value::Boolean(true));
        assert_eq!(table.get_integer(513), value);
        assert!(table.heap_bytes() > 0);
    }

    #[test]
    fn singleton_record_preserves_lookup_trace_and_traversal_when_expanded() {
        let first = StringId(0x100000001);
        let second = StringId(0x100000002);
        let key = Value::String(first);
        let other = Value::String(second);
        let value = Value::Table(TableId(0x100000003));
        let mut table = Table::with_inline_record();
        assert_eq!(table.next(Value::Nil).unwrap(), None);
        assert!(table.next(key).is_err());
        table.set(key, value).unwrap();
        assert_eq!(table.heap_bytes(), 0);
        assert_eq!(table.get(key), value);
        assert_eq!(table.get_string(first), value);
        let mut hint = 0;
        assert_eq!(table.get_string_cached(first, &mut hint), value);
        assert_eq!(hint, 1);
        assert_eq!(table.get_string_cached(second, &mut hint), Value::Nil);
        let mut scalar = Table::with_inline_record();
        scalar.set(key, Value::Number(1.)).unwrap();
        assert!(scalar.set_existing_string_scalar(first, Value::Number(2.)));
        assert!(scalar.set_string_scalar_in_place(first, Value::Number(3.), &mut hint, false));
        assert_eq!(scalar.get(key), Value::Number(3.));
        assert!(!scalar.set_string_scalar_in_place(second, Value::Number(4.), &mut hint, false));
        assert_eq!(
            scalar.overwrite_cached_number_prefix(&[first], &[4.], &[1]),
            1
        );
        assert_eq!(scalar.existing_scalar_global_slot(first), Some(1));
        assert!(scalar.set_cached_global_scalar(first, Value::Nil, &mut hint, true));
        assert!(!scalar.set_existing_string_scalar(first, Value::Number(5.)));
        assert!(!scalar.set_cached_global_scalar(first, Value::Number(5.), &mut hint, false));
        assert!(scalar.set_cached_global_scalar(first, Value::Number(5.), &mut hint, true));
        assert_eq!(scalar.get(key), Value::Number(5.));
        assert_eq!(scalar.fields_version(), 6);
        assert_eq!(scalar.string_keys_added(), 2);
        assert_eq!(scalar.heap_bytes(), 0);
        assert_eq!(table.pairs().collect::<Vec<_>>(), vec![(key, value)]);
        let (_, entries) = table.small_strong_trace(1).unwrap();
        assert_eq!(entries[0].trace_key(false), key);
        let (next, array, entries) = table.trace_slice(0, 1);
        assert_eq!(next, None);
        assert!(array.is_empty());
        assert_eq!(entries[0].value, value);
        assert_eq!(table.copy_literal().unwrap().get(key), value);
        assert!(!table.can_reserve_fresh_numeric_hash());
        assert!(!table.share_dense_sequence(3));
        table.clear_weak_hash_slots(0, 1);
        assert_eq!(table.get(key), Value::Nil);
        assert_eq!(table.next(key).unwrap(), None);
        table.set(other, Value::Nil).unwrap();
        assert!(table.next(other).is_err());
        table.set(key, value).unwrap();
        table.set(key, Value::Nil).unwrap();
        table.set(other, Value::Boolean(true)).unwrap();
        assert!(table.heap_bytes() > 0);
        assert_eq!(
            table.next(key).unwrap(),
            Some((other, Value::Boolean(true)))
        );
        table.set(key, value).unwrap();
        table.set(Value::Number(1.), Value::Boolean(false)).unwrap();
        assert_eq!(
            table.next(Value::Nil).unwrap(),
            Some((Value::Number(1.), Value::Boolean(false)))
        );
        assert_eq!(table.get(key), value);
        assert_eq!(table.get(other), Value::Boolean(true));
        let mut list = Table::with_inline_record();
        list.set(key, value).unwrap();
        list.grow_list_array(3).unwrap();
        list.set_grown_list(0, Value::Boolean(true));
        assert_eq!(list.get(key), value);
        assert_eq!(list.get_integer(1), Value::Boolean(true));
    }

    #[test]
    fn implicit_integer_hashes_retain_lookup_iteration_and_mutation_order() {
        let mut table = Table::default();
        table.set(Value::Number(1.), Value::Boolean(true)).unwrap();
        assert!(table.install_identity_range(0, -1, 64, usize::MAX));
        assert!(table.hash_part().identity_range().is_some());
        assert!(table.matches_integer_identity(0, -1, 64));
        for number in -63..=0 {
            assert_eq!(table.get_integer(number), Value::Number(number as f64));
        }
        assert_eq!(table.get(Value::Number(-64.)), Value::Nil);
        table.set(Value::Boolean(false), Value::Number(7.)).unwrap();
        assert!(table.hash_part().identity_range().is_some());
        let expected: Vec<_> = std::iter::once((Value::Number(1.), Value::Boolean(true)))
            .chain((0..64).map(|offset| IdentityRange::pair(-offset)))
            .chain(std::iter::once((Value::Boolean(false), Value::Number(7.))))
            .collect();
        assert_eq!(table.pairs().collect::<Vec<_>>(), expected);
        let mut key = Value::Nil;
        for &(expected_key, expected_value) in &expected {
            assert_eq!(
                table.next(key).unwrap(),
                Some((expected_key, expected_value))
            );
            key = expected_key;
        }
        assert_eq!(table.next(key).unwrap(), None);
        let (result, stats) = probe(1, || table.set(Value::Number(-31.), Value::Nil));
        assert!(result.is_err());
        assert_eq!(stats.attempts, 1);
        assert_eq!(table.pairs().collect::<Vec<_>>(), expected);
        table.set(Value::Number(-31.), Value::Nil).unwrap();
        assert!(table.hash_part().identity_range().is_none());
        assert_eq!(
            table.next(Value::Number(-31.)).unwrap(),
            Some(IdentityRange::pair(-32))
        );
        assert_eq!(table.get(Value::Number(-31.)), Value::Nil);
        assert_eq!(table.get(Value::Boolean(false)), Value::Number(7.));
        assert_eq!(table.pairs().count(), expected.len() - 1);
    }

    #[test]
    fn ascending_implicit_integer_hashes_have_the_first_insertion_order() {
        let mut table = Table::default();
        assert!(table.install_identity_range(-80, 1, 81, usize::MAX));
        assert_eq!(
            table.next(Value::Nil).unwrap(),
            Some(IdentityRange::pair(-80))
        );
        assert_eq!(
            table.next(Value::Number(-1.)).unwrap(),
            Some(IdentityRange::pair(0))
        );
        assert_eq!(table.next(Value::Number(0.)).unwrap(), None);
        assert_eq!(table.get(Value::Number(-0.)), Value::Number(0.));
        // Zero keys are canonical, but assigning a negative-zero value
        // must retain its sign, which is observable in Lua arithmetic.
        table.set(Value::Number(0.), Value::Number(-0.)).unwrap();
        assert!(matches!(
            table.get(Value::Number(0.)),
            Value::Number(v) if v.to_bits() == (-0.0f64).to_bits()
        ));
        assert!(table.hash_part().identity_range().is_none());
        let mut table = Table::default();
        assert!(table.install_identity_range(-80, 1, 81, usize::MAX));
        table
            .set(Value::Number(-42.), Value::Boolean(true))
            .unwrap();
        assert_eq!(table.get(Value::Number(-42.)), Value::Boolean(true));
        assert_eq!(
            table.next(Value::Number(-43.)).unwrap(),
            Some((Value::Number(-42.), Value::Boolean(true)))
        );
    }

    #[test]
    fn recycled_inline_hashes_clear_entries_and_reuse_the_same_block() {
        let mut spare = RecycledHashes::default();
        let mut old = Table::with_capacity(0, INLINE_HASH_ENTRIES).unwrap();
        let key = Value::String(StringId(1 << 32 | 17));
        old.set(key, Value::Boolean(true)).unwrap();
        old.set(hash_key(3), Value::Number(5.0)).unwrap();
        old.set(hash_key(2), Value::Nil).unwrap();
        let address = old.hash_part() as *const HashPart;
        let bytes = old.heap_bytes();
        spare.recycle(&mut old);
        assert!(old.hash.is_none());
        assert_eq!(spare.heap_bytes(), bytes);

        let mut fresh = Table::new_in(Memory::default());
        fresh
            .set_with_recycled_hash(Value::Number(1.0), Value::Nil, |_| 0, &mut spare)
            .unwrap();
        assert_eq!(spare.heap_bytes(), bytes);
        let (result, stats) = probe(1, || {
            fresh.set_with_recycled_hash(hash_key(1), Value::Boolean(false), |_| 0, &mut spare)
        });
        result.unwrap();
        assert_eq!(stats.attempts, 0);
        assert_eq!(fresh.hash_part() as *const HashPart, address);
        assert_eq!(spare.heap_bytes(), 0);
        assert_eq!(fresh.get(key), Value::Nil);
        assert_eq!(fresh.get(hash_key(3)), Value::Nil);
        assert_eq!(
            fresh.next(Value::Nil).unwrap(),
            Some((hash_key(1), Value::Boolean(false)))
        );
        assert_eq!(fresh.next(hash_key(1)).unwrap(), None);

        spare.recycle(&mut fresh);
        let (result, stats) = probe(1, || {
            Table::with_recycled_capacity(0, INLINE_HASH_ENTRIES, Memory::default(), &mut spare)
        });
        let mut fresh = result.unwrap();
        assert_eq!(stats.attempts, 0);
        assert_eq!(fresh.hash_part() as *const HashPart, address);
        assert_eq!(fresh.next(Value::Nil).unwrap(), None);
        for n in 1..=17 {
            fresh.set(hash_key(n), Value::Number(f64::from(n))).unwrap();
        }
        check_hash(&fresh, 17);
        spare.recycle(&mut fresh);
        assert_eq!(spare.heap_bytes(), 0, "large keyed storage is not retained");
    }

    #[test]
    fn fraction_array_sorts_exact_values_and_preserves_a_failed_widening() {
        let mut table = Table::default();
        let expected = |index: i32| Value::Number(f64::from(601 - index) / 1009.0);
        for index in 1..=600 {
            table
                .set(Value::Number(f64::from(index)), expected(index))
                .unwrap();
        }
        assert!(matches!(
            table.array,
            ArrayStorage::Scalars(ScalarArray::Fractions(_))
        ));
        assert!(table.sort_finite_numbers(600));
        for index in 1..=600 {
            assert_eq!(table.get_integer(i64::from(index)), expected(601 - index));
        }

        let key = Value::Number(1.0);
        let value = Value::Number(-0.0);
        let (failed, _) = probe(1, || table.set(key, value));
        assert_eq!(failed.unwrap_err().kind(), ErrorKind::Memory);
        assert!(matches!(
            table.array,
            ArrayStorage::Scalars(ScalarArray::Fractions(_))
        ));
        assert_eq!(table.get(key), expected(600));

        table.set(key, value).unwrap();
        assert!(matches!(table.array, ArrayStorage::Scalars(_)));
        assert!(matches!(table.get(key), Value::Number(n) if n.to_bits() == (-0.0_f64).to_bits()));
        assert_eq!(table.get_integer(600), expected(1));
    }

    #[test]
    fn scalar_array_preserves_signed_zero_and_widens_for_reserved_nan_bits() {
        let mut table = Table::default();
        for i in 1..=600 {
            table
                .set(Value::Number(f64::from(i)), Value::Number(-0.0))
                .unwrap();
        }
        assert!(table.array_values().is_none());
        table.set(Value::Number(3.0), Value::Nil).unwrap();
        table
            .set(Value::Number(4.0), Value::Boolean(false))
            .unwrap();
        assert_eq!(
            table.next(Value::Number(2.0)).unwrap(),
            Some((Value::Number(4.0), Value::Boolean(false)))
        );
        assert!(
            matches!(table.get_integer(1), Value::Number(value) if value.to_bits() == (-0.0_f64).to_bits())
        );
        for scalar in [Scalar::NIL, Scalar::FALSE, Scalar::TRUE] {
            let mut array = table.copy_literal().unwrap();
            array
                .set(Value::Number(5.0), Value::Number(f64::from_bits(scalar.0)))
                .unwrap();
            assert!(array.array_values().is_some());
            assert!(
                matches!(array.get_integer(5), Value::Number(value) if value.to_bits() == scalar.0)
            );
            assert_eq!(array.get_integer(3), Value::Nil);
            assert_eq!(array.get_integer(4), Value::Boolean(false));
        }
    }

    #[test]
    fn entry_keeps_key_payload_and_native_link_independent() {
        let live = Key::String(StringId(u64::MAX));
        let dead = live.dead().unwrap();
        let (bits, kind) = live.identity();
        let mut entry = Entry::new(live, Value::Nil);
        entry.set_next(LUA51_MAX_RECORDS as u32);
        assert_eq!(entry.key(), live);
        assert_eq!(entry.string_key(), Some(StringId(u64::MAX)));
        assert_eq!(entry.hash(), live.hash());

        entry.set_key(dead);
        assert_eq!(entry.next(), LUA51_MAX_RECORDS as u32);
        assert_eq!(entry.key(), dead);
        assert!(entry.matches_next(bits, kind));
        assert!(!entry.matches_key(bits, kind));

        let negative_zero = (-0.0_f64).to_bits();
        entry.set_key(Key::Number(negative_zero));
        let (bits, kind) = Key::Number(0).identity();
        assert!(entry.matches_key(bits, kind));
        assert_eq!(entry.hash(), Key::Number(0).hash());
        assert!(matches!(entry.key(), Key::Number(bits) if bits == negative_zero));
    }

    #[test]
    fn reserved_string_slots_require_insert_permission_and_a_plain_table() {
        let mut table = Table::with_capacity(0, 4).unwrap();
        let key = StringId(1);
        let second = StringId(2);
        let mut hint = 0;
        let version = table.fields_version();
        let added = table.string_keys_added();
        assert!(!table.set_string_scalar_in_place(key, Value::Number(1.0), &mut hint, false));
        assert!(table.set_string_scalar_in_place(key, Value::Number(1.0), &mut hint, true));
        assert_eq!(table.fields_version(), version.wrapping_add(1));
        assert_eq!(table.string_keys_added(), added.saturating_add(1));
        assert_eq!(table.get_string(key), Value::Number(1.0));

        table.set_metatable(Some(TableId(1)));
        assert!(!table.set_string_scalar_in_place(second, Value::Number(2.0), &mut hint, true));
        assert!(table.set_string_scalar_in_place(key, Value::Number(2.0), &mut hint, true));
        assert_eq!(table.get_string(key), Value::Number(2.0));
        assert_eq!(table.get_string(second), Value::Nil);
    }

    #[test]
    fn array_watch_tracks_two_distinct_blocks_before_invalidating() {
        let mut table = Table::default();
        table.watch_array();
        table.touch_array_at(ARRAY_WATCH_BLOCK);
        table.touch_array_at(0);
        table.touch_array_at(ARRAY_WATCH_BLOCK + 1);
        assert_eq!(
            table.array_change(),
            ArrayChange::Dirty {
                blocks: [1, 0],
                len: 2
            }
        );

        table.touch_array_at(2 * ARRAY_WATCH_BLOCK);
        table.touch_array_at(0);
        assert_eq!(table.array_change(), ArrayChange::Unwatched);

        table.watch_array();
        table.touch_array_at(ARRAY_WATCH_LIMIT - 1);
        assert_eq!(
            table.array_change(),
            ArrayChange::Dirty {
                blocks: [ARRAY_WATCH_LIMIT / ARRAY_WATCH_BLOCK - 1, 0],
                len: 1,
            }
        );
        table.touch_array_at(ARRAY_WATCH_LIMIT);
        assert_eq!(table.array_change(), ArrayChange::Unwatched);
    }
    #[test]
    fn max_numeric_key_keeps_live_values_across_block_edges() {
        let mut table = Table::with_capacity(129, 0).unwrap();
        for index in [1, 9, 10, 25, 26, 64, 65, 121, 128, 129] {
            let index = f64::from(index);
            let key = Value::Number(index);
            table.set(key, Value::Boolean(false)).unwrap();
            assert_eq!(table.max_numeric_key(), index);
            table.set(key, Value::Nil).unwrap();
            assert_eq!(table.max_numeric_key(), 0.0);
        }
    }
    #[test]
    fn next_keeps_sparse_array_order_before_hash_entries() {
        let mut table = Table::with_capacity(65, 1).unwrap();
        let first = Value::Number(10.0);
        let middle = Value::Number(35.0);
        let last = Value::Number(65.0);
        let hash = Value::Boolean(true);
        let value = Value::Boolean(false);
        for key in [first, middle, last, hash] {
            table.set(key, value).unwrap();
        }
        assert_eq!(table.next_entry(Value::Nil).unwrap(), Some((first, value)));
        table.set(first, Value::Nil).unwrap();
        assert_eq!(table.next_entry(first).unwrap(), Some((middle, value)));
        assert_eq!(table.next_entry(middle).unwrap(), Some((last, value)));
        assert_eq!(table.next_entry(last).unwrap(), Some((hash, value)));
        assert_eq!(table.next_entry(hash).unwrap(), None);
    }
    #[test]
    fn key_equality_preserves_each_variant_and_numeric_signed_zero() {
        let pairs = [
            (Key::Boolean(false), Key::Boolean(true)),
            (
                Key::Number(1.0_f64.to_bits()),
                Key::Number(2.0_f64.to_bits()),
            ),
            (Key::String(StringId(1)), Key::String(StringId(2))),
            (Key::Table(TableId(1)), Key::Table(TableId(2))),
            (Key::Function(FunctionId(1)), Key::Function(FunctionId(2))),
            (Key::Native(1), Key::Native(2)),
            (Key::Thread(ThreadId(1)), Key::Thread(ThreadId(2))),
            (Key::Userdata(UserdataId(1)), Key::Userdata(UserdataId(2))),
            (Key::LightUserdata(1), Key::LightUserdata(2)),
            (
                Key::ParserPrototype(ParserPrototypeId(1)),
                Key::ParserPrototype(ParserPrototypeId(2)),
            ),
        ];
        for (left, right) in pairs {
            assert_eq!(left, left);
            assert_eq!(right, right);
            assert_ne!(left, right, "{left:?} vs {right:?}");
        }

        let zero = Key::Number(0.0_f64.to_bits());
        let negative_zero = Key::Number((-0.0_f64).to_bits());
        assert_eq!(zero, negative_zero);
        assert_eq!(zero.hash(), negative_zero.hash());

        let distinct_tags = pairs.map(|(key, _)| key);
        for (i, left) in distinct_tags.iter().enumerate() {
            for right in &distinct_tags[i + 1..] {
                assert_ne!(left, right, "different key variants must not alias");
            }
        }
    }
    #[test]
    fn array_index_accepts_only_exact_positive_u32_keys() {
        for (number, expected) in [
            (f64::NEG_INFINITY, None),
            (-10.0, None),
            (-0.0, None),
            (0.0, None),
            (0.5, None),
            (1.0 - f64::EPSILON, None),
            (1.0, Some(0)),
            (1.0 + f64::EPSILON, None),
            (1.5, None),
            (2.0, Some(1)),
            (2.5, None),
            (f64::from(u32::MAX - 1), Some(u32::MAX as usize - 2)),
            (f64::from(u32::MAX), Some(u32::MAX as usize - 1)),
            (f64::from(u32::MAX) + 0.5, None),
            (f64::INFINITY, None),
            (f64::NAN, None),
        ] {
            assert_eq!(
                array_index(Value::Number(number)),
                expected,
                "key {number:?}"
            );
        }
        assert_eq!(array_index(Value::Nil), None);
        assert_eq!(array_index(Value::Boolean(true)), None);
    }
    #[test]
    fn integer_lookup_preserves_array_and_hash_keys() {
        let mut table = Table::with_capacity(3, 16).unwrap();
        table
            .set(Value::Number(-0.0), Value::Boolean(true))
            .unwrap();
        for (ordinal, index) in [
            i64::MIN,
            -i64::from(u32::MAX),
            -1,
            1,
            3,
            4,
            i64::from(u32::MAX),
            1 << 32,
            (1 << 32) + 1,
            (1 << 53) + 1,
            i64::MAX,
        ]
        .into_iter()
        .enumerate()
        {
            let value = Value::Number(ordinal as f64);
            table.set(Value::Number(index as f64), value).unwrap();
            assert_eq!(table.get_integer(index), value);
        }
        assert_eq!(table.get_integer(0), Value::Boolean(true));
        assert_eq!(table.get_integer(2), Value::Nil);
        assert_eq!(table.get_integer(5), Value::Nil);
    }
    #[test]
    fn numeric_hash_keys_and_array_keys_preserve_next_order() {
        let mut table = Table::with_capacity(3, 8).unwrap();
        let keys = [
            1.0,
            2.0,
            3.0,
            -0.0,
            -3.0,
            0.5,
            f64::from(u32::MAX),
            f64::INFINITY,
        ];
        for (i, &key) in keys.iter().enumerate() {
            table
                .set(Value::Number(key), Value::Number(i as f64))
                .unwrap();
        }
        assert_eq!(table.get(Value::Number(0.0)), Value::Number(3.0));
        table.set(Value::Number(0.0), Value::Number(30.0)).unwrap();
        assert_eq!(table.get(Value::Number(-0.0)), Value::Number(30.0));
        let mut seen = Vec::new();
        let mut current = Value::Nil;
        while let Some((key, value)) = table.next(current).unwrap() {
            seen.push((key, value));
            current = key;
        }
        let expected: Vec<_> = keys
            .iter()
            .enumerate()
            .map(|(i, &key)| {
                (
                    Value::Number(key),
                    Value::Number(if i == 3 { 30.0 } else { i as f64 }),
                )
            })
            .collect();
        assert_eq!(seen, expected);
        assert_eq!(table.get(Value::Number(f64::NAN)), Value::Nil);
        assert_eq!(
            table
                .set(Value::Number(f64::NAN), Value::Nil)
                .unwrap_err()
                .kind(),
            ErrorKind::Runtime
        );
        assert!(table.next(Value::Number(f64::NAN)).is_err());
    }
    #[test]
    fn next_hint_preserves_mixed_key_order_and_interleaved_cursors() {
        let mut table = Table::with_capacity(2, 8).unwrap();
        table.set(Value::Number(1.), Value::Number(11.)).unwrap();
        table.set(Value::Number(2.), Value::Number(22.)).unwrap();
        let keys = [
            Value::String(StringId((1u64 << 32) | 7)),
            Value::Table(TableId((2u64 << 32) | 3)),
            Value::Number(-0.0),
            Value::Boolean(false),
            Value::Number(-7.5),
        ];
        for (index, &key) in keys.iter().enumerate() {
            table.set(key, Value::Number((index + 30) as f64)).unwrap();
        }

        let expected = table.pairs().collect::<Vec<_>>();
        let mut actual = Vec::new();
        let mut key = Value::Nil;
        while let Some(pair) = table.next_entry(key).unwrap() {
            actual.push(pair);
            key = pair.0;
        }
        assert_eq!(actual, expected);
        assert_eq!(
            table.hash_part().next_hash_hint.load(Ordering::Relaxed) as u32,
            5
        );
        // Another iterator can overwrite the hint; the original cursor still
        // locates its exact key through the ordinary hash lookup.
        assert_eq!(
            table.next(keys[0]).unwrap(),
            Some((keys[1], Value::Number(31.)))
        );
        assert_eq!(
            table.next(Value::Number(0.)).unwrap(),
            Some((keys[3], Value::Number(33.)))
        );
        assert_eq!(
            table.next(Value::Number(2.)).unwrap(),
            Some((keys[0], Value::Number(30.)))
        );
        table
            .hash_part()
            .next_hash_hint
            .store(u64::from(u32::MAX), Ordering::Relaxed);
        assert_eq!(
            table.next(keys[1]).unwrap(),
            Some((keys[2], Value::Number(32.)))
        );
        assert!(table.next(Value::String(StringId(999))).is_err());
        assert!(table.next(Value::Table(TableId((3u64 << 32) | 3))).is_err());
        assert!(table.next(Value::Number(f64::NAN)).is_err());

        let (visited, stats) = probe(1, || {
            let mut current = Value::Nil;
            let mut visited = 0;
            while let Some((next, _)) = table.next_entry(current).unwrap() {
                visited += 1;
                current = next;
            }
            visited
        });
        assert_eq!(visited, expected.len());
        assert_eq!(stats.attempts, 0);
    }
    #[test]
    fn recent_hash_hint_shortcuts_only_exact_live_string_key_overwrites() {
        let a = StringId((1_u64 << 32) | 11);
        let b = StringId((1_u64 << 32) | 12);
        let mut table = Table::with_capacity(0, 4).unwrap();
        assert_eq!(table.hash_part().next_hash_hint.load(Ordering::Relaxed), 0);
        assert!(!table.set_existing_string_scalar(a, Value::Number(1.)));
        table.set(Value::String(a), Value::Number(2.)).unwrap();
        assert_eq!(table.hash_part().next_hash_hint.load(Ordering::Relaxed), 1);
        let (updated, stats) = probe(1, || table.set_existing_string_scalar(a, Value::Number(3.)));
        assert!(updated);
        assert_eq!(stats.attempts, 0);
        assert_eq!(table.get(Value::String(a)), Value::Number(3.));

        table.set(Value::String(b), Value::Number(4.)).unwrap();
        assert!(table.set_existing_string_scalar(a, Value::Number(5.)));
        assert!(table.set_existing_string_scalar(b, Value::Number(4.)));
        table.set(Value::String(a), Value::Number(5.)).unwrap();
        assert!(table.set_existing_string_scalar(a, Value::Number(6.)));
        table.set(Value::String(a), Value::Nil).unwrap();
        assert!(!table.set_existing_string_scalar(a, Value::Number(7.)));
        table.set(Value::String(a), Value::Number(8.)).unwrap();
        table
            .hash_part()
            .next_hash_hint
            .store(u64::from(u32::MAX), Ordering::Relaxed);
        assert!(table.set_existing_string_scalar(a, Value::Number(9.)));
        table.set(Value::String(a), Value::Number(9.)).unwrap();
        assert!(table.set_existing_string_scalar(a, Value::Number(10.)));
        assert_eq!(table.get(Value::String(a)), Value::Number(10.));
        assert_eq!(
            table.next(Value::String(a)).unwrap(),
            Some((Value::String(b), Value::Number(4.)))
        );
    }
    #[test]
    fn scalar_overwrites_find_four_rotating_string_keys_without_allocating() {
        let keys = [11, 12, 13, 14].map(|slot| StringId((1_u64 << 32) | slot));
        let mut table = Table::with_capacity(0, keys.len()).unwrap();
        for &key in &keys {
            table.set(Value::String(key), Value::Number(0.)).unwrap();
        }
        let original_bytes = table.heap_bytes();
        let ((), stats) = probe(1, || {
            for i in 1..=64 {
                for &key in &keys {
                    assert!(table.set_existing_string_scalar(key, Value::Number(i as f64)));
                }
            }
        });
        assert_eq!(stats.attempts, 0);
        assert_eq!(table.heap_bytes(), original_bytes);
        assert_eq!(
            table.pairs().collect::<Vec<_>>(),
            keys.map(|key| (Value::String(key), Value::Number(64.)))
        );
        table.set(Value::String(keys[0]), Value::Nil).unwrap();
        assert!(!table.set_existing_string_scalar(keys[0], Value::Number(65.)));
        assert_eq!(table.get(Value::String(keys[0])), Value::Nil);
    }
    #[test]
    fn next_hint_allows_deleted_controls_until_tombstones_are_compacted() {
        let mut table = Table::with_capacity(0, 5).unwrap();
        for n in 1..=5 {
            table.set(hash_key(n), Value::Number(n as f64)).unwrap();
        }
        assert_eq!(table.next(Value::Nil).unwrap().unwrap().0, hash_key(1));
        assert_eq!(table.next(hash_key(1)).unwrap().unwrap().0, hash_key(2));
        table.set(hash_key(2), Value::Nil).unwrap();
        assert_eq!(
            table.next(hash_key(2)).unwrap(),
            Some((hash_key(3), Value::Number(3.)))
        );
        table.set(hash_key(1), Value::Nil).unwrap();
        assert_eq!(
            table.next(hash_key(1)).unwrap(),
            Some((hash_key(3), Value::Number(3.)))
        );

        // The next insertion compacts tombstones. A stale physical index must
        // not make a removed key valid after it leaves the hash slots.
        table.set(hash_key(6), Value::Number(6.)).unwrap();
        assert!(table.next(hash_key(1)).is_err());
        assert!(table.next(hash_key(2)).is_err());
        assert_eq!(
            table.next(hash_key(3)).unwrap(),
            Some((hash_key(4), Value::Number(4.)))
        );
        let expected = table.pairs().collect::<Vec<_>>();
        let mut current = Value::Nil;
        for &pair in &expected {
            assert_eq!(table.next(current).unwrap(), Some(pair));
            current = pair.0;
        }
        assert_eq!(table.next(current).unwrap(), None);
    }
    #[test]
    fn lookups_agree_with_a_model_across_the_tagged_slot_boundary() {
        fn key(n: u32) -> Value {
            if n % 3 == 0 {
                Value::String(StringId(u64::from(n) | 1 << 32))
            } else {
                hash_key(n as i32)
            }
        }
        let mut table = Table::with_capacity(0, 0).unwrap();
        let mut model = std::collections::HashMap::new();
        // Grow through the largest tagged slot array into untagged words, with
        // deletions so that tombstone compaction rewrites the words as well.
        for n in 0..3000_u32 {
            table.set(key(n), Value::Number(f64::from(n))).unwrap();
            model.insert(n, f64::from(n));
            if n % 7 == 3 {
                table.set(key(n / 2), Value::Nil).unwrap();
                model.remove(&(n / 2));
            }
            if n % 97 == 0 || (700..800).contains(&n) {
                for probe in 0..n + 50 {
                    let expected = model.get(&probe).map_or(Value::Nil, |v| Value::Number(*v));
                    assert_eq!(table.get(key(probe)), expected, "key {probe} after {n}");
                }
            }
        }
        assert!(table.hash_part().slots.len() > TAGGED_SLOTS);
    }
    // The longest distance from an entry's home slot to the slot that holds it.
    fn longest_probe(table: &Table) -> usize {
        let mask = table.hash_part().slots.len() - 1;
        let (_, index) = Table::slot_tag(table.hash_part().slots.len(), 0);
        let mut longest = 0;
        for (slot, &word) in table.hash_part().slots.iter().enumerate() {
            if word != 0 {
                let entry = &table.hash_part().entries[(word & index) as usize - 1];
                let home = entry.hash() & mask;
                longest = longest.max(slot.wrapping_sub(home) & mask);
            }
        }
        longest
    }
    #[test]
    fn number_keys_spread_across_hash_slots() {
        // Keys whose bits differ only near the top of the word: small integers
        // and simple fractions, as in sparse arrays and beat-keyed tables.
        let families: [(&str, fn(u32) -> f64); 5] = [
            ("from two", |n| f64::from(n) + 2.0),
            ("negative", |n| -f64::from(n)),
            ("quarters", |n| f64::from(n) / 4.0),
            ("from zero", f64::from),
            ("large", |n| f64::from(n) * 65536.0 + 1e9),
        ];
        for (label, key) in families {
            let mut table = Table::with_capacity(0, 0).unwrap();
            for n in 0..4096 {
                table
                    .set(Value::Number(key(n)), Value::Boolean(true))
                    .unwrap();
            }
            if table.hash_part().slots.is_empty() {
                continue;
            }
            let longest = longest_probe(&table);
            assert!(
                longest < 64,
                "{label}: an entry sits {longest} slots from home"
            );
        }
    }
    fn check_hash(table: &Table, count: i32) {
        for n in 1..=count {
            assert_eq!(table.get(hash_key(n)), Value::Number(f64::from(n)));
        }
    }
    #[test]
    fn colocated_hash_storage_survives_moves_copies_and_growth() {
        let mut table = Table::with_capacity(0, INLINE_HASH_ENTRIES).unwrap();
        for n in 1..=INLINE_HASH_ENTRIES as i32 {
            table.set(hash_key(n), Value::Number(f64::from(n))).unwrap();
        }
        assert_eq!(table.hash_part().slots.heap_bytes(), 0);
        assert_eq!(table.hash_part().entries.allocated_capacity(), 0);
        let mut tables = [table.copy_literal().unwrap(), table];
        assert_eq!(tables[0].hash_part().slots.heap_bytes(), 0);
        assert_eq!(tables[0].hash_part().entries.allocated_capacity(), 0);
        for table in &mut tables {
            for n in INLINE_HASH_ENTRIES as i32 + 1..=17 {
                table.set(hash_key(n), Value::Number(f64::from(n))).unwrap();
            }
            assert!(table.hash_part().slots.heap_bytes() > 0);
            assert!(table.hash_part().entries.allocated_capacity() >= 17);
            check_hash(table, 17);
        }
    }

    #[test]
    fn fresh_numeric_hash_keeps_partial_capacity_and_iteration_order() {
        for (first, step, repeated) in [(0, -1, None), (-63, 1, Some(Value::Boolean(true)))] {
            let mut bulk = Table::with_capacity(0, 32).unwrap();
            let mut ordinary = Table::with_capacity(0, 32).unwrap();
            let written = ordinary
                .write_reserved_number_span(first, step, 64, repeated)
                .unwrap();
            let (actual, stats) = probe(0, || {
                bulk.fill_reserved_numeric_hash(first, step, 64, repeated)
            });
            assert_eq!(stats.attempts, 0);
            assert_eq!(actual, written);
            assert_eq!(actual, 32);
            assert_eq!(bulk.fields_version(), ordinary.fields_version());
            assert!(bulk.pairs().eq(ordinary.pairs()));
            for index in 0..64 {
                let key = Value::Number((first + step * index) as f64);
                assert_eq!(bulk.get(key), ordinary.get(key));
            }
        }
    }

    #[test]
    fn integer_identity_checks_writes_in_the_shared_array_and_hash() {
        let mut table = Table::default();
        assert!(table.share_dense_sequence(40));
        assert!(table.reserve_fresh_numeric_hash(40, usize::MAX));
        assert_eq!(table.fill_reserved_numeric_hash(0, -1, 40, None), 40);
        assert!(table.matches_integer_identity(40, -1, 80));
        assert!(!table.matches_integer_identity(40, -1, 81));
        table.set(Value::Number(-17.0), Value::Nil).unwrap();
        assert!(!table.matches_integer_identity(40, -1, 80));
        assert!(table.matches_integer_identity(40, -1, 57));
        table
            .set(Value::Number(17.0), Value::Boolean(false))
            .unwrap();
        assert!(!table.matches_integer_identity(40, -1, 57));
    }

    #[test]
    fn hash_reservations_preserve_values_and_pending_traversal_on_failure() {
        for initialized in [false, true] {
            let mut points = 0;
            // A first entry fits in the new header. Growing the populated
            // table reserves both its entries and its lookup words.
            let expected_points = if initialized { 2 } else { 1 };
            for nth in 0..=expected_points {
                let mut table = if initialized {
                    Table::with_capacity(0, 5).unwrap()
                } else {
                    Table::default()
                };
                let count = if initialized { 5 } else { 0 };
                for n in 1..=count {
                    table.set(hash_key(n), Value::Number(f64::from(n))).unwrap();
                }
                table.trace = TableTrace::Pending(false, false);
                let pairs = table.pairs().collect::<Vec<_>>();
                let (result, stats) = probe(nth, || table.set(hash_key(6), Value::Number(42.)));
                if nth == 0 {
                    points = stats.attempts;
                    assert_eq!(points, expected_points);
                    result.unwrap();
                } else {
                    assert!(nth <= points);
                    assert_eq!(stats.rejected, 1);
                    assert_eq!(result.unwrap_err().kind(), ErrorKind::Memory);
                    assert_eq!(table.get(hash_key(6)), Value::Nil);
                    assert_eq!(table.pairs().collect::<Vec<_>>(), pairs);
                    assert_eq!(table.trace, TableTrace::Pending(false, false));
                    table.set(hash_key(6), Value::Number(42.)).unwrap();
                }
                check_hash(&table, count);
                assert_eq!(table.get(hash_key(6)), Value::Number(42.));
            }
            eprintln!("TABLE_MUTATION_FAILURE_POINTS {points}");
        }
    }
    #[test]
    fn inline_list_keeps_values_when_the_array_grows() {
        let mut table = Table::default();
        table.grow_list_array(3).unwrap();
        assert!(matches!(table.array, ArrayStorage::Triplet { .. }));
        table.set_grown_list(0, Value::Number(1.0));
        table.set_grown_list(2, Value::Number(3.0));
        table.set(Value::Number(5.0), Value::Number(5.0)).unwrap();
        table.set(Value::Number(4.0), Value::Number(4.0)).unwrap();
        assert_eq!(table.array.len(), 5);
        assert_eq!(table.get(Value::Number(1.0)), Value::Number(1.0));
        assert_eq!(table.get(Value::Number(2.0)), Value::Nil);
        assert_eq!(table.get(Value::Number(3.0)), Value::Number(3.0));
        assert_eq!(table.get(Value::Number(4.0)), Value::Number(4.0));
        assert_eq!(table.get(Value::Number(5.0)), Value::Number(5.0));
    }

    #[test]
    fn a_failed_list_array_growth_keeps_nil_holes_and_existing_hash_values() {
        let mut table = Table::with_capacity(1, 3).unwrap();
        for index in [1, 3, 5, 9] {
            table
                .set(Value::Number(index as f64), Value::Number(index as f64))
                .unwrap();
        }
        table.trace = TableTrace::Pending(false, false);
        let before = table.pairs().collect::<Vec<_>>();
        let (result, stats) = probe(1, || table.grow_list_array(6));
        assert_eq!(stats.rejected, 1);
        assert_eq!(result.unwrap_err().kind(), ErrorKind::Memory);
        assert_eq!(table.array.len(), 1);
        assert_eq!(table.pairs().collect::<Vec<_>>(), before);
        assert_eq!(table.trace, TableTrace::Pending(false, false));
        table.grow_list_array(6).unwrap();
        for index in [1, 3, 5, 9] {
            assert_eq!(
                table.get(Value::Number(index as f64)),
                Value::Number(index as f64)
            );
        }
        for index in [2, 4, 6] {
            assert_eq!(table.get(Value::Number(index as f64)), Value::Nil);
        }
    }
    #[test]
    fn a_failed_array_migration_keeps_every_hash_entry_and_the_array_length() {
        for nth in 0..=1 {
            let mut table = Table::with_capacity(4, 0).unwrap();
            for n in (1..=4).chain(6..=20) {
                table
                    .set(Value::Number(f64::from(n)), Value::Number(f64::from(n)))
                    .unwrap();
            }
            table.trace = TableTrace::Pending(false, false);
            let pairs = table.pairs().collect::<Vec<_>>();
            let (result, stats) = probe(nth, || table.set(Value::Number(5.), Value::Number(5.)));
            if nth == 0 {
                result.unwrap();
                assert_eq!(stats.attempts, 1);
            } else {
                assert_eq!(stats.rejected, 1);
                assert_eq!(result.unwrap_err().kind(), ErrorKind::Memory);
                assert_eq!(table.array.len(), 4);
                assert_eq!(table.get(Value::Number(5.)), Value::Nil);
                assert_eq!(table.pairs().collect::<Vec<_>>(), pairs);
                assert_eq!(table.trace, TableTrace::Pending(false, false));
                table.set(Value::Number(5.), Value::Number(5.)).unwrap();
            }
            assert_eq!(table.array.len(), 20);
            for n in 1..=20 {
                assert_eq!(
                    table.get(Value::Number(f64::from(n))),
                    Value::Number(f64::from(n))
                );
            }
        }
        eprintln!("TABLE_MUTATION_FAILURE_POINTS 1");
    }
    #[test]
    fn tombstone_compaction_reuses_storage_when_the_allocator_rejects_every_request() {
        let mut table = Table::with_capacity(0, 5).unwrap();
        for n in 1..=5 {
            table.set(hash_key(n), Value::Number(f64::from(n))).unwrap();
        }
        table.set(hash_key(3), Value::Nil).unwrap();
        assert!(table.next(hash_key(3)).is_ok());
        table.trace = TableTrace::Pending(false, false);
        let (result, stats) = probe(1, || table.set(hash_key(6), Value::Number(42.)));
        result.unwrap();
        assert_eq!(stats.attempts, 0);
        assert_eq!(table.trace, TableTrace::Restart);
        assert!(table.next(hash_key(3)).is_err());
        assert_eq!(table.get(hash_key(6)), Value::Number(42.));
        for n in [1, 2, 4, 5] {
            assert_eq!(table.get(hash_key(n)), Value::Number(f64::from(n)));
        }
    }
    #[test]
    fn updates_and_deletions_need_no_allocation() {
        let mut table = Table::default();
        table.set(Value::Number(1.), Value::Number(17.)).unwrap();
        table.set(hash_key(2), Value::Number(25.)).unwrap();
        let (result, stats) = probe(1, || -> Result<(), Error> {
            table.set(Value::Number(1.), Value::Number(42.))?;
            table.set(hash_key(2), Value::Number(42.))?;
            table.set(hash_key(2), Value::Nil)?;
            table.set(hash_key(3), Value::Nil)
        });
        result.unwrap();
        assert_eq!(stats.attempts, 0);
        assert_eq!(table.get(Value::Number(1.)), Value::Number(42.));
        assert_eq!(table.get(hash_key(2)), Value::Nil);
    }
}

#[cfg(test)]
#[test]
fn global_triplets_keep_bounded_native_arrays_in_their_domain() {
    let memory = Memory::bounded(16384).unwrap();
    let before = memory.budget_usage().unwrap().0;
    let mut table = Table::with_native51_capacity(3, 0, memory.clone()).unwrap();
    assert!(matches!(table.array, ArrayStorage::Heap { .. }));
    assert!(memory.budget_usage().unwrap().0 >= before + 3 * size_of::<Value>());
    table.set(Value::Number(3.0), Value::Number(42.0)).unwrap();
    assert_eq!(table.get(Value::Number(3.0)), Value::Number(42.0));
    drop(table);
    assert_eq!(memory.budget_usage().unwrap().0, before);
    let table = Table::with_native51_capacity(3, 0, Memory::default()).unwrap();
    assert!(matches!(table.array, ArrayStorage::Triplet { .. }));
    assert!(table.array.memory().uses_global_allocator());
}

#[cfg(test)]
#[test]
fn short_inline_list_arrays_keep_holes_and_expand_normally() {
    for length in [1usize, 2] {
        let mut table = Table::default();
        table.grow_list_array(length).unwrap();
        assert!(table.array.is_inline_list());
        assert_eq!(table.heap_bytes(), 0);
        assert_eq!(table.array.len(), length);
        table.set_grown_list(length - 1, Value::Number(7.0));
        assert_eq!(table.get(Value::Number(length as f64)), Value::Number(7.0));
        let copy = table.copy_literal().unwrap();
        assert_eq!(copy.heap_bytes(), 0);
        assert_eq!(
            copy.pairs().collect::<Vec<_>>(),
            table.pairs().collect::<Vec<_>>()
        );
        table
            .set(Value::Number((length + 2) as f64), Value::Number(9.0))
            .unwrap();
        table
            .set(Value::Number((length + 1) as f64), Value::Number(8.0))
            .unwrap();
        assert_eq!(table.array.len(), length + 2);
        assert_eq!(table.get(Value::Number(length as f64)), Value::Number(7.0));
        assert_eq!(
            table.get(Value::Number((length + 1) as f64)),
            Value::Number(8.0)
        );
        assert_eq!(
            table.get(Value::Number((length + 2) as f64)),
            Value::Number(9.0)
        );
    }
}

#[cfg(test)]
#[test]
fn fresh_inline_records_preserve_default_fields_and_string_identity() {
    let key = StringId(0x1_0000_0005);
    for value in [
        Value::Nil,
        Value::Number(3.5),
        Value::Table(TableId(0x2_0000_0007)),
    ] {
        let table = Table::with_inline_string_field(key, value);
        assert_eq!(table.get_string(key), value);
        assert_eq!(table.fields_version, u32::from(value != Value::Nil));
        assert_eq!(table.string_keys_added, u32::from(value != Value::Nil));
        assert!(table.metatable().is_none());
        assert!(table.host_state().is_none());
        assert_eq!(table.heap_bytes(), 0);
    }
}
