//! Register dispatch, interned byte strings, and native Lua tables.

use crate::{
    Error, ErrorKind, FunctionId, ParserPrototypeId, Program, StringId, TableId, ThreadId,
    UserdataId, Value,
    bytecode::{
        COMPARE_BRANCH, ChunkName, Constant, OPEN, OPEN_ARGS, Op, ProgramData, ProgramOwner,
        Prototype, SharedChunkName, Upvalue,
    },
    locale::parse_number,
    table::Table,
};
// Keep the full 64-bit identity, but place its discriminator in the frame's
// existing padding rather than paying for an independently aligned enum.
macro_rules! frame {
    (function: $kind:expr, $($fields:tt)*) => {{
        let (function_id, native) = $kind.parts();
        Frame { function_id, native, $($fields)* }
    }};
}

#[cfg(test)]
mod binding_tests;
mod console;
mod debug;
mod errors;
mod forwarding;
mod fresh_triplet;
mod gc;
mod hooks;
mod host;
mod identity;
pub(crate) mod io;
mod limits;
mod loads;
mod math;
mod memory_limit;
mod meta;
mod native;
mod native_fast;
mod numeric_leaf;
mod os;
mod package;
mod radix_selector;
mod reductions;
mod return_argument;
mod run;
mod simple;
mod standalone;
mod strings;
mod table_literals;
mod table_search;
mod tables;
mod threads;
mod traces;
mod userdata;
use crate::arena::{Arena, index as slot_index};
use crate::memory::{
    Buffer, Memory, Shared,
    capture_pool::{CapturePool, Captures},
    short_strings::{ShortString, ShortStrings},
};
pub use gc::{GcOperation, HeapStats, Root};
pub use host::{
    HostCall, HostFunction, HostThreadState, IndexResolver, IndexView, NativeBuiltinBody,
    NativeCallStatus, NativeDebugFrame, NativeDebugInfo, NativeDebugString, NativeHook,
    NativeHookEvent, NativeHookInfo, NativeLoadStatus, NativeStack, NativeThreadStack,
    NumberFields, TableSnapshot, TripletFieldResolver, TripletResolver,
};
pub use memory_limit::MemoryUsage;
use native::format_number;
pub use threads::NativeThreadStatus;

// Lua 5.1's lua_Integer is ptrdiff_t. The supported SSE2/MSVC profiles
// truncate valid numbers and return the native minimum for invalid ranges.
fn lua_integer(number: f64) -> i64 {
    let minimum = isize::MIN as f64;
    if (minimum..-minimum).contains(&number) {
        number as isize as i64
    } else {
        isize::MIN as i64
    }
}

/// Stable Lua string storage, including the C API's trailing zero byte.
#[derive(Debug)]
struct ByteString {
    storage: StringStorage,
    hash: usize,
}

#[derive(Debug)]
enum StringStorage {
    Owned(Buffer<u8>),
    Packed(Shared<[u8]>),
    SharedName(SharedChunkName),
    Short(ShortString),
}

impl ByteString {
    fn try_new(bytes: &[u8], hash: usize, memory: Memory) -> Result<Self, Error> {
        let size = bytes.len().checked_add(1).ok_or_else(Error::memory)?;
        let mut storage = Buffer::new_in(memory);
        storage
            .try_reserve_exact(size)
            .map_err(|_| Error::memory())?;
        storage.extend_from_slice(bytes);
        storage.push(0);
        // Keep the vector: shrinking an overallocated buffer to a boxed slice
        // must not introduce an infallible reallocation on this failure path.
        Ok(Self {
            storage: StringStorage::Owned(storage),
            hash,
        })
    }
    #[cold]
    fn share_chunk_name(&mut self) -> Result<(), Error> {
        if let StringStorage::Owned(bytes) = &mut self.storage {
            let mut shared =
                SharedChunkName::try_new_in(Buffer::new_in(Memory::default()), Memory::default())?;
            *shared.get_mut().expect("new shared allocation") = std::mem::take(bytes);
            self.storage = StringStorage::SharedName(shared);
        }
        Ok(())
    }

    fn chunk_name(&self) -> ChunkName<'_> {
        match &self.storage {
            StringStorage::SharedName(bytes) => ChunkName::Shared(bytes),
            _ => ChunkName::Bytes(self),
        }
    }

    fn c_bytes(&self) -> &[u8] {
        match &self.storage {
            StringStorage::Owned(storage) => storage,
            StringStorage::Packed(storage) => storage,
            StringStorage::SharedName(storage) => storage,
            StringStorage::Short(storage) => storage.c_bytes(),
        }
    }
    fn storage_bytes(&self) -> usize {
        match &self.storage {
            StringStorage::Owned(storage) => storage.capacity(),
            StringStorage::SharedName(storage) => storage.capacity(),
            StringStorage::Packed(_) | StringStorage::Short(_) => 0,
        }
    }
}
impl std::ops::Deref for ByteString {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        let bytes = self.c_bytes();
        &bytes[..bytes.len() - 1]
    }
}
impl AsRef<[u8]> for ByteString {
    fn as_ref(&self) -> &[u8] {
        self
    }
}

#[derive(Debug, Default)]
struct Strings {
    bytes: Arena<ByteString>,
    reclaimed_epoch: u64,
    buckets: Buffer<u32>,
    payload_bytes: usize,
    // The owner list charges shared payloads once and releases empty blocks
    // during sweep. Each interned string retains its own terminated view.
    packed: Buffer<Shared<Buffer<u8>>>,
    packed_bytes: usize,
    short: ShortStrings,
}

impl Strings {
    const REPEATED_HASH_MIN: usize = 4096;

    // Arena slots are one-based in buckets. Use the remaining bits for a hash
    // tag until the arena's high-water mark requires the entire word.
    const BUCKET_INDEX_MASK: u32 = (1 << if cfg!(test) { 10 } else { 24 }) - 1;

    fn new_in(memory: Memory) -> Self {
        Self {
            bytes: Arena::new_in(memory.clone()),
            reclaimed_epoch: 0,
            buckets: Buffer::new_in(memory.clone()),
            payload_bytes: 0,
            packed: Buffer::new_in(memory.clone()),
            packed_bytes: 0,
            short: ShortStrings::new_in(memory),
        }
    }
    fn hash(bytes: &[u8]) -> usize {
        if bytes.len() >= Self::REPEATED_HASH_MIN && Self::is_repetition(bytes, bytes[0]) {
            return Self::repeated_hash(bytes[0], bytes.len());
        }
        crate::hash::hash_bytes(bytes) as usize
    }

    #[inline]
    fn is_repetition(bytes: &[u8], byte: u8) -> bool {
        let Some((&first, _)) = bytes.split_first() else {
            return true;
        };
        // Check a few positions before testing the full blocks.
        if first != byte || bytes[bytes.len() - 1] != byte || bytes[bytes.len() / 2] != byte {
            return false;
        }
        let (blocks, tail) = bytes.as_chunks::<32>();
        let repeated = [byte; 32];
        blocks.iter().all(|block| *block == repeated) && tail.iter().all(|&value| value == byte)
    }

    fn repeated_hash(byte: u8, len: usize) -> usize {
        debug_assert!(len >= Self::REPEATED_HASH_MIN);
        let mut key = [byte; 9];
        key[..8].copy_from_slice(&(len as u64).to_le_bytes());
        crate::hash::hash_bytes(&key) as usize
    }
    fn find(&self, bytes: &[u8]) -> Option<StringId> {
        self.probe(bytes, Self::hash(bytes)).ok()
    }
    // Return the vacant bucket as well as hits so insertion can reuse the probe.
    fn probe(&self, bytes: &[u8], hash: usize) -> Result<StringId, usize> {
        self.probe_with(hash, |candidate| candidate == bytes)
    }

    #[inline]
    fn probe_with(&self, hash: usize, matches: impl Fn(&[u8]) -> bool) -> Result<StringId, usize> {
        if self.buckets.is_empty() {
            return Err(0);
        }
        let mask = self.buckets.len() - 1;
        let index_mask = self.bucket_index_mask();
        let tag = hash as u32 & !index_mask;
        let mut slot = hash & mask;
        loop {
            let entry = self.buckets[slot];
            if entry == 0 {
                return Err(slot);
            }
            if entry & !index_mask == tag {
                let index = (entry & index_mask) as usize - 1;
                let candidate = &self.bytes[index];
                if candidate.hash == hash && matches(candidate) {
                    return Ok(StringId(
                        self.bytes.key(index).expect("live interned string"),
                    ));
                }
            }
            slot = (slot + 1) & mask;
        }
    }
    fn bucket_index_mask(&self) -> u32 {
        if self.bytes.len() <= Self::BUCKET_INDEX_MASK as usize {
            Self::BUCKET_INDEX_MASK
        } else {
            u32::MAX
        }
    }
    fn place_bucket(buckets: &mut [u32], index: usize, hash: usize, index_mask: u32) {
        let mask = buckets.len() - 1;
        let mut slot = hash & mask;
        while buckets[slot] != 0 {
            slot = (slot + 1) & mask;
        }
        buckets[slot] = (index as u32 + 1) | (hash as u32 & !index_mask);
    }
    fn try_add(&mut self, bytes: ByteString, vacant: usize) -> Result<StringId, Error> {
        let len = self.buckets.len();
        if (self.bytes.live_len() + 1) * 4 >= len * 3 {
            return self.try_add_growing(bytes);
        }
        let hash = bytes.hash;
        let old_index_mask = self.bucket_index_mask();
        let id = self.try_insert_bytes(bytes)?;
        let index_mask = self.bucket_index_mask();
        if index_mask != old_index_mask {
            // Widen the index even if only the arena needed to grow.
            for entry in &mut *self.buckets {
                *entry &= old_index_mask;
            }
        }
        self.buckets[vacant] = (slot_index(id.0) as u32 + 1) | (hash as u32 & !index_mask);
        Ok(id)
    }

    #[cold]
    #[inline(never)]
    fn try_add_growing(&mut self, bytes: ByteString) -> Result<StringId, Error> {
        let len = self.buckets.len();
        let size = len.checked_mul(2).ok_or_else(Error::memory)?.max(16);
        let capacity = self.buckets.capacity();
        self.buckets.try_reserve_exact(size - len)?;
        self.bytes
            .note_alloc((self.buckets.capacity() - capacity) * size_of::<u32>());

        // Keep the old bucket count and entries valid until insertion succeeds.
        let id = self.try_insert_bytes(bytes)?;
        let index_mask = self.bucket_index_mask();
        self.buckets.fill(0);
        self.buckets.resize(size, 0);
        for (index, text) in self.bytes.entries() {
            Self::place_bucket(&mut self.buckets, index, text.hash, index_mask);
        }
        Ok(id)
    }

    fn try_insert_bytes(&mut self, bytes: ByteString) -> Result<StringId, Error> {
        let storage = bytes.storage_bytes();
        let id = self.bytes.try_insert_compact(bytes)?;
        self.bytes.note_alloc(storage);
        self.payload_bytes += storage;
        Ok(StringId(id))
    }
    #[cfg(test)]
    fn intern(&mut self, bytes: &[u8]) -> StringId {
        self.try_intern(bytes).expect("allocate Lua string")
    }
    #[inline(never)]
    fn try_intern(&mut self, bytes: &[u8]) -> Result<StringId, Error> {
        let hash = Self::hash(bytes);
        match self.probe(bytes, hash) {
            Ok(id) => {
                self.bytes.preserve_new_reference(id.0);
                Ok(id)
            }
            Err(vacant) => self.try_intern_miss(bytes, hash, vacant),
        }
    }

    #[inline(never)]
    fn try_intern_miss(
        &mut self,
        bytes: &[u8],
        hash: usize,
        vacant: usize,
    ) -> Result<StringId, Error> {
        let (string, growth) = Self::copy_bytes(&self.bytes, &mut self.short, bytes, hash)?;
        self.bytes.note_alloc(growth);
        self.try_add(string, vacant)
    }
    fn copy_bytes(
        arena: &Arena<ByteString>,
        short: &mut ShortStrings,
        bytes: &[u8],
        hash: usize,
    ) -> Result<(ByteString, usize), Error> {
        // Once the string table is warm, short strings can share a page.
        // Small bare states avoid reserving a page up front.
        if arena.memory().uses_global_allocator()
            && arena.live_len() >= 32
            && ShortStrings::fits(bytes)
        {
            let (storage, growth) = short.insert(bytes)?;
            Ok((
                ByteString {
                    storage: StringStorage::Short(storage),
                    hash,
                },
                growth,
            ))
        } else {
            Ok((ByteString::try_new(bytes, hash, arena.memory().clone())?, 0))
        }
    }

    fn try_intern_owned(&mut self, bytes: Buffer<u8>) -> Result<StringId, Error> {
        let hash = Self::hash(&bytes);
        self.try_intern_owned_hashed(bytes, hash)
    }

    fn try_intern_owned_hashed(
        &mut self,
        bytes: Buffer<u8>,
        hash: usize,
    ) -> Result<StringId, Error> {
        match self.probe(&bytes, hash) {
            Ok(id) => {
                self.bytes.preserve_new_reference(id.0);
                Ok(id)
            }
            Err(vacant) => self.try_add_owned(bytes, hash, vacant),
        }
    }

    fn try_add_owned(
        &mut self,
        mut bytes: Buffer<u8>,
        hash: usize,
        vacant: usize,
    ) -> Result<StringId, Error> {
        debug_assert!(bytes.capacity() > bytes.len());
        bytes.push(0);
        self.try_add(
            ByteString {
                storage: StringStorage::Owned(bytes),
                hash,
            },
            vacant,
        )
    }

    #[cold]
    fn try_join_large(
        &mut self,
        size: usize,
        ids: impl Iterator<Item = StringId> + Clone,
    ) -> Result<StringId, Error> {
        debug_assert!(size >= Self::REPEATED_HASH_MIN);
        let parts = ids.map(|id| self.bytes.get(id.0).map_or(&[][..], ByteString::as_ref));
        let first = *parts
            .clone()
            .find_map(|part| part.first())
            .expect("nonempty join");
        let hash = if parts.clone().all(|part| Self::is_repetition(part, first)) {
            Self::repeated_hash(first, size)
        } else {
            crate::hash::hash_long_parts(size, parts.clone()) as usize
        };
        let vacant = match self.probe_with(hash, |candidate| {
            candidate.len() == size
                && parts
                    .clone()
                    .try_fold(candidate, |rest, part| rest.strip_prefix(part))
                    .is_some()
        }) {
            Ok(id) => {
                self.bytes.preserve_new_reference(id.0);
                return Ok(id);
            }
            Err(vacant) => vacant,
        };
        let capacity = size.checked_add(1).ok_or_else(Error::memory)?;
        let mut bytes = Buffer::new_in(self.bytes.memory().clone());
        bytes.try_reserve_exact(capacity)?;
        for part in parts {
            bytes.extend_from_slice(part);
        }
        self.try_add_owned(bytes, hash, vacant)
    }
    fn substring(
        &mut self,
        id: StringId,
        range: std::ops::Range<usize>,
    ) -> Result<StringId, Error> {
        let slot = slot_index(id.0);
        let source = &self.bytes[slot];
        let bytes = &source[range];
        if bytes.len() == source.len() {
            let key = self.bytes.key(slot).expect("live Lua string slot");
            self.bytes.preserve_new_reference(key);
            return Ok(StringId(key));
        }
        let hash = Self::hash(bytes);
        match self.probe(bytes, hash) {
            Ok(id) => {
                self.bytes.preserve_new_reference(id.0);
                Ok(id)
            }
            Err(vacant) => {
                let (string, growth) = Self::copy_bytes(&self.bytes, &mut self.short, bytes, hash)?;
                self.bytes.note_alloc(growth);
                self.try_add(string, vacant)
            }
        }
    }

    fn pack_substrings(
        &mut self,
        source: StringId,
        first: i64,
        step: i64,
        width: usize,
        count: usize,
        growth: usize,
    ) -> Option<Shared<Buffer<u8>>> {
        let bytes = &self.bytes[slot_index(source.0)];
        let size = (width + 1) * count;
        // Prefer ordinary lookups when this span is already interned or is
        // near a collection boundary. Account for the exact charge below.
        if size + size_of::<ByteString>() * count + 256 > growth
            || self
                .find(&bytes[first as usize..first as usize + width])
                .is_some()
        {
            return None;
        }
        let before = self.packed.capacity();
        self.packed.try_reserve(1).ok()?;
        self.bytes
            .note_alloc((self.packed.capacity() - before) * size_of::<Shared<Buffer<u8>>>());
        let mut data = Buffer::new_in(self.bytes.memory().clone());
        data.try_reserve_exact(size).ok()?;
        let bytes = &self.bytes[slot_index(source.0)];
        let mut at = first;
        for _ in 0..count {
            data.extend_from_slice(&bytes[at as usize..at as usize + width]);
            data.push(0);
            at += step;
        }
        let block = Shared::try_new_in(data, self.bytes.memory().clone()).ok()?;
        let bytes = block.capacity() + block.heap_bytes();
        self.packed_bytes += bytes;
        self.bytes.note_alloc(bytes);
        self.packed.push(block.clone());
        Some(block)
    }

    fn intern_packed(
        &mut self,
        block: &Shared<Buffer<u8>>,
        start: usize,
        width: usize,
    ) -> Result<StringId, Error> {
        let end = start + width;
        let bytes = &block[start..end];
        let hash = Self::hash(bytes);
        match self.probe(bytes, hash) {
            Ok(id) => {
                self.bytes.preserve_new_reference(id.0);
                Ok(id)
            }
            Err(vacant) => self.try_add(
                ByteString {
                    storage: StringStorage::Packed(
                        block.clone().project(|data| &data[start..=end]),
                    ),
                    hash,
                },
                vacant,
            ),
        }
    }

    fn sweep_packed(&mut self) {
        self.short.sweep();
        let retained = &mut self.packed_bytes;
        self.packed.retain(|block| {
            if block.is_sole_owner() {
                *retained -= block.capacity() + block.heap_bytes();
                false
            } else {
                true
            }
        });
    }
}

/// Strings interned from `&'static` slices, found again by the slice's address.
///
/// A `&'static` slice names memory that never changes, so one address and
/// length always hold the same bytes and identify the string without reading
/// them. The collector marks every entry at the start of a cycle.
#[derive(Debug)]
struct StaticStrings {
    // Open addressing over (address, length, string). No slice starts at
    // address zero, which marks a vacant slot.
    slots: Buffer<(usize, usize, StringId)>,
    len: usize,
}
impl StaticStrings {
    fn new_in(memory: Memory) -> Self {
        Self {
            slots: Buffer::new_in(memory),
            len: 0,
        }
    }
    #[inline]
    fn start(&self, address: usize, len: usize) -> usize {
        // Literals lie close together; multiply so that the slot comes from
        // high bits which every address bit reaches.
        let mixed =
            (address ^ len.rotate_left(20)).wrapping_mul(0x9e37_79b9_7f4a_7c15_u64 as usize);
        mixed >> (usize::BITS - self.slots.len().trailing_zeros())
    }
    #[inline]
    fn find(&self, bytes: &'static [u8]) -> Option<StringId> {
        if self.slots.is_empty() {
            return None;
        }
        let (address, len) = (bytes.as_ptr() as usize, bytes.len());
        let mut slot = self.start(address, len);
        loop {
            let (other, other_len, id) = self.slots[slot];
            if other == address && other_len == len {
                return Some(id);
            }
            if other == 0 {
                return None;
            }
            slot = (slot + 1) & (self.slots.len() - 1);
        }
    }
    // Make room for one more entry, so that `insert` cannot fail.
    fn try_reserve(&mut self) -> Result<(), Error> {
        if (self.len + 1) * 2 <= self.slots.len() {
            return Ok(());
        }
        let size = self
            .slots
            .len()
            .checked_mul(2)
            .ok_or_else(Error::memory)?
            .max(64);
        let mut slots = Buffer::new_in(self.slots.memory().clone());
        slots.try_reserve_exact(size)?;
        slots.resize(size, (0, 0, StringId(0)));
        let old = std::mem::replace(&mut self.slots, slots);
        for &(address, len, id) in old.iter().filter(|slot| slot.0 != 0) {
            self.place(address, len, id);
        }
        Ok(())
    }
    fn place(&mut self, address: usize, len: usize, id: StringId) {
        let mut slot = self.start(address, len);
        while self.slots[slot].0 != 0 {
            slot = (slot + 1) & (self.slots.len() - 1);
        }
        self.slots[slot] = (address, len, id);
    }
    fn insert(&mut self, bytes: &'static [u8], id: StringId) {
        self.place(bytes.as_ptr() as usize, bytes.len(), id);
        self.len += 1;
    }
    fn strings(&self) -> impl Iterator<Item = StringId> + '_ {
        self.slots
            .iter()
            .filter(|slot| slot.0 != 0)
            .map(|slot| slot.2)
    }
    fn heap_bytes(&self) -> usize {
        self.slots.capacity() * size_of::<(usize, usize, StringId)>()
    }
}

#[derive(Debug)]
struct LoadedProgram {
    data: ProgramOwner,
    _budget: crate::memory::Reservation,
    constants: Buffer<Value>,
    upvalue_names: Buffer<Buffer<StringId>>,
    debug_strings: Buffer<StringId>,
    // Non-owning prototype map. Each live closure traces only its own subtree.
    parser_prototypes: Buffer<ParserPrototypeId>,
    entry: FunctionId,
}

impl LoadedProgram {
    #[inline]
    fn bound_constants(&self, prototype: usize) -> &[Value] {
        &self.constants[self.data.prototypes[prototype].bound_constant_range()]
    }
}

#[derive(Debug)]
struct Closure {
    program: usize,
    prototype: usize,
    upvalues: Captures,
    env: TableId,
}

#[derive(Debug)]
enum Cell {
    Open(ThreadId, usize),
    Closed(Value),
}

// Numeric native IDs are shared by globals and the explicit continuation frames.
const NEXT: u64 = 9;
const PAIRS: u64 = 10;
const IPAIRS: u64 = 11;
const IPAIRS_STEP: u64 = 12;
const GET_META: u64 = 13;
const SET_META: u64 = 14;
const PCALL: u64 = 15;
const XPCALL: u64 = 16;
const TOSTRING: u64 = 17;
const PRINT: u64 = 18;
const DEBUG_GET_META: u64 = 19;
const DEBUG_SET_META: u64 = 20;
const PAIRS_NEXT: u64 = 21;
const GET_ENV: u64 = 22;
const SET_ENV: u64 = 23;
const LOAD_STRING: u64 = 24;
const DEBUG_GET_ENV: u64 = 25;
const DEBUG_SET_ENV: u64 = 26;
const COLLECT_GARBAGE: u64 = 27;
const GC_INFO: u64 = 28;
const NEW_PROXY: u64 = 29;
const LOAD_READER: u64 = 30;
const LOAD_FILE: u64 = 31;
const DO_FILE: u64 = 121;
const CONT_RAW: u64 = 256;
const CONT_BOOL: u64 = 257;
const CONT_NOT: u64 = 258;
const CONT_IGNORE: u64 = 259;
const CONT_HANDLER: u64 = 260;
const CONT_GC: u64 = 261;
const CONT_HOOK: u64 = 262;
const CONT_TRACE: u64 = 263;
const CONT_RETURN: u64 = 264;
const CONT_FILE: u64 = 265;
const CONT_CONCAT: u64 = 266;
const CONT_STANDALONE: u64 = 267;
const CONT_HOST_CALL: u64 = 268;
const CONT_HOST_META: u64 = 269;
const CONT_HOST_PCALL: u64 = 270;
const CONT_HOST_CONCAT: u64 = 271;
const CONT_HOST_LOAD: u64 = 272;
const CONT_NATIVE_HOOK: u64 = 273;
const CONT_NATIVE_WINDOW: u64 = 274;

#[derive(Clone, Copy, Debug)]
#[repr(usize)]
enum Meta {
    Index,
    NewIndex,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    Unm,
    Len,
    Concat,
    Eq,
    Lt,
    Le,
    Call,
    ToString,
    Protected,
    Mode,
    Gc,
}
const META_NAMES: [&[u8]; 19] = [
    b"__index",
    b"__newindex",
    b"__add",
    b"__sub",
    b"__mul",
    b"__div",
    b"__mod",
    b"__pow",
    b"__unm",
    b"__len",
    b"__concat",
    b"__eq",
    b"__lt",
    b"__le",
    b"__call",
    b"__tostring",
    b"__metatable",
    b"__mode",
    b"__gc",
];

#[derive(Clone, Copy, Debug)]
enum FrameKind {
    Lua(FunctionId),
    Native(u64),
}
impl FrameKind {
    #[inline]
    fn parts(self) -> (u64, bool) {
        match self {
            Self::Lua(id) => (id.0, false),
            Self::Native(id) => (id, true),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Frame {
    function_id: u64,
    native: bool,
    pc: u32,
    base: usize,
    stack_start: usize,
    result: usize,
    wanted: u16,
    // C-boundary depth at entry, including this frame when it is native.
    barriers: u16,
    vararg_start: usize,
    vararg_count: u32,
    tail_calls: u32,
    c_level_bias: u16,
}
impl Frame {
    #[inline]
    fn function(&self) -> FrameKind {
        if self.native {
            FrameKind::Native(self.function_id)
        } else {
            FrameKind::Lua(FunctionId(self.function_id))
        }
    }

    #[inline]
    fn set_function(&mut self, kind: FrameKind) {
        (self.function_id, self.native) = kind.parts();
    }

    fn is_call(self) -> bool {
        !matches!(self.function(), FrameKind::Native(id) if (CONT_RAW..strings::ITERATOR_FIRST).contains(&id))
    }
    fn pc(self) -> usize {
        self.pc as usize
    }
    fn argc(self) -> usize {
        self.vararg_count as usize
    }
}

const FRAME_OPEN: u16 = u16::MAX;
fn frame_wanted(wanted: u32) -> u16 {
    if wanted == OPEN {
        FRAME_OPEN
    } else {
        u16::try_from(wanted).expect("verified result count fits a frame")
    }
}
#[cfg(target_pointer_width = "64")]
const _: () = assert!(std::mem::size_of::<Frame>() == 64);

/// A Lua state with persistent globals and reusable contiguous register storage.
///
/// Object values must only be used with the VM that produced them. Pin values
/// with [`Self::pin`] when the host needs them across executions or collections.
#[derive(Debug)]
pub struct Vm {
    lua51_table_order: bool,
    registers: Buffer<Value>,
    programs: Arena<LoadedProgram>,
    functions: Arena<Closure>,
    capture_pool: CapturePool,
    // Heap payload of tables, userdata, closures, and program objects.
    object_payload_bytes: usize,
    allocation_debt: crate::arena::AllocationDebt,
    upvalues: Arena<Cell>,
    open_upvalues: Buffer<u32>,
    // Upper bound on the highest open register plus one. Rotate it with
    // the open-cell list. Closing cells on a parked, unmarked stack can
    // leave the bound conservative until its next ordinary close.
    open_upvalue_limit: usize,
    frames: Buffer<Frame>,
    call_slots: u16,
    strings: Strings,
    tables: Arena<Table>,
    recycled_hashes: crate::table::RecycledHashes,
    globals: TableId,
    registry: TableId,
    top: usize,
    budget: Option<u64>,
    remaining: u64,
    type_metatables: [Option<TableId>; 9],
    meta_names: [StringId; 19],
    memory_error: StringId,
    output: Option<Vec<u8>>,
    active_native: Option<usize>,
    // A synchronous protected host invocation can also drive child threads.
    native_protected: bool,
    api_calls: Buffer<host::ApiCall>,
    native_bodies: Buffer<host::Body>,
    patterns: crate::pattern::Cache,
    pattern_work: crate::pattern::Work,
    // Parser and code generator storage reused by unbudgeted source loads.
    compile_spare: loads::Spare,
    array_reduction: reductions::while_numeric::ArrayReduction,
    pattern_locale: u64,
    native_closures: Arena<threads::NativeClosure>,
    builtin_envs: Buffer<Option<TableId>>,
    substitutions: Buffer<strings::Substitution>,
    sorts: Buffer<tables::Sort>,
    buffers: Buffer<Buffer<u8>>,
    plain_format: Option<(StringId, Option<strings::PlainFormat>)>,
    threads: Arena<threads::Thread>,
    main: ThreadId,
    initial_globals: TableId,
    thread: ThreadId,
    transition: Option<threads::Transition>,
    gc: gc::Collector,
    roots: Arena<Value>,
    identity: u64,
    parser_prototypes: Arena<loads::ParserPrototype>,
    loads: Buffer<loads::Loading>,
    tracebacks: Buffer<traces::Traceback>,
    hooks: hooks::Hooks,
    userdata: Arena<userdata::Userdata>,
    initializing: bool,
    io: io::Io,
    userdata_order: u64,
    standalone: u64,
    // Completed scalar returns, consumed immediately by native dispatch.
    sort_line: Option<u32>,
    // Embedding-owned state borrowed by host callbacks; never traced.
    host_state: Option<Box<dyn std::any::Any + Send + Sync>>,
    static_strings: StaticStrings,
    field_hints: [[u32; 2]; simple::FIELD_HINTS],
    unpublished_seq: u64,
}

impl Default for Vm {
    fn default() -> Self {
        Self::new()
    }
}

impl Vm {
    /// Create a state with the currently implemented Lua 5.1 libraries.
    ///
    /// # Panics
    /// Panics if initialization fails. Use [`Self::try_new`] for recovery.
    pub fn new() -> Self {
        Self::try_new().expect("allocate Lua state")
    }

    /// Create a Lua state without opening its standard libraries.
    /// Its globals and registry start empty, and strings have no metatable.
    /// The compiler and core language operations remain available to the host.
    ///
    /// # Panics
    /// Panics if allocation fails. Use [`Self::try_new_bare`] for recovery.
    pub fn new_bare() -> Self {
        Self::try_new_bare().expect("allocate Lua state")
    }

    /// Create a state and open its standard libraries with fallible allocation.
    ///
    /// # Errors
    /// Returns a memory error if initialization cannot allocate. The error has
    /// no Lua value, because the unfinished state has been released. Platform
    /// errors reading package paths also release the unfinished state.
    /// This does not make subsequent compilation or execution wholly fallible.
    /// Recovery is supported on the documented Windows and Linux targets.
    pub fn try_new() -> Result<Self, Error> {
        let mut vm = Self::try_new_bare()?;
        vm.initializing = true;
        vm.open_libraries().map_err(Error::without_vm_values)?;
        vm.initializing = false;
        Ok(vm)
    }

    /// Open a state whose table traversal follows Lua 5.1's node placement.
    ///
    /// Useful for existing scripts that build ordered side effects with `pairs`.
    /// String/number/boolean keys follow the reference hash and resize rules;
    /// object-key ordering uses VM identities instead of native pointer addresses.
    /// Ordinary states retain the compact insertion-ordered representation.
    pub fn try_new_with_lua51_table_order() -> Result<Self, Error> {
        let mut vm = Self::try_new_bare()?;
        vm.lua51_table_order = true;
        for id in [vm.globals, vm.registry] {
            vm.tables[slot_index(id.0)] =
                Table::with_native51_capacity(0, 0, vm.tables.memory().clone())?;
        }
        vm.initializing = true;
        vm.open_libraries().map_err(Error::without_vm_values)?;
        vm.initializing = false;
        Ok(vm)
    }

    /// Create a state without standard libraries, returning allocation errors.
    ///
    /// # Errors
    /// Returns a memory error with no Lua value if state allocation fails.
    pub fn try_new_bare() -> Result<Self, Error> {
        Self::try_bare_in(Memory::default()).map_err(Error::without_vm_values)
    }

    pub(crate) fn try_bare_in(memory: Memory) -> Result<Self, Error> {
        let mut tables = Arena::identified_in(memory.clone());
        let globals = TableId(tables.try_insert(Table::new_in(memory.clone()))?);
        let registry = TableId(tables.try_insert(Table::new_in(memory.clone()))?);
        let mut threads = Arena::identified_in(memory.clone());
        let main = ThreadId(threads.try_insert(threads::Thread::main(globals, memory.clone()))?);
        // Builtin IDs fit the collector's four-word bitmap. This fixed buffer
        // also supplies their stable per-VM opaque pointer identities.
        let mut builtin_envs = Buffer::new_in(memory.clone());
        builtin_envs.try_reserve_exact(CONT_RAW as usize)?;
        builtin_envs.resize(CONT_RAW as usize, None);
        let mut vm = Self {
            lua51_table_order: false,
            registers: Buffer::new_in(memory.clone()),
            programs: Arena::new_in(memory.clone()),
            functions: Arena::identified_in(memory.clone()),
            capture_pool: CapturePool::new(memory.clone()),
            object_payload_bytes: 0,
            allocation_debt: crate::arena::AllocationDebt::new(memory.clone())?,
            upvalues: Arena::new_in(memory.clone()),
            open_upvalues: Buffer::new_in(memory.clone()),
            open_upvalue_limit: 0,
            frames: Buffer::new_in(memory.clone()),
            call_slots: 8,
            strings: Strings::new_in(memory.clone()),
            tables,
            recycled_hashes: crate::table::RecycledHashes::default(),
            globals,
            registry,
            top: 0,
            budget: None,
            remaining: 0,
            type_metatables: [None; 9],
            meta_names: [StringId(0); 19],
            memory_error: StringId(0),
            output: None,
            active_native: None,
            native_protected: false,
            api_calls: Buffer::new_in(memory.clone()),
            native_bodies: Buffer::new_in(memory.clone()),
            patterns: crate::pattern::Cache::new_in(memory.clone()),
            pattern_work: crate::pattern::Work::new_in(memory.clone()),
            compile_spare: loads::Spare::default(),
            array_reduction: reductions::while_numeric::ArrayReduction::new_in(memory.clone()),
            pattern_locale: crate::locale::revision(),
            native_closures: Arena::identified_in(memory.clone()),
            builtin_envs,
            substitutions: Buffer::new_in(memory.clone()),
            sorts: Buffer::new_in(memory.clone()),
            buffers: Buffer::new_in(memory.clone()),
            plain_format: None,
            threads,
            thread: main,
            main,
            initial_globals: globals,
            transition: None,
            gc: gc::Collector::new_in(memory.clone()),
            roots: Arena::new_in(memory.clone()),
            identity: gc::new_vm_identity(),
            parser_prototypes: Arena::new_in(memory.clone()),
            loads: Buffer::new_in(memory.clone()),
            tracebacks: Buffer::new_in(memory.clone()),
            hooks: hooks::Hooks::new_in(memory.clone()),
            userdata: Arena::new_in(memory.clone()),
            initializing: true,
            io: io::Io {
                files: Arena::new_in(memory.clone()),
                ..io::Io::default()
            },
            userdata_order: 0,
            standalone: 0,
            sort_line: None,
            host_state: None,
            static_strings: StaticStrings::new_in(memory),
            field_hints: [[0; 2]; simple::FIELD_HINTS],
            unpublished_seq: 0,
        };
        vm.strings.bytes.track_allocations(&vm.allocation_debt);
        vm.tables.track_allocations(&vm.allocation_debt);
        vm.functions.track_allocations(&vm.allocation_debt);
        vm.upvalues.track_allocations(&vm.allocation_debt);
        vm.threads.track_allocations(&vm.allocation_debt);
        vm.native_closures.track_allocations(&vm.allocation_debt);
        vm.programs.track_allocations(&vm.allocation_debt);
        vm.userdata.track_allocations(&vm.allocation_debt);
        vm.parser_prototypes.track_allocations(&vm.allocation_debt);
        vm.io.files.track_allocations(&vm.allocation_debt);
        vm.memory_error = vm.strings.try_intern(b"not enough memory")?;
        for (slot, name) in vm.meta_names.iter_mut().zip(META_NAMES) {
            *slot = vm.strings.try_intern(name)?;
        }
        // An unprotected allocation error must be publishable without allocating
        // again, even when the state's main stack has never held a value.
        vm.registers.try_reserve_exact(1)?;
        vm.reset_gc_debt();
        vm.initializing = false;
        Ok(vm)
    }

    fn open_libraries(&mut self) -> Result<(), Error> {
        let globals = self.globals;
        let registry = self.registry;
        for (id, name) in [
            b"assert".as_slice(),
            b"error",
            b"type",
            b"tonumber",
            b"rawequal",
            b"rawget",
            b"rawset",
            b"select",
            b"unpack",
        ]
        .iter()
        .enumerate()
        {
            self.set_global(name, Value::Native(id as u64))?;
        }
        for (id, name) in [
            (NEXT, b"next".as_slice()),
            (PAIRS, b"pairs"),
            (IPAIRS, b"ipairs"),
            (GET_META, b"getmetatable"),
            (SET_META, b"setmetatable"),
            (PCALL, b"pcall"),
            (XPCALL, b"xpcall"),
            (TOSTRING, b"tostring"),
            (PRINT, b"print"),
            (GET_ENV, b"getfenv"),
            (SET_ENV, b"setfenv"),
            (LOAD_STRING, b"loadstring"),
            (COLLECT_GARBAGE, b"collectgarbage"),
            (GC_INFO, b"gcinfo"),
            (NEW_PROXY, b"newproxy"),
            (LOAD_READER, b"load"),
            (LOAD_FILE, b"loadfile"),
            (DO_FILE, b"dofile"),
        ] {
            let function = match id {
                PAIRS | IPAIRS => self.new_native(
                    threads::NativeKind::Builtin(id),
                    &[Value::Native(if id == PAIRS {
                        PAIRS_NEXT
                    } else {
                        IPAIRS_STEP
                    })],
                )?,
                NEW_PROXY => {
                    let valid = self.try_new_table()?;
                    self.set_metatable(Value::Table(valid), Some(valid))?;
                    let mode = self.try_intern(b"__mode")?;
                    let weak = self.try_intern(b"kv")?;
                    self.raw_set(valid, mode, weak)?;
                    self.new_native(threads::NativeKind::Builtin(id), &[Value::Table(valid)])?
                }
                _ => Value::Native(id),
            };
            self.set_global(name, function)?;
        }
        let debug = self.try_new_table()?;
        for (id, name) in [
            (DEBUG_GET_META, b"getmetatable".as_slice()),
            (DEBUG_SET_META, b"setmetatable"),
            (DEBUG_GET_ENV, b"getfenv"),
            (DEBUG_SET_ENV, b"setfenv"),
            (debug::GET_INFO, b"getinfo"),
            (debug::GET_UPVALUE, b"getupvalue"),
            (debug::SET_UPVALUE, b"setupvalue"),
            (debug::GET_LOCAL, b"getlocal"),
            (debug::SET_LOCAL, b"setlocal"),
            (debug::TRACEBACK, b"traceback"),
            (hooks::GET_HOOK, b"gethook"),
            (hooks::SET_HOOK, b"sethook"),
            (debug::GET_REGISTRY, b"getregistry"),
            (debug::CONSOLE, b"debug"),
        ] {
            let key = self.try_intern(name)?;
            self.raw_set(debug, key, Value::Native(id))?;
        }
        self.set_global(b"debug", Value::Table(debug))?;
        self.set_global(b"_G", Value::Table(globals))?;
        let version = self.try_intern(b"Lua 5.1")?;
        self.set_global(b"_VERSION", version)?;
        self.open_math()?;
        self.open_strings()?;
        self.open_tables()?;
        self.open_threads()?;
        self.open_io()?;
        self.open_os()?;
        let loaded = self.try_new_table()?;
        let key = self.try_intern(b"_LOADED")?;
        self.raw_set(registry, key, Value::Table(loaded))?;
        for name in [
            b"_G".as_slice(),
            b"math",
            b"string",
            b"table",
            b"debug",
            b"coroutine",
            b"io",
            b"os",
        ] {
            let name = self.try_intern(name)?;
            let value = self.tables[slot_index(self.globals.0)].get(name);
            self.raw_set(loaded, name, value)?;
        }
        self.open_package(loaded)?;
        self.reset_gc_debt();
        Ok(())
    }

    /// Set an optional instruction limit for each call to [`Self::execute`].
    pub fn set_instruction_limit(&mut self, limit: Option<u64>) {
        self.budget = limit;
    }

    /// Capture logical bytes from `print` and I/O writes to stdout.
    pub fn set_output_capture(&mut self, enabled: bool) {
        self.output = enabled.then(Vec::new);
    }

    /// Borrow captured output, or `None` when stdout is used directly.
    pub fn output(&self) -> Option<&[u8]> {
        self.output.as_deref()
    }

    /// Intern an arbitrary byte string in this VM.
    pub fn intern(&mut self, bytes: &[u8]) -> Value {
        self.try_intern(bytes).expect("allocate Lua string")
    }

    /// Intern bytes without aborting when string storage cannot be allocated.
    /// Existing strings require no allocation. Store/root the returned value
    /// before any collection, as with [`Self::intern`].
    ///
    /// # Errors
    /// Returns the fixed Lua memory error without publishing a partial string.
    pub fn try_intern(&mut self, bytes: &[u8]) -> Result<Value, Error> {
        self.strings
            .try_intern(bytes)
            .map(Value::String)
            .map_err(|_| self.memory_failure())
    }

    /// Intern a byte string that lives for the whole program, such as a literal.
    ///
    /// The first call with a slice interns it and keeps the string alive for
    /// as long as this VM exists. Every later call with the same slice finds
    /// the string by the slice's address and length, without hashing or
    /// comparing its bytes, so a field name spelled as a literal costs a few
    /// instructions to resolve. The returned value needs no rooting.
    ///
    /// Equal bytes at different addresses yield the same string; each address
    /// is remembered separately. Keep this for a bounded set of names: every
    /// string interned here stays allocated until the VM is dropped.
    ///
    /// ```
    /// use deadlib_lua::{Value, Vm};
    /// let mut vm = Vm::new();
    /// let name = vm.intern_static(b"position")?;
    /// assert_eq!(vm.intern_static(b"position")?, name);
    /// assert_eq!(vm.intern(b"position"), name);
    /// # Ok::<(), deadlib_lua::Error>(())
    /// ```
    ///
    /// # Errors
    /// Returns the fixed Lua memory error if the string or its index entry
    /// cannot be allocated.
    #[inline]
    pub fn intern_static(&mut self, bytes: &'static [u8]) -> Result<Value, Error> {
        match self.static_strings.find(bytes) {
            Some(id) => Ok(Value::String(id)),
            None => self.remember_static(bytes),
        }
    }
    #[cold]
    fn remember_static(&mut self, bytes: &'static [u8]) -> Result<Value, Error> {
        if self.static_strings.try_reserve().is_err() {
            return Err(self.memory_failure());
        }
        // Interning marks the string for a collection in progress; every
        // later cycle marks it from the index.
        let id = match self.strings.try_intern(bytes) {
            Ok(id) => id,
            Err(_) => return Err(self.memory_failure()),
        };
        self.static_strings.insert(bytes, id);
        Ok(Value::String(id))
    }

    fn string_slice(
        &mut self,
        id: StringId,
        range: std::ops::Range<usize>,
    ) -> Result<Value, Error> {
        self.strings
            .substring(id, range)
            .map(Value::String)
            .map_err(|_| self.memory_failure())
    }
    fn intern_number(&mut self, number: f64) -> Result<Value, Error> {
        let text = native::number_text(number);
        let mut bytes = self.try_take_buffer(text.as_bytes().len())?;
        bytes.extend_from_slice(text.as_bytes());
        crate::locale::try_localize_owned(&mut bytes)?;
        self.try_finish_buffer(bytes)
    }
    fn try_take_buffer(&mut self, capacity: usize) -> Result<Buffer<u8>, Error> {
        self.buffers
            .try_reserve(1)
            .map_err(|_| self.memory_failure())?;
        let mut bytes = self
            .buffers
            .pop()
            .unwrap_or_else(|| Buffer::new_in(self.registers.memory().clone()));
        bytes.clear();
        bytes
            .try_reserve(capacity)
            .map_err(|_| self.memory_failure())?;
        Ok(bytes)
    }
    fn try_finish_buffer(&mut self, bytes: Buffer<u8>) -> Result<Value, Error> {
        let value = self.try_intern(&bytes);
        // Recycling is optional; never turn a successful operation or memory
        // error into an infallible allocation just to retain scratch storage.
        if self.buffers.len() < self.buffers.capacity() {
            self.buffers.push(bytes);
        }
        value
    }

    fn recycle_buffer(&mut self, bytes: Buffer<u8>) {
        if self.buffers.len() < self.buffers.capacity() {
            self.buffers.push(bytes);
        }
    }

    /// Borrow bytes for a string identity produced by this VM.
    pub fn string_bytes(&self, id: StringId) -> Option<&[u8]> {
        self.strings.bytes.get(id.0).map(AsRef::as_ref)
    }

    /// Convert strings and numbers to Lua string identities without invoking
    /// `__tostring`. Store or pin a newly interned result before executing Lua.
    pub fn coerce_string(&mut self, value: Value) -> Result<Option<StringId>, Error> {
        self.validate_value(value)?;
        match value {
            Value::String(id) => Ok(Some(id)),
            Value::Number(number) => {
                let Value::String(id) = self.intern_number(number)? else {
                    unreachable!("intern returns a string")
                };
                Ok(Some(id))
            }
            _ => Ok(None),
        }
    }

    /// Read a global variable; absent variables have value `nil`.
    pub fn global(&mut self, name: &[u8]) -> Value {
        let k = self.intern(name);
        self.tables[slot_index(self.globals.0)].get(k)
    }

    /// Read a global variable, honoring the global table's `__index` metamethod.
    ///
    /// The result is retained until the next VM mutation; pin it for longer use.
    /// Unlike [`Self::global`], this can execute Lua. In a standalone context,
    /// lookup runs in the outer main frame without a message handler.
    ///
    /// # Errors
    /// Returns lookup errors or instruction-limit errors.
    pub fn get_global(&mut self, name: &[u8]) -> Result<Value, Error> {
        self.reset_budget();
        let key = self.intern(name);
        let target = Value::Table(self.globals);
        let value = self.tables[slot_index(self.globals.0)].get(key);
        if value != Value::Nil || self.metafield(target, Meta::Index) == Value::Nil {
            self.registers.clear();
            self.registers.push(value);
            self.top = 1;
            return Ok(value);
        }
        // Keep previous results rooted while a lookup callback runs. The
        // console looks up print with its arguments still on the Lua stack.
        let contextual = self.standalone != 0;
        if contextual {
            self.standalone_main(self.standalone, 0);
        }
        let result_slot = self.registers.len();
        self.resize_registers(result_slot + 1);
        let result = self.get_table(target, key, result_slot).and_then(|()| {
            let slot = if self.frames.is_empty() {
                result_slot
            } else {
                self.drive()?;
                if contextual { result_slot } else { 0 }
            };
            self.registers[0] = self.registers[slot];
            self.truncate_registers(1);
            self.top = 1;
            Ok(1)
        });
        if result.is_err() {
            self.standalone = 0;
        }
        self.finish_execution(result).map(|values| values[0])
    }

    /// Set a global variable.
    ///
    /// # Errors
    /// Honors the global table's `__newindex` metamethod.
    /// Returns an error for invalid/collected handles, Lua errors or quotas.
    pub fn set_global(&mut self, name: &[u8], value: Value) -> Result<(), Error> {
        self.reset_budget();
        self.validate_value(value)?;
        let k = self.try_intern(name)?;
        let target = Value::Table(self.globals);
        if self.metafield(target, Meta::NewIndex) == Value::Nil {
            return self.raw_set(self.globals, k, value);
        }
        if self.standalone != 0 {
            self.standalone_setter();
        }
        let result = self.set_table(target, k, value).and_then(|()| {
            if self.frames.is_empty() {
                Ok(0)
            } else {
                self.drive()
            }
        });
        if result.is_err() {
            self.standalone = 0;
        }
        self.finish_execution(result).map(|_| ())
    }

    /// Read a table entry without invoking metamethods.
    /// All object handles must originate in this VM and remain live.
    pub fn raw_table_get(&self, table: TableId, key: Value) -> Result<Value, Error> {
        self.validate_value(Value::Table(table))?;
        self.validate_value(key)?;
        Ok(self.tables[slot_index(table.0)].get(key))
    }

    /// [`HostCall::raw_fields_version`](crate::HostCall::raw_fields_version)
    /// outside a host call.
    ///
    /// # Errors
    /// Returns an error for an invalid or collected table handle.
    #[inline]
    pub fn raw_fields_version(&self, table: TableId) -> Result<u32, Error> {
        self.validate_value(Value::Table(table))?;
        Ok(self.tables[slot_index(table.0)].fields_version())
    }

    /// Return Lua's raw sequence boundary for a live table.
    pub fn raw_table_len(&self, table: TableId) -> Result<usize, Error> {
        self.validate_value(Value::Table(table))?;
        Ok(self.tables[slot_index(table.0)].len())
    }

    /// Set a table entry without invoking metamethods.
    /// All object handles must originate in this VM.
    ///
    /// # Errors
    /// Returns an error for invalid/collected handles, nil keys, NaN keys or
    /// allocation failure. A failed reservation leaves the table values intact.
    pub fn raw_table_set(&mut self, table: TableId, key: Value, value: Value) -> Result<(), Error> {
        self.validate_value(Value::Table(table))?;
        self.validate_value(key)?;
        self.validate_value(value)?;
        self.raw_set(table, key, value)
    }

    /// Read the private embedding-state table attached to a live Lua table.
    /// This slot is separate from Lua entries and metatables.
    pub fn table_host_state(&self, table: TableId) -> Result<Option<TableId>, Error> {
        self.validate_value(Value::Table(table))?;
        Ok(self.tables[slot_index(table.0)].host_state())
    }

    /// Attach private embedding state to a Lua table, or detach it with `None`.
    /// The owner strongly traces this state even when its Lua entries are weak.
    /// Unreachable cycles through the state are collectible. Lua field writes,
    /// iteration and metatable replacement cannot read or detach this slot.
    ///
    /// Both handles must be live and belong to this VM. A failed GC reservation
    /// leaves the previous attachment intact. The slot does not root its owner.
    pub fn set_table_host_state(
        &mut self,
        table: TableId,
        state: Option<TableId>,
    ) -> Result<(), Error> {
        let owner = Value::Table(table);
        self.validate_value(owner)?;
        let value = state.map_or(Value::Nil, Value::Table);
        self.validate_value(value)?;
        self.reserve_gc_barrier(owner, value)?;
        self.tables[slot_index(table.0)].set_host_state(state);
        self.gc_barrier(owner, value);
        Ok(())
    }

    fn raw_set(&mut self, id: TableId, key: Value, value: Value) -> Result<(), Error> {
        // Scalar writes to reserved storage add no collector edges. Existing
        // live string keys are already reachable. The caller resolved metamethods.
        let table = &mut self.tables[slot_index(id.0)];
        let replaced = match key {
            Value::String(name) => table.set_existing_string_scalar(name, value),
            _ => table.set_scalar_in_place(key, value),
        };
        if replaced {
            return Ok(());
        }
        Table::validate_set_key(key).map_err(|error| self.operand_error(error))?;
        self.raw_set_valid_key(id, key, value)
    }

    fn raw_set_valid_key(&mut self, id: TableId, key: Value, value: Value) -> Result<(), Error> {
        self.reserve_gc_table_write(id, key, value)?;
        let table = &mut self.tables[slot_index(id.0)];
        let before = table.heap_bytes();
        let result = table.set_with_recycled_hash(
            key,
            value,
            |id| Table::native_string_hash(&self.strings.bytes[slot_index(id.0)]),
            &mut self.recycled_hashes,
        );
        let after = table.heap_bytes();
        self.note_table_resize(before, after);
        if let Err(error) = result {
            return Err(if error.kind() == ErrorKind::Memory {
                self.memory_failure()
            } else {
                self.operand_error(error)
            });
        }
        self.gc_table_write(id, key, value);
        Ok(())
    }
    #[inline]
    fn note_table_resize(&mut self, before: usize, after: usize) {
        if before != after {
            self.object_payload_bytes = self.object_payload_bytes - before + after;
            let growth = after.saturating_sub(before);
            self.tables.note_alloc(growth);
            self.gc.pending |= growth != 0;
        }
    }
    fn memory_failure(&self) -> Error {
        Error::memory().with_value(Value::String(self.memory_error))
    }
    // Calls and returns reserve on every frame; usually the capacity is there.
    #[inline]
    fn reserve_registers(&mut self, len: usize) -> Result<(), Error> {
        if len <= self.registers.capacity() {
            return Ok(());
        }
        self.grow_registers(len)
    }
    #[cold]
    #[inline(never)]
    fn grow_registers(&mut self, len: usize) -> Result<(), Error> {
        let before = self.registers.capacity();
        let result =
            if (256..1024).contains(&before) && self.registers.memory().uses_global_allocator() {
                // Medium register windows are often shared by several nested
                // Lua frames. A 1.5x class reduces unused reserved values while
                // preserving geometric growth and the requested minimum.
                let next = len.max(before + before / 2);
                self.registers
                    .try_reserve_exact(next.saturating_sub(self.registers.len()))
            } else {
                self.registers
                    .try_reserve(len.saturating_sub(self.registers.len()))
            };
        result.map_err(|_| self.memory_failure())?;
        self.gc_note_control((self.registers.capacity() - before) * std::mem::size_of::<Value>());
        Ok(())
    }
    #[inline]
    fn resize_registers(&mut self, len: usize) {
        let current = self.registers.len();
        if len <= current {
            if len < current {
                self.truncate_registers(len);
            }
            return;
        }
        let before = self.registers.capacity();
        self.registers.resize(len, Value::Nil);
        if self.registers.capacity() != before {
            self.gc_note_control(
                (self.registers.capacity() - before) * std::mem::size_of::<Value>(),
            );
        }
    }
    fn truncate_registers(&mut self, len: usize) {
        self.hooks.preserve_popped(&self.registers, len);
        self.registers.truncate(len);
    }
    #[inline]
    fn push_record(&mut self, mut frame: Frame) {
        frame.c_level_bias = self.threads[slot_index(self.thread.0)].native_bias;
        let before = self.frames.capacity();
        self.frames.push(frame);
        if self.hooks.mask & hooks::CALL != 0 && self.hooks.allowed() {
            self.hook_call_record(frame);
        }
        self.gc_note_control((self.frames.capacity() - before) * std::mem::size_of::<Frame>());
    }

    /// Create an empty table owned by this VM.
    ///
    /// Store or pin the returned identity before executing Lua or collecting.
    pub fn new_table(&mut self) -> TableId {
        self.try_new_table().expect("allocate Lua table")
    }
    /// Try to create an empty table. Store or pin it before executing Lua or
    /// collecting.
    ///
    /// # Errors
    /// Returns a memory error if arena or collector queue allocation fails.
    pub fn try_new_table(&mut self) -> Result<TableId, Error> {
        self.try_table_with_capacity(0, 0)
    }
    fn try_table_with_capacity(&mut self, array: usize, records: usize) -> Result<TableId, Error> {
        self.try_allocate_table(array, records, true)
    }

    // The host builds these with only scalars or other fresh dense arrays,
    // without collection checkpoints or Lua reentry during construction.
    fn try_allocate_dense_table(&mut self, array: usize) -> Result<TableId, Error> {
        self.try_allocate_table(array, 0, false)
    }

    fn try_allocate_number_array(&mut self, numbers: &[f64]) -> Result<TableId, Error> {
        let memory = self.tables.memory();
        if self.lua51_table_order
            && memory.allocator().is_none()
            && let Some(table) = Table::with_shared_number_array(numbers, memory)
        {
            return self.try_insert_table(table, false);
        }
        let table = self.try_allocate_dense_table(numbers.len())?;
        self.tables[slot_index(table.0)].initialize_number_array(numbers);
        Ok(table)
    }

    #[inline]
    fn try_allocate_table(
        &mut self,
        array: usize,
        records: usize,
        needs_trace: bool,
    ) -> Result<TableId, Error> {
        let memory = self.tables.memory().clone();
        let table = if self.lua51_table_order {
            Table::with_native51_capacity(array, records, memory)
        } else {
            Table::with_recycled_capacity(array, records, memory, &mut self.recycled_hashes)
        }
        .map_err(|error| {
            if error.kind() == ErrorKind::Memory {
                self.memory_failure()
            } else {
                error
            }
        })?;
        self.try_insert_table(table, needs_trace)
    }
    fn try_insert_table(&mut self, table: Table, needs_trace: bool) -> Result<TableId, Error> {
        if needs_trace {
            self.reserve_gc_new_value()?;
        }
        let bytes = table.heap_bytes();
        let id = TableId(
            self.tables
                .try_insert(table)
                .map_err(|_| self.memory_failure())?,
        );
        self.object_payload_bytes += bytes;
        self.tables.note_alloc(bytes);
        self.gc.pending |= bytes != 0;
        if needs_trace {
            self.gc_new_value(Value::Table(id));
        } else {
            self.gc_mark_new_dense_table(id);
        }
        Ok(id)
    }
    fn new_record_table(&mut self, capacity: usize) -> Result<TableId, Error> {
        self.try_table_with_capacity(0, capacity)
    }
    fn number(&self, value: Value) -> Option<f64> {
        match value {
            Value::Number(n) => Some(n),
            Value::String(id) => parse_number(self.string_bytes(id)?),
            _ => None,
        }
    }
    fn table(&self, value: Value) -> Result<&Table, Error> {
        if let Value::Table(id) = value
            && let Some(t) = self.tables.get(id.0)
        {
            return Ok(t);
        }
        Err(Error::new(
            ErrorKind::Runtime,
            0,
            format!("attempt to index a {} value", value.type_name()),
        ))
    }

    fn load(&mut self, program: &Program) -> Result<FunctionId, Error> {
        self.bind_program(program)
            .map_err(|_| self.memory_failure())
    }

    // A parser returns a new ProgramData owner for every freshly compiled
    // chunk. Only public Program handles can refer to an already-bound owner.
    fn load_fresh(&mut self, program: &Program) -> Result<FunctionId, Error> {
        self.bind_new_program(program)
            .map_err(|_| self.memory_failure())
    }

    fn bind_program(&mut self, program: &Program) -> Result<FunctionId, Error> {
        let cached = self
            .programs
            .entries()
            .find(|(_, p)| crate::memory::Shared::ptr_eq(&p.data, &program.data))
            .map(|(index, p)| (index, p.entry));
        if let Some((index, old_entry)) = cached {
            if self.functions.contains(old_entry.0) {
                self.reserve_gc_value(Value::Function(old_entry))?;
                self.gc_new_value(Value::Function(old_entry));
                return Ok(old_entry);
            }
            self.functions.try_reserve_medium(1)?;
            let upvalues = self.entry_upvalues(program)?;
            let entry = self.insert_closure(Closure {
                program: index,
                prototype: program.data.entry as usize,
                upvalues,
                env: self.globals,
            });
            self.programs[index].entry = entry;
            self.gc_new_value(Value::Function(entry));
            return Ok(entry);
        }
        self.bind_new_program(program)
    }

    fn load_fresh_prebuilt(
        &mut self,
        program: &Program,
        bound: &[Value],
    ) -> Result<FunctionId, Error> {
        self.bind_prebuilt_program(program, bound)
            .map_err(|_| self.memory_failure())
    }

    #[cold]
    #[inline(never)]
    fn bind_program_upvalue_names(
        &mut self,
        program: &Program,
        memory: &Memory,
    ) -> Result<Buffer<Buffer<StringId>>, Error> {
        let mut upvalue_names = Buffer::new_in(memory.clone());
        upvalue_names.try_reserve_exact(program.data.prototypes.len())?;
        for prototype in &program.data.prototypes {
            let defined_names = prototype.debug.upvalue_names();
            let mut names = Buffer::new_in(memory.clone());
            names.try_reserve_exact(defined_names.len())?;
            for name in defined_names {
                let Value::String(id) = self.try_intern(prototype.debug.name(name))? else {
                    unreachable!()
                };
                names.push(id);
            }
            upvalue_names.push(names);
        }
        Ok(upvalue_names)
    }

    #[inline(never)]
    fn bind_prebuilt_program(
        &mut self,
        program: &Program,
        bound: &[Value],
    ) -> Result<FunctionId, Error> {
        debug_assert_eq!(bound.len(), program.data.bound_constant_count);
        let memory = self.programs.memory().clone();
        let budget = memory.reserve_external(|| program.heap_bytes())?;
        let mut constants = self
            .compile_spare
            .bindings
            .take(&program.data, &memory)
            .unwrap_or_else(|| Buffer::new_in(memory.clone()));
        constants.try_reserve_exact(bound.len())?;
        constants.extend_from_slice(bound);
        let has_names = program
            .data
            .prototypes
            .iter()
            .any(|prototype| !prototype.debug.upvalue_names().is_empty());
        let upvalue_names = if has_names {
            self.bind_program_upvalue_names(program, &memory)?
        } else {
            Buffer::new_in(memory.clone())
        };
        self.publish_loaded_program(program, memory, budget, constants, upvalue_names)
    }

    #[inline(never)]
    fn bind_new_program(&mut self, program: &Program) -> Result<FunctionId, Error> {
        let memory = self.programs.memory().clone();
        let budget = memory.reserve_external(|| program.heap_bytes())?;
        let mut constants = self
            .compile_spare
            .bindings
            .take(&program.data, &memory)
            .unwrap_or_else(|| Buffer::new_in(memory.clone()));
        constants.try_reserve_exact(program.data.bound_constant_count)?;
        // An empty name table represents a program without any named captures.
        let has_names = program
            .data
            .prototypes
            .iter()
            .any(|prototype| !prototype.debug.upvalue_names().is_empty());
        for (index, prototype) in program.data.prototypes.iter().enumerate() {
            if !prototype
                .shared_owner()
                .is_some_and(|owner| owner as usize != index)
            {
                let values = prototype.constants();
                if values.len() >= 4096 && memory.uses_global_allocator() {
                    self.bind_large_constant_pool(prototype, &mut constants)?;
                } else {
                    for k in values {
                        constants.push(self.bind_constant(k, prototype)?);
                    }
                }
            }
        }
        let upvalue_names = if has_names {
            self.bind_program_upvalue_names(program, &memory)?
        } else {
            Buffer::new_in(memory.clone())
        };
        debug_assert_eq!(constants.len(), program.data.bound_constant_count);
        self.publish_loaded_program(program, memory, budget, constants, upvalue_names)
    }

    #[inline(never)]
    fn publish_loaded_program(
        &mut self,
        program: &Program,
        memory: Memory,
        budget: crate::memory::Reservation,
        constants: Buffer<Value>,
        upvalue_names: Buffer<Buffer<StringId>>,
    ) -> Result<FunctionId, Error> {
        let loaded = LoadedProgram {
            data: program.data.clone(),
            _budget: budget,
            constants,
            upvalue_names,
            debug_strings: Buffer::new_in(memory.clone()),
            parser_prototypes: Buffer::new_in(memory),
            entry: FunctionId(0),
        };
        // All fallible work precedes publishing a program, closure or cell.
        // No collection or callback occurs between these reserved insertions.
        self.programs.try_reserve(1)?;
        self.functions.try_reserve_medium(1)?;
        let upvalues = self.entry_upvalues(program)?;
        let bytes = gc::program_bytes(&loaded);
        let index = slot_index(self.programs.insert(loaded));
        self.programs.note_alloc(bytes);
        self.object_payload_bytes += bytes;
        let entry = self.insert_closure(Closure {
            program: index,
            prototype: program.data.entry as usize,
            upvalues,
            env: self.globals,
        });
        self.programs[index].entry = entry;
        self.gc_new_value(Value::Function(entry));
        Ok(entry)
    }

    #[inline]
    fn bind_constant(
        &mut self,
        constant: &Constant,
        prototype: &Prototype,
    ) -> Result<Value, Error> {
        Ok(match constant {
            Constant::Nil => Value::Nil,
            Constant::Boolean(v) => Value::Boolean(*v),
            Constant::Number(v) => Value::Number(*v),
            Constant::String(_) | Constant::PooledString { .. } | Constant::SharedString(_) => self
                .bind_constant_string(
                    constant
                        .string(prototype.constant_strings())
                        .expect("verified constant string"),
                )?,
        })
    }

    #[cold]
    fn bind_large_constant_pool(
        &mut self,
        prototype: &Prototype,
        constants: &mut Buffer<Value>,
    ) -> Result<(), Error> {
        let values = prototype.constants();
        for (offset, constant) in values.iter().enumerate() {
            if values.len() - offset <= self.strings.bytes.len()
                && !self.strings.bytes.has_insertion_space()
                && let Some(text) = constant.string(prototype.constant_strings())
            {
                self.reserve_constant_string_tail(text, &values[offset..])?;
            }
            constants.push(self.bind_constant(constant, prototype)?);
        }
        Ok(())
    }

    #[cold]
    fn reserve_constant_string_tail(
        &mut self,
        text: &[u8],
        remaining: &[Constant],
    ) -> Result<(), Error> {
        if self.strings.find(text).is_none() {
            let strings = remaining
                .iter()
                .filter(|value| {
                    matches!(
                        value,
                        Constant::String(_)
                            | Constant::PooledString { .. }
                            | Constant::SharedString(_)
                    )
                })
                .count();
            // Leave room for strings interned after binding so the first
            // subsequent insertion does not immediately double the arena.
            const GRANULARITY: usize = 256;
            let additional = strings.next_multiple_of(GRANULARITY) + GRANULARITY;
            if additional < self.strings.bytes.len() {
                self.strings.bytes.try_reserve_exact(additional)?;
            }
        }
        Ok(())
    }

    // The short-call decoders only inspect immutable code. No cached
    // FunctionId or repeated decoder probe is needed for ordinary closures.
    #[cfg(target_pointer_width = "64")]
    fn ordinary_call(prototype: &Prototype) -> bool {
        if prototype.compat_arg {
            return true;
        }
        let code = prototype.code();
        if !prototype.vararg {
            if code.iter().take(3).any(|i| i.op == Op::Return) {
                return false;
            }
            if prototype.upvalues.is_empty()
                && prototype.registers <= 16
                && code.len() <= 32
                && code.iter().any(|i| i.op == Op::GetGlobal)
                && code.iter().any(|i| i.op == Op::SetGlobal)
            {
                return false;
            }
        }
        if prototype.registers > 32 {
            return true;
        }
        if prototype.vararg {
            // The forwarding decoders both reject an instruction outside
            // their union on a compulsory straight-line prefix. Stop before
            // any branch/return/relay: a later instruction might not execute.
            // The fixed-return and numeric-leaf decoders reject varargs
            // outright, so these closures can enter the normal frame directly.
            for i in code.iter().take(12) {
                match i.op {
                    Op::Return | Op::TailCall | Op::Jump | Op::JumpTrue | Op::JumpFalse => {
                        return false;
                    }
                    Op::Move if i.c == 0 => {}
                    Op::Load if i.b == 0 => {}
                    Op::GetUpvalue
                    | Op::Vararg
                    | Op::Close
                    | Op::Neg
                    | Op::Add
                    | Op::Sub
                    | Op::Mul
                    | Op::Div
                    | Op::Mod
                    | Op::Pow => {}
                    _ => return true,
                }
            }
            return false;
        }
        !code
            .iter()
            .take(12)
            .find(|i| !matches!(i.op, Op::Move | Op::Load | Op::GetUpvalue))
            .is_some_and(|i| i.op == Op::TailCall)
    }

    fn insert_closure(&mut self, closure: Closure) -> FunctionId {
        #[cfg(target_pointer_width = "64")]
        let closure = {
            let mut closure = closure;
            let prototype = &self.programs[closure.program].data.prototypes[closure.prototype];
            closure.upvalues.ordinary_call = Self::ordinary_call(prototype);
            closure
        };
        let bytes = closure.upvalues.heap_bytes();
        self.functions.note_alloc(bytes);
        let id = FunctionId(self.functions.insert(closure));
        self.object_payload_bytes += bytes;
        id
    }

    #[inline(never)]
    fn take_captures(&mut self, count: usize) -> Result<Captures, Error> {
        let before = self.capture_pool.heap_bytes();
        let captures = self.capture_pool.take(count);
        self.functions
            .note_alloc(self.capture_pool.heap_bytes() - before);
        captures.map_err(|_| self.memory_failure())
    }

    fn entry_upvalues(&mut self, program: &Program) -> Result<Captures, Error> {
        let count = program.data.prototypes[program.data.entry as usize]
            .upvalues
            .len();
        let mut upvalues = self.take_captures(count)?;
        self.upvalues.try_reserve(count)?;
        self.reserve_gc_new_values(count + 1)?;
        for _ in 0..count {
            let id = slot_index(self.upvalues.insert(Cell::Closed(Value::Nil))) as u32;
            self.gc_new_cell(id as usize);
            upvalues.push(id);
        }
        Ok(upvalues)
    }

    fn capture_register(&mut self, register: usize) -> Result<u32, Error> {
        if let Some(&id) = self
            .open_upvalues
            .iter()
            .find(|&&id| matches!(self.upvalues[id as usize], Cell::Open(_,r) if r == register))
        {
            return Ok(id);
        }
        let before = self.open_upvalues.capacity();
        self.reserve_gc_close_slot()?;
        self.open_upvalues
            .try_reserve(1)
            .map_err(|_| self.memory_failure())?;
        self.gc_note_control((self.open_upvalues.capacity() - before) * size_of::<u32>());
        self.reserve_gc_new_value()?;
        let id = slot_index(
            self.upvalues
                .try_insert(Cell::Open(self.thread, register))
                .map_err(|_| self.memory_failure())?,
        ) as u32;
        self.open_upvalues.push(id);
        self.open_upvalue_limit = self.open_upvalue_limit.max(register + 1);
        self.gc_new_cell(id as usize);
        Ok(id)
    }

    fn close_upvalues(&mut self, base: usize) {
        if base >= self.open_upvalue_limit {
            return;
        }
        let mut limit = 0;
        let mut i = 0;
        while i < self.open_upvalues.len() {
            let id = self.open_upvalues[i] as usize;
            if let Cell::Open(_, r) = self.upvalues[id] {
                if r >= base {
                    self.upvalues[id] = Cell::Closed(self.registers[r]);
                    self.gc_close_cell(id, self.registers[r]);
                    self.open_upvalues.swap_remove(i);
                    continue;
                }
                limit = limit.max(r + 1);
            }
            i += 1;
        }
        self.open_upvalue_limit = limit;
    }

    // Construct the old Lua 5.1 `arg` table once, preserving the exact
    // ordinary numeric insertion extent. A hole followed by another live
    // value retains ordinary hash placement and migration. Native table
    // ordering, custom allocators and memory budgets use the original path.
    #[inline(never)]
    fn compatibility_arguments(&mut self, start: usize, count: usize) -> Result<TableId, Error> {
        let prefix = if !self.lua51_table_order && self.tables.memory().uses_global_allocator() {
            let values = &self.registers[start..start + count];
            let extent = values
                .iter()
                .rposition(|value| *value != Value::Nil)
                .map_or(0, |i| i + 1);
            values[..extent]
                .iter()
                .all(|value| *value != Value::Nil)
                .then_some(extent)
        } else {
            None
        };
        let table = if let Some(extent) = prefix {
            let table = Table::with_argument_prefix(&self.registers[start..start + extent])
                .map_err(|_| self.memory_failure())?;
            self.try_insert_table(table, true)?
        } else {
            let table = self.try_new_table()?;
            for i in 0..count {
                self.raw_set(
                    table,
                    Value::Number((i + 1) as f64),
                    self.registers[start + i],
                )?;
            }
            table
        };
        let key = self.try_intern(b"n")?;
        self.raw_set(table, key, Value::Number(count as f64))?;
        Ok(table)
    }

    fn push_frame(
        &mut self,
        function: FunctionId,
        call: usize,
        count: usize,
        wanted: u32,
    ) -> Result<(), Error> {
        self.check_calls()?;
        let closure = &self.functions[slot_index(function.0)];
        let proto = &self.programs[closure.program].data.prototypes[closure.prototype];
        let (registers, params, compat_arg, vararg) = (
            usize::from(proto.registers),
            usize::from(proto.params),
            proto.compat_arg,
            proto.vararg,
        );
        let base = self.registers.len();
        self.reserve_registers(base + registers)?;
        let fixed = call + 1..call + 1 + count.min(params);
        // Small fixed prefixes can be copied directly from the caller while
        // initializing the callee's window. Only the tail still needs nils.
        match fixed.len() {
            0 => self.registers.resize(base + registers, Value::Nil),
            1 => {
                let argument = self.registers[fixed.start];
                self.registers.push(argument);
                self.registers.resize(base + registers, Value::Nil);
            }
            2 => {
                let arguments = [self.registers[fixed.start], self.registers[fixed.start + 1]];
                self.registers.extend_from_slice(&arguments);
                self.registers.resize(base + registers, Value::Nil);
            }
            32.. => {
                self.registers.extend_from_within(fixed.clone());
                self.registers.resize(base + registers, Value::Nil);
            }
            _ => {
                self.registers.resize(base + registers, Value::Nil);
                self.registers.copy_within(fixed.clone(), base);
            }
        }
        // lua_pcall keeps a stack-slot reference, including when that slot is
        // passed as a parameter. Follow moved fixed arguments; vararg entry
        // clears their original slots as Lua 5.1 adjust_varargs does.
        let vararg_start = fixed.end;
        if self.native_protected {
            if vararg {
                self.discard_native_error_function_slots(fixed);
            } else {
                self.relocate_native_error_functions(fixed, base);
                self.discard_native_error_function_slots(vararg_start..call + 1 + count);
            }
        }
        if self
            .frames
            .last()
            .is_some_and(|frame| matches!(frame.function(), FrameKind::Native(CONT_HOST_META)))
        {
            // Native API operands remain in the visible C window. Their
            // private metamethod argument copies stop owning roots after
            // entering Lua; vararg extras remain in the callee's vararg area.
            let end = if vararg {
                vararg_start
            } else {
                call + 1 + count
            };
            self.registers[call + 1..end].fill(Value::Nil);
        }
        let vararg_count = count.saturating_sub(params);
        if compat_arg {
            let t = self.compatibility_arguments(vararg_start, vararg_count)?;
            self.registers[base + params] = Value::Table(t);
        }
        self.push_record(frame! {
            function: FrameKind::Lua(function),
            pc: 0,
            base,
            stack_start: base,
            result: call,
            wanted: frame_wanted(wanted),
            barriers: self.frames.last().map_or(0, |f| f.barriers),
            vararg_start,
            vararg_count: vararg_count as u32,
            tail_calls: 0,
            c_level_bias: 0,
        });
        self.top = base;
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn preserve_tail_hook_scratch(&mut self, arguments: std::ops::Range<usize>, scratch: usize) {
        // A suspended host hook can observe the old scratch slots when popped.
        self.registers.resize(scratch + arguments.len(), Value::Nil);
        self.registers.copy_within(arguments, scratch);
    }

    #[cold]
    #[inline(never)]
    fn rotate_tail_varargs(&mut self, start: usize, end: usize, extras: usize) {
        self.registers[start..end].rotate_right(extras);
    }

    fn tail_frame(&mut self, function: FunctionId, call: usize, count: usize) -> Result<(), Error> {
        let frame = *self.frames.last().expect("tail call has an active frame");
        let closure = &self.functions[slot_index(function.0)];
        let proto = &self.programs[closure.program].data.prototypes[closure.prototype];
        let (registers, params, compat_arg) = (
            usize::from(proto.registers),
            usize::from(proto.params),
            proto.compat_arg,
        );
        let extras = count.saturating_sub(params);
        // Keep varargs below the register window; open calls can grow above it.
        let base = frame.stack_start + extras;
        let end = base + registers;
        let scratch = self.registers.len().max(end);
        // Keep the same register capacity and collector accounting as frame setup.
        self.reserve_registers(scratch + count)?;
        if !self.open_upvalues.is_empty() {
            self.close_upvalues(frame.base);
        }
        let arguments = call + 1..call + 1 + count;
        if self.hooks.popped.is_empty() {
            self.registers.resize(scratch, Value::Nil);
        } else {
            self.preserve_tail_hook_scratch(arguments.clone(), scratch);
        }
        let argument_end = frame.stack_start + count;
        self.registers.copy_within(arguments, frame.stack_start);
        if extras != 0 && params != 0 {
            self.rotate_tail_varargs(frame.stack_start, argument_end, extras);
        }
        self.registers[argument_end..end].fill(Value::Nil);
        self.truncate_registers(end);
        if compat_arg {
            let t = self.compatibility_arguments(frame.stack_start, extras)?;
            self.registers[base + params] = Value::Table(t);
        }
        *self
            .frames
            .last_mut()
            .expect("tail call has an active frame") = frame! {
            function: FrameKind::Lua(function),
            pc: 0,
            base,
            vararg_start: frame.stack_start,
            vararg_count: extras as u32,
            tail_calls: frame.tail_calls.saturating_add(1),
            c_level_bias: frame.c_level_bias,
            ..frame
        };
        self.top = base;
        Ok(())
    }

    fn return_frame(
        &mut self,
        frame: Frame,
        source: usize,
        count: usize,
    ) -> Result<Option<usize>, Error> {
        if self.complete_native_body(frame, source, count)? {
            return Ok(Some(count));
        }
        if self.hooks.mask & hooks::RETURN != 0
            && self.hooks.allowed()
            && self.defer_hook_return(frame, source, count)?
        {
            return Ok(None);
        }
        self.finish_frame(frame, source, count)
    }
    #[inline]
    fn finish_frame(
        &mut self,
        frame: Frame,
        source: usize,
        count: usize,
    ) -> Result<Option<usize>, Error> {
        self.finish_frame_storage(frame, source, count)
            .map_err(|()| self.memory_failure())
    }
    // Frame completion cannot call out and has only the fixed memory error.
    // Keep other reservation callers unchanged; only this hot return path
    // carries the compact failure across its function boundary.
    fn finish_frame_storage(
        &mut self,
        frame: Frame,
        source: usize,
        count: usize,
    ) -> Result<Option<usize>, ()> {
        let wanted = if frame.wanted == FRAME_OPEN {
            count
        } else {
            frame.wanted as usize
        };
        let top = frame.result + wanted;
        let end = frame.stack_start.max(top);
        if self.frames.len() > 1
            && end > self.registers.capacity()
            && self.grow_registers(end).is_err()
        {
            return Err(());
        }
        if frame.is_call() {
            self.relocate_native_error_functions(
                frame.base..self.registers.len(),
                frame.result + 1,
            );
        }
        self.close_upvalues(frame.base);
        if self.frames.len() == 1 {
            let destination = if self.thread == self.main {
                0
            } else {
                frame.result
            };
            let total = destination + count;
            self.registers
                .copy_within(source..source + count, destination);
            self.truncate_registers(total);
            self.top = total;
            self.frames.clear();
            return Ok(Some(total));
        }
        // An API call on a suspended state can truncate the spare storage of
        // its pending Lua caller. A resumed native yield must restore that
        // caller's register window, as luaD_poscall restores ci->top.
        if self.registers.len() < end {
            self.registers.resize(end, Value::Nil);
        }
        let copied = count.min(wanted);
        match copied {
            0 => {}
            1 => self.registers[frame.result] = self.registers[source],
            2 => {
                let values = [self.registers[source], self.registers[source + 1]];
                self.registers[frame.result..frame.result + 2].copy_from_slice(&values);
            }
            _ => self
                .registers
                .copy_within(source..source + copied, frame.result),
        }
        if copied < wanted {
            self.registers[frame.result + copied..top].fill(Value::Nil);
        }
        self.registers.truncate(end);
        self.top = top;
        self.frames.pop();
        Ok(None)
    }

    /// Load a verified program as a function without executing it.
    ///
    /// The function is retained in the result registers until the next VM
    /// mutation. Pin it when retaining it across other executions or collections.
    /// A live Program also retains its entry binding; dropping the Program lets
    /// Lua ownership alone determine the function/environment's lifetime.
    /// Use [`Self::try_load_program`] to recover from allocation failure.
    pub fn load_program(&mut self, program: &Program) -> FunctionId {
        self.try_load_program(program).expect("load Lua program")
    }

    /// Bind a verified program without executing it, retaining its entry in the
    /// result registers with the same ownership rules as [`Self::load_program`].
    /// Immutable compiled code stays shared; runtime bindings use this VM's heap.
    ///
    /// # Errors
    /// Returns the fixed memory error if binding or result storage cannot grow.
    /// Failure preserves the previous result registers and publishes no new
    /// program binding, closure or upvalue cell.
    pub fn try_load_program(&mut self, program: &Program) -> Result<FunctionId, Error> {
        self.reserve_registers(1)?;
        let function = self.load(program)?;
        self.registers.clear();
        self.registers.push(Value::Function(function));
        self.top = 1;
        Ok(function)
    }

    /// Execute verified bytecode, retaining globals and reusing register storage.
    ///
    /// # Errors
    /// Returns Lua runtime errors or an instruction-limit error. Returned values
    /// borrow the register storage until the next mutation of the VM.
    pub fn execute(&mut self, program: &Program) -> Result<&[Value], Error> {
        self.reset_budget();
        if self.standalone != 0 {
            let function = self.load(program)?;
            return self.call_root(Value::Function(function), &[]);
        }
        let function = self.load(program)?;
        let closure = &self.functions[slot_index(function.0)];
        let entry = &self.programs[closure.program].data.prototypes[closure.prototype];
        let compat_arg = entry.compat_arg;
        let params = usize::from(entry.params);
        let registers = usize::from(entry.registers);
        self.reserve_registers(registers)?;
        self.reserve_frames(1)?;
        self.registers.clear();
        self.resize_registers(registers);
        if compat_arg {
            let arg = self.compatibility_arguments(0, 0)?;
            self.registers[params] = Value::Table(arg);
        }
        self.frames.clear();
        self.push_record(frame! {
            function: FrameKind::Lua(function),
            pc: 0,
            base: 0,
            stack_start: 0,
            result: 0,
            wanted: FRAME_OPEN,
            barriers: 0,
            vararg_start: 0,
            vararg_count: 0,
            tail_calls: 0,
            c_level_bias: 0,
        });
        self.top = 0;
        let result = self.drive();
        self.finish_execution(result)
    }

    /// Execute a verified chunk with positional arguments, retaining globals.
    ///
    /// Arguments must belong to this VM and remain live until this call.
    /// Fixed parameters, varargs and Lua 5.1's compatibility `arg` use the same
    /// entry path as ordinary Lua calls. Returned values borrow VM storage.
    ///
    /// # Errors
    /// Returns an invalid-handle, Lua runtime or instruction-limit error.
    pub fn execute_with_args(
        &mut self,
        program: &Program,
        arguments: &[Value],
    ) -> Result<&[Value], Error> {
        if arguments.is_empty() {
            return self.execute(program);
        }
        for &value in arguments {
            self.validate_value(value)?;
        }
        let function = self.load(program)?;
        self.call_root(Value::Function(function), arguments)
    }

    /// Call a live Lua function, builtin or callable object with positional values.
    ///
    /// This starts a top-level call and reuses this VM's globals and storage.
    /// Object arguments must belong to this VM; pin values retained across other
    /// executions or collections. Returned values borrow the register storage.
    ///
    /// # Errors
    /// Returns an invalid-handle, Lua runtime or instruction-limit error.
    pub fn call(&mut self, function: Value, arguments: &[Value]) -> Result<&[Value], Error> {
        self.validate_value(function)?;
        for &value in arguments {
            self.validate_value(value)?;
        }
        self.call_root(function, arguments)
    }

    fn call_root(&mut self, function: Value, arguments: &[Value]) -> Result<&[Value], Error> {
        self.reset_budget();
        if self.standalone != 0 {
            return self.standalone_call(function, arguments, standalone::EntryMode::Message);
        }
        if arguments.len() > u32::MAX as usize {
            return Err(Error::new(ErrorKind::Limit, 0, "too many arguments"));
        }
        self.reserve_registers(arguments.len() + 1)?;
        self.registers.clear();
        self.registers.push(function);
        self.registers.extend_from_slice(arguments);
        self.frames.clear();
        self.top = 0;
        let result = match self.start_lua_call(0, arguments.len(), OPEN, false) {
            Ok(Some(count)) => {
                self.truncate_registers(count);
                self.top = count;
                Ok(count)
            }
            Ok(None) => self.drive(),
            Err(error) => Err(error),
        };
        self.finish_execution(result)
    }

    fn call_unprotected(
        &mut self,
        function: Value,
        arguments: &[Value],
    ) -> Result<&[Value], Error> {
        if self.standalone != 0 {
            self.standalone_call(function, arguments, standalone::EntryMode::Unprotected)
        } else {
            self.call_root(function, arguments)
        }
    }

    fn finish_execution(&mut self, result: Result<usize, Error>) -> Result<&[Value], Error> {
        if result.is_err()
            && let Some(frame) = self.frames.first()
        {
            self.set_thread_native_bias(self.thread, frame.c_level_bias);
        }
        self.close_upvalues(0);
        self.discard_finalizers(0);
        self.frames.clear();
        self.restore_calls();
        self.trim_substitutions();
        self.sorts.clear();
        self.trim_loads();
        self.trim_tracebacks();
        self.trim_hooks();
        match result {
            Ok(count) => Ok(&self.registers[..count]),
            Err(mut error) => {
                error.target_thread = None;
                self.registers.clear();
                if let Some(value) = error.value() {
                    self.registers.push(value);
                }
                self.top = self.registers.len();
                Err(error)
            }
        }
    }

    // Shared entry driver for source execution and host-requested finalization.
    fn drive(&mut self) -> Result<usize, Error> {
        let mut error_line = 0;
        let mut pending = None;
        let result = loop {
            let result = pending
                .take()
                .map_or_else(|| self.run(&mut error_line), Err);
            match result {
                Err(error) if error.catchable() => {
                    if let Some(target) = error.target_thread {
                        self.leave_threads_to(target, &mut error_line)?;
                    }
                    match self.catch_error(&error) {
                        Ok(true) => continue,
                        Ok(false) if self.thread != self.main => {
                            if let Err(error) = self.fail_thread(&error, &mut error_line) {
                                pending = Some(error);
                            }
                            continue;
                        }
                        Ok(false) => break Err(error),
                        Err(next) if next.target_thread.is_some() => {
                            pending = Some(next);
                            continue;
                        }
                        Err(next) => break Err(next),
                    }
                }
                Ok(count) if self.thread != self.main => {
                    if let Err(error) = self.finish_thread(0, count, false, false, &mut error_line)
                    {
                        pending = Some(error);
                    }
                    continue;
                }
                result => break result,
            }
        };
        let result = result.map_err(|error| error.at_line(error_line));
        self.abort_threads(&mut error_line);
        result
    }

    #[inline]
    fn reset_budget(&mut self) {
        self.remaining = self.budget.unwrap_or(0);
    }

    #[inline]
    fn charge(&mut self) -> Result<(), Error> {
        if self.budget.is_some() {
            if self.remaining == 0 {
                return Err(Error::new(
                    ErrorKind::Limit,
                    0,
                    "instruction limit exceeded",
                ));
            }
            self.remaining -= 1;
        }
        Ok(())
    }

    /// Continue an already restarted fixed self-tail call. Restrict the run
    /// to simple instructions and leave any host resolver to ordinary dispatch.
    #[inline(never)]
    fn run_simple_tail_chain(
        &mut self,
        frame: &mut Frame,
        prototype: &crate::bytecode::Prototype,
        function: FunctionId,
        stop_before_for_loop: Option<usize>,
    ) -> usize {
        if !self.sort_fast_context() {
            return 0;
        }
        let params = usize::from(prototype.params);
        let max_args = params.min(self.registers.capacity() - self.registers.len());
        let closure = &self.functions[slot_index(function.0)];
        let can_change_field_liveness = self.gc_can_change_field_liveness();
        let mut context = simple::Context {
            registers: &mut self.registers,
            constants: &self.programs[closure.program].constants[prototype.bound_constant_range()],
            field_hints: &mut self.field_hints,
            tables: &mut self.tables,
            strings: &self.strings.bytes,
            upvalue_ids: &closure.upvalues,
            upvalues: &self.upvalues,
            threads: &self.threads,
            thread: self.thread,
            code: prototype.code(),
            stop_before_for_loop,
            ignored_numeric_while: None,
            env: closure.env,
            base: frame.base,
            gc_pending: false,
            can_change_field_liveness,
            open_upvalue_limit: 0,
            index_name: self.meta_names[Meta::Index as usize],
            resolvers: None,
            string_metatable: self.type_metatables[meta::STRING_METATABLE_SLOT],
        };
        let (next, tail_calls) =
            simple::run_fixed_self_tails(&mut context, function, params, max_args);
        frame.tail_calls = frame.tail_calls.saturating_add(tail_calls);
        self.frames.last_mut().expect("active Lua frame").tail_calls = frame.tail_calls;
        next
    }

    #[inline]
    fn restart_fixed_tail(
        &mut self,
        frame_index: usize,
        frame: &mut Frame,
        arguments: usize,
        count: usize,
        end: usize,
    ) -> bool {
        let base = frame.base;
        let len = self.registers.len();
        if base != frame.stack_start
            || len < end
            || len + count > self.registers.capacity()
            || self.frames.len() == self.frames.capacity()
            || self.frames.len() + 1 >= usize::from(self.call_slots)
            || !self.open_upvalues.is_empty()
            || self.hooks.mask != 0
            || !self.hooks.popped.is_empty()
            || self.hooks.enter.is_some()
            || self.hooks.tail.is_some()
            || self.frame_gc_due()
        {
            return false;
        }

        // The fixed self-call can reuse its prototype, environment and register
        // window. Publish a new logical activation before dispatching its code.
        simple::reload_fixed_tail_registers(&mut self.registers[..end], base, arguments, count);
        self.registers.truncate(end);
        self.top = base;
        self.gc.pending = false;
        frame.pc = 0;
        frame.vararg_start = base;
        frame.vararg_count = 0;
        frame.tail_calls = frame.tail_calls.saturating_add(1);
        // The target, stack base and return destination are unchanged.
        let active = &mut self.frames[frame_index];
        active.pc = 0;
        active.vararg_start = base;
        active.vararg_count = 0;
        active.tail_calls = frame.tail_calls;
        true
    }

    #[inline]
    fn operand_value(
        &self,
        base: usize,
        program: usize,
        constant_range: &std::ops::Range<usize>,
        operand: u32,
    ) -> Value {
        if operand < crate::bytecode::RK {
            self.registers[base + operand as usize]
        } else {
            self.programs[program].constants[constant_range.clone()]
                [(operand - crate::bytecode::RK) as usize]
        }
    }

    fn concat_bytes(&self, value: Value) -> Result<Vec<u8>, Error> {
        match value {
            Value::String(id) => {
                let source = self.string_bytes(id).unwrap_or_default();
                let mut bytes = Vec::new();
                bytes
                    .try_reserve_exact(source.len())
                    .map_err(|_| self.memory_failure())?;
                bytes.extend_from_slice(source);
                Ok(bytes)
            }
            Value::Number(n) => native::try_format_number(n).map_err(|_| self.memory_failure()),
            _ => Err(Error::new(
                ErrorKind::Runtime,
                0,
                format!("attempt to concatenate a {} value", value.type_name()),
            )),
        }
    }
}

#[cfg(test)]
#[test]
fn medium_register_growth_preserves_the_requested_minimum() {
    let mut vm = Vm::new();
    vm.reserve_registers(480).unwrap();
    assert_eq!(vm.registers.capacity(), 480);
    vm.reserve_registers(481).unwrap();
    assert_eq!(vm.registers.capacity(), 720);
    vm.reserve_registers(1100).unwrap();
    assert!(vm.registers.capacity() >= 1100);
}

#[cfg(test)]
#[test]
fn compatibility_argument_prefix_preserves_nil_tail_and_hashed_holes() {
    let source = br#"
        local function collect(...) return arg end
        local a = collect()
        assert(a.n == 0 and next(a) == 'n')
        a = collect(1, 2, 3, nil)
        assert(a.n == 4 and #a == 3 and a[1] == 1 and a[3] == 3 and a[4] == nil)
        a = collect(1, nil, 3)
        assert(a.n == 3 and a[1] == 1 and a[2] == nil and a[3] == 3)
        a[2] = 2
        assert(#a == 3)
        a = collect(nil, nil)
        assert(a.n == 2 and next(a) == 'n')
        return true
    "#;
    let program = crate::compile(source).unwrap();
    for create in [Vm::try_new, Vm::try_new_with_lua51_table_order] {
        let mut vm = create().unwrap();
        assert_eq!(vm.execute(&program).unwrap(), [Value::Boolean(true)]);
    }
}

#[cfg(all(test, target_pointer_width = "64"))]
#[test]
fn vararg_admission_retains_forwarding_and_skips_impossible_decoders() {
    let mut vm = Vm::new();
    vm.execute(&crate::compile(b"function materialize(...) return {...} end; function dynamic(...) if select('#',...)>0 then return ... end end; function drop1(a,...) return ... end; function add(...) local a,b=...; return a+b end").unwrap()).unwrap();
    for (name, ordinary) in [
        (b"materialize".as_slice(), true),
        (b"dynamic".as_slice(), true),
        (b"drop1".as_slice(), false),
        (b"add".as_slice(), false),
    ] {
        let Value::Function(f) = vm.get_global(name).unwrap() else {
            panic!("function");
        };
        assert_eq!(
            vm.functions[slot_index(f.0)].upvalues.ordinary_call,
            ordinary,
            "{name:?}"
        );
        if ordinary {
            for count in 0..=8 {
                assert!(forwarding::Plan::build(&vm, f, count).is_none());
                assert!(forwarding::numeric::Plan::build(&vm, f, count).is_none());
            }
        }
    }
    let p=crate::compile(b"local a=materialize(1,nil,3); assert(a[1]==1 and a[2]==nil and a[3]==3); assert(dynamic(4)==4 and drop1(1,2)==2 and add(2,3)==5);return 11").unwrap();
    assert_eq!(vm.execute(&p).unwrap(), &[Value::Number(11.0)]);
}
