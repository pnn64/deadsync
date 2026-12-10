//! Append-ordered constants with a temporary index for larger function pools.
use crate::{
    Error, Value,
    bytecode::{ChunkName, Constant, SharedChunkName},
    lexer::LexemeView,
    memory::{AstBuffer, PackedConstants, fallible::VecExt},
};

/// Direct VM constant binder used during synchronous VM-owned compilation.
pub(crate) trait ConstantBinder {
    fn intern_string(&mut self, bytes: &[u8]) -> Result<Value, Error>;
    fn commit_prototype(&mut self, values: &[Value]) -> Result<(), Error>;
}

#[derive(Default)]
pub(super) struct Constants {
    values: Vec<Constant>,
    bound: AstBuffer<Value>,
    strings: AstBuffer<u8>,
    slots: AstBuffer<u32>,
    /// Maps parser constant slots to one-based IDs assigned during emission.
    source_ids: AstBuffer<u32>,
    /// A string without a parser slot requires lookup by content for this pool.
    lookup_strings: bool,
    shared_source: Option<SharedChunkName>,
}

#[derive(Clone, Copy)]
enum Key<'a> {
    Nil,
    Boolean(bool),
    Number(f64),
    String(&'a [u8]),
}
enum Entry {
    Present(u32),
    Vacant(usize, u32),
}
const LINEAR: usize = usize::MAX;
const INDEX_AT: usize = 16;

// Rebuild chooses a power-of-two bucket count above the largest stored
// one-based ID; append rebuilds before that ID exceeds the mask. Use every
// remaining hash bit to avoid touching unrelated constant records.
#[inline]
fn bucket_index_mask(buckets: usize) -> u32 {
    u32::try_from(buckets - 1).unwrap_or(u32::MAX)
}

trait LookupKey {
    fn lookup_hash(&self) -> Option<usize>;
    fn matches_constant(&self, value: &Constant, strings: &[u8]) -> bool;
}
impl LookupKey for Key<'_> {
    #[inline]
    fn lookup_hash(&self) -> Option<usize> {
        self.hash()
    }
    #[inline]
    fn matches_constant(&self, value: &Constant, strings: &[u8]) -> bool {
        self.matches(value, strings)
    }
}
#[derive(Clone, Copy)]
enum ScalarKey {
    Nil,
    Boolean(bool),
    Number(f64),
}
impl LookupKey for ScalarKey {
    #[inline]
    fn lookup_hash(&self) -> Option<usize> {
        match *self {
            Self::Nil => Some(mix_bits(0x9e3779b97f4a7c15)),
            Self::Boolean(v) => Some(mix_bits(0xc2b2ae3d27d4eb4f ^ u64::from(v))),
            Self::Number(v) => number_hash(v),
        }
    }
    #[inline]
    fn matches_constant(&self, value: &Constant, _: &[u8]) -> bool {
        match (*self, value) {
            (Self::Nil, Constant::Nil) => true,
            (Self::Boolean(a), Constant::Boolean(b)) => a == *b,
            (Self::Number(a), Constant::Number(b)) => a == *b,
            _ => false,
        }
    }
}
impl LookupKey for &[u8] {
    #[inline]
    fn lookup_hash(&self) -> Option<usize> {
        Some(crate::hash::hash_bytes(self) as usize)
    }
    #[inline]
    fn matches_constant(&self, value: &Constant, strings: &[u8]) -> bool {
        value.string(strings).is_some_and(|other| other == *self)
    }
}
#[inline]
fn mix_bits(bits: u64) -> usize {
    let hash = (bits ^ (bits >> 32)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    (hash ^ (hash >> 32)) as usize
}
#[inline]
fn number_hash(v: f64) -> Option<usize> {
    if v.is_nan() {
        return None;
    }
    Some(mix_bits(
        0x165667b19e3779f9 ^ if v == 0.0 { 0 } else { v.to_bits() },
    ))
}
impl<'a> Key<'a> {
    fn from_constant(value: &'a Constant, strings: &'a [u8]) -> Self {
        match value {
            Constant::Nil => Key::Nil,
            Constant::Boolean(v) => Key::Boolean(*v),
            Constant::Number(v) => Key::Number(*v),
            Constant::String(_) | Constant::PooledString { .. } | Constant::SharedString(_) => {
                Key::String(value.string(strings).expect("constant string"))
            }
        }
    }
    fn matches(self, value: &Constant, strings: &[u8]) -> bool {
        match (self, value) {
            (Self::Nil, Constant::Nil) => true,
            (Self::Boolean(a), Constant::Boolean(b)) => a == *b,
            (Self::Number(a), Constant::Number(b)) => a == *b,
            (Self::String(a), b) => b.string(strings).is_some_and(|b| a == b),
            _ => false,
        }
    }
    fn hash(self) -> Option<usize> {
        let bits = match self {
            Self::Nil => 0x9e3779b97f4a7c15,
            Self::Boolean(v) => 0xc2b2ae3d27d4eb4f ^ u64::from(v),
            // Numeric equality merges both zero signs; the stored first value
            // and the compiler's existing zero-sign selection are unchanged.
            Self::Number(v) => return number_hash(v),
            Self::String(bytes) => return Some(crate::hash::hash_bytes(bytes) as usize),
        };
        // Fold the high bits down before multiplying. Nearby integral and
        // fractional constants often share their low representation bits.
        Some(mix_bits(bits))
    }
}

/// Root constant indexes and source bytes can live in bounded synchronous
/// compiler storage; the published constant records remain independently owned.
pub(super) struct Workspace {
    bound: [std::mem::MaybeUninit<Value>; 256],
    strings: [std::mem::MaybeUninit<u8>; 1024],
    slots: [std::mem::MaybeUninit<u32>; 256],
    source_ids: [std::mem::MaybeUninit<u32>; 256],
}
impl Default for Workspace {
    fn default() -> Self {
        Self {
            bound: [const { std::mem::MaybeUninit::uninit() }; 256],
            strings: [const { std::mem::MaybeUninit::uninit() }; 1024],
            slots: [const { std::mem::MaybeUninit::uninit() }; 256],
            source_ids: [const { std::mem::MaybeUninit::uninit() }; 256],
        }
    }
}
impl Constants {
    #[allow(unsafe_code)]
    pub(super) unsafe fn attach_workspace(&mut self, workspace: &mut Workspace) {
        // SAFETY: closed compilation retains the exclusive workspace until
        // detach, including when its root function sits in the parent list.
        fn attach<T>(buffer: &mut AstBuffer<T>, storage: &mut [std::mem::MaybeUninit<T>]) {
            if buffer.capacity() == 0 {
                unsafe {
                    let len = storage.len();
                    buffer.attach(std::ptr::NonNull::from(storage).cast(), len);
                }
            }
        }
        attach(&mut self.bound, &mut workspace.bound);
        attach(&mut self.strings, &mut workspace.strings);
        attach(&mut self.slots, &mut workspace.slots);
        attach(&mut self.source_ids, &mut workspace.source_ids);
    }
    #[allow(unsafe_code)]
    pub(super) unsafe fn attach_direct_workspace(
        &mut self,
        bound: &mut [std::mem::MaybeUninit<Value>],
        strings: &mut [std::mem::MaybeUninit<u8>],
        slots: &mut [std::mem::MaybeUninit<u32>],
    ) {
        // SAFETY: closed direct compilation retains the exclusive slices until
        // detach, including when its root function sits in the parent list.
        // Direct compilation never populates `source_ids`.
        fn attach<T>(buffer: &mut AstBuffer<T>, storage: &mut [std::mem::MaybeUninit<T>]) {
            if buffer.capacity() == 0 {
                unsafe {
                    let len = storage.len();
                    buffer.attach(std::ptr::NonNull::from(storage).cast(), len);
                }
            }
        }
        attach(&mut self.bound, bound);
        attach(&mut self.strings, strings);
        attach(&mut self.slots, slots);
    }
    pub(super) fn detach_workspace(&mut self) {
        debug_assert!(
            self.values.is_empty()
                && self.bound.is_empty()
                && self.strings.is_empty()
                && self.slots.is_empty()
                && self.source_ids.is_empty()
        );
        self.bound.detach();
        self.strings.detach();
        self.slots.detach();
        self.source_ids.detach();
    }
    #[cfg(test)]
    pub(super) fn workspace_owned(&self) -> bool {
        self.bound.capacity() == self.bound.allocated_capacity()
            && self.strings.capacity() == self.strings.allocated_capacity()
            && self.slots.capacity() == self.slots.allocated_capacity()
            && self.source_ids.capacity() == self.source_ids.allocated_capacity()
    }
    pub(super) fn bound_values(&self) -> &[Value] {
        &self.bound
    }
    pub(super) fn retain_source(&mut self, source: &[u8], name: ChunkName<'_>) {
        if let ChunkName::Shared(owner) = name
            && source.len() >= 4096
            && std::ptr::eq(source, name.bytes())
        {
            self.shared_source = Some(owner.clone());
        }
    }
    pub(super) fn len(&self) -> usize {
        self.values.len()
    }

    pub(super) fn stored(&self, index: usize) -> Option<(&Constant, &[u8])> {
        Some((self.values.get(index)?, &self.strings))
    }

    /// The parser can first learn the root's zero sign in a later batch.
    pub(super) fn set_zero_sign(&mut self, negative: bool) {
        if let Some(constant) = self
            .values
            .iter_mut()
            .find(|constant| matches!(constant, Constant::Number(number) if *number == 0.0))
        {
            *constant = Constant::Number(if negative { -0.0 } else { 0.0 });
        }
    }

    pub(super) fn values_capacity(&self) -> usize {
        self.values.capacity()
    }

    pub(super) fn reuse_empty_values(&mut self, other: &mut Self) {
        debug_assert!(self.values.is_empty() && other.values.is_empty());
        std::mem::swap(&mut self.values, &mut other.values);
    }

    pub(super) fn take_lookup_slots(&mut self) -> Vec<u32> {
        // Only the independent direct emitter transfers this owned index.
        std::mem::take(&mut self.slots).into_vec()
    }

    pub(super) fn restore_lookup_slots(&mut self, mut slots: Vec<u32>) {
        slots.clear();
        self.slots = AstBuffer::from_vec(slots);
    }

    /// Publish the exact-size pools, keeping their work buffers for reuse.
    #[cfg(test)]
    pub fn finish(&mut self) -> Result<PackedConstants, Error> {
        self.finish_reusing(PackedConstants::default())
    }

    #[inline(never)]
    pub fn finish_reusing(&mut self, mut pool: PackedConstants) -> Result<PackedConstants, Error> {
        pool.try_replace(&mut self.values, &self.strings)?;
        self.clear();
        Ok(pool)
    }

    #[cold]
    #[inline(never)]
    pub fn finish_transferring<const ALLOW_SPARE: bool>(
        &mut self,
        mut pool: PackedConstants,
    ) -> Result<PackedConstants, Error> {
        if !pool.try_take_values::<ALLOW_SPARE>(&mut self.values, &self.strings)? {
            return self.finish_reusing(pool);
        }
        self.clear();
        Ok(pool)
    }
    pub fn clear(&mut self) {
        self.values.clear();
        self.bound.clear();
        self.strings.clear();
        self.slots.clear();
        self.source_ids.clear();
        self.lookup_strings = false;
        self.shared_source = None;
    }
    #[cold]
    #[inline(never)]
    fn rebuild(&mut self) -> Result<(), Error> {
        self.slots.clear();
        self.slots
            .try_resize_copy((self.values.len() * 2).next_power_of_two(), 0)?;
        let mask = self.slots.len() - 1;
        let tag_mask = !bucket_index_mask(self.slots.len());
        for (id, value) in self.values.iter().enumerate() {
            if !self.lookup_strings
                && matches!(
                    value,
                    Constant::String(_) | Constant::PooledString { .. } | Constant::SharedString(_)
                )
            {
                continue;
            }
            let Some(hash) = Key::from_constant(value, &self.strings).hash() else {
                continue;
            };
            let mut slot = hash & mask;
            while self.slots[slot] != 0 {
                slot = (slot + 1) & mask;
            }
            self.slots[slot] = (id as u32 + 1) | (hash as u32 & tag_mask);
        }
        Ok(())
    }
    #[inline]
    fn lookup(&mut self, key: impl LookupKey) -> Result<Entry, Error> {
        // A zero slot reserves one encoding. Preserve the original complete
        // u32 ID range by using the linear path at its last representable ID.
        if self.values.len() < INDEX_AT || self.values.len() >= u32::MAX as usize {
            return Ok(self
                .values
                .iter()
                .position(|v| key.matches_constant(v, &self.strings))
                .map_or(Entry::Vacant(LINEAR, 0), |id| Entry::Present(id as u32)));
        }
        if self.slots.is_empty() {
            self.rebuild()?;
        }
        let Some(hash) = key.lookup_hash() else {
            return Ok(Entry::Vacant(LINEAR, 0));
        };
        let mask = self.slots.len() - 1;
        let index_mask = bucket_index_mask(self.slots.len());
        let tag_mask = !index_mask;
        let tag = hash as u32 & tag_mask;
        let mut slot = hash & mask;
        loop {
            let entry = self.slots[slot];
            if entry == 0 {
                return Ok(Entry::Vacant(slot, tag));
            }
            if entry & tag_mask == tag {
                let id = (entry & index_mask) - 1;
                if key.matches_constant(&self.values[id as usize], &self.strings) {
                    return Ok(Entry::Present(id));
                }
            }
            slot = (slot + 1) & mask;
        }
    }
    fn append(&mut self, value: Constant, slot: usize, tag: u32) -> Result<Option<u32>, Error> {
        let Ok(id) = u32::try_from(self.values.len()) else {
            return Ok(None);
        };
        self.values.try_push(value)?;
        if !self.slots.is_empty() && id != u32::MAX && slot != LINEAR {
            if self.values.len() * 4 >= self.slots.len() * 3 {
                self.rebuild()?;
            } else {
                self.slots[slot] = (id + 1) | tag;
            }
        }
        Ok(Some(id))
    }
    pub fn intern(&mut self, value: Constant) -> Result<Option<u32>, Error> {
        self.intern_with_binder(value, None)
    }
    #[cold]
    #[inline(never)]
    fn intern_string_constant(
        &mut self,
        value: Constant,
        binder: Option<&mut (dyn ConstantBinder + '_)>,
    ) -> Result<Option<u32>, Error> {
        self.enable_string_lookup();
        let entry = match Key::from_constant(&value, &[]) {
            Key::String(bytes) => self.lookup(bytes)?,
            key => self.lookup(key)?,
        };
        match entry {
            Entry::Present(id) => Ok(Some(id)),
            Entry::Vacant(slot, tag) => {
                let bound = match binder {
                    Some(binder) => Some(binder.intern_string(
                        value.string(&self.strings).expect("constant string"),
                    )?),
                    None => None,
                };
                let id = self.append(value, slot, tag)?;
                if id.is_some()
                    && let Some(bound) = bound
                {
                    self.bound.try_push(bound)?;
                }
                Ok(id)
            }
        }
    }

    pub fn intern_with_binder(
        &mut self,
        value: Constant,
        binder: Option<&mut (dyn ConstantBinder + '_)>,
    ) -> Result<Option<u32>, Error> {
        let key = match value {
            Constant::Number(number) => ScalarKey::Number(number),
            Constant::Nil => ScalarKey::Nil,
            Constant::Boolean(flag) => ScalarKey::Boolean(flag),
            Constant::String(_) | Constant::PooledString { .. } | Constant::SharedString(_) => {
                return self.intern_string_constant(value, binder);
            }
        };
        match self.lookup(key)? {
            Entry::Present(id) => Ok(Some(id)),
            Entry::Vacant(slot, tag) => {
                let (constant, bound) = match key {
                    ScalarKey::Nil => (Constant::Nil, Value::Nil),
                    ScalarKey::Boolean(v) => (Constant::Boolean(v), Value::Boolean(v)),
                    ScalarKey::Number(v) => (Constant::Number(v), Value::Number(v)),
                };
                let id = self.append(constant, slot, tag)?;
                if id.is_some() && binder.is_some() {
                    self.bound.try_push(bound)?;
                }
                Ok(id)
            }
        }
    }
    #[cfg(test)]
    pub fn string(&mut self, bytes: &[u8]) -> Result<Option<u32>, Error> {
        self.string_with_binder(bytes, None)
    }
    #[inline(never)]
    pub fn string_with_binder(
        &mut self,
        bytes: &[u8],
        binder: Option<&mut (dyn ConstantBinder + '_)>,
    ) -> Result<Option<u32>, Error> {
        self.enable_string_lookup();
        match self.lookup(bytes)? {
            Entry::Present(id) => Ok(Some(id)),
            Entry::Vacant(slot, tag) => {
                let bound = match binder {
                    Some(binder) => Some(binder.intern_string(bytes)?),
                    None => None,
                };
                let id = self.append_string(bytes, slot, tag)?;
                if id.is_some()
                    && let Some(bound) = bound
                {
                    self.bound.try_push(bound)?;
                }
                Ok(id)
            }
        }
    }

    fn enable_string_lookup(&mut self) {
        if !self.lookup_strings {
            self.lookup_strings = true;
            // A later lookup must include previously emitted strings.
            self.slots.clear();
        }
    }

    #[cold]
    #[inline(never)]
    fn append_owned_string(&mut self, bytes: &[u8], slot: usize, tag: u32) -> Result<Option<u32>, Error> {
        let value = Constant::try_string(bytes)?;
        self.append(value, slot, tag)
    }

    fn append_string(&mut self, bytes: &[u8], slot: usize, tag: u32) -> Result<Option<u32>, Error> {
        if bytes.len() >= 4096
            && let Some(value) = self.shared_string(bytes)?
        {
            return self.append(value, slot, tag);
        }
        let start = self.strings.len();
        let Some(end) = start
            .checked_add(bytes.len())
            .and_then(|end| u32::try_from(end).ok())
        else {
            return self.append_owned_string(bytes, slot, tag);
        };
        self.strings.try_extend_from_slice(bytes)?;
        self.append(
            Constant::PooledString {
                start: start as u32,
                end,
            },
            slot,
            tag,
        )
    }

    #[cold]
    #[inline(never)]
    fn shared_string(&self, bytes: &[u8]) -> Result<Option<Constant>, Error> {
        let Some(source) = &self.shared_source else {
            return Ok(None);
        };
        // The name's buffer includes the Lua string terminator. The byte
        // span has to come from this actual source, even for escaped strings.
        let Some(start) = (bytes.as_ptr() as usize).checked_sub(source.as_ptr() as usize) else {
            return Ok(None);
        };
        let Some(end) = start.checked_add(bytes.len()) else {
            return Ok(None);
        };
        if end > source.len() - 1 || !std::ptr::eq(bytes, &source[start..end]) {
            return Ok(None);
        }
        Ok(Some(Constant::try_shared_string(source, start..end)?))
    }

    fn source_id(&self, slot: usize) -> Option<u32> {
        self.source_ids.get(slot).and_then(|id| id.checked_sub(1))
    }

    pub(super) fn emitted_string(&self, spelling: LexemeView<'_>) -> Option<u32> {
        self.source_id(spelling.string_slot()?)
    }

    fn remember_source(&mut self, slot: usize, id: Option<u32>) -> Result<(), Error> {
        if let Some(encoded) = id.and_then(|id| id.checked_add(1)) {
            if slot >= self.source_ids.len() {
                self.source_ids.try_resize_copy(slot + 1, 0)?;
            }
            self.source_ids[slot] = encoded;
        }
        Ok(())
    }

    pub fn source_number(&mut self, slot: usize, number: f64) -> Result<Option<u32>, Error> {
        if let Some(id) = self.source_id(slot) {
            debug_assert!(
                matches!(&self.values[id as usize], Constant::Number(value) if *value == number)
            );
            return Ok(Some(id));
        }
        let id = self.intern(Constant::Number(number))?;
        self.remember_source(slot, id)?;
        Ok(id)
    }

    #[cfg(test)]
    pub fn source_string<'a>(
        &mut self,
        spelling: impl Into<LexemeView<'a>>,
        source: &[u8],
    ) -> Result<Option<u32>, Error> {
        self.source_string_with_binder(spelling, source, None)
    }
    #[inline(always)]
    pub fn source_string_with_binder<'a>(
        &mut self,
        spelling: impl Into<LexemeView<'a>>,
        source: &[u8],
        binder: Option<&mut (dyn ConstantBinder + '_)>,
    ) -> Result<Option<u32>, Error> {
        self.source_string_view_with_binder(spelling.into(), source, binder)
    }

    #[inline(never)]
    fn source_string_view_with_binder(
        &mut self,
        spelling: LexemeView<'_>,
        source: &[u8],
        binder: Option<&mut (dyn ConstantBinder + '_)>,
    ) -> Result<Option<u32>, Error> {
        let Some(slot) = spelling.string_slot() else {
            return self.string_with_binder(spelling.bytes(source), binder);
        };
        if let Some(id) = self.source_id(slot) {
            debug_assert_eq!(
                self.values[id as usize].string(&self.strings),
                Some(spelling.bytes(source))
            );
            return Ok(Some(id));
        }
        let bytes = spelling.bytes(source);
        let id = if self.lookup_strings {
            self.string_with_binder(bytes, binder)?
        } else {
            // The parser already established that different slots denote
            // different strings. Keep IDs in first-emission order.
            let bound = match binder {
                Some(binder) => Some(binder.intern_string(bytes)?),
                None => None,
            };
            let id = self.append_string(bytes, LINEAR, 0)?;
            if id.is_some()
                && let Some(bound) = bound
            {
                self.bound.try_push(bound)?;
            }
            id
        };
        self.remember_source(slot, id)?;
        Ok(id)
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[test]
#[allow(unsafe_code)]
fn scoped_constant_indexes_publish_owned_data_and_detach() {
    let mut workspace = Workspace::default();
    let mut constants = Constants::default();
    // SAFETY: the scope outlives the constant work buffers.
    unsafe {
        constants.attach_workspace(&mut workspace);
    }
    for n in 0..40 {
        assert_eq!(
            constants.intern(Constant::Number(n as f64)).unwrap(),
            Some(n)
        );
    }
    assert_eq!(constants.string(b"example").unwrap(), Some(40));
    assert_eq!(constants.string(b"example").unwrap(), Some(40));
    assert!(!constants.workspace_owned());
    let pool = constants.finish().unwrap();
    constants.detach_workspace();
    assert!(constants.workspace_owned());
    assert_eq!(pool.values().len(), 41);
    assert_eq!(
        pool.values()[40].string(pool.strings()),
        Some(&b"example"[..])
    );
}

#[cfg(test)]
#[test]
fn adaptive_constant_index_leaves_all_unused_bits_for_the_fingerprint() {
    for count in [32usize, 64, 256, 65536, 1 << 24] {
        assert_eq!(bucket_index_mask(count), count as u32 - 1);
    }
    #[cfg(target_pointer_width = "64")]
    assert_eq!(bucket_index_mask(1 << 33), u32::MAX);
}
