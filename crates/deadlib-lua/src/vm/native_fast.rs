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
        // This immediate builtin contributes no C boundary of its own.
        let depth = usize::from(self.native_calls_for(self.thread, self.frames.len()));
        if prototype.code().get(*pc).is_some_and(|next| {
            next.op == Op::Call
                && next.a == instruction.a
                && next.b == 0
                && matches!(next.c, 1 | OPEN)
        }) && self.try_return_source_literal(call, source, depth)
        {
            *error_line = prototype.instruction_line(*pc);
            *pc += 1;
            self.frames.last_mut().expect("Lua caller").pc = *pc as u32;
            return Ok(SourceLoad::Ready);
        }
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
        if bytes.len() >= 256
            || !bytes.trim_ascii_start().starts_with(b"local")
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
        let live = &prototype.gc_maps[(prototype.metadata()[final_pc].gc_live >> 16) as usize];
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

    fn try_return_source_literal(&mut self, call: usize, source: StringId, depth: usize) -> bool {
        use crate::{
            bytecode::Constant,
            compiler::{Literal, scan_literal_return},
        };

        let bytes = &self.strings.bytes[slot_index(source.0)];
        if bytes.len() >= 128
            || depth > 96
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
    ) -> bool {
        let value = self.registers[call + 1];
        if !value.is_truthy()
            || self.frames.len() == self.frames.capacity()
            || self.frames.len() + 1 >= usize::from(self.call_slots)
            || (!checkpoint_ready && !(self.sort_fast_context() && self.sort_gc_ready()))
        {
            return false;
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
                && let Value::Table(id) = self.registers[call + 1] =>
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

    #[inline(never)]
    pub(super) fn try_fast_select(&mut self, call: usize, count: usize) -> Option<usize> {
        if count == 0 || !self.sort_fast_context() {
            return None;
        }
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
