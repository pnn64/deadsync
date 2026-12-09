//! Register instructions and structural verification of immutable compiled programs.

use crate::memory::{
    Buffer, Memory, PackedConstants, PackedDebug, Shared, SharedOriginal, fallible::VecExt,
    text::OwnedBytes,
};
use crate::{Error, ErrorKind};
use std::sync::atomic::{AtomicUsize, Ordering};

pub(crate) const OPEN: u32 = u32::MAX;
pub(crate) const OPEN_ARGS: u16 = u16::MAX;
pub(crate) const COMPARE_BRANCH: u16 = 1;
pub(crate) const BOOLEAN_SKIP: u16 = 2;
pub(crate) const NUMERIC_WHILE: u16 = 3;
/// On RK-capable operands, values below this boundary are register indices;
/// larger values are constant indices plus this boundary.
pub(crate) const RK: u32 = 256;

pub(crate) fn chunk_id(name: &[u8]) -> Vec<u8> {
    chunk_id_limit(name, 60)
}

pub(crate) fn chunk_id_limit(name: &[u8], size: usize) -> Vec<u8> {
    let mut out = vec![0; size];
    let len = chunk_id_into(name, &mut out);
    out.truncate(len);
    out
}

/// Format the bounded Lua chunk identifier without allocating temporary storage.
pub(crate) fn chunk_id_into(name: &[u8], out: &mut [u8]) -> usize {
    let size = out.len();
    let mut used = 0;
    let mut append = |bytes: &[u8]| {
        out[used..used + bytes.len()].copy_from_slice(bytes);
        used += bytes.len();
    };
    if let Some(name) = name.strip_prefix(b"=") {
        let prefix = &name[..name.len().min(size - 1)];
        let end = crate::pattern::find_byte(prefix, 0).unwrap_or(prefix.len());
        append(&prefix[..end]);
        return used;
    }
    if let Some(name) = name.strip_prefix(b"@") {
        let end = crate::pattern::find_byte(name, 0).unwrap_or(name.len());
        let name = &name[..end];
        let limit = size - b" '...' \0".len();
        if name.len() > limit {
            append(b"...");
            append(&name[name.len() - limit..]);
            return used;
        }
        append(name);
        return used;
    }
    let limit = size - b" [string \"...\"] \0".len();
    let prefix = &name[..name.len().min(limit)];
    let len = prefix
        .iter()
        .position(|&b| matches!(b, 0 | b'\n' | b'\r'))
        .unwrap_or(prefix.len());
    append(b"[string \"");
    append(&prefix[..len]);
    if name.get(len).is_some_and(|&b| b != 0) {
        append(b"...");
    }
    append(b"\"]");
    used
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub(crate) enum Op {
    Load,
    Move,
    Bool,
    GetGlobal,
    SetGlobal,
    NewTable,
    GetTable,
    SetTable,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    Concat,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Neg,
    Not,
    Len,
    Jump,
    JumpFalse,
    JumpTrue,
    ForPrep,
    ForLoop,
    Call,
    Return,
    Closure,
    GetUpvalue,
    SetUpvalue,
    Close,
    Vararg,
    SetList,
    TailCall,
    CallIter,
    ConcatRange,
}
impl Op {
    pub(crate) fn rk_b(self) -> bool {
        matches!(
            self,
            Self::Add
                | Self::Sub
                | Self::Mul
                | Self::Div
                | Self::Mod
                | Self::Pow
                | Self::Eq
                | Self::Ne
                | Self::Lt
                | Self::Le
                | Self::Gt
                | Self::Ge
                | Self::SetTable
        )
    }
    pub(crate) fn rk_c(self) -> bool {
        self.rk_b() || self == Self::GetTable
    }
}

/// Eight-byte instructions keep full-width constant and jump indices.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(crate) struct Instruction {
    pub op: Op,
    pub a: u8,
    pub b: u16,
    pub c: u32,
}

#[derive(Clone, Debug)]
pub(crate) enum Constant {
    Nil,
    Boolean(bool),
    Number(f64),
    String(OwnedBytes),
    PooledString { start: u32, end: u32 },
    SharedString(SharedOriginal<SourceString>),
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<Constant>() == 16);

/// A long constant can be a contiguous span of an already owned source.
#[derive(Debug)]
pub(crate) struct SourceString {
    source: SharedChunkName,
    range: std::ops::Range<usize>,
}

impl Constant {
    pub(crate) fn try_string(bytes: &[u8]) -> Result<Self, Error> {
        Ok(Self::String(OwnedBytes::try_new(bytes)?))
    }

    pub(crate) fn try_shared_string(
        source: &SharedChunkName,
        range: std::ops::Range<usize>,
    ) -> Result<Self, Error> {
        assert!(range.start <= range.end && range.end < source.len());
        Ok(Self::SharedString(SharedOriginal::try_new_in(
            SourceString {
                source: source.clone(),
                range,
            },
            Memory::default(),
        )?))
    }

    pub(crate) fn string<'a>(&'a self, pool: &'a [u8]) -> Option<&'a [u8]> {
        match self {
            Self::String(bytes) => Some(bytes),
            Self::PooledString { start, end } => pool.get(*start as usize..*end as usize),
            Self::SharedString(bytes) => bytes.source.get(bytes.range.clone()),
            _ => None,
        }
    }

    pub(crate) fn owned_bytes(&self) -> usize {
        match self {
            Self::String(bytes) => bytes.heap_bytes(),
            // A retired prototype may be the sole owner of this source.
            // Charge its complete retained allocation even when shared.
            Self::SharedString(bytes) => {
                bytes.heap_bytes() + bytes.source.heap_bytes() + bytes.source.capacity()
            }
            _ => 0,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Upvalue {
    Local(u8),
    Outer(u16),
}

#[derive(Clone, Debug)]
pub(crate) struct ClosureBinding {
    pub prototype: u32,
    pub upvalues: Box<[Upvalue]>,
}

#[derive(Clone, Debug)]
pub(crate) struct NativeDebug {
    // Zero selects the program name; other indices select its source pool.
    pub source: u32,
    pub stack: u16,
    pub has_lines: bool,
    pub wire: crate::chunk51::Wire,
}

/// Uncommon wide name ranges retain full usize offsets but use the same
/// four-byte alignment as the packed records. Their fields are copied by value.
#[derive(Clone, Copy, Debug)]
#[repr(C, packed(4))]
pub(crate) struct WideNameRange {
    start: usize,
    end: usize,
}
impl WideNameRange {
    fn new(range: std::ops::Range<usize>) -> Self {
        Self {
            start: range.start,
            end: range.end,
        }
    }
    fn range(self) -> std::ops::Range<usize> {
        self.start..self.end
    }
}
const _: () = {
    assert!(size_of::<WideNameRange>() == size_of::<std::ops::Range<usize>>());
    assert!(align_of::<WideNameRange>() == 4);
};

/// All debug names belong to the prototype's packed debug storage. Only a
/// pool larger than the ordinary 32-bit offsets needs an extra range table.
#[derive(Default)]
pub(crate) struct DebugNames {
    pub(crate) bytes: Vec<u8>,
    pub(crate) wide: Vec<WideNameRange>,
}

impl DebugNames {
    pub(crate) fn clear(&mut self) {
        self.bytes.clear();
        self.wide.clear();
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct DebugName {
    start: u32,
    // Zero selects a constant; one selects a wide range. Other values are
    // the end of a range in the byte pool, biased by two.
    end: u32,
}

impl DebugName {
    pub(crate) fn store(pool: &mut DebugNames, bytes: &[u8]) -> Result<Self, Error> {
        let start = pool.bytes.len();
        pool.bytes.try_extend_from_slice(bytes)?;
        let end = pool.bytes.len();
        if let Some(end) = u32::try_from(end).ok().and_then(|end| end.checked_add(2)) {
            Ok(Self {
                start: start as u32,
                end,
            })
        } else {
            let index = u32::try_from(pool.wide.len()).map_err(|_| Error::memory())?;
            pool.wide.try_push(WideNameRange::new(start..end))?;
            Ok(Self {
                start: index,
                end: 1,
            })
        }
    }

    pub(crate) fn constant(index: u32) -> Self {
        Self {
            start: index,
            end: 0,
        }
    }

    pub(crate) fn constant_index(&self) -> Option<u32> {
        (self.end == 0).then_some(self.start)
    }

    pub(crate) fn bytes<'a>(&self, storage: &'a PackedDebug) -> Option<&'a [u8]> {
        let range = match self.end {
            0 => return None,
            1 => storage.wide_names().get(self.start as usize)?.range(),
            end => self.start as usize..(end - 2) as usize,
        };
        storage.names().get(range)
    }
}

#[cfg(test)]
#[test]
fn debug_name_ranges_cover_pool_constants_and_wide_offsets() {
    let mut names = DebugNames::default();
    let empty = DebugName::store(&mut names, b"").unwrap();
    let text = DebugName::store(&mut names, b"abc\0def").unwrap();
    names.wide.push(WideNameRange::new(1..4));
    let wide = DebugName { start: 0, end: 1 };
    let constant = DebugName::constant(u32::MAX);
    let mut upvalues = vec![empty, text, wide];
    let mut storage = PackedDebug::default();
    storage
        .try_replace(
            &mut upvalues,
            &mut Vec::new(),
            &mut Vec::new(),
            &[],
            &names,
            &[],
        )
        .unwrap();
    assert_eq!(size_of::<DebugName>(), 8);
    assert_eq!(storage.upvalues()[0].bytes(&storage), Some(&b""[..]));
    assert_eq!(
        storage.upvalues()[1].bytes(&storage),
        Some(&b"abc\0def"[..])
    );
    assert_eq!(storage.upvalues()[2].bytes(&storage), Some(&b"bc\0"[..]));
    assert_eq!(constant.bytes(&storage), None);
    assert_eq!(constant.constant_index(), Some(u32::MAX));
    assert_eq!(DebugName { start: 1, end: 1 }.bytes(&storage), None);
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct DebugLocal {
    pub name: DebugName,
    pub start: u32,
    pub end: u32,
    pub register: u16,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum NameKind {
    Unknown,
    Local,
    Global,
    Upvalue,
    Field,
    Method,
}
impl NameKind {
    pub fn bytes(self) -> &'static [u8] {
        match self {
            Self::Unknown => b"",
            Self::Local => b"local",
            Self::Global => b"global",
            Self::Upvalue => b"upvalue",
            Self::Field => b"field",
            Self::Method => b"method",
        }
    }
}

#[derive(Clone, Copy, Debug)]
// The four-byte aligned call workspace can become the published debug block.
pub(crate) struct DebugCall {
    pub pc: u32,
    pub name: DebugName,
    pub kind: NameKind,
    temporary_start: u32,
    // Verified call temporaries are distinct, increasing u8 registers below
    // the call's base register, so no valid range can exceed 255 items.
    temporary_len: u8,
}
const _: () = assert!(size_of::<DebugCall>() == 20);

impl DebugCall {
    pub(crate) fn new(
        pc: u32,
        name: DebugName,
        kind: NameKind,
        temporaries: std::ops::Range<u32>,
    ) -> Option<Self> {
        Some(Self {
            pc,
            name,
            kind,
            temporary_start: temporaries.start,
            temporary_len: u8::try_from(temporaries.end.checked_sub(temporaries.start)?).ok()?,
        })
    }

    #[inline]
    pub(crate) fn temporary_range(&self) -> Option<std::ops::Range<u32>> {
        Some(
            self.temporary_start
                ..self
                    .temporary_start
                    .checked_add(u32::from(self.temporary_len))?,
        )
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct DebugInfo {
    pub stack: u16,
    pub native: Option<Box<NativeDebug>>,
    pub storage: PackedDebug,
}
impl std::ops::Deref for DebugInfo {
    type Target = PackedDebug;

    #[inline]
    fn deref(&self) -> &PackedDebug {
        &self.storage
    }
}
impl DebugInfo {
    pub(crate) fn name<'a>(&'a self, name: &'a DebugName) -> &'a [u8] {
        name.bytes(self).expect("verified debug name")
    }

    pub(crate) fn upvalue_names(&self) -> &[DebugName] {
        let count = self
            .native
            .as_ref()
            .map_or(self.upvalues().len(), |native| native.wire.names);
        &self.upvalues()[..count]
    }

    pub fn heap_bytes(&self) -> usize {
        self.native.as_ref().map_or(0, |n| {
            std::mem::size_of_val(n.as_ref()) + n.wire.heap_bytes()
        }) + self.storage.heap_bytes()
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct InstructionMetadata {
    pub line: u32,
    pub hook_line: u32,
    pub gc_live: u32,
}

/// GC maps of a compiled function. Consecutive low-register prefixes
/// borrow the same immutable masks, regardless of which function uses them.
#[derive(Clone, Debug)]
pub(crate) enum RegisterMaps {
    Prefix {
        start: u8,
        len: u8,
    },
    /// Sparse liveness for functions that never allocate a high register.
    Narrow(Box<[u64]>),
    Owned(Box<[[u64; 4]]>),
}

impl RegisterMaps {
    const PREFIX_CAPACITY: usize = 65;

    pub(crate) fn prefix(start: u8, len: u8) -> &'static [[u64; 4]] {
        static MASKS: [[u64; 4]; RegisterMaps::PREFIX_CAPACITY] = {
            let mut masks = [[0; 4]; RegisterMaps::PREFIX_CAPACITY];
            let mut n = 1;
            while n < masks.len() {
                masks[n][0] = u64::MAX >> (64 - n);
                n += 1;
            }
            masks
        };
        let start = usize::from(start);
        &MASKS[start..start + usize::from(len)]
    }

    pub(crate) fn len(&self) -> usize {
        match self {
            Self::Prefix { len, .. } => usize::from(*len),
            Self::Narrow(maps) => maps.len(),
            Self::Owned(maps) => maps.len(),
        }
    }

    #[inline]
    pub(crate) fn mask(&self, index: usize) -> [u64; 4] {
        match self {
            &Self::Prefix { start, len } => Self::prefix(start, len)[index],
            Self::Narrow(maps) => [maps[index], 0, 0, 0],
            Self::Owned(maps) => maps[index],
        }
    }

    #[inline]
    pub(crate) fn word(&self, index: usize, word: usize) -> u64 {
        match self {
            &Self::Prefix { start, len } => Self::prefix(start, len)[index][word],
            Self::Narrow(maps) => {
                if word == 0 {
                    maps[index]
                } else {
                    0
                }
            }
            Self::Owned(maps) => maps[index][word],
        }
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = [u64; 4]> + '_ {
        (0..self.len()).map(|index| self.mask(index))
    }

    fn verified_len(&self, registers: u16) -> Option<usize> {
        match self {
            &Self::Prefix { start, len } => {
                // Each mask is a prefix of the next, so check the largest.
                let len = usize::from(len);
                let end = usize::from(start) + len;
                (end <= Self::PREFIX_CAPACITY && (len == 0 || end - 1 <= usize::from(registers)))
                    .then_some(len)
            }
            Self::Narrow(maps) => {
                let valid = registers >= 64 || maps.iter().all(|bits| bits >> registers == 0);
                valid.then_some(maps.len())
            }
            Self::Owned(maps) => {
                let invalid = maps.iter().any(|mask| {
                    // Any live bit at or above the register count is invalid.
                    mask.iter().enumerate().any(|(word, &bits)| {
                        let valid = usize::from(registers).saturating_sub(word * 64);
                        valid < 64 && bits >> valid != 0
                    })
                });
                (!invalid).then_some(maps.len())
            }
        }
    }

    pub(crate) fn heap_bytes(&self) -> usize {
        match self {
            Self::Prefix { .. } => 0,
            Self::Narrow(maps) => std::mem::size_of_val(maps.as_ref()),
            Self::Owned(maps) => std::mem::size_of_val(maps.as_ref()),
        }
    }
}

impl Default for RegisterMaps {
    fn default() -> Self {
        Self::Prefix { start: 0, len: 0 }
    }
}

#[cfg(test)]
impl RegisterMaps {
    fn owned_mut(&mut self) -> &mut [[u64; 4]] {
        if !matches!(self, Self::Owned(_)) {
            *self = Self::Owned(self.iter().collect());
        }
        match self {
            Self::Owned(maps) => maps,
            _ => unreachable!("owned register maps"),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct PrototypeBody {
    pub instructions: crate::memory::PackedCode,
    pub gc_maps: RegisterMaps,
    /// The pool of the original body. Use `Prototype::constants` for an instance.
    pub constant_pool: PackedConstants,
    pub registers: u16,
    pub params: u16,
    pub vararg: bool,
    pub compat_arg: bool,
    pub upvalues: Box<[Upvalue]>,
    pub bindings: Box<[ClosureBinding]>,
    pub debug: DebugInfo,
}

impl PrototypeBody {
    #[inline]
    pub(crate) fn code(&self) -> &[Instruction] {
        self.instructions.code()
    }

    #[inline]
    pub(crate) fn metadata(&self) -> crate::memory::MetadataView<'_> {
        self.instructions.metadata()
    }

    #[inline]
    pub(crate) fn constant_strings(&self) -> &[u8] {
        self.constant_pool.strings()
    }

    #[cfg(test)]
    pub(crate) fn replace_test_constants(&mut self, mut values: Vec<Constant>) {
        let strings = self.constant_strings().to_vec();
        self.constant_pool
            .try_replace(&mut values, &strings)
            .unwrap();
    }
}

#[derive(Clone, Debug)]
enum PrototypeStorage {
    Owned(PrototypeBody),
    Shared {
        body: Shared<PrototypeBody>,
        owner: u32,
    },
    Substituted {
        body: Shared<PrototypeBody>,
        // First use of the body in this program, for allocation accounting.
        owner: u32,
        constants: Option<Box<[Constant]>>,
    },
}

/// Identical leaves share their immutable body, including instruction
/// metadata. Each occurrence carries its own source line displacement.
#[derive(Clone, Debug)]
pub(crate) struct Prototype {
    storage: PrototypeStorage,
    pub defined: [u32; 2],
    line_bias: u32,
    /// Position in a loaded program's contiguous constant buffer.
    bound_constant_range: std::ops::Range<usize>,
}

/// A cached leaf needs its shared body and source location only.
pub(crate) struct SharedLeaf {
    body: Shared<PrototypeBody>,
    defined: [u32; 2],
    line_bias: u32,
}

impl SharedLeaf {
    pub(crate) fn for_owner(&self, owner: u32, end: u32) -> Prototype {
        Prototype::from_shared_leaf(&self.body, self.defined, self.line_bias, owner, end)
    }
}

impl std::ops::Deref for Prototype {
    type Target = PrototypeBody;

    #[inline]
    fn deref(&self) -> &PrototypeBody {
        match &self.storage {
            PrototypeStorage::Owned(body) => body,
            PrototypeStorage::Shared { body, .. } | PrototypeStorage::Substituted { body, .. } => {
                body
            }
        }
    }
}

#[cfg(test)]
impl std::ops::DerefMut for Prototype {
    fn deref_mut(&mut self) -> &mut PrototypeBody {
        if !matches!(&self.storage, PrototypeStorage::Owned(_)) {
            let mut body = (**self).clone();
            if let PrototypeStorage::Substituted { constants, .. } = &mut self.storage
                && let Some(constants) = constants.take()
            {
                body.replace_test_constants(constants.into_vec());
            }
            Self::shift_metadata(&mut body, self.line_bias).unwrap();
            self.line_bias = 0;
            self.storage = PrototypeStorage::Owned(body);
        }
        let PrototypeStorage::Owned(body) = &mut self.storage else {
            unreachable!("materialized prototype");
        };
        body
    }
}

impl Prototype {
    pub(crate) fn new(body: PrototypeBody, defined: [u32; 2]) -> Self {
        Self {
            storage: PrototypeStorage::Owned(body),
            defined,
            line_bias: 0,
            bound_constant_range: 0..0,
        }
    }

    fn shift_metadata(body: &mut PrototypeBody, bias: u32) -> Result<(), Error> {
        body.instructions.shift_lines(bias)?;
        for line in body.debug.storage.active_lines_mut() {
            *line = line.wrapping_add(bias);
        }
        Ok(())
    }

    /// An AST template which missed the code cache was emitted with the
    /// original definition's lines. Move its freshly generated metadata.
    pub(crate) fn relocate(&mut self, end: u32) -> Result<(), Error> {
        let bias = end.wrapping_sub(self.defined[1]);
        let PrototypeStorage::Owned(body) = &mut self.storage else {
            unreachable!("freshly generated prototype");
        };
        Self::shift_metadata(body, bias)?;
        self.defined = [self.defined[0].wrapping_add(bias), end];
        Ok(())
    }

    /// A shared prototype has real source lines for all its instructions.
    #[inline]
    pub(crate) fn adjust_line(&self, line: u32) -> u32 {
        line.wrapping_add(self.line_bias)
    }

    #[inline]
    pub(crate) fn adjust_hook_line(&self, line: u32) -> u32 {
        if line == 0 { 0 } else { self.adjust_line(line) }
    }

    #[inline]
    pub(crate) fn instruction_line(&self, pc: usize) -> u32 {
        self.adjust_line(self.instructions.line_at(pc))
    }

    #[inline]
    pub(crate) fn hook_line(&self, pc: usize) -> u32 {
        self.adjust_hook_line(self.instructions.hook_at(pc))
    }

    pub(crate) fn template_lines_valid(&self) -> bool {
        let lines = self.defined[0]..=self.defined[1];
        self.defined[0] != 0
            && self.metadata().iter().all(|m| {
                lines.contains(&self.adjust_line(m.line))
                    && (m.hook_line == 0 || lines.contains(&self.adjust_line(m.hook_line)))
            })
            && self
                .debug
                .active_lines()
                .iter()
                .all(|&line| lines.contains(&self.adjust_line(line)))
    }

    pub(crate) fn shared_owner(&self) -> Option<u32> {
        match self.storage {
            PrototypeStorage::Shared { owner, .. } => Some(owner),
            _ => None,
        }
    }

    #[inline]
    pub(crate) fn bound_constant_range(&self) -> std::ops::Range<usize> {
        self.bound_constant_range.clone()
    }

    pub(crate) fn constants(&self) -> &[Constant] {
        match &self.storage {
            PrototypeStorage::Substituted {
                constants: Some(constants),
                ..
            } => constants,
            _ => self.constant_pool.values(),
        }
    }

    fn call_name_bytes<'a>(&'a self, call: &'a DebugCall) -> Option<&'a [u8]> {
        if let Some(index) = call.name.constant_index() {
            self.constants()
                .get(index as usize)?
                .string(self.constant_strings())
        } else {
            call.name.bytes(&self.debug)
        }
    }

    pub(crate) fn call_name<'a>(&'a self, call: &'a DebugCall) -> &'a [u8] {
        self.call_name_bytes(call).expect("verified call name")
    }

    pub(crate) fn copy_constants(&self) -> Result<Vec<Constant>, Error> {
        let values = self.constants();
        let mut constants = crate::memory::fallible::with_capacity(values.len())?;
        for value in values {
            constants.push(match value {
                Constant::String(bytes) => Constant::try_string(bytes)?,
                _ => value.clone(),
            });
        }
        Ok(constants)
    }

    pub(crate) fn substitute_leaf_constants(
        &self,
        owner: u32,
        line: u32,
        constants: Box<[Constant]>,
    ) -> Self {
        let PrototypeStorage::Shared { body, .. } = &self.storage else {
            unreachable!("substitution into shared code");
        };
        Self {
            storage: PrototypeStorage::Substituted {
                body: body.clone(),
                owner,
                constants: Some(constants),
            },
            defined: [line; 2],
            line_bias: self
                .line_bias
                .wrapping_add(line.wrapping_sub(self.defined[1])),
            bound_constant_range: 0..0,
        }
    }

    pub(crate) fn reuse_leaf(&mut self, id: u32, end: u32) -> Result<Self, Error> {
        self.share_leaf(id)?;
        let PrototypeStorage::Shared { body, .. } = &self.storage else {
            unreachable!("reuse of a shared leaf");
        };
        Ok(Self::from_shared_leaf(
            body,
            self.defined,
            self.line_bias,
            id,
            end,
        ))
    }

    pub(crate) fn share_leaf(&mut self, id: u32) -> Result<(), Error> {
        if let PrototypeStorage::Owned(body) = &mut self.storage {
            debug_assert_eq!(self.line_bias, 0);
            self.storage = PrototypeStorage::Shared {
                body: Shared::try_new_in(std::mem::take(body), Memory::default())?,
                owner: id,
            };
        }
        Ok(())
    }

    pub(crate) fn retain_leaf(&mut self, owner: u32) -> Result<SharedLeaf, Error> {
        self.share_leaf(owner)?;
        let PrototypeStorage::Shared { body, .. } = &self.storage else {
            unreachable!("retention of a shared leaf");
        };
        Ok(SharedLeaf {
            body: body.clone(),
            defined: self.defined,
            line_bias: self.line_bias,
        })
    }

    fn from_shared_leaf(
        body: &Shared<PrototypeBody>,
        defined: [u32; 2],
        line_bias: u32,
        owner: u32,
        end: u32,
    ) -> Self {
        let delta = end.wrapping_sub(defined[1]);
        Self {
            storage: PrototypeStorage::Shared {
                body: body.clone(),
                owner,
            },
            defined: [defined[0].wrapping_add(delta), end],
            line_bias: line_bias.wrapping_add(delta),
            bound_constant_range: 0..0,
        }
    }

    fn same_body(&self, original: &Self) -> bool {
        matches!(
            (&self.storage, &original.storage),
            (PrototypeStorage::Shared { body: a, owner }, PrototypeStorage::Shared { body: b, owner: origin })
                if owner == origin && Shared::ptr_eq(a, b)
        )
    }
}

/// Long names can retain the original terminated Lua string allocation.
pub(crate) type SharedChunkName = SharedOriginal<Buffer<u8>>;

#[derive(Clone, Copy)]
pub(crate) enum ChunkName<'a> {
    Bytes(&'a [u8]),
    Shared(&'a SharedChunkName),
}

impl<'a> ChunkName<'a> {
    pub(crate) fn bytes(self) -> &'a [u8] {
        match self {
            Self::Bytes(bytes) => bytes,
            Self::Shared(bytes) => &bytes[..bytes.len() - 1],
        }
    }
}

#[derive(Debug)]
enum ProgramName {
    // Empty when a borrowed name was copied into the program owner's suffix.
    Owned(Box<[u8]>),
    Shared(SharedChunkName),
}

impl ProgramName {
    fn len(&self) -> usize {
        match self {
            Self::Owned(bytes) => bytes.len(),
            // Count the logical name payload in the same way as copied names.
            Self::Shared(bytes) => bytes.len() - 1,
        }
    }
}

#[derive(Debug)]
pub(crate) struct ProgramData {
    pub prototypes: Box<[Prototype]>,
    pub entry: u32,
    name: ProgramName,
    pub sources: Box<[Box<[u8]>]>,
    pub bound_constant_count: usize,
    // A VM retains the shared code without holding a host handle.
    host_owners: AtomicUsize,
}

pub(crate) struct RecycledPrototype {
    slot: Vec<Prototype>,
    name: Box<[u8]>,
    pub bytes: usize,
}

impl RecycledPrototype {
    pub(crate) fn into_parts(mut self) -> (Vec<Prototype>, PrototypeBody, Box<[u8]>) {
        let prototype = self.slot.pop().expect("one retired prototype");
        let PrototypeStorage::Owned(body) = prototype.storage else {
            unreachable!("retired prototype owns its payload");
        };
        (self.slot, body, self.name)
    }
}

impl ProgramData {
    pub(crate) fn take_reusable_prototype(&mut self, room: usize) -> Option<RecycledPrototype> {
        let [prototype] = &*self.prototypes else {
            return None;
        };
        if !matches!(prototype.storage, PrototypeStorage::Owned(_))
            || prototype.debug.native.is_some()
            || !prototype.bindings.is_empty()
            || !prototype.upvalues.is_empty()
            || !self.sources.is_empty()
        {
            return None;
        }
        let bytes = self.heap_bytes() - self.name.len();
        if bytes > room {
            return None;
        }
        // Keep ordinary chunk names without displacing reusable bytecode.
        let name = match &mut self.name {
            ProgramName::Owned(name) if name.len() <= 512 && name.len() <= room - bytes => {
                std::mem::take(name)
            }
            _ => Box::default(),
        };
        let slot = std::mem::take(&mut self.prototypes).into_vec();
        Some(RecycledPrototype {
            slot,
            bytes: bytes + name.len(),
            name,
        })
    }

    fn new(
        mut prototypes: Box<[Prototype]>,
        entry: u32,
        name: ProgramName,
        sources: Box<[Box<[u8]>]>,
    ) -> Self {
        let mut bound_end = 0usize;
        for index in 0..prototypes.len() {
            let prototype = &prototypes[index];
            let range = match prototype.shared_owner() {
                Some(owner) if (owner as usize) < index => {
                    prototypes[owner as usize].bound_constant_range()
                }
                // A forward owner is rejected by verification before the program can load.
                Some(owner) if owner as usize != index => 0..0,
                _ => {
                    let start = bound_end;
                    bound_end = bound_end.saturating_add(prototype.constants().len());
                    start..bound_end
                }
            };
            prototypes[index].bound_constant_range = range;
        }
        Self {
            prototypes,
            entry,
            name,
            sources,
            bound_constant_count: bound_end,
            host_owners: AtomicUsize::new(1),
        }
    }

    pub(crate) fn has_host_owner(&self) -> bool {
        self.host_owners.load(Ordering::Acquire) != 0
    }

    /// Sizes of all owned boxed payloads, excluding the containing shared block.
    pub(crate) fn heap_bytes(&self) -> usize {
        let mut bytes = self.name.len()
            + std::mem::size_of_val(self.sources.as_ref())
            + self
                .sources
                .iter()
                .map(|source| source.len())
                .sum::<usize>()
            + std::mem::size_of_val(self.prototypes.as_ref());
        for (id, prototype) in self.prototypes.iter().enumerate() {
            match &prototype.storage {
                PrototypeStorage::Shared { body, owner } => {
                    if *owner as usize != id {
                        continue;
                    }
                    bytes += body.heap_bytes();
                }
                PrototypeStorage::Substituted {
                    body,
                    owner,
                    constants,
                } => {
                    if let Some(constants) = constants {
                        bytes += std::mem::size_of_val(constants.as_ref())
                            + constants.iter().map(Constant::owned_bytes).sum::<usize>();
                    }
                    if *owner as usize != id {
                        continue;
                    }
                    bytes += body.heap_bytes();
                }
                PrototypeStorage::Owned(_) => {}
            }
            bytes += prototype.instructions.heap_bytes()
                + prototype.debug.heap_bytes()
                + prototype.gc_maps.heap_bytes()
                + std::mem::size_of_val(prototype.upvalues.as_ref())
                + std::mem::size_of_val(prototype.bindings.as_ref())
                + prototype
                    .bindings
                    .iter()
                    .map(|binding| std::mem::size_of_val(binding.upvalues.as_ref()))
                    .sum::<usize>()
                + prototype.constant_pool.heap_bytes()
                + prototype
                    .constant_pool
                    .values()
                    .iter()
                    .map(Constant::owned_bytes)
                    .sum::<usize>();
        }
        bytes
    }
}

pub(crate) type ProgramOwner = Shared<ProgramData, true>;

impl ProgramOwner {
    pub(crate) fn name(&self) -> &[u8] {
        match &self.name {
            ProgramName::Owned(bytes) if bytes.is_empty() => self.suffix(),
            ProgramName::Owned(bytes) => bytes,
            ProgramName::Shared(bytes) => ChunkName::Shared(bytes).bytes(),
        }
    }

    pub(crate) fn source(&self, prototype: &Prototype) -> &[u8] {
        match prototype.debug.native.as_ref().map_or(0, |n| n.source) {
            0 => self.name(),
            n => &self.sources[n as usize - 1],
        }
    }
}

/// Verified bytecode and immutable constants, independent of any runtime heap.
///
/// While the host holds a program or its clones, each VM that loaded it retains
/// its entry closure and function environment. Dropping the last host copy makes
/// those bindings collectible; escaped Lua closures still retain their code.
#[derive(Debug)]
pub struct Program {
    pub(crate) data: ProgramOwner,
}

impl Clone for Program {
    fn clone(&self) -> Self {
        if self.data.host_owners.fetch_add(1, Ordering::Relaxed) >= isize::MAX as usize {
            std::process::abort();
        }
        Self {
            data: self.data.clone(),
        }
    }
}
impl Drop for Program {
    fn drop(&mut self) {
        self.data.host_owners.fetch_sub(1, Ordering::Release);
    }
}

impl Program {
    pub(crate) fn heap_bytes(&self) -> usize {
        self.data.heap_bytes() + ProgramData::heap_bytes(&self.data)
    }

    /// Return the number of register instructions.
    pub fn instruction_count(&self) -> usize {
        self.data.prototypes.iter().map(|p| p.code().len()).sum()
    }

    /// Return the number of statically reserved register slots.
    pub fn register_count(&self) -> u16 {
        self.data.prototypes[self.data.entry as usize].registers
    }

    pub(crate) fn try_new_reusing_name(
        prototypes: Vec<Prototype>,
        entry: u32,
        name: ChunkName<'_>,
        mut storage: Box<[u8]>,
    ) -> Result<Self, Error> {
        let prototypes = prototypes.try_into_boxed_slice()?;
        let (name, suffix) = match name {
            ChunkName::Bytes(bytes) if storage.len() == bytes.len() => {
                storage.copy_from_slice(bytes);
                (ProgramName::Owned(storage), &[][..])
            }
            ChunkName::Bytes(bytes) => (ProgramName::Owned(Box::default()), bytes),
            ChunkName::Shared(bytes) => (ProgramName::Shared(bytes.clone()), &[][..]),
        };
        let data = ProgramData::new(prototypes, entry, name, Box::default());
        Ok(Self {
            data: Shared::try_new_with_suffix_in(data, suffix, Memory::default())?,
        })
    }

    pub(crate) fn try_from_parts(
        prototypes: Box<[Prototype]>,
        entry: u32,
        name: Box<[u8]>,
        sources: Box<[Box<[u8]>]>,
    ) -> Result<Self, Error> {
        let data = ProgramData::new(prototypes, entry, ProgramName::Owned(name), sources);
        Ok(Self {
            data: Shared::try_new_with_suffix_in(data, &[], Memory::default())?,
        })
    }

    #[cfg(test)]
    pub(crate) fn data_mut(&mut self) -> &mut ProgramData {
        let previous = self.data.clone();
        let replacement = ProgramData::new(
            previous.prototypes.clone(),
            previous.entry,
            ProgramName::Owned(previous.name().into()),
            previous.sources.clone(),
        );
        let data = Shared::replace_mut(&mut self.data, replacement);
        previous.host_owners.fetch_sub(1, Ordering::Release);
        data
    }

    /// Publish the same verified instructions and metadata with one numeric
    /// constant replaced. The source loader checks that the source change
    /// affects only this constant and that no same-program alias uses it.
    pub(crate) fn with_number(
        base: &ProgramOwner,
        prototype: usize,
        constant: usize,
        value: f64,
    ) -> Result<Self, Error> {
        Self::with_numbers(base, prototype, &[(constant, value)])
    }

    pub(crate) fn with_numbers(
        base: &ProgramOwner,
        prototype: usize,
        replacements: &[(usize, f64)],
    ) -> Result<Self, Error> {
        Self::with_constant_pools(base, true, |id, p| {
            if id == prototype {
                let mut constants = p.copy_constants()?;
                for &(constant, value) in replacements {
                    debug_assert!(matches!(constants[constant], Constant::Number(_)));
                    constants[constant] = Constant::Number(value);
                }
                Ok(Some(constants.try_into_boxed_slice()?))
            } else {
                Ok(None)
            }
        })
    }

    /// Retain verified code and debug metadata while substituting whole
    /// constant pools. Shared leaf aliases can keep the original verifier
    /// shortcut only if their owner retains the original pool.
    pub(crate) fn with_constant_pools(
        base: &ProgramOwner,
        preserve_shared: bool,
        replacement: impl FnMut(usize, &Prototype) -> Result<Option<Box<[Constant]>>, Error>,
    ) -> Result<Self, Error> {
        Self::with_named_constant_pools(
            base,
            preserve_shared,
            ChunkName::Bytes(base.name()),
            replacement,
        )
    }

    pub(crate) fn with_named_constant_pools(
        base: &ProgramOwner,
        preserve_shared: bool,
        name: ChunkName<'_>,
        mut replacement: impl FnMut(usize, &Prototype) -> Result<Option<Box<[Constant]>>, Error>,
    ) -> Result<Self, Error> {
        let mut prototypes = crate::memory::fallible::with_capacity(base.prototypes.len())?;
        for (id, p) in base.prototypes.iter().enumerate() {
            let replacement = replacement(id, p)?;
            let storage = match &p.storage {
                PrototypeStorage::Owned(_) => PrototypeStorage::Substituted {
                    body: base.clone().project(|data| &*data.prototypes[id]),
                    owner: id as u32,
                    constants: replacement,
                },
                PrototypeStorage::Shared { body, owner }
                    if preserve_shared && replacement.is_none() =>
                {
                    PrototypeStorage::Shared {
                        body: body.clone(),
                        owner: *owner,
                    }
                }
                PrototypeStorage::Shared { body, owner } => PrototypeStorage::Substituted {
                    body: body.clone(),
                    owner: *owner,
                    constants: replacement,
                },
                PrototypeStorage::Substituted {
                    body,
                    owner,
                    constants,
                } => {
                    let constants = if replacement.is_some() || constants.is_none() {
                        replacement
                    } else {
                        Some(p.copy_constants()?.try_into_boxed_slice()?)
                    };
                    PrototypeStorage::Substituted {
                        body: body.clone(),
                        owner: *owner,
                        constants,
                    }
                }
            };
            prototypes.push(Prototype {
                storage,
                defined: p.defined,
                line_bias: p.line_bias,
                bound_constant_range: 0..0,
            });
        }
        let program = Self::try_new_reusing_name(prototypes, base.entry, name, Box::default())?;
        debug_assert!(program.verify().is_ok());
        Ok(program)
    }

    /// Verify operands, register ranges, constants, and control flow targets.
    ///
    /// # Errors
    /// Returns a bytecode error if any instruction is malformed.
    pub fn verify(&self) -> Result<(), Error> {
        if self
            .data
            .prototypes
            .get(self.data.entry as usize)
            .is_none_or(|p| !p.upvalues.is_empty() && p.debug.native.is_none())
        {
            return Err(Error::new_static(
                ErrorKind::Bytecode,
                0,
                "invalid entry prototype",
            ));
        }
        for (id, prototype) in self.data.prototypes.iter().enumerate() {
            if let Some(owner) = prototype.shared_owner() {
                let owner = owner as usize;
                if owner < id {
                    let origin = &self.data.prototypes[owner];
                    // The earlier owner verified the shared payload once.
                    if prototype.same_body(origin)
                        && prototype.defined[0] != 0
                        && prototype.defined[0] <= prototype.defined[1]
                        && prototype.defined
                            == origin.defined.map(|line| {
                                line.wrapping_add(
                                    prototype.line_bias.wrapping_sub(origin.line_bias),
                                )
                            })
                    {
                        continue;
                    }
                } else if owner == id
                    && prototype.template_lines_valid()
                    && prototype.debug.native.is_none()
                {
                    prototype.verify(&self.data.prototypes)?;
                    continue;
                }
                return Err(Error::new_static(
                    ErrorKind::Bytecode,
                    0,
                    "invalid shared prototype",
                ));
            }
            if prototype
                .debug
                .native
                .as_ref()
                .is_some_and(|n| n.source as usize > self.data.sources.len())
            {
                return Err(Error::new_static(
                    ErrorKind::Bytecode,
                    0,
                    "invalid source index",
                ));
            }
            prototype.verify(&self.data.prototypes)?;
        }
        Ok(())
    }
}

impl Prototype {
    pub fn debug_line(&self, pc: usize) -> i64 {
        if self.debug.native.as_ref().is_some_and(|n| !n.has_lines) {
            0
        } else {
            i64::from(self.instruction_line(pc) as i32)
        }
    }

    pub fn debug_registers(&self) -> usize {
        usize::from(self.debug.native.as_ref().map_or(
            if self.debug.stack == 0 {
                self.registers
            } else {
                self.debug.stack
            },
            |n| n.stack,
        ))
    }

    fn verify(&self, prototypes: &[Prototype]) -> Result<(), Error> {
        let code = self.code();
        let metadata = self.metadata();
        let constants = self.constants();
        let string_bytes = self.constant_strings().len();
        let registers = self.registers;
        let fail = |pc: usize, message: &'static str| {
            Error::new_static(
                ErrorKind::Bytecode,
                metadata.get(pc).map_or(0, |m| self.adjust_line(m.line)),
                message,
            )
        };
        let Some(gc_map_count) = self.gc_maps.verified_len(registers) else {
            return Err(fail(0, "invalid program layout"));
        };
        if registers > 256
            || self.debug.stack > registers
            || registers == 0
            || self.params > registers
            || self.upvalues.len() > if self.debug.native.is_some() { 255 } else { 60 }
            || self.debug.native.as_ref().is_some_and(|n| {
                n.stack == 0 || n.stack > registers || n.wire.names > self.debug.upvalues().len()
            })
            || metadata.len() != code.len()
            || metadata.invalid_live_maps(gc_map_count)
            || code.is_empty()
            || constants.iter().any(|constant| {
                matches!(constant, Constant::PooledString { start, end }
                    if start > end || *end as usize > string_bytes)
            })
            || self.debug.upvalues().len() != self.upvalues.len()
            || self
                .debug
                .upvalues()
                .iter()
                .any(|name| name.bytes(&self.debug).is_none())
            || self.defined[0] > self.defined[1]
            || self.debug.active_lines().first() == Some(&0)
            || self.debug.active_lines().windows(2).any(|l| l[0] >= l[1])
            || self.debug.locals().iter().any(|l| {
                l.start > l.end
                    || l.end as usize > code.len()
                    || l.register >= registers
                    || l.name.bytes(&self.debug).is_none()
            })
            || self.debug.calls().windows(2).any(|c| c[0].pc >= c[1].pc)
            || self.debug.calls().iter().any(|c| {
                let Some(i) = code.get(c.pc as usize) else {
                    return true;
                };
                let Some(range) = c.temporary_range() else {
                    return true;
                };
                !matches!(i.op, Op::Call | Op::TailCall | Op::CallIter)
                    || self.call_name_bytes(c).is_none()
                    || range.end as usize > self.debug.temporaries().len()
                    || self.debug.temporaries()[range.start as usize..range.end as usize]
                        .windows(2)
                        .any(|r| r[0] >= r[1])
                    || self.debug.temporaries()[range.start as usize..range.end as usize]
                        .iter()
                        .any(|&r| {
                            r >= i.a
                                || u16::from(r) >= registers
                                || self.gc_maps.word(
                                    metadata.live_at(c.pc as usize) as u16 as usize,
                                    usize::from(r) / 64,
                                ) & (1u64 << (r % 64))
                                    == 0
                        })
            })
        {
            return Err(fail(0, "invalid program layout"));
        }
        for (pc, i) in code.iter().enumerate() {
            let reg = |r: u32| {
                if r < u32::from(registers) {
                    Ok(())
                } else {
                    Err(fail(pc, "register out of bounds"))
                }
            };
            let range = |start: u32, count: u32| {
                if start
                    .checked_add(count)
                    .is_some_and(|end| end <= u32::from(registers))
                {
                    Ok(())
                } else {
                    Err(fail(pc, "register range out of bounds"))
                }
            };
            match i.op {
                Op::Load | Op::GetGlobal | Op::SetGlobal => {
                    reg(u32::from(i.a))?;
                    let k = self
                        .constants()
                        .get(i.c as usize)
                        .ok_or_else(|| fail(pc, "constant out of bounds"))?;
                    if i.op != Op::Load
                        && !matches!(
                            k,
                            Constant::String(_)
                                | Constant::PooledString { .. }
                                | Constant::SharedString(_)
                        )
                    {
                        return Err(fail(pc, "global name must be a string"));
                    }
                    if i.op == Op::Load && (i.b > 1 || (i.b == 1 && !matches!(k, Constant::Nil))) {
                        return Err(fail(pc, "invalid initial nil marker"));
                    }
                }
                Op::NewTable => {
                    reg(u32::from(i.a))?;
                    if i.b > 511 || i.c > 511 {
                        return Err(fail(pc, "invalid table size hint"));
                    }
                }
                Op::SetList => {
                    reg(u32::from(i.a))?;
                    if i.b != OPEN_ARGS {
                        range(u32::from(i.a) + 1, u32::from(i.b))?;
                    }
                    if i.c == 0 {
                        return Err(fail(pc, "invalid array starting index"));
                    }
                }
                Op::Closure => {
                    reg(u32::from(i.a))?;
                    let (target, captures) = match i.b {
                        0 => (i.c, None),
                        1 => {
                            let binding = self
                                .bindings
                                .get(i.c as usize)
                                .ok_or_else(|| fail(pc, "closure binding out of bounds"))?;
                            (binding.prototype, Some(binding.upvalues.as_ref()))
                        }
                        _ => return Err(fail(pc, "invalid closure binding mode")),
                    };
                    let child = prototypes
                        .get(target as usize)
                        .ok_or_else(|| fail(pc, "prototype out of bounds"))?;
                    let captures = captures.unwrap_or(&child.upvalues);
                    if captures.len() != child.upvalues.len() {
                        return Err(fail(pc, "invalid capture count"));
                    }
                    for capture in captures {
                        match capture {
                            Upvalue::Local(r) => reg(u32::from(*r))?,
                            Upvalue::Outer(u) if usize::from(*u) < self.upvalues.len() => {}
                            _ => return Err(fail(pc, "capture out of bounds")),
                        }
                    }
                }
                Op::GetUpvalue | Op::SetUpvalue => {
                    reg(u32::from(i.a))?;
                    if i.c as usize >= self.upvalues.len() {
                        return Err(fail(pc, "upvalue out of bounds"));
                    }
                }
                Op::Close => reg(u32::from(i.a))?,
                Op::Vararg => {
                    if !self.vararg {
                        return Err(fail(pc, "vararg in fixed-arity function"));
                    }
                    if i.c == OPEN {
                        reg(u32::from(i.a))?;
                    } else {
                        range(u32::from(i.a), i.c)?;
                    }
                }
                Op::Move | Op::Bool | Op::Neg | Op::Not | Op::Len => {
                    reg(u32::from(i.a))?;
                    reg(u32::from(i.b))?;
                    if i.op == Op::Bool
                        && (i.c > 1
                            || pc == 0
                            || !matches!(
                                code[pc - 1].op,
                                Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge
                            )
                            || u16::from(code[pc - 1].a) != i.b)
                    {
                        return Err(fail(pc, "invalid comparison materialization"));
                    }
                }
                Op::Add
                | Op::Sub
                | Op::Mul
                | Op::Div
                | Op::Mod
                | Op::Pow
                | Op::Eq
                | Op::Ne
                | Op::Lt
                | Op::Le
                | Op::Gt
                | Op::Ge
                | Op::GetTable
                | Op::SetTable => {
                    reg(u32::from(i.a))?;
                    let operand = |value: u32| {
                        if value < RK {
                            reg(value)
                        } else if (value - RK) as usize >= constants.len() {
                            Err(fail(pc, "constant operand out of bounds"))
                        } else {
                            Ok(())
                        }
                    };
                    if i.op.rk_b() {
                        operand(u32::from(i.b))?;
                    } else {
                        reg(u32::from(i.b))?;
                    }
                    operand(i.c)?;
                }
                Op::ForPrep | Op::ForLoop => {
                    range(u32::from(i.a), 4)?;
                }
                Op::Concat | Op::ConcatRange => {
                    reg(u32::from(i.a))?;
                    reg(u32::from(i.b))?;
                    reg(i.c)?;
                    if i.op == Op::ConcatRange && u32::from(i.b) >= i.c {
                        return Err(fail(pc, "invalid concatenation range"));
                    }
                }
                Op::JumpFalse | Op::JumpTrue => {
                    reg(u32::from(i.a))?;
                    if i.b > COMPARE_BRANCH
                        || (i.b == COMPARE_BRANCH
                            && (pc == 0
                                || !matches!(
                                    code[pc - 1].op,
                                    Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge
                                )
                                || code[pc - 1].a != i.a))
                    {
                        return Err(fail(pc, "invalid comparison branch"));
                    }
                }
                Op::Jump => {
                    if i.b != 0
                        && !(i.b == NUMERIC_WHILE && (i.c as usize) < pc)
                        && (i.b != BOOLEAN_SKIP
                            || pc == 0
                            || i.c as usize != pc + 2
                            || !code.get(pc + 1).is_some_and(|next| {
                                let previous = code[pc - 1];
                                previous.op == Op::Load
                                    && next.op == Op::Load
                                    && previous.a == next.a
                                    && matches!(
                                        constants.get(previous.c as usize),
                                        Some(Constant::Boolean(false))
                                    )
                                    && matches!(
                                        constants.get(next.c as usize),
                                        Some(Constant::Boolean(true))
                                    )
                            }))
                    {
                        return Err(fail(pc, "invalid boolean skip"));
                    }
                }
                Op::Call | Op::TailCall | Op::CallIter => {
                    reg(u32::from(i.a))?;
                    if i.b != OPEN_ARGS {
                        range(u32::from(i.a) + 1, u32::from(i.b))?;
                    }
                    if i.op != Op::TailCall && i.c != OPEN {
                        range(u32::from(i.a), i.c)?;
                    }
                }
                Op::Return => {
                    if i.c != OPEN {
                        range(u32::from(i.a), i.c)?;
                    } else {
                        reg(u32::from(i.a))?;
                    }
                }
            }
            if matches!(
                i.op,
                Op::Jump | Op::JumpFalse | Op::JumpTrue | Op::ForPrep | Op::ForLoop
            ) {
                let target = code
                    .get(i.c as usize)
                    .ok_or_else(|| fail(pc, "jump target out of bounds"))?;
                if matches!(
                    target,
                    Instruction { op: Op::Bool, .. }
                        | Instruction {
                            op: Op::JumpFalse | Op::JumpTrue,
                            b: COMPARE_BRANCH,
                            ..
                        }
                        | Instruction {
                            op: Op::Jump,
                            b: BOOLEAN_SKIP,
                            ..
                        }
                ) {
                    return Err(fail(pc, "jump into comparison materialization"));
                }
            }
            if pc + 1 == code.len() && !matches!(i.op, Op::Return | Op::Jump | Op::TailCall) {
                return Err(fail(pc, "instruction can fall off end of program"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compiler_shares_prefix_register_maps_and_promotes_wide_functions() {
        let a = crate::compile(b"return 42").unwrap();
        let b = crate::compile(b"return true").unwrap();
        let a_maps = &a.data.prototypes[a.data.entry as usize].gc_maps;
        let b_maps = &b.data.prototypes[b.data.entry as usize].gc_maps;
        let prefix = |maps: &RegisterMaps| match *maps {
            RegisterMaps::Prefix { start, len } => RegisterMaps::prefix(start, len),
            _ => panic!("expected shared prefix"),
        };
        assert!(std::ptr::eq(prefix(a_maps), prefix(b_maps)));

        // The early masks fit a prefix. The wide function adds another word
        // after the dense map index has passed its linear-search threshold.
        let names = (0..80).map(|i| format!("r{i}")).collect::<Vec<_>>();
        let values = vec!["{}"; names.len()];
        let source = format!(
            "local {} = {}\nreturn r79",
            names.join(","),
            values.join(",")
        );
        let wide = crate::compile(source.as_bytes()).unwrap();
        let maps = &wide.data.prototypes[wide.data.entry as usize].gc_maps;
        assert!(matches!(maps, RegisterMaps::Owned(_)));
        assert!(maps.iter().any(|map| map[1] != 0));
        wide.verify().unwrap();
    }

    #[test]
    fn narrow_register_maps_preserve_sparse_masks_and_bounds() {
        let mut maps = RegisterMaps::Narrow(Box::new([0, 0b100010, 1 << 63]));
        assert_eq!(maps.len(), 3);
        assert_eq!(maps.heap_bytes(), 3 * size_of::<u64>());
        assert_eq!(maps.mask(1), [0b100010, 0, 0, 0]);
        assert_eq!(maps.word(2, 0), 1 << 63);
        assert_eq!(maps.word(2, 1), 0);
        assert_eq!(maps.verified_len(64), Some(3));
        assert_eq!(maps.verified_len(63), None);
        maps.owned_mut()[2][3] = 1;
        assert_eq!(maps.verified_len(64), None);
        assert_eq!(maps.verified_len(193), Some(3));
    }

    #[test]
    fn verifier_rejects_invalid_register_prefix_descriptors() {
        for (start, len) in [(64, 2), (0, 65), (0, 0)] {
            let mut program = crate::compile(b"return 42").unwrap();
            let data = program.data_mut();
            data.prototypes[data.entry as usize].gc_maps = RegisterMaps::Prefix { start, len };
            assert_eq!(program.verify().unwrap_err().kind(), ErrorKind::Bytecode);
        }
        assert_eq!(
            RegisterMaps::Prefix { start: 63, len: 2 }.verified_len(64),
            Some(2)
        );
    }

    #[test]
    fn shared_leaf_prototypes_share_metadata_and_validate_line_bias() {
        let source = format!(
            "local a = function() return 'shared callback literal' end\n\
             local b = function() return 'shared callback literal' end\n\
             return a, b\n--{}",
            ".".repeat(2200)
        );
        let mut program = crate::compile(source.as_bytes()).unwrap();
        let [first, second, _] = program.data.prototypes.as_ref() else {
            panic!("expected two leaves and their parent");
        };
        assert_eq!(second.shared_owner(), Some(0));
        assert!(second.same_body(first));
        assert_eq!(first.defined, [1; 2]);
        assert_eq!(second.defined, [2; 2]);
        assert_eq!(first.instruction_line(0), 1);
        assert_eq!(second.instruction_line(0), 2);
        assert!(first.metadata().as_ptr() == second.metadata().as_ptr());

        let data = program.data_mut();
        data.prototypes[1].line_bias = 0;
        assert_eq!(program.verify().unwrap_err().kind(), ErrorKind::Bytecode);
    }

    #[test]
    fn verifier_rejects_invalid_comparison_materialization_and_hook_maps() {
        let good = crate::compile(b"local x=1; if x<3 then x=x+1 end;return x==2").unwrap();
        for corrupt in 0..4 {
            let mut p = good.clone();
            let data = p.data_mut();
            let proto = &mut data.prototypes[data.entry as usize];
            let boolean = proto.code().iter().position(|i| i.op == Op::Bool).unwrap();
            match corrupt {
                0 => proto.instructions.code_mut()[boolean].b = proto.registers,
                1 => proto.instructions.code_mut()[boolean].c = 2,
                2 => {
                    let jump = proto
                        .instructions
                        .code_mut()
                        .iter_mut()
                        .find(|i| matches!(i.op, Op::Jump | Op::JumpFalse | Op::JumpTrue))
                        .unwrap();
                    jump.c = boolean as u32;
                }
                _ => proto.instructions.omit_metadata(),
            }
            assert_eq!(p.verify().unwrap_err().kind(), ErrorKind::Bytecode);
        }
    }

    #[test]
    fn verifier_rejects_corrupt_operands_and_edges() {
        let good = crate::compile(b"local x = 1; while x < 3 do x = x + 1 end; return x").unwrap();
        for pc in 0..good.instruction_count() {
            let mut p = good.clone();
            let data = p.data_mut();
            let prototype = &mut data.prototypes[data.entry as usize];
            prototype.instructions.code_mut()[pc] = Instruction {
                op: Op::Jump,
                a: 0,
                b: 0,
                c: u32::MAX,
            };
            assert_eq!(p.verify().unwrap_err().kind(), ErrorKind::Bytecode);
            let data = p.data_mut();
            data.prototypes[data.entry as usize].instructions.code_mut()[pc] = Instruction {
                op: Op::Load,
                a: 0,
                b: 0,
                c: u32::MAX,
            };
            assert!(p.verify().is_err());
            let data = p.data_mut();
            data.prototypes[data.entry as usize].instructions.code_mut()[pc] = Instruction {
                op: Op::Move,
                a: 0,
                b: u16::MAX,
                c: 0,
            };
            assert!(p.verify().is_err());
        }
    }

    #[test]
    fn verifier_rejects_broken_boolean_branch_and_skip_boundaries() {
        let good = crate::compile(b"local a,b,c=2,3,false;return not((a<b)or c)").unwrap();
        for corrupt in 0..7 {
            let mut p = good.clone();
            let data = p.data_mut();
            let proto = &mut data.prototypes[data.entry as usize];
            let branch = proto
                .code()
                .iter()
                .position(|i| matches!(i.op, Op::JumpFalse | Op::JumpTrue) && i.b == 1)
                .unwrap();
            let skip = proto
                .code()
                .iter()
                .position(|i| i.op == Op::Jump && i.b == 2)
                .unwrap();
            let jump = proto
                .code()
                .iter()
                .position(|i| i.op == Op::Jump && i.b == 0)
                .unwrap();
            match corrupt {
                0 => proto.instructions.code_mut()[branch].b = 2,
                1 => {
                    proto.instructions.code_mut()[branch].a =
                        (proto.code()[branch].a + 1) % proto.registers as u8
                }
                2 => proto.instructions.code_mut()[skip].b = 1,
                3 => proto.instructions.code_mut()[skip].c -= 1,
                4 => proto.instructions.code_mut()[skip - 1].c = 0,
                5 => proto.instructions.code_mut()[jump].c = branch as u32,
                _ => proto.instructions.code_mut()[jump].c = skip as u32,
            }
            assert_eq!(p.verify().unwrap_err().kind(), ErrorKind::Bytecode);
        }
    }

    #[test]
    fn verifier_bounds_constant_operands_and_source_debug_windows() {
        let good = crate::compile(b"local a=2;local t={key=a};return a+3,3-a,t.key").unwrap();
        let proto = &good.data.prototypes[good.data.entry as usize];
        assert!(proto.code().iter().any(|i| i.op.rk_c() && i.c >= RK));
        assert!(
            proto
                .code()
                .iter()
                .any(|i| i.op.rk_b() && u32::from(i.b) >= RK)
        );
        for corrupt in 0..5 {
            let mut bad = good.clone();
            let data = bad.data_mut();
            let p = &mut data.prototypes[data.entry as usize];
            let count = p.constants().len() as u32;
            match corrupt {
                0 => {
                    p.instructions
                        .code_mut()
                        .iter_mut()
                        .find(|i| i.op.rk_b())
                        .unwrap()
                        .b = (RK + count) as u16
                }
                1 => {
                    p.instructions
                        .code_mut()
                        .iter_mut()
                        .find(|i| i.op.rk_c())
                        .unwrap()
                        .c = RK + count
                }
                2 => {
                    p.instructions
                        .code_mut()
                        .iter_mut()
                        .find(|i| i.op == Op::GetTable)
                        .unwrap()
                        .b = RK as u16
                }
                3 => {
                    let constant = p
                        .constant_pool
                        .values_mut()
                        .iter_mut()
                        .find(|constant| matches!(constant, Constant::PooledString { .. }))
                        .unwrap();
                    *constant = Constant::PooledString {
                        start: 0,
                        end: u32::MAX,
                    };
                }
                _ => p.debug.stack = p.registers + 1,
            }
            assert_eq!(bad.verify().unwrap_err().kind(), ErrorKind::Bytecode);
        }
    }

    #[test]
    fn verifier_rejects_corrupt_collector_metadata() {
        let good = crate::compile(b"local t={};return t").unwrap();
        for corrupt in 0..3 {
            let mut p = good.clone();
            let data = p.data_mut();
            let prototype = &mut data.prototypes[data.entry as usize];
            match corrupt {
                0 => prototype.instructions.omit_metadata(),
                1 => prototype.instructions.set_test_gc_live(0, u32::MAX),
                _ => prototype.gc_maps.owned_mut()[0][3] = 1u64 << 63,
            }
            assert_eq!(p.verify().unwrap_err().kind(), ErrorKind::Bytecode);
        }
    }

    #[test]
    fn verifier_rejects_corrupt_debug_ranges_names_and_call_sites() {
        let good =
            crate::compile(b"local x=1;local function f()return x end;f();return f()").unwrap();
        for corrupt in 0..12 {
            let mut p = good.clone();
            let data = p.data_mut();
            let proto = &mut data.prototypes[data.entry as usize];
            match corrupt {
                0 => proto.debug.storage.locals_mut()[0].start = u32::MAX,
                1 => proto.debug.storage.locals_mut()[0].end = u32::MAX,
                2 => proto.debug.storage.locals_mut()[0].register = proto.registers,
                3 => proto.debug.storage.calls_mut()[0].pc = u32::MAX,
                4 => proto.debug.storage.calls_mut()[0].pc = 0,
                5 => proto.debug.storage.calls_mut()[1].pc = proto.debug.calls()[0].pc,
                7 => {
                    data.prototypes
                        .iter_mut()
                        .find(|p| !p.upvalues.is_empty())
                        .unwrap()
                        .debug
                        .storage = PackedDebug::default()
                }
                8 => {
                    let call = &mut proto.debug.storage.calls_mut()[0];
                    call.temporary_start = u32::MAX;
                    call.temporary_len = 1;
                }
                6 | 9 => {
                    let debug = &proto.debug;
                    let mut upvalues = debug.upvalues().to_vec();
                    let mut locals = debug.locals().to_vec();
                    let mut calls = debug.calls().to_vec();
                    let names = DebugNames {
                        bytes: debug.names().to_vec(),
                        wide: debug.wide_names().to_vec(),
                    };
                    let mut lines = debug.active_lines().to_vec();
                    let mut temporaries = debug.temporaries().to_vec();
                    if corrupt == 6 {
                        lines = vec![3, 2];
                    } else {
                        temporaries = vec![proto.code()[calls[0].pc as usize].a];
                        calls[0].temporary_start = 0;
                        calls[0].temporary_len = 1;
                    }
                    proto
                        .debug
                        .storage
                        .try_replace(
                            &mut upvalues,
                            &mut locals,
                            &mut calls,
                            &lines,
                            &names,
                            &temporaries,
                        )
                        .unwrap();
                }
                10 => {
                    proto.debug.storage.locals_mut()[0].name = DebugName { start: 2, end: 2 };
                }
                _ => {
                    proto.debug.storage.calls_mut()[0].name = DebugName::constant(u32::MAX);
                }
            }
            assert_eq!(
                p.verify()
                    .expect_err(&format!("corrupt debug case {corrupt}"))
                    .kind(),
                ErrorKind::Bytecode
            );
        }
    }
}

#[cfg(test)]
#[test]
fn compact_debug_call_ranges_keep_full_offsets() {
    let name = DebugName::constant(0);
    for range in [0..0, 0..255, u32::MAX - 255..u32::MAX, u32::MAX..u32::MAX] {
        let call = DebugCall::new(1, name, NameKind::Global, range.clone()).unwrap();
        assert_eq!(call.temporary_range(), Some(range));
    }
    assert!(DebugCall::new(1, name, NameKind::Global, 0..256).is_none());
    assert!(DebugCall::new(1, name, NameKind::Global, 8..7).is_none());
}
