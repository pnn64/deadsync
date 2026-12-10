//! Builtin results when no frame observer is active.
use super::*;
use crate::{
    bytecode::{Instruction, Prototype},
    compiler::DirectOutput,
};

pub(super) enum SourceLoad {
    Fallback,
    Ready,
    Collect,
}

#[derive(Clone, Copy)]
struct EffectEntry {
    index: u32,
    key: Option<StringId>,
    initial: Value,
    hint: Option<u32>,
}
#[derive(Clone, Copy)]
struct EffectWrite {
    key: StringId,
    hint: u32,
    value: Value,
}
struct EffectGlobals<'a> {
    table: &'a Table,
    strings: &'a Strings,
    functions: &'a Arena<Closure>,
    programs: &'a Arena<LoadedProgram>,
    entries: [Option<EffectEntry>; 16],
    writes: [Option<EffectWrite>; 32],
    count: usize,
}
impl EffectGlobals<'_> {
    fn resolve(&mut self, index: u32, name: &[u8]) -> EffectEntry {
        let at = index as usize % self.entries.len();
        if let Some(entry) = self.entries[at]
            && entry.index == index
        {
            return entry;
        }
        let key = self.strings.find(name);
        let initial = if let Some(key) = key {
            self.writes[..self.count]
                .iter()
                .rev()
                .flatten()
                .find(|w| w.key == key)
                .map_or_else(|| self.table.get_string(key), |w| w.value)
        } else {
            Value::Nil
        };
        let hint = key.and_then(|key| self.table.existing_scalar_global_slot(key));
        let entry = EffectEntry {
            index,
            key,
            initial,
            hint,
        };
        self.entries[at] = Some(entry);
        entry
    }
}
impl crate::compiler::ScalarEnvironment for EffectGlobals<'_> {
    fn read(&mut self, index: u32, name: &[u8]) -> Option<Value> {
        let entry = self.resolve(index, name);
        let value = entry.initial;
        matches!(
            value,
            Value::Nil
                | Value::Boolean(_)
                | Value::Number(_)
                | Value::Function(_)
                | Value::Native(0)
        )
        .then_some(value)
    }
    fn stage(&mut self, index: u32, name: &[u8], value: Value) -> Option<()> {
        if !matches!(value, Value::Nil | Value::Boolean(_) | Value::Number(_)) {
            return None;
        }
        let entry = self.resolve(index, name);
        let key = entry.key?;
        let hint = entry.hint?;
        *self.writes.get_mut(self.count)? = Some(EffectWrite { key, hint, value });
        self.count += 1;
        // A string may have multiple constant indices; update every cached
        // occurrence by exact generation-checked key identity.
        for cached in self.entries.iter_mut().flatten() {
            if cached.key == Some(key) {
                cached.initial = value;
            }
        }
        Some(())
    }
    fn call(&mut self, function: Value, args: &[Value], room: usize) -> Option<Value> {
        if function == Value::Native(0) {
            let [value] = args else {
                return None;
            };
            return value.is_truthy().then_some(*value);
        }
        let Value::Function(id) = function else {
            return None;
        };
        let closure = self.functions.get(id.0)?;
        let proto = &self.programs[closure.program].data.prototypes[closure.prototype];
        if proto.vararg
            || proto.compat_arg
            || !proto.upvalues.is_empty()
            || usize::from(proto.registers) > room
        {
            return None;
        }
        let first = proto.code().first()?;
        let argument = match first.op {
            Op::Return if first.c == 1 => first.a,
            Op::Move if first.c == 0 => {
                let result = proto.code().get(1)?;
                if result.op != Op::Return || result.c != 1 || result.a != first.a {
                    return None;
                }
                u8::try_from(first.b).ok()?
            }
            _ => return None,
        };
        if u16::from(argument) >= proto.params {
            return None;
        }
        Some(
            args.get(usize::from(argument))
                .copied()
                .unwrap_or(Value::Nil),
        )
    }
}

enum ScalarSource {
    Executed,
    Untried,
    Prepared(Result<Option<Program>, Error>),
}

pub(super) fn next_pair(tables: &Arena<Table>, registers: &mut [Value], call: usize) -> bool {
    let Value::Table(id) = registers[call + 1] else {
        return false;
    };
    let Some(table) = tables.get(id.0) else {
        return false;
    };
    let Ok(entry) = table.next_entry(registers[call + 2]) else {
        return false;
    };
    let (key, value) = entry.unwrap_or((Value::Nil, Value::Nil));
    registers[call] = key;
    registers[call + 1] = value;
    true
}

// Each cached pair consists of immutable, generation-checked string IDs.
// Only a successfully validated opener and closer enter the cache.
#[derive(Default)]
pub(super) struct LiteralDelimiters {
    pair: Option<(StringId, StringId, usize, usize)>,
}

fn long_literal_delimiters(open: &[u8], close: &[u8]) -> Option<usize> {
    let opener = open
        .trim_ascii_start()
        .strip_prefix(b"return")
        .and_then(|tail| tail.trim_ascii_start().strip_prefix(b"["))?;
    let equals = opener.iter().position(|&byte| byte != b'=')?;
    // Lua strips the opener's initial newline, not a byte of the body.
    if &opener[equals..] != b"[\n" {
        return None;
    }
    let close = close.trim_ascii_end();
    if close.len() != equals + 2
        || close.first() != Some(&b']')
        || close.last() != Some(&b']')
        || close[1..equals + 1] != opener[..equals]
    {
        return None;
    }
    Some(equals)
}

fn valid_long_literal_body(body: &[u8], close: &[u8], equals: usize) -> bool {
    // Carriage returns require normalization; nested zero-level brackets
    // and early closing delimiters also defer to the ordinary scanner.
    if body.contains(&b'\r') || (equals == 0 && body.windows(2).any(|window| window == b"[[")) {
        return false;
    }
    body.len() < close.len() - 1
        || (!body.ends_with(&close[..close.len() - 1])
            && !body.windows(close.len()).any(|window| window == close))
}

#[cfg(test)]
fn whole_long_literal_body(open: &[u8], body: &[u8], close: &[u8]) -> bool {
    long_literal_delimiters(open, close)
        .is_some_and(|equals| valid_long_literal_body(body, &close[..equals + 2], equals))
}

impl Vm {
    #[inline(never)]
    pub(super) fn try_inline_source_load(
        &mut self,
        call: usize,
        instruction: Instruction,
        prototype: &Prototype,
        pc: &mut usize,
        error_line: &mut u32,
    ) -> Result<SourceLoad, Error> {
        let Value::String(source) = self.registers[call + 1] else {
            return Ok(SourceLoad::Fallback);
        };
        if self.frames.len() == self.frames.capacity()
            || self.frames.len() + 1 >= usize::from(self.call_slots)
            || !self.registers.memory().uses_global_allocator()
            || !self.loads.is_empty()
            || !self.sort_fast_context()
            || self.strings.bytes[slot_index(source.0)].first() == Some(&27)
        {
            return Ok(SourceLoad::Fallback);
        }
        if prototype.code().get(*pc).is_some_and(|next| {
            next.op == Op::Call
                && next.a == instruction.a
                && next.b == 0
                && matches!(next.c, 1 | OPEN)
        }) && self.try_return_source_literal(call, source)
        {
            *error_line = prototype.instruction_line(*pc);
            *pc += 1;
            self.frames.last_mut().expect("Lua caller").pc = *pc as u32;
            return Ok(SourceLoad::Ready);
        }
        // This immediate builtin contributes no C boundary of its own.
        let depth = usize::from(self.native_calls_for(self.thread, self.frames.len()));
        let (value, failure) = match self.try_inline_scalar_source(
            call,
            instruction,
            prototype,
            pc,
            error_line,
            source,
            depth,
        ) {
            ScalarSource::Executed => return Ok(SourceLoad::Ready),
            ScalarSource::Untried => self.load_string_result(source, source, depth, false),
            ScalarSource::Prepared(prepared) => {
                self.load_prepared_scalar_source(source, depth, prepared)
            }
        }
        .map_err(|error| self.attach_error_value(error, 0))?;
        self.registers[call] = value;
        self.top = call + 1;
        if let Some(failure) = failure {
            self.registers[call + 1] = failure;
            if instruction.c == OPEN {
                self.top += 1;
            }
        }
        Ok(if self.sort_gc_ready() {
            SourceLoad::Ready
        } else {
            SourceLoad::Collect
        })
    }

    #[inline(never)]
    fn try_inline_scalar_source(
        &mut self,
        call: usize,
        instruction: Instruction,
        prototype: &Prototype,
        pc: &mut usize,
        error_line: &mut u32,
        source: StringId,
        depth: usize,
    ) -> ScalarSource {
        let bytes = &self.strings.bytes[slot_index(source.0)];
        if bytes.len() >= 256 {
            return if bytes.len() <= 2048 && bytes.trim_ascii_start().starts_with(b"local") {
                self.try_inline_effect_source(
                    call,
                    instruction,
                    prototype,
                    pc,
                    error_line,
                    source,
                    depth,
                )
            } else {
                ScalarSource::Untried
            };
        }
        if !bytes.trim_ascii_start().starts_with(b"local")
            || depth > 96
            || prototype.debug.native.is_some()
            || self.frames.capacity() - self.frames.len() < 2
            || self.frames.len() + 2 >= usize::from(self.call_slots)
            || !self.open_upvalues.is_empty()
            || !self.can_skip_gc_checkpoint()
        {
            return ScalarSource::Untried;
        }
        let Some(next) = prototype.code().get(*pc) else {
            return ScalarSource::Untried;
        };
        let (target, final_pc, result) =
            if next.op == Op::Call && next.a == instruction.a && next.b == 0 {
                (call, *pc, next.c)
            } else if instruction.c == OPEN
                && instruction.a != 0
                && next.op == Op::Call
                && next.a == instruction.a - 1
                && next.b == OPEN_ARGS
                && next.c == 1
                && self.registers[call - 1] == Value::Native(0)
                && let Some(last) = prototype.code().get(*pc + 1)
                && last.op == Op::Call
                && last.a == next.a
                && last.b == 0
            {
                (call - 1, *pc + 1, last.c)
            } else {
                return ScalarSource::Untried;
            };
        if !matches!(result, 0 | 1 | OPEN) {
            return ScalarSource::Untried;
        }
        // The generated closure cannot escape through a live caller slot.
        let register = usize::from(instruction.a);
        let live = prototype
            .gc_maps
            .mask((prototype.instructions.live_at(final_pc) >> 16) as usize);
        let is_live = |reg: usize| live[reg / 64] & (1u64 << (reg % 64)) != 0;
        if (target != call && is_live(register))
            || (result == 0 && is_live(register - usize::from(target != call)))
            || self.gc_may_call_out()
            || self
                .compile_spare
                .has_recent_source(source, depth, &self.programs)
        {
            return ScalarSource::Untried;
        }
        let builtin_assert = self.strings.find(b"assert").is_some_and(|id| {
            self.tables[slot_index(self.globals.0)].get_string(id) == Value::Native(0)
        });
        let room = self.registers.capacity() - self.registers.len();
        let value = match self
            .compile_spare
            .evaluate_direct_scalar(bytes, builtin_assert, room)
        {
            Ok(Some(DirectOutput::Scalar(value))) => value,
            Ok(Some(DirectOutput::Program(program))) => {
                return ScalarSource::Prepared(Ok(Some(program)));
            }
            Ok(None) => return ScalarSource::Prepared(Ok(None)),
            Err(error) => return ScalarSource::Prepared(Err(error)),
        };
        if target != call {
            self.registers[call] = Value::Nil;
        }
        self.registers[target] = value.unwrap_or(Value::Nil);
        self.top = target
            + match result {
                OPEN => usize::from(value.is_some()),
                1 => 1,
                _ => 0,
            };
        *error_line = prototype.instruction_line(final_pc);
        *pc = final_pc + 1;
        self.frames.last_mut().expect("Lua caller").pc = *pc as u32;
        self.gc.pending = false;
        ScalarSource::Executed
    }

    #[inline(never)]
    fn try_inline_effect_source(
        &mut self,
        call: usize,
        instruction: Instruction,
        prototype: &Prototype,
        pc: &mut usize,
        error_line: &mut u32,
        source: StringId,
        depth: usize,
    ) -> ScalarSource {
        // The caller established the complete source bound and prefix.
        if depth > 96
            || prototype.debug.native.is_some()
            || self.frames.capacity() - self.frames.len() < 3
            || self.frames.len() + 3 >= usize::from(self.call_slots)
            || self.open_upvalue_limit > call.saturating_sub(1)
            || !self.can_skip_gc_checkpoint()
            || self.tables[slot_index(self.globals.0)]
                .metatable()
                .is_some()
        {
            return ScalarSource::Untried;
        }
        let Some(next) = prototype.code().get(*pc) else {
            return ScalarSource::Untried;
        };
        let (target, final_pc, result) =
            if next.op == Op::Call && next.a == instruction.a && next.b == 0 {
                (call, *pc, next.c)
            } else if instruction.c == OPEN
                && instruction.a != 0
                && next.op == Op::Call
                && next.a == instruction.a - 1
                && next.b == OPEN_ARGS
                && next.c == 1
                && self.registers[call - 1] == Value::Native(0)
                && let Some(last) = prototype.code().get(*pc + 1)
                && last.op == Op::Call
                && last.a == next.a
                && last.b == 0
            {
                (call - 1, *pc + 1, last.c)
            } else {
                return ScalarSource::Untried;
            };
        if !matches!(result, 0 | 1 | OPEN) {
            return ScalarSource::Untried;
        }
        // The generated closure cannot escape through a live caller slot.
        let register = usize::from(instruction.a);
        let live = prototype
            .gc_maps
            .mask((prototype.instructions.live_at(final_pc) >> 16) as usize);
        let is_live = |reg: usize| live[reg / 64] & (1u64 << (reg % 64)) != 0;
        if (target != call && is_live(register))
            || (result == 0 && is_live(register - usize::from(target != call)))
            || self.gc_may_call_out()
            || self
                .compile_spare
                .has_recent_source(source, depth, &self.programs)
        {
            return ScalarSource::Untried;
        }
        let room = self.registers.capacity() - self.registers.len();
        let compiled = self.evaluate_effect_source(source, room);
        let value = match compiled {
            Ok(Some(DirectOutput::Scalar(value))) => value,
            Ok(Some(DirectOutput::Program(program))) => {
                return ScalarSource::Prepared(Ok(Some(program)));
            }
            Ok(None) => return ScalarSource::Prepared(Ok(None)),
            Err(error) => return ScalarSource::Prepared(Err(error)),
        };
        if target != call {
            self.registers[call] = Value::Nil;
        }
        self.registers[target] = value.unwrap_or(Value::Nil);
        self.top = target
            + match result {
                OPEN => usize::from(value.is_some()),
                1 => 1,
                _ => 0,
            };
        *error_line = prototype.instruction_line(final_pc);
        *pc = final_pc + 1;
        self.frames.last_mut().expect("Lua caller").pc = *pc as u32;
        self.gc.pending = false;
        ScalarSource::Executed
    }

    /// The unpublished chunk can stage writes but must not expose any
    /// mutation unless its entire execution succeeds. Keep the transaction
    /// storage off the original short scalar path's stack.
    #[inline(never)]
    fn evaluate_effect_source(
        &mut self,
        source: StringId,
        room: usize,
    ) -> Result<Option<DirectOutput>, Error> {
        let bytes = &self.strings.bytes[slot_index(source.0)];
        let mut environment = EffectGlobals {
            table: &self.tables[slot_index(self.globals.0)],
            strings: &self.strings,
            functions: &self.functions,
            programs: &self.programs,
            entries: [None; 16],
            writes: [None; 32],
            count: 0,
        };
        let compiled = self
            .compile_spare
            .evaluate_direct_effects(bytes, &mut environment, room);
        if matches!(&compiled, Ok(Some(DirectOutput::Scalar(_)))) {
            // Every slot and value was checked while staging; nothing can
            // change the table or collector between staging and commit.
            let count = environment.count;
            let writes = environment.writes;
            let table = &mut self.tables[slot_index(self.globals.0)];
            for &write in &writes[..count] {
                let mut write = write.expect("staged global write");
                assert!(table.set_cached_global_scalar(
                    write.key,
                    write.value,
                    &mut write.hint,
                    true
                ));
            }
        }
        compiled
    }

    /// Fuse an allocation-free literal load when the source is a short string
    /// concatenation in a dead temporary. No observer can see either call or
    /// the materialized source between these adjacent instructions.
    #[inline(never)]
    pub(super) fn try_concat_source_literal(
        &mut self,
        first: usize,
        last: usize,
        register: u8,
        prototype: &Prototype,
        pc: &mut usize,
        error_line: &mut u32,
        delimiters: &mut LiteralDelimiters,
    ) -> bool {
        use crate::{
            bytecode::Constant,
            compiler::{Literal, scan_literal_return},
            lexer::Lexeme,
        };
        if !matches!(prototype.code().get(*pc..*pc + 2), Some([load, invoke])
            if load.op == Op::Call && load.a == register - 1 && load.b == 1 && load.c == 1
            && invoke.op == Op::Call && invoke.a == load.a && invoke.b == 0 && matches!(invoke.c, 1 | OPEN))
            || !(1..=23).contains(&last.saturating_sub(first))
            || prototype.debug.native.is_some()
            || (first - 1 < self.open_upvalue_limit
                && self.open_upvalues.iter().any(|&id| {
                    matches!(self.upvalues[id as usize], Cell::Open(thread, slot)
                    if thread == self.thread && (first - 1..=last).contains(&slot))
                }))
            || self.frames.len() == self.frames.capacity()
            || self.frames.len() + 1 >= usize::from(self.call_slots)
            || self.registers.capacity() - self.registers.len() < 3
            || !self.registers.memory().uses_global_allocator()
            || !self.loads.is_empty()
            || !self.sort_fast_context()
            || !self.can_skip_gc_checkpoint()
        {
            return false;
        }
        let map = prototype
            .gc_maps
            .mask((prototype.instructions.live_at(*pc + 1) >> 16) as usize);
        let reg = usize::from(register);
        if map[reg / 64] & (1 << (reg % 64)) != 0 {
            return false;
        }
        let value = if let Some(id) = self.segmented_long_literal(first, last, delimiters) {
            Value::String(id)
        } else {
            let mut bytes = [0u8; 128];
            let mut size = 0;
            for &value in &self.registers[first..=last] {
                let Value::String(id) = value else {
                    return false;
                };
                let part = &self.strings.bytes[slot_index(id.0)];
                if part.len() >= bytes.len() - size {
                    return false;
                }
                let end = size + part.len();
                bytes[size..end].copy_from_slice(part);
                size = end;
            }
            let bytes = &bytes[..size];
            if !bytes.trim_ascii_start().starts_with(b"return") {
                return false;
            }
            let Ok(Some((literal, _, _))) = scan_literal_return(bytes) else {
                return false;
            };
            match literal {
                Literal::Scalar(Constant::Nil) => Value::Nil,
                Literal::Scalar(Constant::Boolean(value)) => Value::Boolean(value),
                Literal::Scalar(Constant::Number(value)) => Value::Number(value),
                Literal::String(text) => {
                    // A source-borrowed literal can already be a complete input
                    // segment. Reuse its identity without hashing again.
                    let mut existing = None;
                    if let Lexeme::Source { start, end, .. } = &text {
                        let mut offset = 0;
                        for &value in &self.registers[first..=last] {
                            let Value::String(id) = value else {
                                unreachable!()
                            };
                            let next = offset + self.strings.bytes[slot_index(id.0)].len();
                            if offset == *start as usize && next == *end as usize {
                                existing = Some(id);
                                break;
                            }
                            offset = next;
                        }
                    }
                    let Some(id) = existing.or_else(|| self.strings.find(text.bytes(bytes))) else {
                        return false;
                    };
                    Value::String(id)
                }
                _ => return false,
            }
        };
        if !self.literal_source_depth_is_shallow() || self.gc_may_call_out() {
            return false;
        }
        if let Value::String(id) = value {
            self.strings.bytes.preserve_new_reference(id.0);
        }
        self.registers[first - 1] = value;
        self.registers[first] = Value::Nil;
        self.top = first;
        self.gc.pending = false;
        *error_line = prototype.instruction_line(*pc + 1);
        *pc += 2;
        self.frames.last_mut().expect("Lua caller").pc = *pc as u32;
        true
    }

    /// A long literal whose opener and closer are separate complete strings
    /// can return the already interned middle segment without joining or hashing.
    #[inline]
    fn segmented_long_literal(
        &self,
        first: usize,
        last: usize,
        delimiters: &mut LiteralDelimiters,
    ) -> Option<StringId> {
        let [
            Value::String(open),
            Value::String(text),
            Value::String(close),
        ] = self.registers[first..=last]
        else {
            return None;
        };
        let body = &self.strings.bytes[slot_index(text.0)];
        let closer = &self.strings.bytes[slot_index(close.0)];
        let (equals, total) = if let Some((cached_open, cached_close, equals, total)) =
            delimiters.pair
            && open == cached_open
            && close == cached_close
        {
            (equals, total)
        } else {
            let opener = &self.strings.bytes[slot_index(open.0)];
            let total = opener.len().checked_add(closer.len())?;
            if total >= 128 {
                return None;
            }
            let equals = long_literal_delimiters(opener, closer)?;
            delimiters.pair = Some((open, close, equals, total));
            (equals, total)
        };
        (body.len() < 128 - total && valid_long_literal_body(body, &closer[..equals + 2], equals))
            .then_some(text)
    }

    // A literal needs only a conservative bound, not the precise parser
    // nesting level. Each frame contributes at most one C boundary and one
    // iterator boundary; without an active loader the parser nesting is zero.
    #[inline]
    fn literal_source_depth_is_shallow(&self) -> bool {
        debug_assert!(self.loads.is_empty());
        let thread = &self.threads[slot_index(self.thread.0)];
        let bound = usize::from(thread.depth)
            .saturating_add(usize::from(thread.native_bias))
            .saturating_add(self.frames.len().saturating_mul(2))
            .saturating_add(1);
        bound <= 96 || self.native_calls_for(self.thread, self.frames.len()) <= 96
    }

    fn try_return_source_literal(&mut self, call: usize, source: StringId) -> bool {
        use crate::{
            bytecode::Constant,
            compiler::{Literal, scan_literal_return},
        };

        let bytes = &self.strings.bytes[slot_index(source.0)];
        if bytes.len() >= 128
            || !self.literal_source_depth_is_shallow()
            || self.registers.capacity() - self.registers.len() < 3
            || !bytes
                .iter()
                .position(|&byte| !crate::locale::ascii_space(byte))
                .is_some_and(|start| bytes[start..].starts_with(b"return"))
            || !self.can_skip_gc_checkpoint()
        {
            return false;
        }
        let Ok(Some((literal, _, _))) = scan_literal_return(bytes) else {
            return false;
        };
        let value = match literal {
            Literal::Scalar(Constant::Nil) => Value::Nil,
            Literal::Scalar(Constant::Boolean(value)) => Value::Boolean(value),
            Literal::Scalar(Constant::Number(value)) => Value::Number(value),
            Literal::String(text) => {
                // Only bypass the two calls when the literal already exists
                // and can be returned without allocation.
                let Some(id) = self.strings.find(text.bytes(bytes)) else {
                    return false;
                };
                Value::String(id)
            }
            _ => return false,
        };
        if self.gc_may_call_out() {
            return false;
        }
        if let Value::String(id) = value {
            self.strings.bytes.preserve_new_reference(id.0);
        }
        self.registers[call] = value;
        self.top = call + 1;
        self.gc.pending = false;
        true
    }

    #[inline(never)]
    pub(super) fn try_inline_allocating_substring(&mut self, call: usize) -> Result<bool, Error> {
        let [
            _,
            Value::String(source),
            Value::Number(first),
            Value::Number(last),
        ] = self.registers[call..call + 4]
        else {
            return Ok(false);
        };
        if self.frames.len() == self.frames.capacity()
            || self.frames.len() + 1 >= usize::from(self.call_slots)
            || !self.registers.memory().uses_global_allocator()
            || !self.sort_fast_context()
        {
            return Ok(false);
        }
        let len = self.strings.bytes[slot_index(source.0)].len();
        let first = strings::relative(lua_integer(first), len);
        let last = strings::relative(lua_integer(last), len);
        let result = self.string_slice(source, strings::slice_range(first, last, len))?;
        self.registers[call] = result;
        self.top = call + 1;
        // Match the native return checkpoint, with the result already rooted.
        self.maybe_gc()?;
        Ok(true)
    }

    #[inline(never)]
    pub(super) fn try_inline_substring(&mut self, call: usize, checkpoint_ready: bool) -> bool {
        let [
            _,
            Value::String(source),
            Value::Number(first),
            Value::Number(last),
        ] = self.registers[call..call + 4]
        else {
            return false;
        };
        if self.frames.len() == self.frames.capacity()
            || self.frames.len() + 1 >= usize::from(self.call_slots)
            || !checkpoint_ready && !self.sort_fast_context()
        {
            return false;
        }
        let bytes = &self.strings.bytes[slot_index(source.0)];
        let len = bytes.len();
        let first = strings::relative(lua_integer(first), len);
        let last = strings::relative(lua_integer(last), len);
        let range = strings::slice_range(first, last, len);
        let result = if range.len() == len {
            source
        } else if let Some(result) = self.strings.find(&bytes[range]) {
            result
        } else {
            return false;
        };
        if !checkpoint_ready && !self.sort_gc_ready() {
            return false;
        }
        self.strings.bytes.preserve_new_reference(result.0);
        self.registers[call] = Value::String(result);
        self.top = call + 1;
        true
    }

    pub(super) fn try_inline_extremum(
        &mut self,
        call: usize,
        keep: bool,
        minimum: bool,
        checkpoint_ready: bool,
    ) -> bool {
        let Some(result) =
            math::numeric_extremum(self.registers[call + 1], self.registers[call + 2], minimum)
        else {
            return false;
        };
        if self.frames.len() == self.frames.capacity()
            || self.frames.len() + 1 >= usize::from(self.call_slots)
            || (!checkpoint_ready && !(self.sort_fast_context() && self.sort_gc_ready()))
        {
            return false;
        }
        self.registers[call] = result;
        self.top = call + usize::from(keep);
        true
    }

    pub(super) fn try_inline_assert(
        &mut self,
        call: usize,
        keep: bool,
        checkpoint_ready: bool,
        carry_checkpoint: &mut bool,
    ) -> bool {
        let value = self.registers[call + 1];
        if !value.is_truthy()
            || self.frames.len() == self.frames.capacity()
            || self.frames.len() + 1 >= usize::from(self.call_slots)
        {
            return false;
        }
        if !checkpoint_ready {
            if !self.sort_fast_context() {
                return false;
            }
            if matches!(value, Value::Boolean(_) | Value::Number(_)) {
                let Some(full) = self.scalar_call_checkpoint() else {
                    return false;
                };
                *carry_checkpoint = full;
            } else if !self.sort_gc_ready() {
                return false;
            }
        }
        self.registers[call] = value;
        self.top = call + usize::from(keep);
        true
    }

    pub(super) fn try_inline_next_pair(&mut self, call: usize, checkpoint_ready: bool) -> bool {
        if self.frames.len() == self.frames.capacity()
            || self.frames.len() + 1 >= usize::from(self.call_slots)
            || (!checkpoint_ready && !(self.sort_fast_context() && self.sort_gc_ready()))
            || !next_pair(&self.tables, &mut self.registers, call)
        {
            return false;
        }
        self.top = call + 2;
        true
    }

    pub(super) fn try_inline_numeric_primitive(
        &mut self,
        id: u64,
        call: usize,
        count: usize,
        wanted: usize,
        checkpoint_ready: bool,
    ) -> bool {
        if self.frames.len() == self.frames.capacity()
            || self.frames.len() + 1 >= usize::from(self.call_slots)
        {
            return false;
        }
        let Some(value) = math::numeric_primitive(id, &self.registers[call + 1..call + 1 + count])
        else {
            return false;
        };
        if !checkpoint_ready && !(self.sort_fast_context() && self.sort_gc_ready()) {
            return false;
        }
        self.registers[call] = value;
        self.top = call + wanted;
        true
    }

    #[inline(never)]
    pub(super) fn try_fast_native(&mut self, id: u64, call: usize, count: usize) -> Option<usize> {
        if !self.sort_fast_context() {
            return None;
        }
        if id == PCALL {
            return self.try_fast_pcall_inline(call, count);
        }
        self.try_fast_native_inner(id, call, count)
    }

    #[inline(always)]
    fn try_fast_pcall_inline(&mut self, call: usize, count: usize) -> Option<usize> {
        if count == 0
            || !self.loads.is_empty()
            || self.frame_gc_due()
            || self.frames.len() + 2 >= usize::from(self.call_slots)
            || self.threads[slot_index(self.thread.0)].native_bias != 0
            || usize::from(self.frames.last().map_or(0, |f| f.barriers))
                + usize::from(self.threads[slot_index(self.thread.0)].depth)
                >= 196
        {
            return None;
        }
        let Value::Native(inner) = self.registers[call + 1] else {
            return None;
        };
        let inner_call = call + 1;
        let inner_count = count - 1;
        if let Some(actual) = self.try_fast_native_inner(inner, inner_call, inner_count) {
            self.registers[call] = Value::Boolean(true);
            return Some(actual + 1);
        }
        // `pcall(select, bad_index, ...)` always fails from the PCALL native frame
        // with no Lua chunk:line prefix and a fixed Lua 5.1 argument error string.
        if inner == 7
            && inner_count != 0
            && let Value::Number(index) = self.registers[inner_call + 1]
            && native::select_start(lua_integer(index) as i32, inner_count - 1).is_none()
            && let Ok(message) = self.try_intern(b"bad argument #1 to '?' (index out of range)")
        {
            self.registers[call] = Value::Boolean(false);
            self.registers[call + 1] = message;
            return Some(2);
        }
        None
    }

    #[inline(always)]
    fn try_fast_native_inner(&mut self, id: u64, call: usize, count: usize) -> Option<usize> {
        match id {
            0 if count != 0 && self.registers[call + 1].is_truthy() => {
                self.registers.copy_within(call + 1..call + 1 + count, call);
                Some(count)
            }
            2 if count != 0 => {
                let name = self.registers[call + 1].type_name();
                let id = self.strings.find(name.as_bytes())?;
                self.strings.bytes.preserve_new_reference(id.0);
                self.registers[call] = Value::String(id);
                Some(1)
            }
            3 if count == 1 => {
                self.registers[call] = self
                    .number(self.registers[call + 1])
                    .map_or(Value::Nil, Value::Number);
                Some(1)
            }
            4 if count >= 2 => {
                self.registers[call] =
                    Value::Boolean(self.registers[call + 1] == self.registers[call + 2]);
                Some(1)
            }
            5 if count >= 2
                && let Value::Table(id) = self.registers[call + 1] =>
            {
                let table = self.tables.get(id.0)?;
                self.registers[call] = match self.registers[call + 2] {
                    Value::String(key) => table.get_string(key),
                    key => table.get(key),
                };
                Some(1)
            }
            6 if count >= 3
                && let Value::Table(id) = self.registers[call + 1]
                && matches!(self.registers[call + 2], Value::Number(_)) =>
            {
                let key = self.registers[call + 2];
                let value = self.registers[call + 3];
                if !self
                    .tables
                    .get_mut(id.0)?
                    .set_array_scalar_in_place(key, value)
                {
                    return None;
                }
                self.registers[call] = Value::Table(id);
                Some(1)
            }
            7 if count != 0 => {
                let available = count - 1;
                match self.registers[call + 1] {
                    Value::String(id)
                        if self
                            .string_bytes(id)
                            .is_some_and(|bytes| bytes.first() == Some(&b'#')) =>
                    {
                        self.registers[call] = Value::Number(available as f64);
                        Some(1)
                    }
                    Value::Number(index) => {
                        let start = native::select_start(lua_integer(index) as i32, available)?;
                        self.registers
                            .copy_within(call + 2 + start..call + 2 + available, call);
                        Some(available - start)
                    }
                    _ => None,
                }
            }
            GET_META | DEBUG_GET_META if count != 0 => {
                self.registers[call] =
                    self.metatable_result(self.registers[call + 1], id == GET_META);
                Some(1)
            }
            55 | 56
                if count != 0
                    && let Value::Number(value) = self.registers[call + 1] =>
            {
                let (first, second) = Self::math_split(id, value);
                self.registers[call] = Value::Number(first);
                self.registers[call + 1] = Value::Number(second);
                Some(2)
            }
            57 if count >= 2
                && let (Value::Number(value), Value::Number(exponent)) =
                    (self.registers[call + 1], self.registers[call + 2]) =>
            {
                self.registers[call] =
                    Value::Number(math::ldexp(value, lua_integer(exponent) as i32));
                Some(1)
            }
            tables::TAB_GETN | tables::TAB_MAXN
                if count != 0
                    && let Value::Table(table) = self.registers[call + 1] =>
            {
                let table = self.tables.get(table.0)?;
                let size = if id == tables::TAB_GETN {
                    table.len() as f64
                } else {
                    table.max_numeric_key()
                };
                self.registers[call] = Value::Number(size);
                Some(1)
            }
            IPAIRS_STEP if count >= 2 => {
                let (Value::Table(table), Value::Number(previous)) =
                    (self.registers[call + 1], self.registers[call + 2])
                else {
                    return None;
                };
                let next = (previous as i32).wrapping_add(1);
                let value = self.tables.get(table.0)?.get_integer(i64::from(next));
                if value == Value::Nil {
                    return Some(0);
                }
                self.registers[call] = Value::Number(f64::from(next));
                self.registers[call + 1] = value;
                Some(2)
            }
            NEXT | PAIRS_NEXT
                if count != 0
                    && let Value::Table(table) = self.registers[call + 1] =>
            {
                let key = if count > 1 {
                    self.registers[call + 2]
                } else {
                    Value::Nil
                };
                if let Some((key, value)) = self.tables.get(table.0)?.next_entry(key).ok()? {
                    self.registers[call] = key;
                    self.registers[call + 1] = value;
                    Some(2)
                } else {
                    self.registers[call] = Value::Nil;
                    Some(1)
                }
            }
            _ => None,
        }
    }

    #[inline(never)]
    pub(super) fn try_fast_string(&mut self, id: u64, call: usize, count: usize) -> Option<usize> {
        if !matches!(
            (id, count),
            (strings::STR_LEN, 1) | (strings::STR_BYTE, 1 | 2)
        ) || !self.sort_fast_context()
        {
            return None;
        }
        let Value::String(source) = self.registers[call + 1] else {
            return None;
        };
        let bytes = self.strings.bytes.get(source.0)?;
        let number = if id == strings::STR_LEN {
            bytes.len() as f64
        } else {
            let offset = if count == 1 {
                0
            } else {
                let Value::Number(index) = self.registers[call + 2] else {
                    return None;
                };
                (strings::relative(lua_integer(index), bytes.len()) as usize).wrapping_sub(1)
            };
            let Some(&byte) = bytes.get(offset) else {
                return Some(0);
            };
            f64::from(byte)
        };
        self.registers[call] = Value::Number(number);
        Some(1)
    }

    #[inline(never)]
    pub(super) fn try_fast_find_byte(&mut self, call: usize, count: usize) -> Option<usize> {
        // Let ordinary dispatch reserve the native argument window if it needs growth.
        if !(2..=4).contains(&count) || self.registers.capacity() - self.registers.len() <= count {
            return None;
        }
        let (Value::String(source), Value::String(pattern)) =
            (self.registers[call + 1], self.registers[call + 2])
        else {
            return None;
        };
        let [byte] = self.string_bytes(pattern)? else {
            return None;
        };
        if (!self.argument(call, count, 3).is_truthy() && crate::pattern::has_magic(&[*byte]))
            || !self.sort_fast_context()
        {
            return None;
        }
        let raw_start = match self.argument(call, count, 2) {
            Value::Nil => 1,
            Value::Number(index) => lua_integer(index),
            _ => return None,
        };
        let source = self.string_bytes(source)?;
        let start = strings::find_start(raw_start, source.len());
        if let Some(offset) = crate::pattern::find_byte(&source[start..], *byte) {
            let position = Value::Number((start + offset + 1) as f64);
            self.registers[call] = position;
            self.registers[call + 1] = position;
            Some(2)
        } else {
            self.registers[call] = Value::Nil;
            Some(1)
        }
    }

    #[inline(never)]
    pub(super) fn try_fast_char(&mut self, call: usize, count: usize) -> Option<usize> {
        // Preserve the allocation behavior of reserving and taking scratch storage.
        if self.buffers.len() == self.buffers.capacity()
            || self.buffers.last()?.capacity() < count
            || !self.sort_fast_context()
        {
            return None;
        }
        let id = if count == 0 {
            self.strings.find(b"")?
        } else {
            let Value::Number(number) = self.registers[call + 1] else {
                return None;
            };
            self.strings.find(&[strings::char_byte(number)?])?
        };
        self.strings.bytes.preserve_new_reference(id.0);
        self.registers[call] = Value::String(id);
        Some(1)
    }

    #[inline(never)]
    pub(super) fn try_fast_repeat(&mut self, call: usize, repeat: f64) -> Option<usize> {
        let Value::String(source) = self.registers[call + 1] else {
            return None;
        };
        let repeat = lua_integer(repeat) as i32;
        if repeat > 1 || !self.sort_fast_context() || !self.strings.bytes.contains(source.0) {
            return None;
        }
        let result = if repeat == 1 {
            source
        } else {
            self.strings.find(b"")?
        };
        self.strings.bytes.preserve_new_reference(result.0);
        self.registers[call] = Value::String(result);
        Some(1)
    }

    #[inline(never)]
    pub(super) fn try_fast_whole_substring(&mut self, call: usize) -> Option<usize> {
        let Value::String(source) = self.registers[call + 1] else {
            return None;
        };
        if !self.sort_fast_context() || !self.strings.bytes.contains(source.0) {
            return None;
        }
        self.strings.bytes.preserve_new_reference(source.0);
        self.registers[call] = Value::String(source);
        Some(1)
    }

    /// Derive the range of a plain unpack without coercing strings or
    /// changing the error path. The ordinary call handles every rejected case.
    fn unpack_range(&self, call: usize, count: usize) -> Option<(TableId, i64, usize)> {
        let Value::Table(id) = self.registers[call + 1] else {
            return None;
        };
        let table = self.tables.get(id.0)?;
        let start = if count < 2 || self.registers[call + 2] == Value::Nil {
            1
        } else if let Value::Number(number) = self.registers[call + 2] {
            lua_integer(number) as i32
        } else {
            return None;
        };
        let end = if count < 3 || self.registers[call + 3] == Value::Nil {
            table.len() as i32
        } else if let Value::Number(number) = self.registers[call + 3] {
            lua_integer(number) as i32
        } else {
            return None;
        };
        let results = (i64::from(end) - i64::from(start) + 1).max(0);
        (results <= limits::MAX_CSTACK.saturating_sub(count) as i64).then_some((
            id,
            i64::from(start),
            results as usize,
        ))
    }

    fn unpack_fixed_results(
        &mut self,
        id: TableId,
        start: i64,
        results: usize,
        destination: usize,
        wanted: usize,
    ) -> bool {
        if destination + wanted > self.registers.len() {
            return false;
        }
        let results = results.min(wanted);
        let slots = &mut self.registers[destination..destination + wanted];
        let table = &self.tables[slot_index(id.0)];
        if results != 0 {
            if let Some(values) = table.array_slice(start, start + results as i64 - 1) {
                slots[..results].copy_from_slice(values);
            } else {
                for (offset, value) in slots[..results].iter_mut().enumerate() {
                    *value = table.get_integer(start + offset as i64);
                }
            }
        }
        slots[results..].fill(Value::Nil);
        self.top = destination + wanted;
        true
    }

    // A fixed or open consumer can avoid pushing a native frame for `unpack`.
    // Keep the normal builtin whenever its arguments, observers, or capacity
    // require full C-call behavior.
    #[inline(never)]
    pub(super) fn try_inline_unpack(
        &mut self,
        call: usize,
        instruction: Instruction,
        prototype: &Prototype,
        base: usize,
        pc: &mut usize,
        error_line: &mut u32,
    ) -> bool {
        use crate::bytecode::{OPEN_ARGS, Op};
        if !(1..=3).contains(&instruction.b)
            || prototype.debug.native.is_some()
            || self.frames.len() == self.frames.capacity()
            || self.frames.len() + 1 >= usize::from(self.call_slots)
            || !self.registers.memory().uses_global_allocator()
            || !self.loads.is_empty()
            || !self.sort_fast_context()
        {
            return false;
        }
        let Some(pause_idle) = self.scalar_call_checkpoint() else {
            return false;
        };
        let Some((id, start, results)) = self.unpack_range(call, usize::from(instruction.b)) else {
            return false;
        };
        let dirty = call..call + results.max(1);
        if self.open_upvalues.iter().any(|&id| {
            matches!(self.upvalues[id as usize], Cell::Open(thread, slot)
                if thread == self.thread && dirty.contains(&slot))
        }) {
            return false;
        }

        if instruction.c != OPEN {
            if !self.unpack_fixed_results(id, start, results, call, instruction.c as usize) {
                return false;
            }
        } else {
            let Some(next) = prototype.code().get(*pc).copied() else {
                return false;
            };
            let destination = base + usize::from(next.a);
            let dead = |live: &[u64; 4], first: usize, end: usize| {
                (first.max(base)..end.min(base + usize::from(prototype.registers))).all(|slot| {
                    let register = slot - base;
                    live[register / 64] & (1u64 << (register % 64)) == 0
                })
            };
            if next.op == Op::Call
                && next.b == OPEN_ARGS
                && next.c != OPEN
                && destination + 2 == call
                && self.registers[destination] == Value::Native(7)
                && {
                    let live = prototype
                        .gc_maps
                        .mask((prototype.instructions.live_at(*pc) >> 16) as usize);
                    dead(
                        &live,
                        (destination + next.c as usize).max(call),
                        call + results,
                    )
                }
            {
                let wanted = next.c as usize;
                let selected = match self.registers[destination + 1] {
                    Value::String(id)
                        if self
                            .string_bytes(id)
                            .is_some_and(|s| s.first() == Some(&b'#')) =>
                    {
                        if destination + wanted > self.registers.len() {
                            return false;
                        }
                        if wanted != 0 {
                            self.registers[destination] = Value::Number(results as f64);
                            self.registers[destination + 1..destination + wanted].fill(Value::Nil);
                        }
                        self.top = destination + wanted;
                        true
                    }
                    Value::Number(number) => {
                        let Some(offset) =
                            native::select_start(lua_integer(number) as i32, results)
                        else {
                            return false;
                        };
                        self.unpack_fixed_results(
                            id,
                            start + offset as i64,
                            results - offset,
                            destination,
                            wanted,
                        )
                    }
                    _ => false,
                };
                if !selected {
                    return false;
                }
            } else if pause_idle
                && next.op == Op::SetList
                && next.b == OPEN_ARGS
                && next.c == 1
                && destination + 1 == call
                && results != 0
                && prototype.metadata().get(*pc + 1).is_some_and(|following| {
                    // SETLIST does not itself change the compiler's live map.
                    // The next instruction records the retired list temporaries.
                    let after = &prototype.gc_maps.mask(following.gc_live as u16 as usize);
                    dead(after, call, call + results)
                })
                && let Value::Table(target) = self.registers[destination]
                && target != id
                && self.tables.contains(target.0)
            {
                let (source, target) = self
                    .tables
                    .distinct_slots_mut(slot_index(id.0), slot_index(target.0));
                let Some(values) = source.array_slice(start, start + results as i64 - 1) else {
                    return false;
                };
                if !target.share_open_list_sequence(values) {
                    return false;
                }
                let frame_end = base + usize::from(prototype.registers);
                self.top = (call + results).min(frame_end);
                if call + results > frame_end && self.registers.len() > frame_end {
                    self.truncate_registers(frame_end);
                }
            } else {
                let end = call + results;
                if end > self.registers.capacity() {
                    return false;
                }
                if end > self.registers.len() {
                    self.registers.extend_fill_within_capacity(end, Value::Nil);
                }
                if results != 0 {
                    let slots = &mut self.registers[call..end];
                    let table = &self.tables[slot_index(id.0)];
                    if let Some(values) = table.array_slice(start, start + results as i64 - 1) {
                        slots.copy_from_slice(values);
                    } else {
                        for (offset, value) in slots.iter_mut().enumerate() {
                            *value = table.get_integer(start + offset as i64);
                        }
                    }
                }
                self.top = end;
                self.gc.pending = false;
                return true;
            }
            *error_line = prototype.instruction_line(*pc);
            *pc += 1;
            self.frames.last_mut().expect("Lua caller").pc = *pc as u32;
        }
        self.gc.pending = false;
        true
    }

    #[inline(never)]
    pub(super) fn try_fast_math(&mut self, id: u64, call: usize, count: usize) -> Option<usize> {
        if count == 0 || !self.sort_fast_context() {
            return None;
        }
        let Value::Number(mut result) = self.registers[call + 1] else {
            return None;
        };
        if matches!(id, math::MATH_MIN | math::MATH_MAX) {
            for &value in self.registers.get(call + 2..call + 1 + count)? {
                let Value::Number(number) = value else {
                    return None;
                };
                if if id == math::MATH_MIN {
                    number < result
                } else {
                    number > result
                } {
                    result = number;
                }
            }
        } else {
            result = Self::math_unary(id, result)?;
        }
        self.registers[call] = Value::Number(result);
        Some(1)
    }

    #[inline(never)]
    pub(super) fn try_fast_binary_math(
        &mut self,
        id: u64,
        call: usize,
        count: usize,
    ) -> Option<usize> {
        if count < 2 || !self.sort_fast_context() {
            return None;
        }
        let (Value::Number(left), Value::Number(right)) =
            (self.registers[call + 1], self.registers[call + 2])
        else {
            return None;
        };
        self.registers[call] = Value::Number(Self::math_binary(id, left, right));
        Some(1)
    }
}

#[cfg(test)]
#[test]
fn joined_literal_return_does_not_materialize_a_dead_source() {
    let mut vm = Vm::new();
    vm.reserve_registers(128).unwrap();
    vm.reserve_frames(8).unwrap();
    vm.gc_control(GcOperation::Stop).unwrap();
    let program = crate::compile(
        br#"
        local prefix='return [=[\n'
        local body='joined-literal-body-42'
        local suffix=']=]'
        local function keep() return body end
        local result=loadstring(prefix..body..suffix)()
        assert(result==keep())
        return 42
    "#,
    )
    .unwrap();
    let source = b"return [=[\njoined-literal-body-42]=]";
    assert!(vm.strings.find(source).is_none());
    assert_eq!(vm.execute(&program).unwrap(), &[Value::Number(42.)]);
    assert!(
        vm.strings.find(source).is_none(),
        "the joined source should never be interned"
    );
    // An instruction budget forces ordinary dispatch and materializes it.
    vm.set_instruction_limit(Some(u64::MAX));
    assert_eq!(vm.execute(&program).unwrap(), &[Value::Number(42.)]);
    assert!(vm.strings.find(source).is_some());
}

#[cfg(test)]
#[test]
fn long_literal_segments_keep_the_exact_middle_bytes() {
    use crate::compiler::{Literal, scan_literal_return};
    for (open, close) in [
        (b"return [[\n".as_slice(), b"]]".as_slice()),
        (b"  return[=[\n", b"]=]  "),
        (b"return [==[\n", b"]==]"),
    ] {
        for body in [
            b"".as_slice(),
            b"\n",
            b"a\0b",
            b"\r",
            b"]",
            b"]=",
            b"]==",
            b"]]x",
            b"z]=]x",
            b"z]==]x",
            b"foo\nbar",
        ] {
            if whole_long_literal_body(open, body, close) {
                let source = [open, body, close].concat();
                let (Literal::String(text), _, _) = scan_literal_return(&source).unwrap().unwrap()
                else {
                    panic!("expected exact string literal")
                };
                assert_eq!(text.bytes(&source), body);
            }
        }
    }
    assert!(!whole_long_literal_body(b"return [[\n", b"]", b"]]"));
    assert!(!whole_long_literal_body(b"return [[\n", b"[[nested", b"]]"));
    assert!(!whole_long_literal_body(b"return [=[\n", b"]=", b"]=]"));
    assert!(!whole_long_literal_body(b"return [==[\n", b"]==", b"]==]"));
    assert!(!whole_long_literal_body(b"return [[\n", b"a\rb", b"]]"));
    assert!(!whole_long_literal_body(b"return [[", b"\n", b"]]"));
    assert!(whole_long_literal_body(b"return [==[\n", b"\na]b", b"]==]"));
}

#[cfg(test)]
#[test]
fn unpack_consumers_preserve_bounds_results_and_independent_tables() {
    let source = br#"
local items = {}
for i = 1, 2048 do items[i] = i end
assert(select('#', unpack(items)) == 2048)
assert(select(-1, unpack(items)) == 2048)
assert(select(2048, unpack(items)) == 2048)
local first, second = unpack(items)
assert(first == 1 and second == 2)
local a, b, c = unpack(items, 2048, 2048)
assert(a == 2048 and b == nil and c == nil)
local copy = { unpack(items) }
assert(#copy == 2048 and copy[2048] == 2048)
copy[1] = 44
assert(copy[1] == 44 and items[1] == 1)
assert(not pcall(unpack, items, 1, 9000))
assert(not pcall(function() return select(0, unpack(items)) end))
local absent = { unpack(items, 3, 2) }
assert(next(absent) == nil)
local text = { "one", false, "three" }
local duplicate = { unpack(text) }
assert(duplicate[1] == "one" and duplicate[2] == false and duplicate[3] == "three")
return #items, #copy
"#;
    let mut vm = crate::Vm::new();
    assert_eq!(
        vm.execute(&crate::compile(source).unwrap()).unwrap(),
        &[crate::Value::Number(2048.0), crate::Value::Number(2048.0)]
    );
}
