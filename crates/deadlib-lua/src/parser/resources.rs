//! Lua 5.1 logical stack accounting, independent of physical bytecode registers.
//!
//! Descriptors retain only register effects, constant identity and pending jump
//! lists. Checks run at parser continuations, before the next reader request
//! whenever the reference would already reject the source. No code is emitted.
use super::{
    Ast, ConstantOperand, Expr, ExprId, ExprText, ListLiteral, NativeRootEvent, RootText,
    SHORT_TEXT_HASH,
    bindings::{Bindings, Reference},
    hash,
};
use crate::lexer::{Kind, LexemeView};
use crate::{
    Error, ErrorKind,
    memory::{
        AstBuffer,
        fallible::{self, VecExt},
    },
};

type Check<T = ()> = Result<T, Error>;
fn too_complex() -> Error {
    Error::new_static(ErrorKind::Limit, 0, "function or expression too complex")
}
const RK: u16 = 256;
const UNTRACKED_SLOT: u32 = u32::MAX;
#[derive(Clone, Copy, Debug, PartialEq)]
enum Form {
    Void,
    Nil,
    False,
    True,
    Number,
    Constant,
    Local,
    Upvalue,
    Global,
    Index,
    Reloc,
    Not,
    Concat,
    Temp,
    Call,
    Vararg,
    Jump,
}
#[derive(Clone, Copy, Debug)]
pub(super) struct Value {
    // Number descriptors use both words for the exact f64 bits. Other
    // descriptors use them for a register or constant slot and an index key.
    payload: [u32; 2],
    form: Form,
    jumps: u8,
}
const _: () = assert!(size_of::<Value>() == 12);
impl Value {
    fn new(form: Form, info: u32) -> Self {
        Self {
            payload: [info, 0],
            form,
            jumps: 0,
        }
    }
    fn number(number: f64) -> Self {
        let bits = number.to_bits();
        Self {
            payload: [bits as u32, (bits >> 32) as u32],
            form: Form::Number,
            jumps: 0,
        }
    }
    fn number_value(self) -> f64 {
        debug_assert_eq!(self.form, Form::Number);
        let [lo, hi] = self.payload;
        f64::from_bits(u64::from(lo) | (u64::from(hi) << 32))
    }
    fn info(self) -> u32 {
        debug_assert_ne!(self.form, Form::Number);
        self.payload[0]
    }
    fn set_info(&mut self, info: u32) {
        debug_assert_ne!(self.form, Form::Number);
        self.payload[0] = info;
    }
    fn key(self) -> u16 {
        debug_assert_ne!(self.form, Form::Number);
        self.payload[1] as u16
    }
    fn set_key(&mut self, key: u16) {
        debug_assert_ne!(self.form, Form::Number);
        self.payload[1] = u32::from(key);
    }
    fn numeral(self) -> bool {
        self.form == Form::Number && self.jumps == 0
    }
    fn multi(self) -> bool {
        matches!(self.form, Form::Call | Form::Vararg)
    }
}
#[derive(Clone, Copy, Debug)]
pub(super) struct Key {
    // High bits identify the payload, leaving 61 bits of the original hash.
    hash_and_kind: u64,
    data: u64,
}
const _: () = assert!(size_of::<Key>() == 16);
#[derive(Debug, Default)]
struct Pool {
    entries: AstBuffer<Key>,
    buckets: AstBuffer<u32>,
    first_number_reused: bool,
    omitted_numbers: bool,
}
pub(super) struct Context<'a> {
    pub ast: &'a Ast,
    pub input: &'a [u8],
    pub bindings: &'a Bindings,
}

impl Key {
    const KIND_SHIFT: u32 = 61;
    const HASH_MASK: u64 = (1 << Self::KIND_SHIFT) - 1;

    // Kinds are 0 number, 1 nil, 2 false, 3 true, 4 AST string, 5 interned name,
    // and 6 a string retained from an earlier root statement.
    fn new(hash: u64, data: u64, kind: u8) -> Self {
        Self {
            hash_and_kind: (hash & Self::HASH_MASK) | (u64::from(kind) << Self::KIND_SHIFT),
            data,
        }
    }

    fn hash(self) -> u64 {
        self.hash_and_kind & Self::HASH_MASK
    }

    fn kind(self) -> u8 {
        (self.hash_and_kind >> Self::KIND_SHIFT) as u8
    }

    fn native_event(self, cx: &Context<'_>, negative_zero: bool) -> Result<NativeRootEvent, Error> {
        use crate::bytecode::Constant;
        let constant = match self.kind() {
            0 => Constant::Number(if negative_zero && self.data == 0 {
                -0.0
            } else {
                f64::from_bits(self.data)
            }),
            1 => Constant::Nil,
            2 | 3 => Constant::Boolean(self.kind() == 3),
            4 | 6 => {
                let text = RootText::from_lexeme(self.string(cx.ast))?;
                return Ok(NativeRootEvent::ConstantText(text));
            }
            5 => {
                let text = cx.bindings.root_text(cx.input, self.data as u32)?;
                return Ok(NativeRootEvent::ConstantText(text));
            }
            _ => unreachable!(),
        };
        Ok(NativeRootEvent::Constant(constant))
    }
    fn string(self, ast: &Ast) -> LexemeView<'_> {
        if self.kind() == 6 {
            return (&ast.names[self.data as usize]).into();
        }
        let Expr::String(bytes) = &ast.exprs[self.data as usize].0 else {
            unreachable!()
        };
        bytes.view(ast)
    }
    fn scalar(kind: u8, data: u64) -> Self {
        Self::new(hash(&data.to_le_bytes()) ^ u64::from(kind), data, kind)
    }
    fn number(n: f64) -> Self {
        Self::scalar(0, if n == 0.0 { 0 } else { n.to_bits() })
    }
    fn bytes<'a>(self, cx: &Context<'a>) -> &'a [u8] {
        if self.kind() == 5 {
            cx.bindings.bytes(cx.input, self.data as u32)
        } else {
            self.string(cx.ast).bytes(cx.input)
        }
    }
    fn matches(self, other: Self, cx: &Context<'_>) -> bool {
        if self.hash_and_kind == other.hash_and_kind && self.data == other.data {
            return true;
        }
        let kind = self.kind();
        let other_kind = other.kind();
        let hash = self.hash();
        hash == other.hash()
            && kind >= 4
            && other_kind >= 4
            && (hash & SHORT_TEXT_HASH != 0
                || ((kind != 5 || other_kind != 5) && self.bytes(cx) == other.bytes(cx)))
    }
}
impl Pool {
    fn clear(&mut self) {
        self.entries.clear();
        self.buckets.clear();
        self.first_number_reused = false;
        self.omitted_numbers = false;
    }

    // The table holds at most half as many entries as buckets. A compact
    // index leaves a hash tag in the same word, so a probe usually rejects
    // collisions without loading the entry.
    fn bucket_index_mask(bucket_count: usize) -> u32 {
        const INDEX_BITS: u32 = if cfg!(test) { 8 } else { 24 };
        if bucket_count <= 1 << INDEX_BITS {
            (1 << INDEX_BITS) - 1
        } else {
            u32::MAX
        }
    }

    fn insert(&mut self, key: Key, cx: &Context<'_>) -> Result<u32, Error> {
        self.insert_with::<false>(key, cx)
    }

    fn insert_with<const RK_ONLY: bool>(
        &mut self,
        key: Key,
        cx: &Context<'_>,
    ) -> Result<u32, Error> {
        const INDEX_AT: usize = 8;
        let mut slot = 0;
        let mut index_mask = Self::bucket_index_mask(self.buckets.len());
        let found = if self.buckets.is_empty() {
            self.entries
                .iter()
                .position(|&entry| entry.matches(key, cx))
        } else {
            let mask = self.buckets.len() - 1;
            let tag = key.hash() as u32 & !index_mask;
            slot = key.hash() as usize & mask;
            loop {
                let encoded = self.buckets[slot];
                if encoded == 0 {
                    break None;
                }
                if encoded & !index_mask == tag {
                    let index = ((encoded & index_mask) - 1) as usize;
                    if self.entries[index].matches(key, cx) {
                        break Some(index);
                    }
                }
                slot = (slot + 1) & mask;
            }
        };
        if let Some(index) = found {
            if index == 0 && key.kind() == 0 {
                self.first_number_reused = true;
            }
            return Ok(index as u32);
        }
        if RK_ONLY && self.entries.len() >= usize::from(RK) {
            // The compiler can intern this spelling when emitting the load.
            // Existing slots still determine which keys can be used as RK.
            return Ok(UNTRACKED_SLOT);
        }
        let index = self.entries.len() as u32;
        if self.buckets.is_empty() && self.entries.len() < INDEX_AT {
            self.entries.try_push(key)?;
            return Ok(index);
        }
        if (self.entries.len() + 1) * 2 >= self.buckets.len() {
            let size = (self.buckets.len() * 2).max(16);
            self.buckets.clear();
            self.buckets.try_resize_copy(size, 0)?;
            index_mask = Self::bucket_index_mask(size);
            for (index, entry) in self.entries.iter().enumerate() {
                let mut slot = entry.hash() as usize & (size - 1);
                while self.buckets[slot] != 0 {
                    slot = (slot + 1) & (size - 1);
                }
                self.buckets[slot] = (index as u32 + 1) | (entry.hash() as u32 & !index_mask);
            }
            slot = key.hash() as usize & (size - 1);
            while self.buckets[slot] != 0 {
                slot = (slot + 1) & (size - 1);
            }
        }
        self.entries.try_push(key)?;
        self.buckets[slot] = (index + 1) | (key.hash() as u32 & !index_mask);
        Ok(index)
    }
    fn detach_workspace(&mut self) {
        if (self.entries.capacity() != 0 && self.entries.allocated_capacity() == 0)
            || (self.buckets.capacity() != 0 && self.buckets.allocated_capacity() == 0)
        {
            // The root's descriptor table cannot keep indexes into a cleared
            // stack slice. Retain any owned spill capacity for later parsing.
            self.clear();
        }
        self.entries.detach();
        self.buckets.detach();
    }
    fn heap_bytes(&self) -> usize {
        self.entries.allocated_capacity() * size_of::<Key>()
            + self.buckets.allocated_capacity() * size_of::<u32>()
    }
}
#[derive(Debug, Default)]
struct Function {
    next: u16,
    max: u16,
    locals: u16,
    pool: Pool,
    zero_sign: Option<bool>,
}
#[derive(Debug)]
struct Table {
    reg: u16,
    saved: u16,
    last: Option<ExprId>,
    pending: u8,
    prepared: bool,
}

/// Register accounting retains the values of active expressions. Constant
/// operands and the AST retain their original IDs after these slots are reused.
#[derive(Debug, Default)]
struct Values {
    entries: AstBuffer<Value>,
    tail: ValueRange,
    earlier: Vec<ValueRange>,
}

#[derive(Clone, Copy, Debug, Default)]
struct ValueRange {
    first: ExprId,
    /// The difference between an expression ID and its entry index.
    offset: usize,
}

#[derive(Clone, Copy)]
pub(super) struct ValueMark {
    tail: ValueRange,
    len: usize,
    ranges: usize,
}

impl Values {
    fn mark(&self) -> ValueMark {
        ValueMark {
            tail: self.tail,
            len: self.entries.len(),
            ranges: self.earlier.len(),
        }
    }

    fn rewind(&mut self, mark: ValueMark, next: ExprId) -> Check {
        self.entries.truncate(mark.len);
        self.earlier.truncate(mark.ranges);
        if mark.tail.first < mark.len + mark.tail.offset {
            self.earlier.try_push(mark.tail)?;
        }
        self.tail = ValueRange {
            first: next,
            offset: next - mark.len,
        };
        Ok(())
    }

    #[inline]
    fn slot(&self, id: ExprId) -> usize {
        if id >= self.tail.first {
            id - self.tail.offset
        } else {
            self.earlier_slot(id)
        }
    }

    #[cold]
    fn earlier_slot(&self, id: ExprId) -> usize {
        let mut end = self.tail.first - self.tail.offset;
        for &range in self.earlier.iter().rev() {
            if id >= range.first {
                let slot = id - range.offset;
                assert!(slot < end, "discarded expression value");
                return slot;
            }
            end = range.first - range.offset;
        }
        panic!("discarded expression value")
    }
}

impl std::ops::Index<ExprId> for Values {
    type Output = Value;

    #[inline]
    fn index(&self, id: ExprId) -> &Value {
        &self.entries[self.slot(id)]
    }
}

impl std::ops::IndexMut<ExprId> for Values {
    #[inline]
    fn index_mut(&mut self, id: ExprId) -> &mut Value {
        let slot = self.slot(id);
        &mut self.entries[slot]
    }
}

#[derive(Debug, Default)]
pub(super) struct Resources {
    function: Function,
    parents: AstBuffer<Function>,
    child_pools: Vec<Pool>,
    values: Values,
    tables: Vec<Table>,
    constants: AstBuffer<(ExprId, ConstantOperand)>,
    /// Root constant slots touched in the current statement and their retained
    /// name indices. The sentinel denotes a previously unretained spelling.
    statement_strings: Option<Vec<(u32, u32)>>,
}
pub(super) struct ListWorkspace {
    operands: [std::mem::MaybeUninit<(ExprId, ConstantOperand)>; 128],
    parents: [std::mem::MaybeUninit<Function>; 8],
}
impl Default for ListWorkspace {
    fn default() -> Self {
        Self {
            operands: [const { std::mem::MaybeUninit::uninit() }; 128],
            parents: [const { std::mem::MaybeUninit::uninit() }; 8],
        }
    }
}
impl Resources {
    /// SAFETY: workspace remains exclusive until detach_lists is called.
    #[allow(unsafe_code)]
    pub(super) unsafe fn attach_lists(&mut self, workspace: &mut ListWorkspace) {
        use std::ptr::NonNull;
        unsafe {
            if self.constants.capacity() == 0 {
                self.constants.attach(
                    NonNull::new(workspace.operands.as_mut_ptr().cast()).unwrap(),
                    workspace.operands.len(),
                );
            }
            if self.parents.capacity() == 0 {
                self.parents.attach(
                    NonNull::new(workspace.parents.as_mut_ptr().cast()).unwrap(),
                    workspace.parents.len(),
                );
            }
        }
    }
    pub(super) fn detach_lists(&mut self) {
        self.constants.detach();
        // On an abandoned closed parse the parent stack can still hold the
        // root pool. Restore it before releasing borrowed frame storage.
        if self.parents.allocated_capacity() == 0 {
            while !self.parents.is_empty() {
                self.leave();
            }
        }
        self.parents.detach();
    }
    pub(super) fn initializer_numbers(&self, first: f64) -> Option<impl Iterator<Item = f64> + '_> {
        let pool = &self.function.pool;
        let (initializer, rest) = pool.entries.split_first()?;
        if pool.omitted_numbers
            || pool.first_number_reused
            || initializer.kind() != 0
            || initializer.data != first.to_bits()
        {
            return None;
        }
        Some(
            rest.iter()
                .filter(|key| key.kind() == 0)
                .map(|key| f64::from_bits(key.data)),
        )
    }

    /// Return to the default state, keeping storage.
    pub(super) fn clear(&mut self) {
        // A recursive parse can stop inside a function before the streaming
        // parser restarts. Recover the pools from those unfinished scopes too.
        while !self.parents.is_empty() {
            self.leave();
        }
        self.function.pool.clear();
        self.function.next = 0;
        self.function.max = 0;
        self.function.locals = 0;
        self.function.zero_sign = None;
        self.discard_values(0);
        self.tables.clear();
        self.constants.clear();
        self.statement_strings = None;
    }

    pub(super) fn begin_statements(&mut self) {
        self.statement_strings = Some(Vec::new());
    }

    pub(super) fn retire_statement_batch(&mut self, ast: &mut Ast) -> Result<(), Error> {
        // Keep only the root pool's spellings. Child pools have already
        // closed, and all other expression references end with this batch.
        let touched = self.statement_strings.as_mut().expect("root statements");
        for (slot, retained) in touched.drain(..) {
            let key = &mut self.function.pool.entries[slot as usize];
            let Expr::String(text) = &mut ast.exprs[key.data as usize].0 else {
                unreachable!("root literal")
            };
            let text = std::mem::replace(
                text,
                ExprText::Source {
                    start: 0,
                    end: 0,
                    string_id: 0,
                },
            );
            let text = ast.take_expr_text(text);
            let index = if retained == u32::MAX {
                u32::try_from(ast.add_name(text)?).map_err(|_| Error::memory())?
            } else {
                ast.names[retained as usize] = text;
                retained
            };
            *key = Key::new(key.hash(), index as u64, 6);
        }
        ast.clear_statement();
        self.reuse_operands(ast);
        self.discard_values(0);
        Ok(())
    }

    pub(super) fn reuse_operands(&mut self, ast: &mut Ast) {
        // A successful parse moved the operand buffer into the output tree.
        if ast.constant_operands.capacity() > self.constants.capacity() {
            std::mem::swap(&mut ast.constant_operands, &mut self.constants);
        }
    }
    /// Reserve per-expression accounting for an estimated expression count.
    pub(super) fn reserve_values(&mut self, expressions: usize) -> Result<(), Error> {
        self.values.entries.try_reserve(expressions)
    }
    pub(super) fn value_capacity(&self) -> usize {
        self.values.entries.capacity()
    }
    /// SAFETY: the caller keeps the exclusive storage live until detach.
    #[allow(unsafe_code)]
    pub(super) unsafe fn attach_values(&mut self, storage: &mut [std::mem::MaybeUninit<Value>]) {
        if self.values.entries.capacity() == 0 {
            // SAFETY: the scoped parser owns this storage exclusively.
            unsafe {
                self.values.entries.attach(
                    std::ptr::NonNull::new(storage.as_mut_ptr().cast()).unwrap(),
                    storage.len(),
                );
            }
        }
    }
    pub(super) fn detach_values(&mut self) {
        self.values.entries.detach();
    }
    pub(super) fn pool_workspace_ready(&self) -> bool {
        self.function.pool.entries.capacity() != 0 && self.function.pool.buckets.capacity() != 0
    }
    /// SAFETY: both caller-owned spans remain exclusive until detach_pools.
    #[allow(unsafe_code)]
    pub(super) unsafe fn attach_root_pool(
        &mut self,
        entries: &mut [std::mem::MaybeUninit<Key>],
        buckets: &mut [std::mem::MaybeUninit<u32>],
    ) {
        assert!(self.parents.is_empty());
        let pool = &mut self.function.pool;
        // SAFETY: the caller keeps both disjoint spans alive throughout parsing.
        unsafe {
            if pool.entries.capacity() == 0 {
                pool.entries.attach(
                    std::ptr::NonNull::new(entries.as_mut_ptr().cast()).unwrap(),
                    entries.len(),
                );
            }
            if pool.buckets.capacity() == 0 {
                pool.buckets.attach(
                    std::ptr::NonNull::new(buckets.as_mut_ptr().cast()).unwrap(),
                    buckets.len(),
                );
            }
        }
    }
    pub(super) fn detach_pools(&mut self) {
        self.function.pool.detach_workspace();
        for function in &mut self.parents {
            function.pool.detach_workspace();
        }
        for pool in &mut self.child_pools {
            pool.detach_workspace();
        }
    }

    pub(super) fn discard_values(&mut self, next: ExprId) {
        self.values.entries.clear();
        self.values.earlier.clear();
        self.values.tail = ValueRange {
            first: next,
            offset: next,
        };
    }
    pub(super) fn value_mark(&self) -> ValueMark {
        self.values.mark()
    }
    pub(super) fn reuse_fields(&mut self, mark: ValueMark, next: ExprId) -> Check {
        if self.values.entries.len() - mark.len >= 128 {
            self.values.rewind(mark, next)?;
        }
        Ok(())
    }
    pub(super) fn keep_constructor(&mut self, mark: ValueMark, id: ExprId) -> Check {
        if id - (mark.len + mark.tail.offset) >= 128 {
            let value = self.values[id];
            self.values.rewind(mark, id)?;
            self.values.entries.try_push(value)?;
        }
        Ok(())
    }
    pub(super) fn constant_count(&self) -> usize {
        self.function.pool.entries.len()
    }
    pub(super) fn append_native_constants(
        &self,
        start: usize,
        cx: &Context<'_>,
        events: &mut Vec<NativeRootEvent>,
    ) -> Result<(), Error> {
        let entries = &self.function.pool.entries[start..];
        if entries.is_empty() {
            return Ok(());
        }
        fallible::reserve(events, entries.len())?;
        let before = events.len();
        let negative_zero = self.function.zero_sign == Some(true);
        for key in entries {
            match key.native_event(cx, negative_zero) {
                Ok(event) => events.push(event),
                Err(error) => {
                    events.truncate(before);
                    return Err(error);
                }
            }
        }
        Ok(())
    }
    pub(super) fn heap_bytes(&self) -> usize {
        self.parents.allocated_capacity() * size_of::<Function>()
            + self.values.entries.allocated_capacity() * size_of::<Value>()
            + self.values.earlier.capacity() * size_of::<ValueRange>()
            + self.tables.capacity() * size_of::<Table>()
            + self.constants.allocated_capacity() * size_of::<(ExprId, ConstantOperand)>()
            + self
                .statement_strings
                .as_ref()
                .map_or(0, |slots| slots.capacity() * size_of::<(u32, u32)>())
            + self.function.pool.heap_bytes()
            + self.child_pools.capacity() * size_of::<Pool>()
            + self.child_pools.iter().map(Pool::heap_bytes).sum::<usize>()
            + self
                .parents
                .iter()
                .map(|f| f.pool.heap_bytes())
                .sum::<usize>()
    }
    pub(super) fn check(&mut self, count: usize) -> Check {
        if usize::from(self.function.next) + count >= 250 {
            Err(too_complex())
        } else {
            self.function.max = self.function.max.max(self.function.next + count as u16);
            Ok(())
        }
    }
    pub(super) fn default_step(&mut self, cx: &Context<'_>) -> Check {
        self.function.pool.insert(Key::number(1.0), cx)?;
        self.reserve(1)?;
        Ok(())
    }
    pub(super) fn reserve(&mut self, count: usize) -> Check<u16> {
        self.check(count)?;
        let start = self.function.next;
        self.function.next += count as u16;
        Ok(start)
    }
    pub(super) fn locals(&mut self, count: u16) {
        self.function.locals = count;
        self.function.next = count;
        self.function.max = self.function.max.max(count);
    }
    pub(super) fn reset(&mut self) {
        self.function.next = self.function.locals;
    }
    pub(super) fn enter(&mut self, count: u16) -> Result<(), Error> {
        let depth = self.parents.len();
        if depth == self.child_pools.len() {
            self.child_pools.try_push(Pool::default())?;
        }
        self.parents.try_push(std::mem::take(&mut self.function))?;
        self.function.pool = std::mem::take(&mut self.child_pools[depth]);
        self.locals(count);
        Ok(())
    }
    pub(super) fn leave(&mut self) -> (Option<bool>, u16) {
        let mut child = std::mem::replace(
            &mut self.function,
            self.parents.pop().expect("resource parent"),
        );
        child.pool.clear();
        self.child_pools[self.parents.len()] = child.pool;
        (child.zero_sign, child.max.max(2))
    }
    pub(super) fn saved_operands(&self) -> usize {
        self.constants.len()
    }

    pub(super) fn can_compact_number_record(&self, operands: usize) -> bool {
        operands == self.constants.len() && self.wide_pool_is_full()
    }

    pub(super) fn wide_pool_is_full(&self) -> bool {
        self.function.pool.entries.len() > 255
    }

    pub(super) fn discard_record_values(&mut self, first: ExprId, count: usize) {
        // The key has no pool slot and accounting has consumed both operands.
        let slot = self.values.slot(first);
        debug_assert_eq!(slot + count, self.values.entries.len());
        self.values.entries.truncate(slot);
    }

    pub(super) fn finish(&mut self, ast: &mut Ast) {
        // An operand normally has a direct index. Only oversized operand
        // lists and conflicting entries require the ordered lookup path.
        let indexed = self.constants.len() < usize::from(u16::MAX)
            && self
                .constants
                .iter()
                .enumerate()
                .all(|(index, &(id, operand))| {
                    let slot = &mut ast.exprs[id].1.operand;
                    if *slot == 0 {
                        *slot = (index + 1) as u16;
                        true
                    } else {
                        Self::same_operand(self.constants[usize::from(*slot - 1)].1, operand)
                    }
                });
        if !indexed {
            self.constants.sort_unstable_by_key(|&(id, _)| id);
            let mut offset = 0;
            for group in self.constants.chunk_by(|left, right| left.0 == right.0) {
                let id = group[0].0;
                let index = if group.len() == 1 {
                    offset
                } else {
                    self.constants
                        .binary_search_by_key(&id, |&(id, _)| id)
                        .expect("known operand")
                };
                ast.exprs[id].1.operand = u16::try_from(index + 1).unwrap_or(u16::MAX);
                offset += group.len();
            }
        }
        ast.constant_operands = std::mem::take(&mut self.constants);
        ast.root_zero_sign = self.function.zero_sign;
        ast.root_stack = self.function.max.max(2);
    }
    fn same_operand(left: ConstantOperand, right: ConstantOperand) -> bool {
        match (left, right) {
            (ConstantOperand::Nil, ConstantOperand::Nil) => true,
            (ConstantOperand::Boolean(left), ConstantOperand::Boolean(right)) => left == right,
            (ConstantOperand::String(left), ConstantOperand::String(right))
            | (ConstantOperand::RetainedString(left), ConstantOperand::RetainedString(right)) => {
                left == right
            }
            (ConstantOperand::Number(left, a), ConstantOperand::Number(right, b)) => {
                left.to_bits() == right.to_bits() && a == b
            }
            _ => false,
        }
    }
    fn number(&mut self, number: f64, cx: &Context<'_>) -> Result<u32, Error> {
        if number == 0.0 && self.function.zero_sign.is_none() {
            self.function.zero_sign = Some(number.is_sign_negative());
        }
        self.function.pool.insert(Key::number(number), cx)
    }
    fn save_operand(&mut self, id: ExprId, operand: u16) -> Result<(), Error> {
        if operand < RK {
            return Ok(());
        }
        let key = self.function.pool.entries[usize::from(operand - RK)];
        let constant = match key.kind() {
            0 => {
                let number = f64::from_bits(key.data);
                ConstantOperand::Number(
                    if number == 0.0 && self.function.zero_sign == Some(true) {
                        -0.0
                    } else {
                        number
                    },
                    Some((operand - RK) as u8),
                )
            }
            1 => ConstantOperand::Nil,
            2 | 3 => ConstantOperand::Boolean(key.kind() == 3),
            4 => ConstantOperand::String(key.data as ExprId),
            6 => ConstantOperand::RetainedString(key.data as usize),
            _ => unreachable!("a constant string operand has an AST literal"),
        };
        self.constants.try_push((id, constant))?;
        Ok(())
    }
    fn free(&mut self, reg: u16) {
        if reg < RK && reg >= self.function.locals {
            debug_assert_eq!(reg + 1, self.function.next, "logical stack free");
            self.function.next -= 1;
        }
    }
    fn free_value(&mut self, value: Value) {
        if value.form == Form::Temp {
            self.free(value.info() as u16);
        }
    }
    fn discharge(&mut self, value: &mut Value) {
        value.form = match value.form {
            Form::Local | Form::Call => Form::Temp,
            Form::Upvalue | Form::Global | Form::Vararg => Form::Reloc,
            Form::Index => {
                self.free(value.key());
                self.free(value.info() as u16);
                Form::Reloc
            }
            other => other,
        };
    }
    fn load(&mut self, value: &mut Value, reg: u16, cx: &Context<'_>) -> Result<(), Error> {
        if value.form == Form::Number {
            self.number(value.number_value(), cx)?;
        }
        *value = Value {
            jumps: value.jumps,
            ..Value::new(Form::Temp, u32::from(reg))
        };
        Ok(())
    }
    fn next_value(&mut self, value: &mut Value, cx: &Context<'_>) -> Check {
        self.discharge(value);
        self.next_discharged(value, cx)
    }
    // Once discharged, a descriptor cannot free an indexed address again.
    // Reuse this state instead of reclassifying it at every conversion.
    fn next_discharged(&mut self, value: &mut Value, cx: &Context<'_>) -> Check {
        self.free_value(*value);
        let reg = self.reserve(1)?;
        self.load(value, reg, cx)?;
        value.jumps = 0;
        Ok(())
    }
    fn any_value(&mut self, value: &mut Value, cx: &Context<'_>) -> Check {
        self.discharge(value);
        self.any_discharged(value, cx)
    }
    fn any_discharged(&mut self, value: &mut Value, cx: &Context<'_>) -> Check {
        if value.form == Form::Temp
            && (value.jumps == 0 || value.info() >= u32::from(self.function.locals))
        {
            value.jumps = 0;
            Ok(())
        } else {
            self.next_discharged(value, cx)
        }
    }
    fn plain_any_discharged(&mut self, value: &mut Value, cx: &Context<'_>) -> Check {
        if value.form != Form::Temp {
            let reg = self.reserve(1)?;
            self.load(value, reg, cx)?;
        }
        Ok(())
    }
    fn value(&mut self, value: &mut Value, cx: &Context<'_>) -> Check {
        if value.jumps != 0 {
            self.any_value(value, cx)
        } else {
            self.discharge(value);
            Ok(())
        }
    }
    fn rk(&mut self, value: &mut Value, cx: &Context<'_>) -> Check<u16> {
        self.value(value, cx)?;
        if self.function.pool.entries.len() <= 255 {
            let index = match value.form {
                Form::Number => Some(self.number(value.number_value(), cx)?),
                Form::Nil => Some(self.function.pool.insert(Key::scalar(1, 0), cx)?),
                Form::False => Some(self.function.pool.insert(Key::scalar(2, 0), cx)?),
                Form::True => Some(self.function.pool.insert(Key::scalar(3, 0), cx)?),
                _ => None,
            };
            if let Some(index) = index {
                *value = Value::new(Form::Constant, index);
            }
        }
        if value.form == Form::Constant && value.info() <= 255 {
            Ok(RK + value.info() as u16)
        } else {
            self.any_discharged(value, cx)?;
            Ok(value.info() as u16)
        }
    }
    pub(super) fn next(&mut self, id: ExprId, cx: &Context<'_>) -> Check {
        let mut v = self.values[id];
        self.next_value(&mut v, cx)?;
        self.values[id] = v;
        Ok(())
    }
    pub(super) fn any(&mut self, id: ExprId, cx: &Context<'_>) -> Check {
        let mut v = self.values[id];
        self.any_value(&mut v, cx)?;
        self.values[id] = v;
        Ok(())
    }
    pub(super) fn val(&mut self, id: ExprId, cx: &Context<'_>) -> Check {
        let mut v = self.values[id];
        self.value(&mut v, cx)?;
        self.values[id] = v;
        Ok(())
    }
    fn reference(&mut self, reference: Reference, cx: &Context<'_>) -> Check<Value> {
        Ok(match reference {
            Reference::Local { register, .. } => Value::new(Form::Local, u32::from(register)),
            Reference::Upvalue => Value::new(Form::Upvalue, 0),
            Reference::Global(symbol) => {
                let index = self.function.pool.insert(
                    Key::new(cx.bindings.symbol_hash(symbol), u64::from(symbol), 5),
                    cx,
                )?;
                Value::new(Form::Global, index)
            }
        })
    }
    pub(super) fn resolve(
        &mut self,
        id: ExprId,
        reference: Reference,
        cx: &Context<'_>,
    ) -> Check<Option<u32>> {
        let value = self.reference(reference, cx)?;
        self.values[id] = value;
        Ok((value.form == Form::Global).then_some(value.info()))
    }
    pub(super) fn push_reference(
        &mut self,
        reference: Reference,
        cx: &Context<'_>,
    ) -> Check<Option<u32>> {
        let value = self.reference(reference, cx)?;
        self.values.entries.try_push(value)?;
        Ok((value.form == Form::Global).then_some(value.info()))
    }
    fn condition_value(&mut self, value: &mut Value, truth: bool, cx: &Context<'_>) -> Check {
        self.discharge(value);
        let no_jump = if truth {
            matches!(value.form, Form::Constant | Form::Number | Form::True)
        } else {
            matches!(value.form, Form::Nil | Form::False)
        };
        if !no_jump {
            if !matches!(value.form, Form::Jump | Form::Not) {
                self.plain_any_discharged(value, cx)?;
                self.free_value(*value);
            }
            value.jumps |= if truth { 2 } else { 1 };
        }
        value.jumps &= if truth { 2 } else { 1 };
        Ok(())
    }
    pub(super) fn condition(&mut self, id: ExprId, cx: &Context<'_>) -> Check {
        let mut v = self.values[id];
        if v.form == Form::Nil {
            v.form = Form::False;
        }
        self.condition_value(&mut v, true, cx)?;
        self.values[id] = v;
        Ok(())
    }
    pub(super) fn infix(&mut self, id: ExprId, op: Kind, cx: &Context<'_>) -> Check {
        let mut v = self.values[id];
        match op {
            Kind::And => self.condition_value(&mut v, true, cx)?,
            Kind::Or => self.condition_value(&mut v, false, cx)?,
            Kind::Concat => self.next_value(&mut v, cx)?,
            Kind::Plus | Kind::Minus | Kind::Star | Kind::Slash | Kind::Percent | Kind::Caret
                if v.numeral() => {}
            _ => {
                self.rk(&mut v, cx)?;
            }
        }
        self.values[id] = v;
        Ok(())
    }
    fn unary(&mut self, op: Kind, mut v: Value, cx: &Context<'_>) -> Check<Value> {
        if op == Kind::Not {
            self.discharge(&mut v);
            v.form = match v.form {
                Form::Nil | Form::False => Form::True,
                Form::Number => {
                    v.payload = [0; 2];
                    Form::False
                }
                Form::Constant | Form::True => Form::False,
                Form::Jump => Form::Jump,
                _ => {
                    self.plain_any_discharged(&mut v, cx)?;
                    self.free_value(v);
                    Form::Not
                }
            };
            v.jumps = ((v.jumps & 1) << 1) | ((v.jumps & 2) >> 1);
            return Ok(v);
        }
        if op == Kind::Minus && v.numeral() {
            return Ok(Value::number(-v.number_value()));
        }
        self.any_value(&mut v, cx)?;
        // A discharged temporary is already a register operand.
        debug_assert_eq!(v.form, Form::Temp);
        debug_assert_eq!(v.jumps, 0);
        self.free_value(v);
        Ok(Value {
            form: Form::Reloc,
            ..v
        })
    }
    fn binary(
        &mut self,
        op: Kind,
        left: ExprId,
        right: ExprId,
        mut a: Value,
        mut b: Value,
        cx: &Context<'_>,
    ) -> Check<Value> {
        if matches!(op, Kind::And | Kind::Or) {
            self.discharge(&mut b);
            b.jumps |= a.jumps;
            return Ok(b);
        }
        if op == Kind::Concat {
            self.value(&mut b, cx)?;
            if b.form == Form::Concat {
                self.free_value(a);
                b.set_info(a.info());
                return Ok(b);
            }
            self.next_discharged(&mut b, cx)?;
            debug_assert_eq!(b.form, Form::Temp);
            debug_assert_eq!(b.jumps, 0);
            if a.form != Form::Temp || a.jumps != 0 {
                self.rk(&mut a, cx)?;
            }
            self.free_value(b);
            self.free_value(a);
            return Ok(Value::new(Form::Concat, a.info()));
        }
        let comparison = matches!(
            op,
            Kind::Eq | Kind::Ne | Kind::Lt | Kind::Le | Kind::Gt | Kind::Ge
        );
        if !comparison
            && a.numeral()
            && b.numeral()
            && let Some(number) =
                crate::optimizer::fold_arithmetic(op, a.number_value(), b.number_value())
        {
            return Ok(Value::number(number));
        }
        let folded_left = (a.numeral() && !matches!(cx.ast.exprs[left].0, Expr::Number(_)))
            .then(|| a.number_value());
        let (ar, br) = if comparison {
            (self.rk(&mut a, cx)?, self.rk(&mut b, cx)?)
        } else {
            let br = self.rk(&mut b, cx)?;
            (self.rk(&mut a, cx)?, br)
        };
        self.save_operand(left, ar)?;
        self.save_operand(right, br)?;
        if ar < RK
            && let Some(number) = folded_left
        {
            self.constants
                .try_push((left, ConstantOperand::Number(number, None)))?;
        }
        if ar > br {
            self.free_value(a);
            self.free_value(b);
        } else {
            self.free_value(b);
            self.free_value(a);
        }
        Ok(Value::new(
            if comparison { Form::Jump } else { Form::Reloc },
            0,
        ))
    }
    pub(super) fn method(&mut self, id: ExprId, symbol: u32, cx: &Context<'_>) -> Check<u32> {
        let index = self.function.pool.insert(
            Key::new(cx.bindings.symbol_hash(symbol), u64::from(symbol), 5),
            cx,
        )?;
        let mut v = self.values[id];
        self.any_value(&mut v, cx)?;
        self.free_value(v);
        let base = self.reserve(2)?;
        let mut key = Value::new(Form::Constant, index);
        self.rk(&mut key, cx)?;
        self.free_value(key);
        self.values[id] = Value::new(Form::Temp, u32::from(base));
        Ok(index)
    }
    fn returns(&mut self, value: Value, count: Option<usize>) -> Check {
        if value.form == Form::Vararg {
            self.reserve(1)?;
        }
        if let Some(count) = count
            && count > 1
        {
            self.reserve(count - 1)?;
        }
        Ok(())
    }
    pub(super) fn adjust(&mut self, wanted: usize, values: &[ExprId], cx: &Context<'_>) -> Check {
        if let Some(&last) = values.last() {
            let v = self.values[last];
            if v.multi() {
                self.returns(
                    v,
                    Some(wanted.saturating_add(1).saturating_sub(values.len())),
                )?;
            } else {
                self.next(last, cx)?;
                if wanted > values.len() {
                    self.reserve(wanted - values.len())?;
                }
            }
        } else {
            self.reserve(wanted)?;
        }
        Ok(())
    }
    pub(super) fn return_values(&mut self, values: &[ExprId], cx: &Context<'_>) -> Check {
        if let Some(&last) = values.last() {
            if self.values[last].multi() {
                self.returns(self.values[last], None)?;
            } else if values.len() == 1 {
                self.any(last, cx)?;
            } else {
                self.next(last, cx)?;
            }
        }
        Ok(())
    }
    pub(super) fn arguments(&mut self, values: &[ExprId]) -> Check {
        if let Some(&last) = values.last()
            && self.values[last].multi()
        {
            self.returns(self.values[last], None)?;
        }
        Ok(())
    }
    pub(super) fn conflict(&mut self, targets: &[ExprId], id: ExprId) -> Check {
        let v = self.values[id];
        if v.form != Form::Local {
            return Ok(());
        }
        let reg = v.info() as u16;
        let mut copy = None;
        for &id in targets {
            let mut t = self.values[id];
            if t.form == Form::Index && (t.info() == u32::from(reg) || t.key() == reg) {
                let fresh = if let Some(r) = copy {
                    r
                } else {
                    let r = self.reserve(1)?;
                    copy = Some(r);
                    r
                };
                if t.info() == u32::from(reg) {
                    t.set_info(u32::from(fresh));
                }
                if t.key() == reg {
                    t.set_key(fresh);
                }
                self.values[id] = t;
            }
        }
        Ok(())
    }
    pub(super) fn assignment(
        &mut self,
        targets: &[ExprId],
        values: &[ExprId],
        cx: &Context<'_>,
    ) -> Check {
        for &target in targets {
            if let Expr::Index(_, key) = cx.ast.exprs[target].0 {
                self.save_operand(key, self.values[target].key())?;
            }
        }
        if targets.len() == values.len() {
            let mut value = self.values[*values.last().unwrap()];
            let target = self.values[*targets.last().unwrap()];
            self.discharge(&mut value);
            if target.form == Form::Local {
                self.load(&mut value, target.info() as u16, cx)?;
            } else {
                if target.form == Form::Index {
                    self.rk(&mut value, cx)?;
                } else {
                    self.any_discharged(&mut value, cx)?;
                }
            }
        } else {
            self.adjust(targets.len(), values, cx)?;
        }
        Ok(())
    }
    pub(super) fn begin_table(&mut self) -> Check {
        let reg = self.reserve(1)?;
        self.tables.try_push(Table {
            reg,
            saved: self.function.next,
            last: None,
            pending: 0,
            prepared: false,
        })?;
        Ok(())
    }
    pub(super) fn prepare_field(&mut self, cx: &Context<'_>) -> Check {
        self.prepare_field_for_source::<false>(cx)
    }
    pub(super) fn prepare_field_for_source<const WIDE: bool>(&mut self, cx: &Context<'_>) -> Check {
        let t = self.tables.last().expect("constructor");
        if t.prepared {
            return Ok(());
        }
        if let Some(last) = t.last {
            if WIDE && self.function.pool.entries.len() > 255 && self.values[last].numeral() {
                let register = self.reserve(1)?;
                self.omit_number(self.values[last].number_value());
                self.values[last] = Value::new(Form::Temp, u32::from(register));
            } else {
                self.next(last, cx)?;
            }
        }
        let t = self.tables.last_mut().unwrap();
        if t.pending == 50 {
            self.function.next = t.reg + 1;
            t.pending = 0;
        }
        t.last = None;
        t.saved = self.function.next;
        t.prepared = true;
        Ok(())
    }
    pub(super) fn record_key(&mut self, id: ExprId, cx: &Context<'_>) -> Check {
        let mut v = self.values[id];
        let operand = self.rk(&mut v, cx)?;
        self.save_operand(id, operand)?;
        self.values[id] = v;
        Ok(())
    }
    pub(super) fn field(&mut self, key: Option<ExprId>, value: ExprId, cx: &Context<'_>) -> Check {
        if key.is_some() {
            let mut v = self.values[value];
            let operand = self.rk(&mut v, cx)?;
            self.save_operand(value, operand)?;
            self.function.next = self.tables.last().unwrap().saved;
        }
        let t = self.tables.last_mut().unwrap();
        if key.is_none() {
            t.last = Some(value);
            t.pending += 1;
        }
        t.prepared = false;
        Ok(())
    }

    pub(super) fn packed_field(&mut self) {
        let table = self.tables.last_mut().expect("constructor");
        debug_assert!(table.last.is_none());
        table.pending += 1;
        table.prepared = false;
    }

    pub(super) fn discharge_packed_field(
        &mut self,
        literal: ListLiteral,
        last: bool,
        cx: &Context<'_>,
    ) -> Check {
        self.reserve(1)?;
        if let ListLiteral::Number(number) = literal {
            if last {
                self.number(number, cx)?;
            } else {
                self.omit_number(number);
            }
        }
        Ok(())
    }
    pub(super) fn wide_field(
        &mut self,
        key: Option<ExprId>,
        value: ExprId,
        cx: &Context<'_>,
    ) -> Check {
        let number = self.values[value];
        if key.is_none() || self.function.pool.entries.len() <= 255 || !number.numeral() {
            return self.field(key, value, cx);
        }
        // A saturated RK pool cannot supply an operand for the number. The
        // emitter interns this register load while assigning its final slot.
        self.finish_wide_number_record(number.number_value())
    }

    pub(super) fn finish_wide_number_record(&mut self, number: f64) -> Check {
        self.check(1)?;
        self.omit_number(number);
        let table = self.tables.last_mut().expect("constructor");
        self.function.next = table.saved;
        table.prepared = false;
        Ok(())
    }

    fn omit_number(&mut self, number: f64) {
        if number == 0.0 && self.function.zero_sign.is_none() {
            self.function.zero_sign = Some(number.is_sign_negative());
        }
        self.function.pool.omitted_numbers = true;
    }

    fn string_constant<const RK_ONLY: bool>(
        &mut self,
        id: ExprId,
        text: &ExprText,
        cx: &Context<'_>,
    ) -> Check<u32> {
        let key = Key::new(hash(text.view(cx.ast).bytes(cx.input)), id as u64, 4);
        let previous_count = self.function.pool.entries.len();
        let slot = self.function.pool.insert_with::<RK_ONLY>(key, cx)?;
        // An identifier or method may have interned these bytes first.
        // Retain this literal as an allocation-free compiler source.
        if !RK_ONLY || slot != UNTRACKED_SLOT {
            let entry = &mut self.function.pool.entries[slot as usize];
            if self.parents.is_empty()
                && let Some(touched) = &mut self.statement_strings
                && (slot as usize == previous_count || entry.kind() != 4)
            {
                let retained = if entry.kind() == 6 {
                    entry.data as u32
                } else {
                    u32::MAX
                };
                touched.try_push((slot, retained))?;
            }
            *entry = key;
        }
        Ok(slot)
    }

    pub(super) fn push_number(&mut self, number: f64) -> Check {
        self.values.entries.try_push(Value::number(number))
    }

    // A reused child body has already passed its register and constant checks.
    // The parent only needs the index of the resulting closure expression.
    pub(super) fn skip_child_values(&mut self, count: usize) -> Check {
        let entries = &mut self.values.entries;
        entries.try_reserve(count)?;
        for _ in 0..count {
            entries.push(Value::new(Form::Void, 0));
        }
        Ok(())
    }

    pub(super) fn push_string<const RK_ONLY: bool>(
        &mut self,
        id: ExprId,
        cx: &Context<'_>,
    ) -> Check<u32> {
        let Expr::String(text) = &cx.ast.exprs[id].0 else {
            unreachable!("string expression")
        };
        debug_assert_eq!(self.values.tail.offset + self.values.entries.len(), id);
        let slot = self.string_constant::<RK_ONLY>(id, text, cx)?;
        self.values
            .entries
            .try_push(Value::new(Form::Constant, slot))?;
        Ok(slot)
    }

    pub(super) fn numeric_result(&self, id: ExprId) -> Option<f64> {
        let value = self.values[id];
        if !value.numeral() {
            return None;
        }
        let number = value.number_value();
        (!number.is_nan()).then_some(number)
    }

    pub(super) fn expression(&mut self, id: ExprId, cx: &Context<'_>) -> Check<Option<u32>> {
        let mut string_slot = None;
        let v = match &cx.ast.exprs[id].0 {
            Expr::Nil => Value::new(Form::Nil, 0),
            Expr::Boolean(v) => Value::new(if *v { Form::True } else { Form::False }, 0),
            Expr::Number(n) => Value::number(*n),
            Expr::Name(_) => Value::new(Form::Void, 0),
            Expr::String(bytes) => {
                let k = self.string_constant::<false>(id, bytes, cx)?;
                string_slot = Some(k);
                Value::new(Form::Constant, k)
            }
            Expr::Vararg => Value::new(Form::Vararg, 0),
            Expr::Function(..) => Value::new(Form::Reloc, 0),
            Expr::Paren(inner, ..) => {
                let mut v = self.values[*inner];
                self.discharge(&mut v);
                v
            }
            Expr::Unary(op, inner, ..) => self.unary(*op, self.values[*inner], cx)?,
            Expr::Binary(op, a, b, _, ..) => {
                self.binary(*op, *a, *b, self.values[*a], self.values[*b], cx)?
            }
            Expr::Index(table, key) => {
                let mut k = self.values[*key];
                let operand = self.rk(&mut k, cx)?;
                self.save_operand(*key, operand)?;
                let mut v = self.values[*table];
                v.form = Form::Index;
                v.set_key(operand);
                v
            }
            Expr::Table(..) => {
                let t = self.tables.pop().expect("constructor");
                if t.pending != 0 {
                    if let Some(last) = t.last {
                        if self.values[last].multi() {
                            self.returns(self.values[last], None)?;
                        } else {
                            self.next(last, cx)?;
                        }
                    }
                    self.function.next = t.reg + 1;
                }
                Value::new(Form::Temp, u32::from(t.reg))
            }
            Expr::Call(function, ..) | Expr::Method(function, ..) => {
                let args = match cx.ast.exprs[id].0 {
                    Expr::Call(_, args, _) => args,
                    Expr::Method(_, detail) => cx.ast.methods[detail].args,
                    _ => unreachable!(),
                };
                if let Some(&last) = cx.ast.ids(args).last()
                    && !self.values[last].multi()
                {
                    self.next(last, cx)?;
                }
                let base = self.values[*function].info();
                self.function.next = base as u16 + 1;
                Value::new(Form::Call, base)
            }
        };
        debug_assert_eq!(self.values.tail.offset + self.values.entries.len(), id);
        self.values.entries.try_push(v)?;
        Ok(string_slot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn value_ranges_preserve_outer_descriptors_across_nested_reuse() {
        let mut values = Values::default();
        values.entries.try_push(Value::number(1.0)).unwrap();
        let outer = values.mark();
        values.rewind(outer, 130).unwrap();
        values.entries.try_push(Value::number(2.0)).unwrap();
        let inner = values.mark();
        values.rewind(inner, 260).unwrap();
        values.entries.try_push(Value::number(3.0)).unwrap();
        assert_eq!(values[0].number_value(), 1.0);
        assert_eq!(values[130].number_value(), 2.0);
        assert_eq!(values[260].number_value(), 3.0);

        values.rewind(outer, 261).unwrap();
        values.entries.try_push(Value::number(4.0)).unwrap();
        assert_eq!(values[0].number_value(), 1.0);
        assert_eq!(values[261].number_value(), 4.0);
        assert_eq!(values.entries.len(), 2);
    }

    #[test]
    fn constant_slots_survive_index_promotion() {
        let ast = Ast::default();
        let bindings = Bindings::try_new().unwrap();
        let cx = Context {
            ast: &ast,
            input: b"",
            bindings: &bindings,
        };
        let mut pool = Pool::default();
        assert_eq!(pool.insert(Key::number(-0.0), &cx).unwrap(), 0);
        for n in 1..8 {
            assert_eq!(pool.insert(Key::number(f64::from(n)), &cx).unwrap(), n);
        }
        assert!(pool.buckets.is_empty());
        assert_eq!(pool.insert(Key::number(0.0), &cx).unwrap(), 0);
        assert!(pool.first_number_reused);
        assert_eq!(pool.insert(Key::number(8.0), &cx).unwrap(), 8);
        assert!(!pool.buckets.is_empty());
        for n in 0..9 {
            assert_eq!(pool.insert(Key::number(f64::from(n)), &cx).unwrap(), n);
        }
        assert_ne!(Pool::bucket_index_mask(pool.buckets.len()), u32::MAX);
        for n in 9..200 {
            assert_eq!(pool.insert(Key::number(f64::from(n)), &cx).unwrap(), n);
        }
        assert_eq!(Pool::bucket_index_mask(pool.buckets.len()), u32::MAX);
        for n in (0..200).rev() {
            assert_eq!(pool.insert(Key::number(f64::from(n)), &cx).unwrap(), n);
        }
    }

    #[test]
    fn parser_restart_recovers_constant_buffers_from_unfinished_scopes() {
        let mut resources = Resources::default();
        for (depth, capacity) in [8, 16, 32].into_iter().enumerate() {
            if depth != 0 {
                resources.enter(1).unwrap();
            }
            let pool = &mut resources.function.pool;
            pool.entries.try_reserve(capacity).unwrap();
            pool.entries.push(Key::number(depth as f64));
        }

        resources.clear();
        assert!(resources.parents.is_empty());
        for (depth, capacity) in [8, 16, 32].into_iter().enumerate() {
            if depth != 0 {
                resources.enter(1).unwrap();
            }
            let pool = &resources.function.pool;
            assert!(pool.entries.is_empty());
            assert!(pool.entries.capacity() >= capacity);
        }
    }
}

#[cfg(test)]
#[test]
#[allow(unsafe_code)]
fn scoped_value_descriptors_detach_or_spill_owned() {
    use std::mem::MaybeUninit;
    let mut storage = [const { MaybeUninit::<Value>::uninit() }; 4];
    let mut resources = Resources::default();
    // SAFETY: resources is detached or dropped before storage expires.
    unsafe {
        resources.attach_values(&mut storage);
    }
    resources
        .values
        .entries
        .try_push(Value::number(1.0))
        .unwrap();
    assert_eq!(resources.values.entries.allocated_capacity(), 0);
    resources.detach_values();
    assert_eq!(resources.value_capacity(), 0);
    unsafe {
        resources.attach_values(&mut storage);
    }
    for n in 0..5 {
        resources
            .values
            .entries
            .try_push(Value::number(n as f64))
            .unwrap();
    }
    let capacity = resources.values.entries.allocated_capacity();
    assert!(capacity >= 5);
    resources.detach_values();
    assert_eq!(resources.value_capacity(), capacity);
    assert_eq!(resources.values.entries[4].number_value(), 4.0);
}

#[cfg(test)]
#[test]
#[allow(unsafe_code)]
fn scoped_root_pool_detaches_even_while_nested() {
    use std::mem::MaybeUninit;
    let mut entries = [const { MaybeUninit::<Key>::uninit() }; 16];
    let mut buckets = [const { MaybeUninit::<u32>::uninit() }; 32];
    let mut resources = Resources::default();
    unsafe {
        resources.attach_root_pool(&mut entries, &mut buckets);
    }
    resources
        .function
        .pool
        .entries
        .try_push(Key::number(1.0))
        .unwrap();
    resources
        .function
        .pool
        .buckets
        .try_resize_copy(16, 0)
        .unwrap();
    assert_eq!(resources.function.pool.heap_bytes(), 0);
    resources.enter(0).unwrap();
    resources.detach_pools();
    assert_eq!(resources.parents[0].pool.entries.capacity(), 0);
    assert_eq!(resources.parents[0].pool.buckets.capacity(), 0);
    resources.leave();
    assert!(resources.function.pool.entries.is_empty());
}
