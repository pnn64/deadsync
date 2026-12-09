//! Instructions that neither call out, fail nor allocate.
//!
//! The interpreter runs these without publishing the frame's saved pc or
//! source line: nothing can observe the frame until an instruction outside
//! this set runs, and that instruction publishes both first.
use super::{
    Arena, ByteString, Cell, FunctionId, StringId, Table, TableId, ThreadId, Value, Vm, slot_index,
    threads,
};
use crate::bytecode::{COMPARE_BRANCH, Instruction, NUMERIC_WHILE, OPEN, Op, RK};
use std::ops::Deref;

mod counted_tails;

pub(super) const FIELD_HINTS: usize = 128;

// Position hints are verified against the actual key on every use. Group
// accesses to the same interned field across functions, rather than forcing
// unrelated fields at the same instruction offset to compete for a slot.
#[inline(always)]
fn field_hint(key: Value, pc: usize) -> usize {
    match key {
        Value::String(id) => slot_index(id.0) % FIELD_HINTS,
        _ => pc % FIELD_HINTS,
    }
}

/// The registers, constants and tables one simple instruction can touch.
pub(super) struct Context<'a, Threads = &'a Arena<threads::Thread>> {
    pub registers: &'a mut [Value],
    pub constants: &'a [Value],
    pub field_hints: &'a mut [[u32; 2]; FIELD_HINTS],
    pub tables: &'a mut Arena<Table>,
    pub strings: &'a Arena<ByteString>,
    pub upvalue_ids: &'a [u32],
    pub upvalues: &'a Arena<Cell>,
    pub threads: Threads,
    pub thread: ThreadId,
    pub code: &'a [Instruction],
    pub stop_before_for_loop: Option<usize>,
    pub ignored_numeric_while: Option<usize>,
    pub env: TableId,
    pub base: usize,
    /// A pending collection must still be polled by the normal SetTable path.
    pub gc_pending: bool,
    /// A string slot can change liveness without a write barrier.
    pub can_change_field_liveness: bool,
    /// A close starting at this register or above cannot close a cell.
    pub open_upvalue_limit: usize,
    /// The interned `__index` name, for inherited field reads.
    pub index_name: StringId,
    /// Host `__index` resolvers, when no hook could observe a skipped call.
    pub resolvers: Option<Resolvers<'a>>,
    pub string_metatable: Option<TableId>,
}

/// The closures and strings a host [`IndexResolver`](super::IndexResolver) reads.
#[derive(Clone, Copy)]
pub(super) struct Resolvers<'a> {
    pub natives: &'a Arena<threads::NativeClosure>,
    pub strings: &'a Arena<ByteString>,
}
impl Resolvers<'_> {
    /// Ask the handler's resolver, if it has one, for `owner[key]`.
    #[inline]
    fn resolve(
        &self,
        tables: &Arena<Table>,
        index_name: StringId,
        handler: u64,
        owner: TableId,
        key: Value,
    ) -> Option<Value> {
        let closure = self.natives.get(handler)?;
        let threads::NativeKind::Host(function) = &closure.kind else {
            return None;
        };
        let resolver = function.resolver()?;
        resolver(
            &super::IndexView::new(
                tables,
                self.strings,
                index_name,
                &closure.captures,
                function.data(),
            ),
            owner,
            key,
        )
    }
}

/// Table-valued `__index` handlers followed before deferring to the general
/// interpreter, which owns the 100-step `loop in gettable` diagnostic.
const INDEX_CHAIN: usize = 8;

impl<Threads> Context<'_, Threads> {
    #[inline(always)]
    fn constant(&self, index: usize) -> Value {
        self.constants[index]
    }
    #[inline(always)]
    fn operand(&self, operand: u32) -> Value {
        if operand < RK {
            self.registers[self.base + operand as usize]
        } else {
            self.constant((operand - RK) as usize)
        }
    }
}

/// Read `key` through table-valued `__index` handlers after a raw miss.
///
/// `owner` is the table whose `metatable` is consulted first. Table handlers
/// neither call out nor fail, and a host handler's resolver answers without a
/// call when `resolvers` permits it. `None` defers any other function handler,
/// a non-table handler or a long chain to the general interpreter.
#[cold]
#[inline(never)]
pub(super) fn inherited(
    tables: &Arena<Table>,
    index_name: StringId,
    resolvers: Option<&Resolvers<'_>>,
    mut owner: TableId,
    mut metatable: TableId,
    key: Value,
    mut hints: Option<&mut [u32; 2]>,
) -> Option<Value> {
    for _ in 0..INDEX_CHAIN {
        let table = &tables[slot_index(metatable.0)];
        let handler = if let Some(hints) = hints.as_deref_mut() {
            table.get_string_cached(index_name, &mut hints[1])
        } else {
            table.get_string(index_name)
        };
        let parent_id = match handler {
            Value::Nil => return Some(Value::Nil),
            Value::Table(parent) => parent,
            Value::Native(handler) => {
                return resolvers?.resolve(tables, index_name, handler, owner, key);
            }
            _ => return None,
        };
        let parent = &tables[slot_index(parent_id.0)];
        let value = match (key, hints.as_deref_mut()) {
            (Value::String(id), Some(hints)) => parent.get_string_cached(id, &mut hints[0]),
            (Value::String(id), None) => parent.get_string(id),
            (key, _) => parent.get(key),
        };
        if value != Value::Nil {
            return Some(value);
        }
        match parent.metatable() {
            Some(next) => {
                owner = parent_id;
                metatable = next;
            }
            None => return Some(Value::Nil),
        }
    }
    None
}

/// Execute the instruction at `pc` if it is simple, returning the next pc.
/// `None` leaves every register unchanged for the general interpreter.
#[inline(always)]
pub(super) fn step(
    cx: &mut Context<'_, impl Deref<Target = Arena<threads::Thread>>>,
    pc: usize,
) -> Option<usize> {
    let i = cx.code[pc];
    let base = cx.base;
    let a = base + usize::from(i.a);
    let mut next = pc + 1;
    match i.op {
        Op::Move if i.c != OPEN => cx.registers[a] = cx.registers[base + usize::from(i.b)],
        Op::Load => {
            if i.b == 0 {
                cx.registers[a] = cx.constant(i.c as usize);
            }
        }
        Op::GetGlobal => {
            let table = &cx.tables[slot_index(cx.env.0)];
            let key = cx.constant(i.c as usize);
            let mut value = match key {
                Value::String(id) => {
                    table.get_string_cached(id, &mut cx.field_hints[field_hint(key, pc)][0])
                }
                key => table.get(key),
            };
            if value == Value::Nil
                && let Some(metatable) = table.metatable()
            {
                value = inherited(
                    cx.tables,
                    cx.index_name,
                    cx.resolvers.as_ref(),
                    cx.env,
                    metatable,
                    key,
                    Some(&mut cx.field_hints[field_hint(key, pc)]),
                )?;
            }
            cx.registers[a] = value;
        }
        Op::SetGlobal => {
            let Value::String(name) = cx.constant(i.c as usize) else {
                return None;
            };
            if !cx.tables[slot_index(cx.env.0)].set_cached_global_scalar(
                name,
                cx.registers[a],
                &mut cx.field_hints[field_hint(Value::String(name), pc)][0],
                cx.can_change_field_liveness,
            ) {
                return None;
            }
        }
        Op::GetTable => {
            let target = cx.registers[base + usize::from(i.b)];
            let key = cx.operand(i.c);
            let id = match (target, key) {
                (Value::Table(id), _) => id,
                (Value::String(_), Value::String(name)) => {
                    let metatable = cx.string_metatable?;
                    let hints = &mut cx.field_hints[field_hint(key, pc)];
                    let Value::Table(methods) = cx.tables[slot_index(metatable.0)]
                        .get_string_cached(cx.index_name, &mut hints[1])
                    else {
                        return None;
                    };
                    let value =
                        cx.tables[slot_index(methods.0)].get_string_cached(name, &mut hints[0]);
                    if value == Value::Nil {
                        return None;
                    }
                    cx.registers[a] = value;
                    return Some(next);
                }
                _ => return None,
            };
            let table = &cx.tables[slot_index(id.0)];
            let mut value = match key {
                Value::String(id) => {
                    table.get_string_cached(id, &mut cx.field_hints[field_hint(key, pc)][0])
                }
                key => table.get(key),
            };
            if value == Value::Nil
                && let Some(metatable) = table.metatable()
            {
                value = inherited(
                    cx.tables,
                    cx.index_name,
                    cx.resolvers.as_ref(),
                    id,
                    metatable,
                    key,
                    Some(&mut cx.field_hints[field_hint(key, pc)]),
                )?;
            }
            cx.registers[a] = value;
        }
        Op::GetUpvalue => {
            let id = cx.upvalue_ids[i.c as usize] as usize;
            cx.registers[a] = match cx.upvalues[id] {
                Cell::Closed(value) => value,
                Cell::Open(thread, register) if thread == cx.thread => cx.registers[register],
                Cell::Open(thread, register) => {
                    cx.threads[slot_index(thread.0)].registers[register]
                }
            };
        }
        Op::SetUpvalue => {
            let value = cx.registers[a];
            if !matches!(
                value,
                Value::Nil | Value::Boolean(_) | Value::Number(_) | Value::LightUserdata(_)
            ) {
                return None;
            }
            let Cell::Open(thread, register) = cx.upvalues[cx.upvalue_ids[i.c as usize] as usize]
            else {
                return None;
            };
            if thread != cx.thread {
                return None;
            }
            // Scalar writes to an active stack slot add no collector edge.
            cx.registers[register] = value;
        }
        Op::SetTable => {
            if cx.gc_pending {
                return None;
            }
            let Value::Table(id) = cx.registers[a] else {
                return None;
            };
            let key = cx.operand(u32::from(i.b));
            let value = cx.operand(i.c);
            let table = &mut cx.tables[slot_index(id.0)];
            // An existing non-nil string field skips __newindex even with a
            // metatable. Array writes need an absent metatable because a
            // missing value can trigger __newindex. Scalars create no GC edge.
            let written = match key {
                Value::String(name) => table.set_string_scalar_in_place(
                    name,
                    value,
                    &mut cx.field_hints[field_hint(key, pc)][0],
                    cx.can_change_field_liveness,
                ),
                _ if table.metatable().is_none() => table.set_array_scalar_in_place(key, value),
                _ => false,
            };
            if !written {
                return None;
            }
        }
        Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Mod | Op::Pow => {
            let (Value::Number(x), Value::Number(y)) =
                (cx.operand(u32::from(i.b)), cx.operand(i.c))
            else {
                return None;
            };
            cx.registers[a] = Value::Number(Vm::number_op(i.op, x, y));
        }
        Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge => {
            let (left, right) = (cx.operand(u32::from(i.b)), cx.operand(i.c));
            let result = match (left, right) {
                (Value::Number(x), Value::Number(y)) => match i.op {
                    Op::Eq => x == y,
                    Op::Ne => x != y,
                    Op::Lt => x < y,
                    Op::Le => x <= y,
                    Op::Gt => x > y,
                    _ => x >= y,
                },
                _ if matches!(i.op, Op::Eq | Op::Ne) => {
                    let equal = left == right;
                    // A shared __eq handler needs metatables on both objects.
                    if !equal {
                        match (left, right) {
                            (Value::Table(a), Value::Table(b))
                                if cx.tables[slot_index(a.0)].metatable().is_some()
                                    && cx.tables[slot_index(b.0)].metatable().is_some() =>
                            {
                                return None;
                            }
                            (Value::Userdata(_), Value::Userdata(_)) => return None,
                            _ => {}
                        }
                    }
                    equal == (i.op == Op::Eq)
                }
                _ => return None,
            };
            cx.registers[a] = Value::Boolean(result);
            // The consumer of a comparison runs with it.
            if let Some(following) = cx.code.get(next) {
                match following.op {
                    Op::Bool => {
                        cx.registers[base + usize::from(following.a)] =
                            Value::Boolean(result ^ (following.c != 0));
                        next += 1;
                    }
                    Op::JumpFalse | Op::JumpTrue if following.b == COMPARE_BRANCH => {
                        if result == (following.op == Op::JumpTrue) {
                            next = following.c as usize;
                        } else {
                            next += 1;
                        }
                    }
                    _ => {}
                }
            }
        }
        Op::Neg => {
            let Value::Number(x) = cx.registers[base + usize::from(i.b)] else {
                return None;
            };
            cx.registers[a] = Value::Number(-x);
        }
        Op::Len => {
            let length = match cx.registers[base + usize::from(i.b)] {
                Value::Table(id) => cx.tables[slot_index(id.0)].len(),
                Value::String(id) => cx.strings.get(id.0).map_or(0, |s| s.len()),
                _ => return None,
            };
            cx.registers[a] = Value::Number(length as f64);
        }
        Op::Not => {
            cx.registers[a] = Value::Boolean(!cx.registers[base + usize::from(i.b)].is_truthy());
        }
        Op::Bool => {
            let source = cx.registers[base + usize::from(i.b)];
            cx.registers[a] = if i.c == 0 {
                source
            } else {
                Value::Boolean(!source.is_truthy())
            };
        }
        Op::Close if a >= cx.open_upvalue_limit => {}
        Op::Jump => {
            if i.b == NUMERIC_WHILE && cx.ignored_numeric_while != Some(pc) {
                return None;
            }
            next = i.c as usize;
        }
        Op::JumpFalse => {
            if !cx.registers[a].is_truthy() {
                next = i.c as usize;
            }
        }
        Op::JumpTrue => {
            if cx.registers[a].is_truthy() {
                next = i.c as usize;
            }
        }
        Op::ForLoop => {
            if cx.stop_before_for_loop == Some(pc) {
                return None;
            }
            let (Value::Number(index), Value::Number(limit), Value::Number(step)) =
                (cx.registers[a], cx.registers[a + 1], cx.registers[a + 2])
            else {
                return None;
            };
            let value = index + step;
            if if step > 0.0 {
                value <= limit
            } else {
                value >= limit
            } {
                cx.registers[a] = Value::Number(value);
                cx.registers[a + 3] = Value::Number(value);
                next = i.c as usize;
            }
        }
        _ => return None,
    }
    Some(next)
}

#[inline]
pub(super) fn reload_fixed_tail_registers(
    registers: &mut [Value],
    base: usize,
    arguments: usize,
    count: usize,
) {
    match count {
        0 => {}
        1 => registers[base] = registers[arguments],
        2 => {
            let first = registers[arguments];
            let second = registers[arguments + 1];
            registers[base] = first;
            registers[base + 1] = second;
        }
        _ => registers.copy_within(arguments..arguments + count, base),
    }
    registers[base + count..].fill(Value::Nil);
}

/// An ordinary fixed self-tail restart already checked frame and register
/// capacity and cleared the idle GC checkpoint. Simple instructions cannot
/// change those conditions, so retain the dispatch context until a slow
/// instruction or a different callee needs normal frame bookkeeping.
#[inline(never)]
pub(super) fn run_fixed_self_tails(
    cx: &mut Context<'_>,
    function: FunctionId,
    params: usize,
    max_args: usize,
) -> (usize, u32) {
    let mut tails = if params == max_args {
        counted_tails::advance(cx, function, params).unwrap_or(0)
    } else {
        0
    };
    loop {
        let mut pc = 0;
        while let Some(next) = step(cx, pc) {
            pc = next;
        }
        let call = cx.code[pc];
        let count = usize::from(call.b);
        if call.op != Op::TailCall || count > max_args {
            return (pc, tails);
        }
        let callee = cx.base + usize::from(call.a);
        if cx.registers[callee] != Value::Function(function) {
            return (pc, tails);
        }
        reload_fixed_tail_registers(cx.registers, cx.base, callee + 1, count);
        tails = tails.saturating_add(1);
    }
}
