//! Compact register-resident unhooked dispatch loop and monitored fallback.
//!
//! Ordinary unhooked, unbudgeted Lua execution runs in [`Vm::run_unhooked`],
//! keeping hot opcodes compact and register-resident while outlining cold
//! specializations and deferring source-line decoding to error paths.
//! Hooked, budgeted, or host-API-nested execution seamlessly switches to
//! [`Vm::run_monitored`], which preserves full hook and instruction-budget
//! observation.
use super::*;
use crate::bytecode::{Instruction, NUMERIC_WHILE, RK};

pub(super) struct RunCaches {
    numeric_call: numeric_leaf::Cache,
    return_argument: return_argument::Cache,
    radix: radix_selector::Cache,
    forwarding: forwarding::Cache,
    table_literal: table_literals::Cache,
    triplet_sites: fresh_triplet::Sites,
    literal_delimiters: native_fast::LiteralDelimiters,
    reduction_retry: Option<reductions::Retry>,
    deferred_literal: Option<fresh_triplet::Pending>,
    resume_hints: threads::inline_resume::ResumeHints,
}

impl Default for RunCaches {
    fn default() -> Self {
        Self {
            numeric_call: numeric_leaf::Cache::default(),
            return_argument: return_argument::Cache::default(),
            radix: radix_selector::Cache::default(),
            forwarding: forwarding::Cache::default(),
            table_literal: table_literals::Cache::default(),
            triplet_sites: fresh_triplet::Sites::default(),
            literal_delimiters: native_fast::LiteralDelimiters::default(),
            reduction_retry: None,
            deferred_literal: None,
            resume_hints: threads::inline_resume::ResumeHints::default(),
        }
    }
}

impl RunCaches {
    #[inline(always)]
    fn for_loop_stop(&self, frame_index: usize) -> usize {
        match &self.reduction_retry {
            Some(retry) if retry.frame == frame_index => retry.pc,
            _ => usize::MAX,
        }
    }
}

enum StepAction {
    Continue,
    SwitchFrame,
    Done(usize),
}

impl Vm {
    pub(super) fn run(&mut self, error_line: &mut u32) -> Result<usize, Error> {
        let mut held: Option<ProgramOwner> = None;
        let mut held_program = usize::MAX;
        let mut caches = RunCaches::default();
        loop {
            if self.sort_fast_context()
                && let Some(count) =
                    self.run_unhooked(&mut held, &mut held_program, &mut caches, error_line)?
            {
                return Ok(count);
            }
            if let Some(count) =
                self.run_monitored(&mut held, &mut held_program, &mut caches, error_line)?
            {
                return Ok(count);
            }
        }
    }

    #[cold]
    #[inline(never)]
    fn fail_at_pc(
        &mut self,
        frame_index: usize,
        prototype: &Prototype,
        op_pc: usize,
        error_line: &mut u32,
        error: Error,
    ) -> Error {
        self.frames[frame_index].pc = (op_pc + 1) as u32;
        *error_line = self.resolve_error_line(prototype, op_pc);
        error
    }

    #[cold]
    #[inline(never)]
    fn resolve_error_line(&self, prototype: &Prototype, pc: usize) -> u32 {
        prototype
            .instructions
            .line_at(pc)
            .wrapping_add(prototype.adjust_line(0))
    }

    #[cold]
    #[inline(never)]
    fn resolve_caller_error_line(&self, frame_index: usize) -> Option<u32> {
        for index in (0..=frame_index).rev() {
            let frame = self.frames[index];
            if let FrameKind::Lua(function) = frame.function() {
                let closure = &self.functions[slot_index(function.0)];
                let prototype = &self.programs[closure.program].data.prototypes[closure.prototype];
                return Some(self.resolve_error_line(prototype, (frame.pc as usize).saturating_sub(1)));
            }
        }
        None
    }

    #[cold]
    #[inline(never)]
    fn refresh_held_program(
        &self,
        program_index: usize,
        held: &mut Option<ProgramOwner>,
        held_program: &mut usize,
    ) {
        let current = &self.programs[program_index].data;
        if !held
            .as_ref()
            .is_some_and(|data| crate::memory::Shared::ptr_eq(data, current))
        {
            *held = Some(current.clone());
        }
        *held_program = program_index;
    }

    #[inline(never)]
    fn exec_native_unhooked(
        &mut self,
        frame_index: usize,
        frame: Frame,
        id: u64,
        error_line: &mut u32,
    ) -> Result<Option<usize>, Error> {
        let id = self.body_code(self.thread, frame_index).unwrap_or(id);
        let previous = self.active_native.replace(frame_index);
        let result = if matches!(id, threads::CO_RESUME | threads::CO_YIELD) {
            self.coroutine_step(id, frame)
        } else {
            self.step_native(id, frame)
        }
        .map_err(|error| self.attach_error_value(error, 1));
        self.active_native = previous;
        if let Some(line) = self.sort_line.take() {
            *error_line = line;
        } else if result.is_err()
            && (id != tables::TAB_SORT || *error_line == 0)
            && frame_index > 0
            && let Some(line) = self.resolve_caller_error_line(frame_index - 1)
        {
            *error_line = line;
        }
        if let Some(count) = result? {
            return Ok(Some(count));
        }
        if self.suspend_native_body(frame_index) {
            return Ok(Some(0));
        }
        if let Some(count) = self.apply_transition(error_line)? {
            return Ok(Some(count));
        }
        Ok(None)
    }

    #[cold]
    #[inline(never)]
    fn exec_table_search_unhooked(
        &mut self,
        frame_index: usize,
        function: FunctionId,
        prototype: &Prototype,
        base: usize,
        entry_pc: u32,
        error_line: &mut u32,
    ) -> Result<Option<Option<usize>>, Error> {
        let Some((return_pc, value)) = self.try_table_search(function, prototype, base) else {
            return Ok(None);
        };
        self.frames[frame_index].pc = (return_pc + 1) as u32;
        self.registers[base] = value;
        let frame = Frame {
            pc: entry_pc,
            ..self.frames[frame_index]
        };
        match self.return_frame(frame, base, 1) {
            Ok(done) => Ok(Some(done)),
            Err(error) => {
                *error_line = self.resolve_error_line(prototype, return_pc);
                Err(error)
            }
        }
    }

    #[cold]
    #[inline(never)]
    fn consume_deferred_literal(
        &mut self,
        caches: &mut RunCaches,
        base: usize,
        frame_index: usize,
        pc: &mut usize,
        prototype: &Prototype,
        error_line: &mut u32,
    ) -> Result<bool, Error> {
        let Some(literal) = caches.deferred_literal.take() else {
            return Ok(false);
        };
        let op_pc = *pc - 1;
        let table_slot = base + usize::from(literal.register);
        if literal.end == op_pc {
            match self.write_inlined_triplet(table_slot) {
                Ok(true) => {
                    *pc += 1;
                    self.frames[frame_index].pc = *pc as u32;
                    self.top = table_slot - 3;
                    return Ok(true);
                }
                Ok(false) => {}
                Err(error) => {
                    return Err(self.fail_at_pc(frame_index, prototype, op_pc, error_line, error));
                }
            }
        }
        match self.try_table_with_capacity(3, 0) {
            Ok(id) => {
                self.registers[table_slot] = Value::Table(id);
                Ok(false)
            }
            Err(error) => Err(self.fail_at_pc(frame_index, prototype, op_pc, error_line, error)),
        }
    }

    /// Compact register-resident dispatch loop for unhooked, unbudgeted Lua.
    #[inline(never)]
    #[allow(unsafe_code)]
    fn run_unhooked(
        &mut self,
        held: &mut Option<ProgramOwner>,
        held_program: &mut usize,
        caches: &mut RunCaches,
        error_line: &mut u32,
    ) -> Result<Option<usize>, Error> {
        'frames: loop {
            if !self.sort_fast_context() {
                return Ok(None);
            }
            self.maybe_gc()?;
            let frame_index = self.frames.len() - 1;
            // SAFETY: `frame_index = frames.len() - 1` is always in bounds.
            let frame = unsafe { *self.frames.get_unchecked(frame_index) };
            let function = match frame.function() {
                FrameKind::Native(id) => {
                    if let Some(count) =
                        self.exec_native_unhooked(frame_index, frame, id, error_line)?
                    {
                        return Ok(Some(count));
                    }
                    continue 'frames;
                }
                FrameKind::Lua(id) => id,
            };
            // SAFETY: active frame's closure and its program/env are GC-rooted.
            let (program_index, proto_index, env) = unsafe {
                let closure = self.functions.get_live_unchecked(slot_index(function.0));
                (closure.program, closure.prototype, closure.env)
            };
            let env_slot = slot_index(env.0);
            if program_index != *held_program {
                self.refresh_held_program(program_index, held, held_program);
            }
            // SAFETY: `refresh_held_program` guarantees `held` is `Some`.
            let data = unsafe { held.as_ref().unwrap_unchecked() };
            // SAFETY: verified closure prototype index is in bounds.
            let prototype = unsafe { data.prototypes.get_unchecked(proto_index) };
            let body = &**prototype;
            let code = body.instructions.code();
            let constant_range = prototype.bound_constant_range();
            // SAFETY: `program_index` is live and `constant_range` is verified in bounds.
            let constants_ptr = unsafe {
                self.programs
                    .get_live_unchecked(program_index)
                    .constants
                    .as_ptr()
                    .add(constant_range.start)
            };
            let mut pc = frame.pc as usize;
            let base = frame.base;
            if pc == 0
                && (code.len() == 19 || code.len() == 20)
                && body.params == 1
                && !body.vararg
                && let Some(done) = self.exec_table_search_unhooked(
                    frame_index,
                    function,
                    prototype,
                    base,
                    frame.pc,
                    error_line,
                )?
            {
                if let Some(count) = done {
                    return Ok(Some(count));
                }
                continue 'frames;
            }
            let mut numeric_checkpoint_ready = false;
            let mut ignored_numeric_while = usize::MAX;
            let mut stop_for_loop = caches.for_loop_stop(frame_index);
            let mut has_deferred_literal = false;
            loop {
                // SAFETY: compiler-verified bytecode keeps `pc < code.len()`.
                let i = unsafe { *code.get_unchecked(pc) };
                pc += 1;
                let a = base + usize::from(i.a);
                match i.op {
                    Op::Move if i.c != OPEN => unsafe {
                        *self.registers.get_unchecked_mut(a) =
                            *self.registers.get_unchecked(base + usize::from(i.b));
                    },
                    Op::Load => {
                        if i.b == 0 {
                            // SAFETY: verified register and constant indices.
                            unsafe {
                                *self.registers.get_unchecked_mut(a) =
                                    *constants_ptr.add(i.c as usize);
                            }
                        }
                    }
                    Op::GetGlobal => {
                        // SAFETY: verified constant, live env table, verified destination register.
                        let (key, value, has_mt) = unsafe {
                            let key = *constants_ptr.add(i.c as usize);
                            let table = self.tables.get_live_unchecked(env_slot);
                            let value = match key {
                                Value::String(id) => {
                                    let slot = slot_index(id.0) & (simple::FIELD_HINTS - 1);
                                    table.get_string_cached(id, &mut self.field_hints[slot][0])
                                }
                                _ => table.get(key),
                            };
                            (key, value, table.metatable().is_some())
                        };
                        if value != Value::Nil || !has_mt {
                            unsafe { *self.registers.get_unchecked_mut(a) = value };
                        } else {
                            if has_deferred_literal {
                                has_deferred_literal = false;
                                if self.consume_deferred_literal(
                                    caches, base, frame_index, &mut pc, prototype, error_line,
                                )? {
                                    continue;
                                }
                            }
                            if self.exec_get_global_slow(
                                frame_index,
                                pc,
                                env,
                                key,
                                a,
                                prototype,
                                error_line,
                            )? {
                                continue 'frames;
                            }
                            numeric_checkpoint_ready = false;
                        }
                    }
                    Op::SetGlobal => {
                        // SAFETY: verified constant, destination register, and live env table.
                        let (key, value, written) = unsafe {
                            let key = *constants_ptr.add(i.c as usize);
                            let value = *self.registers.get_unchecked(a);
                            let written = if let Value::String(name) = key {
                                let slot = slot_index(name.0) & (simple::FIELD_HINTS - 1);
                                let can_change = self.gc_can_change_field_liveness();
                                self.tables
                                    .get_live_unchecked_mut(env_slot)
                                    .set_cached_global_scalar(
                                        name,
                                        value,
                                        &mut self.field_hints[slot][0],
                                        can_change,
                                    )
                            } else {
                                false
                            };
                            (key, value, written)
                        };
                        if !written {
                            if has_deferred_literal {
                                has_deferred_literal = false;
                                if self.consume_deferred_literal(
                                    caches, base, frame_index, &mut pc, prototype, error_line,
                                )? {
                                    continue;
                                }
                            }
                            if self.exec_set_global_slow(
                                frame_index,
                                pc,
                                env,
                                key,
                                value,
                                prototype,
                                error_line,
                            )? {
                                continue 'frames;
                            }
                            numeric_checkpoint_ready = false;
                        }
                    }
                    Op::GetTable => {
                        // SAFETY: verified operand registers/constants and live GC table.
                        let (target, key) = unsafe {
                            let target = *self.registers.get_unchecked(base + usize::from(i.b));
                            let key = if i.c < RK {
                                *self.registers.get_unchecked(base + i.c as usize)
                            } else {
                                *constants_ptr.add((i.c - RK) as usize)
                            };
                            (target, key)
                        };
                        if let Value::Table(id) = target {
                            let (value, has_mt) = unsafe {
                                let table = self.tables.get_live_unchecked(slot_index(id.0));
                                let value = match key {
                                    Value::String(sid) => {
                                        let slot = slot_index(sid.0) & (simple::FIELD_HINTS - 1);
                                        table.get_string_cached(sid, &mut self.field_hints[slot][0])
                                    }
                                    _ => table.get(key),
                                };
                                (value, table.metatable().is_some())
                            };
                            if value != Value::Nil || !has_mt {
                                unsafe { *self.registers.get_unchecked_mut(a) = value };
                                continue;
                            }
                        }
                        if has_deferred_literal {
                            has_deferred_literal = false;
                            if self.consume_deferred_literal(
                                caches, base, frame_index, &mut pc, prototype, error_line,
                            )? {
                                continue;
                            }
                        }
                        if self.exec_get_table_slow(
                            frame_index,
                            pc,
                            target,
                            key,
                            a,
                            prototype,
                            error_line,
                        )? {
                            continue 'frames;
                        }
                        numeric_checkpoint_ready = false;
                    }
                    Op::SetTable => {
                        let (target, key, value) = unsafe {
                            let target = *self.registers.get_unchecked(a);
                            let kb = u32::from(i.b);
                            let key = if kb < RK {
                                *self.registers.get_unchecked(base + kb as usize)
                            } else {
                                *constants_ptr.add((kb - RK) as usize)
                            };
                            let value = if i.c < RK {
                                *self.registers.get_unchecked(base + i.c as usize)
                            } else {
                                *constants_ptr.add((i.c - RK) as usize)
                            };
                            (target, key, value)
                        };
                        let written = if !self.gc.pending
                            && let Value::Table(id) = target
                        {
                            unsafe {
                                let can_change = self.gc_can_change_field_liveness();
                                let table = self.tables.get_live_unchecked_mut(slot_index(id.0));
                                match key {
                                    Value::String(name) => {
                                        let slot = slot_index(name.0) & (simple::FIELD_HINTS - 1);
                                        table.set_string_scalar_in_place(
                                            name,
                                            value,
                                            &mut self.field_hints[slot][0],
                                            can_change,
                                        )
                                    }
                                    _ if table.metatable().is_none() => {
                                        table.set_array_scalar_in_place(key, value)
                                    }
                                    _ => false,
                                }
                            }
                        } else {
                            false
                        };
                        if !written {
                            if has_deferred_literal {
                                has_deferred_literal = false;
                                if self.consume_deferred_literal(
                                    caches, base, frame_index, &mut pc, prototype, error_line,
                                )? {
                                    continue;
                                }
                            }
                            if self.exec_set_table_slow(
                                frame_index,
                                pc,
                                target,
                                key,
                                value,
                                prototype,
                                error_line,
                            )? {
                                continue 'frames;
                            }
                            numeric_checkpoint_ready = false;
                        }
                    }
                    Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Mod | Op::Pow => {
                        let (left, right) = unsafe {
                            let kb = u32::from(i.b);
                            let left = if kb < RK {
                                *self.registers.get_unchecked(base + kb as usize)
                            } else {
                                *constants_ptr.add((kb - RK) as usize)
                            };
                            let right = if i.c < RK {
                                *self.registers.get_unchecked(base + i.c as usize)
                            } else {
                                *constants_ptr.add((i.c - RK) as usize)
                            };
                            (left, right)
                        };
                        if let (Value::Number(x), Value::Number(y)) = (left, right) {
                            unsafe {
                                *self.registers.get_unchecked_mut(a) =
                                    Value::Number(Self::number_op(i.op, x, y));
                            }
                        } else {
                            if has_deferred_literal {
                                has_deferred_literal = false;
                                if self.consume_deferred_literal(
                                    caches, base, frame_index, &mut pc, prototype, error_line,
                                )? {
                                    continue;
                                }
                            }
                            if self.exec_arith_slow(
                                frame_index,
                                pc,
                                i.op,
                                left,
                                right,
                                a,
                                prototype,
                                error_line,
                            )? {
                                continue 'frames;
                            }
                            numeric_checkpoint_ready = false;
                        }
                    }
                    Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge => {
                        let (left, right) = unsafe {
                            let kb = u32::from(i.b);
                            let left = if kb < RK {
                                *self.registers.get_unchecked(base + kb as usize)
                            } else {
                                *constants_ptr.add((kb - RK) as usize)
                            };
                            let right = if i.c < RK {
                                *self.registers.get_unchecked(base + i.c as usize)
                            } else {
                                *constants_ptr.add((i.c - RK) as usize)
                            };
                            (left, right)
                        };
                        let fast_result = match (left, right) {
                            (Value::Number(x), Value::Number(y)) => Some(match i.op {
                                Op::Eq => x == y,
                                Op::Ne => x != y,
                                Op::Lt => x < y,
                                Op::Le => x <= y,
                                Op::Gt => x > y,
                                _ => x >= y,
                            }),
                            _ if matches!(i.op, Op::Eq | Op::Ne) => {
                                let equal = left == right;
                                let slow_eq = !equal
                                    && match (left, right) {
                                        (Value::Table(t1), Value::Table(t2)) => unsafe {
                                            self.tables
                                                .get_live_unchecked(slot_index(t1.0))
                                                .metatable()
                                                .is_some()
                                                && self
                                                    .tables
                                                    .get_live_unchecked(slot_index(t2.0))
                                                    .metatable()
                                                    .is_some()
                                        },
                                        (Value::Userdata(_), Value::Userdata(_)) => true,
                                        _ => false,
                                    };
                                (!slow_eq).then_some(equal == (i.op == Op::Eq))
                            }
                            _ => None,
                        };
                        let result = if let Some(result) = fast_result {
                            unsafe { *self.registers.get_unchecked_mut(a) = Value::Boolean(result) };
                            result
                        } else {
                            if has_deferred_literal {
                                has_deferred_literal = false;
                                if self.consume_deferred_literal(
                                    caches, base, frame_index, &mut pc, prototype, error_line,
                                )? {
                                    continue;
                                }
                            }
                            if self.exec_compare_slow(
                                frame_index,
                                pc,
                                i.op,
                                left,
                                right,
                                a,
                                prototype,
                                error_line,
                            )? {
                                continue 'frames;
                            }
                            numeric_checkpoint_ready = false;
                            unsafe { self.registers.get_unchecked(a).is_truthy() }
                        };
                        if let Some(&following) = code.get(pc) {
                            match following.op {
                                Op::Bool => {
                                    unsafe {
                                        *self
                                            .registers
                                            .get_unchecked_mut(base + usize::from(following.a)) =
                                            Value::Boolean(result ^ (following.c != 0));
                                    }
                                    pc += 1;
                                }
                                Op::JumpFalse | Op::JumpTrue if following.b == COMPARE_BRANCH => {
                                    if result == (following.op == Op::JumpTrue) {
                                        pc = following.c as usize;
                                    } else {
                                        pc += 1;
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    Op::Neg => {
                        let value = unsafe { *self.registers.get_unchecked(base + usize::from(i.b)) };
                        if let Value::Number(x) = value {
                            unsafe { *self.registers.get_unchecked_mut(a) = Value::Number(-x) };
                        } else {
                            if has_deferred_literal {
                                has_deferred_literal = false;
                                if self.consume_deferred_literal(
                                    caches, base, frame_index, &mut pc, prototype, error_line,
                                )? {
                                    continue;
                                }
                            }
                            if self.exec_arith_slow(
                                frame_index,
                                pc,
                                Op::Neg,
                                value,
                                value,
                                a,
                                prototype,
                                error_line,
                            )? {
                                continue 'frames;
                            }
                            numeric_checkpoint_ready = false;
                        }
                    }
                    Op::Not => unsafe {
                        let v = *self.registers.get_unchecked(base + usize::from(i.b));
                        *self.registers.get_unchecked_mut(a) = Value::Boolean(!v.is_truthy());
                    },
                    Op::Bool => unsafe {
                        let v = *self.registers.get_unchecked(base + usize::from(i.b));
                        *self.registers.get_unchecked_mut(a) = if i.c == 0 {
                            v
                        } else {
                            Value::Boolean(!v.is_truthy())
                        };
                    },
                    Op::Len => {
                        let value = unsafe { *self.registers.get_unchecked(base + usize::from(i.b)) };
                        match value {
                            Value::Table(id) => unsafe {
                                let len = self.tables.get_live_unchecked(slot_index(id.0)).len();
                                *self.registers.get_unchecked_mut(a) = Value::Number(len as f64);
                            },
                            Value::String(id) => unsafe {
                                let len = self
                                    .strings
                                    .bytes
                                    .get_live_unchecked(slot_index(id.0))
                                    .len();
                                *self.registers.get_unchecked_mut(a) = Value::Number(len as f64);
                            },
                            _ => {
                                if has_deferred_literal {
                                    has_deferred_literal = false;
                                    if self.consume_deferred_literal(
                                        caches, base, frame_index, &mut pc, prototype, error_line,
                                    )? {
                                        continue;
                                    }
                                }
                                if self.exec_len_slow(
                                    frame_index,
                                    pc,
                                    value,
                                    a,
                                    prototype,
                                    error_line,
                                )? {
                                    continue 'frames;
                                }
                                numeric_checkpoint_ready = false;
                            }
                        }
                    }
                    Op::GetUpvalue => unsafe {
                        let up_id = *self
                            .functions
                            .get_live_unchecked(slot_index(function.0))
                            .upvalues
                            .get_unchecked(i.c as usize) as usize;
                        let value = match *self.upvalues.get_live_unchecked(up_id) {
                            Cell::Closed(v) => v,
                            Cell::Open(thread, reg) if thread == self.thread => {
                                *self.registers.get_unchecked(reg)
                            }
                            Cell::Open(thread, reg) => {
                                *self
                                    .threads
                                    .get_live_unchecked(slot_index(thread.0))
                                    .registers
                                    .get_unchecked(reg)
                            }
                        };
                        *self.registers.get_unchecked_mut(a) = value;
                    },
                    Op::SetUpvalue => {
                        let value = unsafe { *self.registers.get_unchecked(a) };
                        let up_id = unsafe {
                            *self
                                .functions
                                .get_live_unchecked(slot_index(function.0))
                                .upvalues
                                .get_unchecked(i.c as usize) as usize
                        };
                        let cell = unsafe { self.upvalues.get_live_unchecked(up_id) };
                        if matches!(
                            value,
                            Value::Nil
                                | Value::Boolean(_)
                                | Value::Number(_)
                                | Value::LightUserdata(_)
                        ) && let Cell::Open(thread, reg) = *cell
                            && thread == self.thread
                        {
                            unsafe { *self.registers.get_unchecked_mut(reg) = value };
                        } else {
                            if has_deferred_literal {
                                has_deferred_literal = false;
                                if self.consume_deferred_literal(
                                    caches, base, frame_index, &mut pc, prototype, error_line,
                                )? {
                                    continue;
                                }
                            }
                            self.exec_set_upvalue_slow(
                                frame_index,
                                pc,
                                up_id,
                                value,
                                prototype,
                                error_line,
                            )?;
                            numeric_checkpoint_ready = false;
                        }
                    }
                    Op::Close => {
                        if a < self.open_upvalue_limit {
                            if has_deferred_literal {
                                has_deferred_literal = false;
                                if self.consume_deferred_literal(
                                    caches, base, frame_index, &mut pc, prototype, error_line,
                                )? {
                                    continue;
                                }
                            }
                            self.close_upvalues(a);
                            numeric_checkpoint_ready = false;
                        }
                    }
                    Op::Jump => {
                        if i.b == NUMERIC_WHILE && ignored_numeric_while != pc - 1 {
                            if has_deferred_literal {
                                has_deferred_literal = false;
                                if self.consume_deferred_literal(
                                    caches, base, frame_index, &mut pc, prototype, error_line,
                                )? {
                                    continue;
                                }
                            }
                            if !self.exec_numeric_while(
                                frame_index,
                                code,
                                i.c as usize,
                                pc - 1,
                                base,
                                program_index,
                                proto_index,
                            ) {
                                ignored_numeric_while = pc - 1;
                            }
                            numeric_checkpoint_ready = false;
                        }
                        pc = i.c as usize;
                    }
                    Op::JumpFalse => {
                        if !unsafe { self.registers.get_unchecked(a).is_truthy() } {
                            pc = i.c as usize;
                        }
                    }
                    Op::JumpTrue => {
                        if unsafe { self.registers.get_unchecked(a).is_truthy() } {
                            pc = i.c as usize;
                        }
                    }
                    Op::ForLoop => {
                        if stop_for_loop == pc - 1 {
                            if has_deferred_literal {
                                has_deferred_literal = false;
                                if self.consume_deferred_literal(
                                    caches, base, frame_index, &mut pc, prototype, error_line,
                                )? {
                                    continue;
                                }
                            }
                            stop_for_loop = self.exec_retry_for_loop(
                                caches,
                                frame_index,
                                pc,
                                base,
                                usize::from(i.a),
                                prototype,
                                program_index,
                                proto_index,
                            );
                            numeric_checkpoint_ready = false;
                        }
                        let (index, limit, step) = unsafe {
                            (
                                *self.registers.get_unchecked(a),
                                *self.registers.get_unchecked(a + 1),
                                *self.registers.get_unchecked(a + 2),
                            )
                        };
                        if let (Value::Number(index), Value::Number(limit), Value::Number(step)) =
                            (index, limit, step)
                        {
                            let next = index + step;
                            if if step > 0.0 {
                                next <= limit
                            } else {
                                next >= limit
                            } {
                                unsafe {
                                    *self.registers.get_unchecked_mut(a) = Value::Number(next);
                                    *self.registers.get_unchecked_mut(a + 3) = Value::Number(next);
                                }
                                pc = i.c as usize;
                            }
                        } else {
                            return Err(self.fail_at_pc(
                                frame_index,
                                prototype,
                                pc - 1,
                                error_line,
                                Error::new(ErrorKind::Runtime, 0, "invalid numeric for state"),
                            ));
                        }
                    }
                    Op::Vararg => {
                        if has_deferred_literal {
                            has_deferred_literal = false;
                            if self.consume_deferred_literal(
                                caches, base, frame_index, &mut pc, prototype, error_line,
                            )? {
                                continue;
                            }
                        }
                        let f = unsafe { *self.frames.get_unchecked(frame_index) };
                        let argc = f.vararg_count as usize;
                        let vararg_start = f.vararg_start;
                        let wanted = if i.c == OPEN { argc } else { i.c as usize };
                        let copied = wanted.min(argc);
                        let end = a + wanted;
                        if end > self.registers.len() {
                            self.resize_registers(end);
                        }
                        if copied != 0 {
                            self.registers
                                .copy_within(vararg_start..vararg_start + copied, a);
                        }
                        if copied < wanted {
                            self.registers[a + copied..end].fill(Value::Nil);
                        }
                        self.top = end;
                        numeric_checkpoint_ready = false;
                    }
                    Op::SetList => {
                        if has_deferred_literal {
                            has_deferred_literal = false;
                            if self.consume_deferred_literal(
                                caches, base, frame_index, &mut pc, prototype, error_line,
                            )? {
                                continue;
                            }
                        }
                        let count = if i.b == OPEN_ARGS {
                            self.top - a - 1
                        } else {
                            usize::from(i.b)
                        };
                        let c = i.c as usize;
                        let target = unsafe { *self.registers.get_unchecked(a) };
                        let fast = if !self.gc.pending
                            && c != 0
                            && let Value::Table(id) = target
                        {
                            let end = c.saturating_add(count).saturating_sub(1);
                            end <= u32::MAX as usize && {
                                let table =
                                    unsafe { self.tables.get_live_unchecked_mut(slot_index(id.0)) };
                                let list = &self.registers[a + 1..a + 1 + count];
                                table.set_scalar_list_in_place(c - 1, list)
                            }
                        } else {
                            false
                        };
                        if fast {
                            if i.b == OPEN_ARGS {
                                let frame_end = base + usize::from(body.registers);
                                if self.top > frame_end {
                                    self.registers.truncate(frame_end);
                                    self.top = frame_end;
                                }
                            }
                        } else {
                            self.exec_set_list_slow(
                                frame_index,
                                pc,
                                i,
                                a,
                                count,
                                base,
                                body.registers,
                                prototype,
                                error_line,
                            )?;
                        }
                        numeric_checkpoint_ready = false;
                    }
                    Op::NewTable => {
                        if has_deferred_literal {
                            has_deferred_literal = false;
                            if self.consume_deferred_literal(
                                caches, base, frame_index, &mut pc, prototype, error_line,
                            )? {
                                continue;
                            }
                        }
                        let switched = self.exec_new_table_unhooked(
                            caches,
                            frame_index,
                            function,
                            prototype,
                            program_index,
                            proto_index,
                            base,
                            a,
                            i,
                            &mut pc,
                            &mut has_deferred_literal,
                            error_line,
                        )?;
                        numeric_checkpoint_ready = false;
                        if switched {
                            continue 'frames;
                        }
                    }
                    Op::Closure => {
                        if has_deferred_literal {
                            has_deferred_literal = false;
                            if self.consume_deferred_literal(
                                caches, base, frame_index, &mut pc, prototype, error_line,
                            )? {
                                continue;
                            }
                        }
                        if self.exec_closure_unhooked(
                            frame_index,
                            pc,
                            function,
                            program_index,
                            proto_index,
                            env,
                            base,
                            a,
                            i,
                            prototype,
                            error_line,
                        )? {
                            continue 'frames;
                        }
                        numeric_checkpoint_ready = false;
                    }
                    Op::ForPrep => {
                        if has_deferred_literal {
                            has_deferred_literal = false;
                            if self.consume_deferred_literal(
                                caches, base, frame_index, &mut pc, prototype, error_line,
                            )? {
                                continue;
                            }
                        }
                        if self.exec_for_prep_unhooked(
                            caches,
                            frame_index,
                            base,
                            i,
                            &mut pc,
                            &mut stop_for_loop,
                            prototype,
                            program_index,
                            proto_index,
                            error_line,
                        )? {
                            continue 'frames;
                        }
                        numeric_checkpoint_ready = false;
                    }
                    Op::Concat | Op::ConcatRange => {
                        if has_deferred_literal {
                            has_deferred_literal = false;
                            if self.consume_deferred_literal(
                                caches, base, frame_index, &mut pc, prototype, error_line,
                            )? {
                                continue;
                            }
                        }
                        if self.exec_concat_unhooked(
                            caches,
                            frame_index,
                            base,
                            a,
                            i,
                            &mut pc,
                            &mut numeric_checkpoint_ready,
                            prototype,
                            error_line,
                        )? {
                            continue 'frames;
                        }
                    }
                    Op::Call => {
                        if has_deferred_literal {
                            has_deferred_literal = false;
                            if self.consume_deferred_literal(
                                caches, base, frame_index, &mut pc, prototype, error_line,
                            )? {
                                continue;
                            }
                        }
                        let callee = unsafe { *self.registers.get_unchecked(a) };
                        #[inline(always)]
                        fn is_ordinary_call(upvalues: &Captures) -> bool {
                            #[cfg(target_pointer_width = "64")]
                            {
                                upvalues.ordinary_call
                            }
                            #[cfg(not(target_pointer_width = "64"))]
                            {
                                let _ = upvalues;
                                false
                            }
                        }
                        match callee {
                            Value::Function(target)
                                if is_ordinary_call(
                                    &unsafe {
                                        self.functions.get_live_unchecked(slot_index(target.0))
                                    }
                                    .upvalues,
                                ) =>
                            {
                                unsafe {
                                    self.frames.get_unchecked_mut(frame_index).pc = pc as u32;
                                }
                                let count = if i.b == OPEN_ARGS {
                                    match self.top.checked_sub(a + 1) {
                                        Some(c) => c,
                                        None => {
                                            *error_line =
                                                self.resolve_error_line(prototype, pc - 1);
                                            return Err(Error::new(
                                                ErrorKind::Runtime,
                                                0,
                                                "invalid open argument range",
                                            ));
                                        }
                                    }
                                } else {
                                    usize::from(i.b)
                                };
                                if let Err(error) =
                                    self.push_frame_unhooked(frame_index, target, a, count, i.c)
                                {
                                    *error_line = self.resolve_error_line(prototype, pc - 1);
                                    return Err(error);
                                }
                                continue 'frames;
                            }
                            Value::Native(0)
                                if (i.b == 1 || (i.b == OPEN_ARGS && self.top == a + 2))
                                    && i.c <= 1
                                    && unsafe { self.registers.get_unchecked(a + 1).is_truthy() }
                                    && self.frames.len() < self.frames.capacity()
                                    && self.frames.len() + 1 < usize::from(self.call_slots)
                                    && self.try_assert_checkpoint(
                                        unsafe { *self.registers.get_unchecked(a + 1) },
                                        &mut numeric_checkpoint_ready,
                                    ) =>
                            {
                                unsafe {
                                    *self.registers.get_unchecked_mut(a) =
                                        *self.registers.get_unchecked(a + 1);
                                }
                                self.top = a + i.c as usize;
                            }
                            _ => match self.exec_call_slow_unhooked(
                                caches,
                                frame_index,
                                function,
                                env,
                                program_index,
                                &constant_range,
                                prototype,
                                base,
                                a,
                                i,
                                &mut pc,
                                &mut numeric_checkpoint_ready,
                                error_line,
                            )? {
                                StepAction::Continue => {}
                                StepAction::SwitchFrame => continue 'frames,
                                StepAction::Done(count) => return Ok(Some(count)),
                            },
                        }
                    }
                    Op::TailCall => {
                        if has_deferred_literal {
                            has_deferred_literal = false;
                            if self.consume_deferred_literal(
                                caches, base, frame_index, &mut pc, prototype, error_line,
                            )? {
                                continue;
                            }
                        }
                        match self.exec_tail_call_unhooked(
                            caches,
                            frame_index,
                            function,
                            prototype,
                            base,
                            a,
                            i,
                            &mut pc,
                            &mut ignored_numeric_while,
                            &mut numeric_checkpoint_ready,
                            error_line,
                        )? {
                            StepAction::Continue => {}
                            StepAction::SwitchFrame => continue 'frames,
                            StepAction::Done(count) => return Ok(Some(count)),
                        }
                    }
                    Op::CallIter => {
                        if has_deferred_literal {
                            has_deferred_literal = false;
                            if self.consume_deferred_literal(
                                caches, base, frame_index, &mut pc, prototype, error_line,
                            )? {
                                continue;
                            }
                        }
                        if i.b == 2
                            && i.c == 2
                            && matches!(
                                unsafe { *self.registers.get_unchecked(a) },
                                Value::Native(NEXT | PAIRS_NEXT)
                            )
                            && unsafe { *self.registers.get_unchecked(a + 2) != Value::Nil }
                            && self.try_inline_next_pair(a, numeric_checkpoint_ready)
                        {
                            numeric_checkpoint_ready = true;
                            continue;
                        }
                        match self.exec_call_iter_unhooked(
                            frame_index,
                            prototype,
                            base,
                            a,
                            i,
                            pc,
                            &mut numeric_checkpoint_ready,
                            error_line,
                        )? {
                            StepAction::Continue => {}
                            StepAction::SwitchFrame => continue 'frames,
                            StepAction::Done(count) => return Ok(Some(count)),
                        }
                    }
                    Op::Return => {
                        if has_deferred_literal {
                            has_deferred_literal = false;
                            if self.consume_deferred_literal(
                                caches, base, frame_index, &mut pc, prototype, error_line,
                            )? {
                                continue;
                            }
                        }
                        let count = if i.c == OPEN {
                            match self.top.checked_sub(a) {
                                Some(c) => c,
                                None => {
                                    return Err(self.fail_at_pc(
                                        frame_index,
                                        prototype,
                                        pc - 1,
                                        error_line,
                                        Error::new(
                                            ErrorKind::Runtime,
                                            0,
                                            "invalid open return range",
                                        ),
                                    ));
                                }
                            }
                        } else {
                            i.c as usize
                        };
                        let current = unsafe { *self.frames.get_unchecked(frame_index) };
                        if self.frames.len() > 1
                            && current.base >= self.open_upvalue_limit
                            && !matches!(
                                unsafe { self.frames.get_unchecked(frame_index - 1).function() },
                                FrameKind::Native(tables::TAB_SORT)
                            )
                        {
                            let wanted = if current.wanted == FRAME_OPEN {
                                count
                            } else {
                                current.wanted as usize
                            };
                            let top = current.result + wanted;
                            let end = current.stack_start.max(top);
                            if end <= self.registers.capacity() {
                                if self.registers.len() < end {
                                    self.registers.extend_fill_within_capacity(end, Value::Nil);
                                }
                                let copied = count.min(wanted);
                                match copied {
                                    0 => {}
                                    1 => unsafe {
                                        *self.registers.get_unchecked_mut(current.result) =
                                            *self.registers.get_unchecked(a);
                                    },
                                    2 => unsafe {
                                        let v0 = *self.registers.get_unchecked(a);
                                        let v1 = *self.registers.get_unchecked(a + 1);
                                        *self.registers.get_unchecked_mut(current.result) = v0;
                                        *self.registers.get_unchecked_mut(current.result + 1) = v1;
                                    },
                                    _ => self
                                        .registers
                                        .copy_within(a..a + copied, current.result),
                                }
                                if copied < wanted {
                                    self.registers[current.result + copied..top].fill(Value::Nil);
                                }
                                self.registers.truncate(end);
                                self.top = top;
                                self.frames.pop();
                                continue 'frames;
                            }
                        }
                        if let Some(done) = self.exec_return_slow_unhooked(
                            frame_index, current, a, count, prototype, pc - 1, error_line,
                        )? {
                            return Ok(Some(done));
                        }
                        continue 'frames;
                    }
                    Op::Move => {
                        if has_deferred_literal {
                            has_deferred_literal = false;
                            if self.consume_deferred_literal(
                                caches, base, frame_index, &mut pc, prototype, error_line,
                            )? {
                                continue;
                            }
                        }
                        self.exec_move_open_unhooked(
                            frame_index,
                            a,
                            base + usize::from(i.b),
                            prototype,
                            pc - 1,
                            error_line,
                        )?;
                        numeric_checkpoint_ready = false;
                    }
                }
            }
        }
    }

    #[inline(always)]
    fn try_assert_checkpoint(&mut self, value: Value, checkpoint_ready: &mut bool) -> bool {
        if *checkpoint_ready {
            return true;
        }
        if matches!(value, Value::Boolean(_) | Value::Number(_)) {
            if let Some(full) = self.scalar_call_checkpoint() {
                *checkpoint_ready = full;
                return true;
            }
            false
        } else if self.sort_gc_ready() {
            *checkpoint_ready = true;
            true
        } else {
            false
        }
    }

    #[inline(always)]
    #[allow(unsafe_code)]
    fn push_frame_unhooked(
        &mut self,
        caller_index: usize,
        function: FunctionId,
        call: usize,
        count: usize,
        wanted: u32,
    ) -> Result<(), Error> {
        let frames_len = self.frames.len();
        if frames_len < self.frames.capacity() && frames_len + 1 < usize::from(self.call_slots) {
            let (registers, params, compat_arg) = unsafe {
                let closure = self.functions.get_live_unchecked(slot_index(function.0));
                let proto = self
                    .programs
                    .get_live_unchecked(closure.program)
                    .data
                    .prototypes
                    .get_unchecked(closure.prototype);
                (
                    usize::from(proto.registers),
                    usize::from(proto.params),
                    proto.compat_arg,
                )
            };
            let base = self.registers.len();
            if !compat_arg && base + registers <= self.registers.capacity() {
                let fixed_len = count.min(params);
                let fixed_start = call + 1;
                match fixed_len {
                    0 => {}
                    1 => {
                        let arg0 = unsafe { *self.registers.get_unchecked(fixed_start) };
                        self.registers.push_within_capacity(arg0);
                    }
                    2 => {
                        let arg0 = unsafe { *self.registers.get_unchecked(fixed_start) };
                        let arg1 = unsafe { *self.registers.get_unchecked(fixed_start + 1) };
                        self.registers.push_within_capacity(arg0);
                        self.registers.push_within_capacity(arg1);
                    }
                    _ => {
                        self.registers
                            .extend_fill_within_capacity(base + fixed_len, Value::Nil);
                        self.registers
                            .copy_within(fixed_start..fixed_start + fixed_len, base);
                    }
                }
                self.registers
                    .extend_fill_within_capacity(base + registers, Value::Nil);
                let barriers = unsafe { self.frames.get_unchecked(caller_index).barriers };
                let c_level_bias = unsafe {
                    self.threads
                        .get_live_unchecked(slot_index(self.thread.0))
                        .native_bias
                };
                self.frames.push_within_capacity(frame! {
                    function: FrameKind::Lua(function),
                    pc: 0,
                    base,
                    stack_start: base,
                    result: call,
                    wanted: frame_wanted(wanted),
                    barriers,
                    vararg_start: fixed_start + fixed_len,
                    vararg_count: count.saturating_sub(params) as u32,
                    tail_calls: 0,
                    c_level_bias,
                });
                self.top = base;
                return Ok(());
            }
        }
        self.push_frame(function, call, count, wanted)
    }

    #[cold]
    #[inline(never)]
    fn exec_get_global_slow(
        &mut self,
        frame_index: usize,
        pc: usize,
        env: TableId,
        key: Value,
        a: usize,
        prototype: &Prototype,
        error_line: &mut u32,
    ) -> Result<bool, Error> {
        let table = &self.tables[slot_index(env.0)];
        if let Some(metatable) = table.metatable() {
            let slot = match key {
                Value::String(id) => slot_index(id.0) % simple::FIELD_HINTS,
                _ => (pc - 1) % simple::FIELD_HINTS,
            };
            let resolvers = simple::Resolvers {
                natives: &self.native_closures,
                strings: &self.strings.bytes,
            };
            if let Some(value) = simple::inherited(
                &self.tables,
                self.meta_names[Meta::Index as usize],
                Some(&resolvers),
                env,
                metatable,
                key,
                Some(&mut self.field_hints[slot]),
            ) {
                self.registers[a] = value;
                return Ok(false);
            }
        }
        self.frames[frame_index].pc = pc as u32;
        if let Err(error) = self.get_table(Value::Table(env), key, a) {
            *error_line = self.resolve_error_line(prototype, pc - 1);
            return Err(error);
        }
        Ok(self.frames.len() != frame_index + 1)
    }

    #[inline(never)]
    fn exec_set_global_slow(
        &mut self,
        frame_index: usize,
        pc: usize,
        env: TableId,
        key: Value,
        value: Value,
        prototype: &Prototype,
        error_line: &mut u32,
    ) -> Result<bool, Error> {
        self.frames[frame_index].pc = pc as u32;
        if !matches!(key, Value::String(name)
            if self.tables[slot_index(env.0)].set_existing_string_scalar(name, value))
        {
            if let Err(error) = self.set_table(Value::Table(env), key, value) {
                *error_line = self.resolve_error_line(prototype, pc - 1);
                return Err(error);
            }
        }
        Ok(self.frames.len() != frame_index + 1)
    }

    #[cold]
    #[inline(never)]
    fn exec_get_table_slow(
        &mut self,
        frame_index: usize,
        pc: usize,
        target: Value,
        key: Value,
        a: usize,
        prototype: &Prototype,
        error_line: &mut u32,
    ) -> Result<bool, Error> {
        let slot = match key {
            Value::String(id) => slot_index(id.0) % simple::FIELD_HINTS,
            _ => (pc - 1) % simple::FIELD_HINTS,
        };
        match (target, key) {
            (Value::String(_), Value::String(name)) => {
                if let Some(metatable) = self.type_metatables[meta::STRING_METATABLE_SLOT] {
                    let hints = &mut self.field_hints[slot];
                    if let Value::Table(methods) = self.tables[slot_index(metatable.0)]
                        .get_string_cached(self.meta_names[Meta::Index as usize], &mut hints[1])
                    {
                        let value = self.tables[slot_index(methods.0)]
                            .get_string_cached(name, &mut hints[0]);
                        if value != Value::Nil {
                            self.registers[a] = value;
                            return Ok(false);
                        }
                    }
                }
            }
            (Value::Table(id), _) => {
                if let Some(metatable) = self.tables[slot_index(id.0)].metatable() {
                    let resolvers = simple::Resolvers {
                        natives: &self.native_closures,
                        strings: &self.strings.bytes,
                    };
                    if let Some(value) = simple::inherited(
                        &self.tables,
                        self.meta_names[Meta::Index as usize],
                        Some(&resolvers),
                        id,
                        metatable,
                        key,
                        Some(&mut self.field_hints[slot]),
                    ) {
                        self.registers[a] = value;
                        return Ok(false);
                    }
                }
            }
            _ => {}
        }
        self.frames[frame_index].pc = pc as u32;
        if let Err(error) = self.get_table(target, key, a) {
            *error_line = self.resolve_error_line(prototype, pc - 1);
            return Err(error);
        }
        Ok(self.frames.len() != frame_index + 1)
    }

    #[inline(never)]
    fn exec_set_table_slow(
        &mut self,
        frame_index: usize,
        pc: usize,
        target: Value,
        key: Value,
        value: Value,
        prototype: &Prototype,
        error_line: &mut u32,
    ) -> Result<bool, Error> {
        self.frames[frame_index].pc = pc as u32;
        let result = if let Value::Table(id) = target
            && self.tables[slot_index(id.0)].metatable().is_none()
        {
            self.raw_set(id, key, value)
        } else {
            self.set_table(target, key, value)
        };
        if let Err(error) = result {
            *error_line = self.resolve_error_line(prototype, pc - 1);
            return Err(error);
        }
        if self.gc.pending && self.frames.len() == frame_index + 1 {
            if let Err(error) = self.maybe_gc() {
                *error_line = self.resolve_error_line(prototype, pc - 1);
                return Err(error);
            }
        }
        Ok(self.frames.len() != frame_index + 1)
    }

    #[cold]
    #[inline(never)]
    fn exec_arith_slow(
        &mut self,
        frame_index: usize,
        pc: usize,
        op: Op,
        left: Value,
        right: Value,
        a: usize,
        prototype: &Prototype,
        error_line: &mut u32,
    ) -> Result<bool, Error> {
        self.frames[frame_index].pc = pc as u32;
        if let Err(error) = self.arithmetic(op, left, right, a) {
            *error_line = self.resolve_error_line(prototype, pc - 1);
            return Err(error);
        }
        Ok(self.frames.len() != frame_index + 1)
    }

    #[cold]
    #[inline(never)]
    fn exec_compare_slow(
        &mut self,
        frame_index: usize,
        pc: usize,
        op: Op,
        left: Value,
        right: Value,
        a: usize,
        prototype: &Prototype,
        error_line: &mut u32,
    ) -> Result<bool, Error> {
        self.frames[frame_index].pc = pc as u32;
        if let Err(error) = self.compare(op, left, right, a) {
            *error_line = self.resolve_error_line(prototype, pc - 1);
            return Err(error);
        }
        Ok(self.frames.len() != frame_index + 1)
    }

    #[cold]
    #[inline(never)]
    fn exec_len_slow(
        &mut self,
        frame_index: usize,
        pc: usize,
        value: Value,
        a: usize,
        prototype: &Prototype,
        error_line: &mut u32,
    ) -> Result<bool, Error> {
        self.frames[frame_index].pc = pc as u32;
        if let Err(error) = self.length(value, a) {
            *error_line = self.resolve_error_line(prototype, pc - 1);
            return Err(error);
        }
        Ok(self.frames.len() != frame_index + 1)
    }

    #[inline(never)]
    fn exec_set_upvalue_slow(
        &mut self,
        frame_index: usize,
        pc: usize,
        up_id: usize,
        value: Value,
        prototype: &Prototype,
        error_line: &mut u32,
    ) -> Result<(), Error> {
        self.frames[frame_index].pc = pc as u32;
        if let Err(error) = self.set_cell(up_id, value) {
            *error_line = self.resolve_error_line(prototype, pc - 1);
            return Err(error);
        }
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn exec_numeric_while(
        &mut self,
        frame_index: usize,
        code: &[Instruction],
        start: usize,
        back_jump: usize,
        base: usize,
        program_index: usize,
        proto_index: usize,
    ) -> bool {
        self.frames[frame_index].pc = (back_jump + 1) as u32;
        self.run_numeric_while(code, start, back_jump, base, program_index, proto_index)
    }

    #[cold]
    #[inline(never)]
    fn exec_retry_for_loop(
        &mut self,
        caches: &mut RunCaches,
        frame_index: usize,
        pc: usize,
        base: usize,
        reg_a: usize,
        prototype: &Prototype,
        program_index: usize,
        proto_index: usize,
    ) -> usize {
        self.frames[frame_index].pc = pc as u32;
        if let Some(retry) = &mut caches.reduction_retry
            && retry.frame == frame_index
            && retry.pc + 1 == pc
            && !self.retry_numeric_loop(base, reg_a, prototype, program_index, proto_index, retry)
        {
            caches.reduction_retry = None;
        }
        caches.for_loop_stop(frame_index)
    }

    #[inline(never)]
    fn exec_set_list_slow(
        &mut self,
        frame_index: usize,
        pc: usize,
        i: Instruction,
        a: usize,
        count: usize,
        base: usize,
        frame_registers: u16,
        prototype: &Prototype,
        error_line: &mut u32,
    ) -> Result<(), Error> {
        self.frames[frame_index].pc = pc as u32;
        let c = i.c as usize;
        let result = (|| -> Result<(), Error> {
            let table = self.registers[a];
            self.table(table)?;
            let Value::Table(id) = table else {
                unreachable!("validated table")
            };
            let end = c
                .checked_add(count)
                .and_then(|end| end.checked_sub(1))
                .ok_or_else(|| self.memory_failure())?;
            let target = &mut self.tables[slot_index(id.0)];
            let filled = c != 0 && end <= u32::MAX as usize && {
                let list = &self.registers[a + 1..a + 1 + count];
                target.set_scalar_list_in_place(c - 1, list)
                    || (i.b == OPEN_ARGS && c == 1 && target.share_open_list_sequence(list))
            };
            if !filled {
                let before = target.heap_bytes();
                let res = target.grow_list_array(end);
                let after = target.heap_bytes();
                self.note_table_resize(before, after);
                res.map_err(|_| self.memory_failure())?;
                if end <= u32::MAX as usize {
                    for offset in 0..count {
                        let value = self.registers[a + 1 + offset];
                        let index = c + offset - 1;
                        if matches!(value, Value::Nil | Value::Boolean(_) | Value::Number(_)) {
                            self.tables[slot_index(id.0)].set_grown_list(index, value);
                        } else {
                            let key = Value::Number((index + 1) as f64);
                            self.reserve_gc_table_write(id, key, value)?;
                            self.tables[slot_index(id.0)].set_grown_list(index, value);
                            self.gc_table_write(id, key, value);
                        }
                    }
                } else {
                    for offset in 0..count {
                        let value = self.registers[a + 1 + offset];
                        self.raw_set(id, Value::Number((c + offset) as f64), value)?;
                    }
                }
            }
            if i.b == OPEN_ARGS {
                let frame_end = base + usize::from(frame_registers);
                if self.top > frame_end {
                    self.registers.truncate(frame_end);
                    self.top = frame_end;
                }
            }
            if self.gc.pending {
                self.maybe_gc()?;
            }
            Ok(())
        })();
        if let Err(error) = result {
            *error_line = self.resolve_error_line(prototype, pc - 1);
            return Err(error);
        }
        Ok(())
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn exec_new_table_unhooked(
        &mut self,
        caches: &mut RunCaches,
        frame_index: usize,
        function: FunctionId,
        prototype: &Prototype,
        program_index: usize,
        proto_index: usize,
        base: usize,
        a: usize,
        i: Instruction,
        pc: &mut usize,
        has_deferred_literal: &mut bool,
        error_line: &mut u32,
    ) -> Result<bool, Error> {
        let op_pc = *pc - 1;
        if i.b == 3
            && i.c == 0
            && i.a >= 3
            && self.lua51_table_order
            && self.has_triplet_resolver(self.registers[a - 3])
            && let Some(end) = caches.triplet_sites.fill_end(function, prototype, *pc)
            && self.open_upvalues.is_empty()
            && self.tables.has_free_slots(2)
            && self.tables.memory().uses_global_allocator()
            && self.can_defer_inline_triplet()
        {
            self.gc.pending = false;
            caches.deferred_literal = Some(fresh_triplet::Pending {
                end,
                register: i.a,
            });
            *has_deferred_literal = true;
            self.registers[a] = Value::Nil;
            return Ok(false);
        }
        let result = (|| -> Result<(), Error> {
            let reduced = if i.b == 0
                && i.c == 0
                && matches!(
                    prototype.code().get(*pc).map(|next| next.op),
                    Some(
                        Op::ForPrep
                            | Op::Load
                            | Op::Move
                            | Op::Add
                            | Op::Sub
                            | Op::Mul
                            | Op::Div
                            | Op::Mod
                            | Op::Pow
                            | Op::Neg
                    )
                ) {
                self.elide_fresh_dense_fill(base, *pc, prototype, program_index, proto_index)
            } else if (i.c == 0 && i.b >= table_literals::MIN_WIDE_HINT)
                || (i.b == 0 && i.c >= u32::from(table_literals::MIN_WIDE_HINT))
            {
                self.frames[frame_index].pc = *pc as u32;
                self.build_wide_table_literal(
                    &mut caches.table_literal,
                    function,
                    prototype,
                    base,
                    *pc,
                )?
            } else if i.c == 0 && i.b >= table_literals::MIN_ARRAY_HINT {
                self.frames[frame_index].pc = *pc as u32;
                self.copy_table_literal(
                    &mut caches.table_literal,
                    function,
                    prototype,
                    base,
                    *pc,
                )?
            } else {
                None
            };
            if let Some(end) = reduced {
                *pc = end;
                self.frames[frame_index].pc = *pc as u32;
            } else {
                let id = if self.lua51_table_order {
                    let array = table_literals::allocation_hint(u32::from(i.b))?;
                    let records = table_literals::allocation_hint(i.c)?;
                    self.try_table_with_capacity(array, records)?
                } else if i.b == 0 && i.c == 1 && self.tables.memory().uses_global_allocator() {
                    self.try_insert_table(Table::with_inline_record(), true)?
                } else {
                    self.try_new_table()?
                };
                self.registers[a] = Value::Table(id);
            }
            if self.frame_gc_due() {
                self.frames[frame_index].pc = *pc as u32;
                self.maybe_gc()?;
            } else {
                self.gc.pending = false;
            }
            Ok(())
        })();
        if let Err(error) = result {
            return Err(self.fail_at_pc(frame_index, prototype, op_pc, error_line, error));
        }
        Ok(self.frames.len() != frame_index + 1)
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn exec_closure_unhooked(
        &mut self,
        frame_index: usize,
        pc: usize,
        function: FunctionId,
        program_index: usize,
        proto_index: usize,
        env: TableId,
        base: usize,
        a: usize,
        i: Instruction,
        prototype: &Prototype,
        error_line: &mut u32,
    ) -> Result<bool, Error> {
        let c = i.c as usize;
        let result = (|| -> Result<(), Error> {
            let target = if i.b == 0 {
                c
            } else {
                self.programs[program_index].data.prototypes[proto_index].bindings[c].prototype
                    as usize
            };
            let len = self.programs[program_index].data.prototypes[target]
                .upvalues
                .len();
            let mut upvalues = self.take_captures(len)?;
            self.functions
                .try_reserve_medium(1)
                .map_err(|_| self.memory_failure())?;
            for index in 0..len {
                let capture = if i.b == 0 {
                    self.programs[program_index].data.prototypes[target].upvalues[index]
                } else {
                    self.programs[program_index].data.prototypes[proto_index].bindings[c].upvalues
                        [index]
                };
                upvalues.push(match capture {
                    Upvalue::Local(r) => self.capture_register(base + usize::from(r))?,
                    Upvalue::Outer(u) => {
                        self.functions[slot_index(function.0)].upvalues[usize::from(u)]
                    }
                });
            }
            self.reserve_gc_new_value()?;
            let id = self.insert_closure(Closure {
                program: program_index,
                prototype: target,
                upvalues,
                env,
            });
            self.registers[a] = Value::Function(id);
            self.gc_new_value(Value::Function(id));
            if self.frame_gc_due() {
                self.frames[frame_index].pc = pc as u32;
                self.maybe_gc()?;
            } else {
                self.gc.pending = false;
            }
            Ok(())
        })();
        if let Err(error) = result {
            return Err(self.fail_at_pc(frame_index, prototype, pc - 1, error_line, error));
        }
        Ok(self.frames.len() != frame_index + 1)
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn exec_for_prep_unhooked(
        &mut self,
        caches: &mut RunCaches,
        frame_index: usize,
        base: usize,
        i: Instruction,
        pc: &mut usize,
        stop_for_loop: &mut usize,
        prototype: &Prototype,
        program_index: usize,
        proto_index: usize,
        error_line: &mut u32,
    ) -> Result<bool, Error> {
        let a = base + usize::from(i.a);
        let c = i.c as usize;
        let op_pc = *pc - 1;
        let start = match self.number(self.registers[a]) {
            Some(v) => v,
            None => {
                return Err(self.fail_at_pc(
                    frame_index,
                    prototype,
                    op_pc,
                    error_line,
                    Error::new(
                        ErrorKind::Runtime,
                        0,
                        "'for' initial value must be a number",
                    ),
                ));
            }
        };
        let limit = match self.number(self.registers[a + 1]) {
            Some(v) => v,
            None => {
                return Err(self.fail_at_pc(
                    frame_index,
                    prototype,
                    op_pc,
                    error_line,
                    Error::new(ErrorKind::Runtime, 0, "'for' limit must be a number"),
                ));
            }
        };
        let step = match self.number(self.registers[a + 2]) {
            Some(v) => v,
            None => {
                return Err(self.fail_at_pc(
                    frame_index,
                    prototype,
                    op_pc,
                    error_line,
                    Error::new(ErrorKind::Runtime, 0, "'for' step must be a number"),
                ));
            }
        };
        self.registers[a] = Value::Number(start - step);
        self.registers[a + 1] = Value::Number(limit);
        self.registers[a + 2] = Value::Number(step);
        let code = prototype.code();
        if c.checked_sub(*pc) == Some(12) {
            self.frames[frame_index].pc = *pc as u32;
            match self.reduce_filtered_string_keys(prototype, base, *pc, c, error_line) {
                Ok(Some(next)) => {
                    self.frames[frame_index].pc = next as u32;
                    if self.frames.len() != frame_index + 1 {
                        return Ok(true);
                    }
                    *pc = next;
                    return Ok(false);
                }
                Ok(None) => {}
                Err(error) => {
                    if *error_line == 0 {
                        *error_line = self.resolve_error_line(prototype, op_pc);
                    }
                    return Err(error);
                }
            }
        }
        let distance = if step > 0.0 {
            limit - start
        } else {
            start - limit
        };
        let short = step != 0.0 && step.is_finite() && distance < step.abs() * 15.0;
        let reduction = if short
            && code.get(*pc..c).is_some_and(|body| {
                body.iter().any(|op| {
                    matches!(op.op, Op::Call | Op::CallIter | Op::GetTable | Op::Vararg)
                })
            }) {
            None
        } else {
            self.frames[frame_index].pc = *pc as u32;
            self.reduce_numeric_loop(
                base,
                usize::from(i.a),
                c,
                prototype,
                program_index,
                proto_index,
            )
        };
        if let Some(
            result @ (reductions::Reduction::Retry
            | reductions::Reduction::Partial
            | reductions::Reduction::Deferred),
        ) = reduction
        {
            caches.reduction_retry = Some(reductions::Retry {
                frame: frame_index,
                pc: c,
                attempts: reductions::Retry::ATTEMPTS,
                delay: if matches!(result, reductions::Reduction::Deferred) {
                    reductions::Retry::DEFER_INTERVAL
                } else {
                    0
                },
            });
            *stop_for_loop = c;
        }
        *pc = c;
        Ok(self.frames.len() != frame_index + 1)
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn exec_concat_unhooked(
        &mut self,
        caches: &mut RunCaches,
        frame_index: usize,
        base: usize,
        a: usize,
        i: Instruction,
        pc: &mut usize,
        numeric_checkpoint_ready: &mut bool,
        prototype: &Prototype,
        error_line: &mut u32,
    ) -> Result<bool, Error> {
        let op_pc = *pc - 1;
        let b = base + usize::from(i.b);
        let c = i.c as usize;
        self.frames[frame_index].pc = *pc as u32;
        if i.op == Op::Concat {
            let result = self.concatenate(self.registers[b], self.registers[base + c], a);
            if let Err(error) = result {
                *error_line = self.resolve_error_line(prototype, op_pc);
                return Err(error);
            }
            if self.frames.len() == frame_index + 1 {
                if let Err(error) = self.maybe_gc() {
                    *error_line = self.resolve_error_line(prototype, op_pc);
                    return Err(error);
                }
            }
            *numeric_checkpoint_ready = false;
            return Ok(self.frames.len() != frame_index + 1);
        }
        if i.a != 0
            && usize::from(i.a) == usize::from(i.b)
            && self.registers[a - 1] == Value::Native(LOAD_STRING)
            && self.try_concat_source_literal(
                a,
                base + c,
                i.a,
                prototype,
                pc,
                error_line,
                &mut caches.literal_delimiters,
            )
        {
            *numeric_checkpoint_ready = self.open_upvalues.is_empty();
            return Ok(false);
        }
        if let Err(error) = self.concat_range(a, b, base + c) {
            *error_line = self.resolve_error_line(prototype, op_pc);
            return Err(error);
        }
        if self.frames.len() == frame_index + 1 {
            if let Err(error) = self.maybe_gc() {
                *error_line = self.resolve_error_line(prototype, op_pc);
                return Err(error);
            }
        }
        *numeric_checkpoint_ready = false;
        Ok(self.frames.len() != frame_index + 1)
    }

    /// Run a burst of inline coroutine resumes using `ResumeHints` without
    /// bloating the primary unhooked dispatch loop.
    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn run_co_resume_burst(
        &mut self,
        caches: &mut RunCaches,
        frame_index: usize,
        function: FunctionId,
        env: TableId,
        program_index: usize,
        constant_range: &std::ops::Range<usize>,
        prototype: &Prototype,
        base: usize,
        pc: &mut usize,
    ) {
        if self.frames.len() >= self.frames.capacity()
            || self.frames.len() + 1 >= usize::from(self.call_slots)
        {
            caches.resume_hints.clear();
            return;
        }
        let code = prototype.code();
        let can_change_field_liveness = self.gc_can_change_field_liveness();
        let mut cx = simple::Context {
            registers: &mut self.registers,
            constants: &self.programs[program_index].constants[constant_range.clone()],
            field_hints: &mut self.field_hints,
            tables: &mut self.tables,
            strings: &self.strings.bytes,
            upvalue_ids: &self.functions[slot_index(function.0)].upvalues,
            upvalues: &self.upvalues,
            threads: &mut self.threads,
            thread: self.thread,
            code,
            stop_before_for_loop: caches
                .reduction_retry
                .as_ref()
                .filter(|retry| retry.frame == frame_index)
                .map(|retry| retry.pc),
            ignored_numeric_while: None,
            env,
            base,
            gc_pending: self.gc.pending,
            can_change_field_liveness,
            open_upvalue_limit: self.open_upvalue_limit,
            index_name: self.meta_names[Meta::Index as usize],
            resolvers: Some(simple::Resolvers {
                natives: &self.native_closures,
                strings: &self.strings.bytes,
            }),
            string_metatable: self.type_metatables[meta::STRING_METATABLE_SLOT],
        };
        if let Some((next, resumed)) =
            caches.resume_hints.run_consumer_cycle(&mut cx, *pc, &mut self.top)
        {
            *pc = next;
            if resumed {
                self.gc.pending = false;
            }
        }
        loop {
            while let Some(next) = simple::step(&mut cx, *pc) {
                *pc = next;
            }
            let call = cx.code[*pc];
            if call.op != Op::Call {
                break;
            }
            let slot = base + usize::from(call.a);
            match (cx.registers[slot], call.b) {
                (Value::Native(threads::CO_RESUME), 1)
                    if call.c == 2 && caches.resume_hints.resume(&mut cx, slot) =>
                {
                    self.gc.pending = false;
                }
                (Value::Native(threads::CO_RESUME), 1)
                    if call.c != OPEN
                        && caches.resume_hints.resume_projected(
                            &mut cx,
                            &self.functions,
                            &self.programs,
                            slot,
                            call.c as usize,
                        ) =>
                {
                    self.gc.pending = false;
                }
                (Value::Native(NEXT | PAIRS_NEXT), 2)
                    if call.c == 2 && native_fast::next_pair(cx.tables, cx.registers, slot) => {}
                (Value::Native(0), 1) if call.c <= 1 && cx.registers[slot + 1].is_truthy() => {
                    cx.registers[slot] = cx.registers[slot + 1];
                }
                _ => break,
            }
            self.top = slot + call.c as usize;
            *pc += 1;
        }
        caches.resume_hints.write_back(cx.threads);
        caches.resume_hints.clear();
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn exec_call_slow_unhooked(
        &mut self,
        caches: &mut RunCaches,
        frame_index: usize,
        function: FunctionId,
        env: TableId,
        program_index: usize,
        constant_range: &std::ops::Range<usize>,
        prototype: &Prototype,
        base: usize,
        a: usize,
        i: Instruction,
        pc: &mut usize,
        numeric_checkpoint_ready: &mut bool,
        error_line: &mut u32,
    ) -> Result<StepAction, Error> {
        let op_pc = *pc - 1;
        let c = i.c as usize;
        let code = prototype.code();
        let checkpoint_ready = std::mem::take(numeric_checkpoint_ready);
        self.frames[frame_index].pc = *pc as u32;
        if i.b == 2
            && i.c == 1
            && self.registers[a] == Value::Native(debug::GET_INFO)
            && let Some(get) = code.get(*pc)
            && get.op == Op::GetTable
            && get.a == i.a
            && usize::from(get.b) == usize::from(i.a)
            && get.c >= RK
            && self.try_debug_name_field(
                a,
                frame_index,
                self.programs[program_index].constants[constant_range.clone()]
                    [(get.c - RK) as usize],
            )
        {
            *pc += 1;
            self.frames[frame_index].pc = *pc as u32;
            return Ok(StepAction::Continue);
        }
        if (i.c <= 1 || i.c == OPEN)
            && let Value::Function(callee) = self.registers[a]
            && let Some(projection) = caches.return_argument.get(self, callee)
            && self.try_return_argument(projection, a, i.b, i.c, checkpoint_ready, error_line)
        {
            *numeric_checkpoint_ready = self.open_upvalues.is_empty();
            return Ok(StepAction::Continue);
        }
        if i.b == OPEN_ARGS && self.top == a + 2 {
            let mut carry_checkpoint = true;
            let completed = match self.registers[a] {
                Value::Native(LOAD_STRING) if matches!(i.c, 1 | OPEN) => {
                    match self.try_inline_source_load(a, i, prototype, pc, error_line) {
                        Ok(native_fast::SourceLoad::Ready) => true,
                        Ok(native_fast::SourceLoad::Fallback) => false,
                        Ok(native_fast::SourceLoad::Collect) => return Ok(StepAction::SwitchFrame),
                        Err(error) => {
                            if *error_line == 0 {
                                *error_line = self.resolve_error_line(prototype, op_pc);
                            }
                            return Err(error);
                        }
                    }
                }
                Value::Native(0) if i.c <= 1 => {
                    self.try_inline_assert(a, i.c == 1, checkpoint_ready, &mut carry_checkpoint)
                }
                _ => false,
            };
            if completed {
                *numeric_checkpoint_ready = carry_checkpoint;
                return Ok(StepAction::Continue);
            }
        }
        if i.b != OPEN_ARGS {
            if i.b >= 2
                && i.c <= 1
                && let Value::Function(callee) = self.registers[a]
                && let Some(next) = self.try_radix_selection(
                    &mut caches.radix,
                    callee,
                    radix_selector::Window {
                        code,
                        caller: function,
                        env,
                        base,
                        next: *pc,
                    },
                    error_line,
                )
            {
                *pc = next;
                self.frames[frame_index].pc = *pc as u32;
                *numeric_checkpoint_ready = self.open_upvalues.is_empty();
                return Ok(StepAction::Continue);
            }
            let mut carry_checkpoint = true;
            let mut resumed_co = false;
            let completed = match self.registers[a] {
                Value::Native(LOAD_STRING) if i.b == 1 && matches!(i.c, 1 | OPEN) => {
                    match self.try_inline_source_load(a, i, prototype, pc, error_line) {
                        Ok(native_fast::SourceLoad::Ready) => true,
                        Ok(native_fast::SourceLoad::Fallback) => false,
                        Ok(native_fast::SourceLoad::Collect) => return Ok(StepAction::SwitchFrame),
                        Err(error) => {
                            if *error_line == 0 {
                                *error_line = self.resolve_error_line(prototype, op_pc);
                            }
                            return Err(error);
                        }
                    }
                }
                Value::Native(8) => {
                    self.try_inline_unpack(a, i, prototype, base, pc, error_line)
                }
                Value::Native(NEXT | PAIRS_NEXT) if i.b == 2 && i.c == 2 => {
                    self.try_inline_next_pair(a, checkpoint_ready)
                }
                Value::Native(0) if i.b == 1 && i.c <= 1 => {
                    self.try_inline_assert(a, i.c == 1, checkpoint_ready, &mut carry_checkpoint)
                }
                Value::Native(id @ (32..=35 | math::MATH_FMOD)) if i.c <= 1 => {
                    self.try_inline_numeric_primitive(id, a, usize::from(i.b), c, checkpoint_ready)
                }
                Value::Native(id @ (math::MATH_MIN | math::MATH_MAX)) if i.b == 2 && i.c <= 1 => {
                    self.try_inline_extremum(a, i.c == 1, id == math::MATH_MIN, checkpoint_ready)
                }
                Value::Native(threads::CO_RESUME) if i.b == 1 && i.c != OPEN => {
                    let ok = self.try_inline_coroutine_resume(
                        a,
                        c,
                        checkpoint_ready,
                        &mut caches.resume_hints,
                    );
                    resumed_co = ok;
                    ok
                }
                Value::Native(threads::CO_RESUME)
                    if i.b == 2
                        && i.c == 2
                        && code
                            .get(*pc + 3)
                            .is_some_and(|next| next.op == Op::GetTable) =>
                {
                    if let Some(next) = self.try_run_coroutine_feedback_cycle(op_pc) {
                        *pc = next;
                        true
                    } else {
                        false
                    }
                }
                Value::Native(strings::STR_SUB) if i.b == 3 && i.c == 1 => {
                    if !self.loads.is_empty() {
                        self.try_inline_substring(a, checkpoint_ready)
                    } else {
                        let completed = match self.try_inline_allocating_substring(a) {
                            Ok(v) => v,
                            Err(error) => {
                                *error_line = self.resolve_error_line(prototype, op_pc);
                                return Err(error);
                            }
                        };
                        if completed && self.frames.len() != frame_index + 1 {
                            return Ok(StepAction::SwitchFrame);
                        }
                        completed
                    }
                }
                Value::Function(_) if i.c <= 2 => self.try_numeric_leaf_call(
                    &mut caches.numeric_call,
                    checkpoint_ready,
                    a,
                    usize::from(i.b),
                    c,
                    error_line,
                    &mut carry_checkpoint,
                ),
                _ => false,
            };
            if completed {
                *numeric_checkpoint_ready = carry_checkpoint;
                if resumed_co {
                    self.run_co_resume_burst(
                        caches,
                        frame_index,
                        function,
                        env,
                        program_index,
                        constant_range,
                        prototype,
                        base,
                        pc,
                    );
                }
                return Ok(StepAction::Continue);
            }
            if let Value::Function(callee) = self.registers[a]
                && i.c != OPEN
                && !caches.forwarding.rejects(callee, usize::from(i.b))
                && self.try_forwarded_call(
                    &mut caches.forwarding,
                    callee,
                    a,
                    usize::from(i.b),
                    c,
                    error_line,
                )
            {
                return Ok(StepAction::Continue);
            }
        }
        let count = if i.b == OPEN_ARGS {
            match self.top.checked_sub(a + 1) {
                Some(count) => count,
                None => {
                    *error_line = self.resolve_error_line(prototype, op_pc);
                    return Err(Error::new(
                        ErrorKind::Runtime,
                        0,
                        "invalid open argument range",
                    ));
                }
            }
        } else {
            usize::from(i.b)
        };
        let actual = match self.start_lua_call(a, count, i.c, false) {
            Ok(actual) => actual,
            Err(error) => {
                *error_line = self.resolve_error_line(prototype, op_pc);
                return Err(error);
            }
        };
        if let Some(actual) = actual {
            self.finish_call(a, actual, i.c);
            if self.frames.len() == frame_index + 1
                && !self.frame_gc_due()
                && self.sort_fast_context()
                && self.functions[slot_index(function.0)].env == env
            {
                self.gc.pending = false;
                return Ok(StepAction::Continue);
            }
        }
        Ok(StepAction::SwitchFrame)
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn exec_self_tail_unhooked(
        &mut self,
        caches: &mut RunCaches,
        frame_index: usize,
        function: FunctionId,
        prototype: &Prototype,
        base: usize,
        a: usize,
        count: usize,
        pc: &mut usize,
        ignored_numeric_while: &mut usize,
        numeric_checkpoint_ready: &mut bool,
    ) -> bool {
        let body = &**prototype;
        let mut frame = self.frames[frame_index];
        if self.restart_fixed_tail(
            frame_index,
            &mut frame,
            a + 1,
            count,
            base + usize::from(body.registers),
        ) {
            *pc = self.run_simple_tail_chain(
                &mut frame,
                prototype,
                function,
                caches
                    .reduction_retry
                    .as_ref()
                    .filter(|retry| retry.frame == frame_index)
                    .map(|retry| retry.pc),
            );
            *numeric_checkpoint_ready = false;
            *ignored_numeric_while = usize::MAX;
            return true;
        }
        false
    }

    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    fn exec_tail_call_unhooked(
        &mut self,
        caches: &mut RunCaches,
        frame_index: usize,
        function: FunctionId,
        prototype: &Prototype,
        base: usize,
        a: usize,
        i: Instruction,
        pc: &mut usize,
        ignored_numeric_while: &mut usize,
        numeric_checkpoint_ready: &mut bool,
        error_line: &mut u32,
    ) -> Result<StepAction, Error> {
        let op_pc = *pc - 1;
        let body = &**prototype;
        let code = body.instructions.code();
        self.frames[frame_index].pc = *pc as u32;
        let count = if i.b == OPEN_ARGS {
            match self.top.checked_sub(a + 1) {
                Some(count) => count,
                None => {
                    *error_line = self.resolve_error_line(prototype, op_pc);
                    return Err(Error::new(
                        ErrorKind::Runtime,
                        0,
                        "invalid open argument range",
                    ));
                }
            }
        } else {
            usize::from(i.b)
        };
        if i.b != OPEN_ARGS
            && self.registers[a] == Value::Function(function)
            && count <= usize::from(body.params)
            && !body.vararg
            && !body.compat_arg
            && (body.params != 1 || !matches!(code.len(), 19 | 20))
            && self.exec_self_tail_unhooked(
                caches,
                frame_index,
                function,
                prototype,
                base,
                a,
                count,
                pc,
                ignored_numeric_while,
                numeric_checkpoint_ready,
            )
        {
            return Ok(StepAction::Continue);
        }
        let non_lua_callee = !matches!(self.registers[a], Value::Function(_));
        let actual = match self.start_lua_call(a, count, OPEN, true) {
            Ok(actual) => actual,
            Err(error) => {
                *error_line = self.resolve_error_line(prototype, op_pc);
                return Err(error);
            }
        };
        let Some(actual) = actual else {
            if non_lua_callee {
                *error_line = self.resolve_error_line(prototype, op_pc);
            }
            return Ok(StepAction::SwitchFrame);
        };
        let frame = self.frames[frame_index];
        match self.return_frame(frame, a, actual) {
            Ok(Some(done)) => Ok(StepAction::Done(done)),
            Ok(None) => Ok(StepAction::SwitchFrame),
            Err(error) => {
                *error_line = self.resolve_error_line(prototype, op_pc);
                Err(error)
            }
        }
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn exec_call_iter_unhooked(
        &mut self,
        frame_index: usize,
        prototype: &Prototype,
        base: usize,
        a: usize,
        i: Instruction,
        pc: usize,
        numeric_checkpoint_ready: &mut bool,
        error_line: &mut u32,
    ) -> Result<StepAction, Error> {
        let op_pc = pc - 1;
        let checkpoint_ready = std::mem::take(numeric_checkpoint_ready);
        self.frames[frame_index].pc = pc as u32;
        if usize::from(self.frames[frame_index].barriers)
            + usize::from(self.threads[slot_index(self.thread.0)].depth)
            >= 197
            || self.threads[slot_index(self.thread.0)].native_bias != 0
            || !self.loads.is_empty()
        {
            if let Err(error) = self.check_iterator_call() {
                *error_line = self.resolve_error_line(prototype, op_pc);
                return Err(error);
            }
        }
        if i.b == 2
            && i.c == 2
            && matches!(self.registers[a], Value::Native(NEXT | PAIRS_NEXT))
        {
            if self.registers[a + 2] == Value::Nil {
                let _ = self.batch_checked_pairs(prototype.code(), op_pc, base);
            }
            if self.try_inline_next_pair(a, checkpoint_ready) {
                *numeric_checkpoint_ready = true;
                return Ok(StepAction::Continue);
            }
        }
        let count = if i.b == OPEN_ARGS {
            match self.top.checked_sub(a + 1) {
                Some(count) => count,
                None => {
                    *error_line = self.resolve_error_line(prototype, op_pc);
                    return Err(Error::new(
                        ErrorKind::Runtime,
                        0,
                        "invalid open argument range",
                    ));
                }
            }
        } else {
            usize::from(i.b)
        };
        let actual = match self.start_lua_call(a, count, i.c, false) {
            Ok(actual) => actual,
            Err(error) => {
                *error_line = self.resolve_error_line(prototype, op_pc);
                return Err(error);
            }
        };
        let Some(actual) = actual else {
            self.frames.last_mut().expect("scheduled iterator").barriers += 1;
            return Ok(StepAction::SwitchFrame);
        };
        self.finish_call(a, actual, i.c);
        Ok(StepAction::SwitchFrame)
    }

    #[cold]
    #[inline(never)]
    fn exec_return_slow_unhooked(
        &mut self,
        frame_index: usize,
        frame: Frame,
        a: usize,
        count: usize,
        prototype: &Prototype,
        op_pc: usize,
        error_line: &mut u32,
    ) -> Result<Option<usize>, Error> {
        if frame_index > 0
            && matches!(
                self.frames[frame_index - 1].function(),
                FrameKind::Native(tables::TAB_SORT)
            )
        {
            *error_line = self.resolve_error_line(prototype, op_pc);
        }
        match self.return_frame(frame, a, count) {
            Ok(done) => Ok(done),
            Err(error) => Err(self.fail_at_pc(frame_index, prototype, op_pc, error_line, error)),
        }
    }

    #[cold]
    #[inline(never)]
    fn exec_move_open_unhooked(
        &mut self,
        frame_index: usize,
        a: usize,
        b: usize,
        prototype: &Prototype,
        op_pc: usize,
        error_line: &mut u32,
    ) -> Result<(), Error> {
        let Some(count) = self.top.checked_sub(b) else {
            return Err(self.fail_at_pc(
                frame_index,
                prototype,
                op_pc,
                error_line,
                Error::new(ErrorKind::Runtime, 0, "invalid open result range"),
            ));
        };
        self.resize_registers(self.registers.len().max(a + count));
        self.registers.copy_within(b..b + count, a);
        self.top = a + count;
        Ok(())
    }

    /// Monitored execution path when debug hooks, instruction limits, or
    /// host-API nesting are active.
    #[cold]
    #[inline(never)]
    fn run_monitored(
        &mut self,
        held: &mut Option<ProgramOwner>,
        held_program: &mut usize,
        caches: &mut RunCaches,
        error_line: &mut u32,
    ) -> Result<Option<usize>, Error> {
        'frames: loop {
            if self.sort_fast_context() {
                return Ok(None);
            }
            self.maybe_gc()?;
            let frame_index = self.frames.len() - 1;
            if self.hooks.enter.is_some() && self.hook_entry(frame_index)? {
                continue;
            }
            if self.hooks.tail.is_some() {
                self.merge_hook_tail(frame_index)?;
            }
            let frame_index = self.frames.len() - 1;
            let function = match self.frames[frame_index].function() {
                FrameKind::Native(id) => {
                    let frame = self.frames[frame_index];
                    self.charge()?;
                    let id = self.body_code(self.thread, frame_index).unwrap_or(id);
                    let previous = self.active_native.replace(frame_index);
                    let result = if matches!(id, threads::CO_RESUME | threads::CO_YIELD) {
                        self.coroutine_step(id, frame)
                    } else {
                        self.step_native(id, frame)
                    }
                    .map_err(|error| self.attach_error_value(error, 1));
                    self.active_native = previous;
                    if let Some(line) = self.sort_line.take() {
                        *error_line = line;
                    }
                    if let Some(count) = result? {
                        return Ok(Some(count));
                    }
                    if self.suspend_native_body(frame_index) {
                        return Ok(Some(0));
                    }
                    if let Some(count) = self.apply_transition(error_line)? {
                        return Ok(Some(count));
                    }
                    continue;
                }
                FrameKind::Lua(id) => id,
            };
            let closure = &self.functions[slot_index(function.0)];
            let (program_index, proto_index, env) =
                (closure.program, closure.prototype, closure.env);
            if program_index != *held_program {
                self.refresh_held_program(program_index, held, held_program);
            }
            let data = held.as_ref().expect("executing program");
            let prototype = &data.prototypes[proto_index];
            let body = &**prototype;
            let instructions = &body.instructions;
            let code = instructions.code();
            let line_bias = prototype.adjust_line(0);
            let constant_range = prototype.bound_constant_range();
            let entry_pc = self.frames[frame_index].pc;
            let mut pc = entry_pc as usize;
            let base = self.frames[frame_index].base;
            let mut ignored_numeric_while = None;
            loop {
                if self.hooks.mask & (hooks::LINE | hooks::COUNT) == 0 && self.budget.is_none() {
                    let can_change_field_liveness = self.gc_can_change_field_liveness();
                    let mut cx = simple::Context {
                        registers: &mut self.registers,
                        constants: &self.programs[program_index].constants[constant_range.clone()],
                        field_hints: &mut self.field_hints,
                        tables: &mut self.tables,
                        strings: &self.strings.bytes,
                        upvalue_ids: &self.functions[slot_index(function.0)].upvalues,
                        upvalues: &self.upvalues,
                        threads: &mut self.threads,
                        thread: self.thread,
                        code,
                        stop_before_for_loop: caches
                            .reduction_retry
                            .as_ref()
                            .filter(|retry| retry.frame == frame_index)
                            .map(|retry| retry.pc),
                        ignored_numeric_while,
                        env,
                        base,
                        gc_pending: self.gc.pending,
                        can_change_field_liveness,
                        open_upvalue_limit: self.open_upvalue_limit,
                        index_name: self.meta_names[Meta::Index as usize],
                        resolvers: (self.hooks.mask == 0).then_some(simple::Resolvers {
                            natives: &self.native_closures,
                            strings: &self.strings.bytes,
                        }),
                        string_metatable: self.type_metatables[meta::STRING_METATABLE_SLOT],
                    };
                    while let Some(next) = simple::step(&mut cx, pc) {
                        pc = next;
                    }
                }
                let i = code[pc];
                let a = base + usize::from(i.a);
                if self.hooks.mask & (hooks::LINE | hooks::COUNT) != 0
                    && self.hook_instruction(frame_index, pc, prototype.hook_line(pc))?
                {
                    continue 'frames;
                }
                self.charge()?;
                *error_line = instructions.line_at(pc).wrapping_add(line_bias);
                pc += 1;
                let b = base + usize::from(i.b);
                let c = i.c as usize;
                self.frames[frame_index].pc = pc as u32;
                if matches!(i.op, Op::Call | Op::CallIter | Op::TailCall | Op::Return)
                    || i.op == Op::Vararg && i.c == OPEN
                    || i.op == Op::SetList && i.b == OPEN_ARGS
                {
                    if self
                        .hooks
                        .resumed_top
                        .is_some_and(|(owner, _)| owner == frame_index)
                    {
                        self.hooks.resumed_top = None;
                    }
                    if self.hooks.yield_owner == Some(frame_index) {
                        self.hooks.yield_owner = None;
                    }
                }
                match i.op {
                    Op::Load => {
                        if i.b == 0 {
                            self.registers[a] =
                                self.programs[program_index].constants[constant_range.clone()][c];
                        }
                    }
                    Op::Move if i.c == OPEN => {
                        let count = self.top.checked_sub(b).ok_or_else(|| {
                            Error::new(ErrorKind::Runtime, 0, "invalid open result range")
                        })?;
                        self.resize_registers(self.registers.len().max(a + count));
                        self.registers.copy_within(b..b + count, a);
                        self.top = a + count;
                    }
                    Op::Move => self.registers[a] = self.registers[b],
                    Op::Bool => {
                        self.registers[a] = if c == 0 {
                            self.registers[b]
                        } else {
                            Value::Boolean(!self.registers[b].is_truthy())
                        }
                    }
                    Op::GetGlobal => self.get_table(
                        Value::Table(env),
                        self.programs[program_index].constants[constant_range.clone()][c],
                        a,
                    )?,
                    Op::SetGlobal => {
                        let key = self.programs[program_index].constants[constant_range.clone()][c];
                        let value = self.registers[a];
                        if !matches!(key, Value::String(name)
                            if self.tables[slot_index(env.0)].set_existing_string_scalar(name, value))
                        {
                            self.set_table(Value::Table(env), key, value)?;
                        }
                    }
                    Op::NewTable => {
                        let id = if self.lua51_table_order {
                            let array = table_literals::allocation_hint(u32::from(i.b))?;
                            let records = table_literals::allocation_hint(i.c)?;
                            self.try_table_with_capacity(array, records)?
                        } else if i.b == 0
                            && i.c == 1
                            && self.tables.memory().uses_global_allocator()
                        {
                            self.try_insert_table(Table::with_inline_record(), true)?
                        } else {
                            self.try_new_table()?
                        };
                        self.registers[a] = Value::Table(id);
                        self.maybe_gc()?;
                    }
                    Op::SetList => {
                        let count = if i.b == OPEN_ARGS {
                            self.top - a - 1
                        } else {
                            usize::from(i.b)
                        };
                        let table = self.registers[a];
                        self.table(table)?;
                        let Value::Table(id) = table else {
                            unreachable!("validated table")
                        };
                        let end = c
                            .checked_add(count)
                            .and_then(|end| end.checked_sub(1))
                            .ok_or_else(|| self.memory_failure())?;
                        let target = &mut self.tables[slot_index(id.0)];
                        let filled = c != 0 && end <= u32::MAX as usize && {
                            let list = &self.registers[a + 1..a + 1 + count];
                            target.set_scalar_list_in_place(c - 1, list)
                                || (i.b == OPEN_ARGS
                                    && c == 1
                                    && target.share_open_list_sequence(list))
                        };
                        if !filled {
                            let before = target.heap_bytes();
                            let result = target.grow_list_array(end);
                            let after = target.heap_bytes();
                            self.note_table_resize(before, after);
                            result.map_err(|_| self.memory_failure())?;
                            if end <= u32::MAX as usize {
                                for offset in 0..count {
                                    let value = self.registers[a + 1 + offset];
                                    let index = c + offset - 1;
                                    if matches!(
                                        value,
                                        Value::Nil | Value::Boolean(_) | Value::Number(_)
                                    ) {
                                        self.tables[slot_index(id.0)].set_grown_list(index, value);
                                    } else {
                                        let key = Value::Number((index + 1) as f64);
                                        self.reserve_gc_table_write(id, key, value)?;
                                        self.tables[slot_index(id.0)].set_grown_list(index, value);
                                        self.gc_table_write(id, key, value);
                                    }
                                }
                            } else {
                                for offset in 0..count {
                                    let value = self.registers[a + 1 + offset];
                                    self.raw_set(id, Value::Number((c + offset) as f64), value)?;
                                }
                            }
                        }
                        if i.b == OPEN_ARGS {
                            let frame_end = base + usize::from(body.registers);
                            if self.top > frame_end {
                                self.truncate_registers(frame_end);
                                self.top = frame_end;
                            }
                        }
                        if self.gc.pending {
                            self.maybe_gc()?;
                        }
                    }
                    Op::Closure => {
                        let target = if i.b == 0 {
                            c
                        } else {
                            self.programs[program_index].data.prototypes[proto_index].bindings[c]
                                .prototype as usize
                        };
                        let len = self.programs[program_index].data.prototypes[target]
                            .upvalues
                            .len();
                        let mut upvalues = self.take_captures(len)?;
                        self.functions
                            .try_reserve_medium(1)
                            .map_err(|_| self.memory_failure())?;
                        for index in 0..len {
                            let capture = if i.b == 0 {
                                self.programs[program_index].data.prototypes[target].upvalues[index]
                            } else {
                                self.programs[program_index].data.prototypes[proto_index].bindings
                                    [c]
                                    .upvalues[index]
                            };
                            upvalues.push(match capture {
                                Upvalue::Local(r) => {
                                    self.capture_register(base + usize::from(r))?
                                }
                                Upvalue::Outer(u) => {
                                    self.functions[slot_index(function.0)].upvalues[usize::from(u)]
                                }
                            });
                        }
                        self.reserve_gc_new_value()?;
                        let id = self.insert_closure(Closure {
                            program: program_index,
                            prototype: target,
                            upvalues,
                            env,
                        });
                        self.registers[a] = Value::Function(id);
                        self.gc_new_value(Value::Function(id));
                        self.maybe_gc()?;
                    }
                    Op::GetUpvalue => {
                        let id = self.functions[slot_index(function.0)].upvalues[c] as usize;
                        self.registers[a] = self.cell_value(id);
                    }
                    Op::SetUpvalue => {
                        let id = self.functions[slot_index(function.0)].upvalues[c] as usize;
                        self.set_cell(id, self.registers[a])?;
                    }
                    Op::Close => self.close_upvalues(a),
                    Op::Vararg => {
                        let argc = self.frames[frame_index].vararg_count as usize;
                        let vararg_start = self.frames[frame_index].vararg_start;
                        let wanted = if i.c == OPEN { argc } else { c };
                        let copied = wanted.min(argc);
                        self.resize_registers(self.registers.len().max(a + wanted));
                        self.registers
                            .copy_within(vararg_start..vararg_start + copied, a);
                        self.registers[a + copied..a + wanted].fill(Value::Nil);
                        self.top = a + wanted;
                    }
                    Op::GetTable => {
                        let target = self.registers[b];
                        let key = self.operand_value(base, program_index, &constant_range, i.c);
                        if let Value::Table(id) = target
                            && self.tables[slot_index(id.0)].metatable().is_none()
                        {
                            self.registers[a] = self.tables[slot_index(id.0)].get(key);
                        } else {
                            self.get_table(target, key, a)?;
                        }
                    }
                    Op::SetTable => {
                        let target = self.registers[a];
                        let key = self.operand_value(
                            base,
                            program_index,
                            &constant_range,
                            u32::from(i.b),
                        );
                        let value = self.operand_value(base, program_index, &constant_range, i.c);
                        if let Value::Table(id) = target
                            && self.tables[slot_index(id.0)].metatable().is_none()
                        {
                            self.raw_set(id, key, value)?;
                        } else {
                            self.set_table(target, key, value)?;
                        }
                        if self.gc.pending && self.frames.len() == frame_index + 1 {
                            self.maybe_gc()?;
                        }
                    }
                    Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Mod | Op::Pow => {
                        let left = self.operand_value(
                            base,
                            program_index,
                            &constant_range,
                            u32::from(i.b),
                        );
                        let right = self.operand_value(base, program_index, &constant_range, i.c);
                        if let (Value::Number(x), Value::Number(y)) = (left, right) {
                            self.registers[a] = Value::Number(Self::number_op(i.op, x, y));
                        } else {
                            self.arithmetic(i.op, left, right, a)?;
                        }
                    }
                    Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge => {
                        let left = self.operand_value(
                            base,
                            program_index,
                            &constant_range,
                            u32::from(i.b),
                        );
                        let right = self.operand_value(base, program_index, &constant_range, i.c);
                        if let (Value::Number(x), Value::Number(y)) = (left, right) {
                            self.registers[a] = Value::Boolean(match i.op {
                                Op::Eq => x == y,
                                Op::Ne => x != y,
                                Op::Lt => x < y,
                                Op::Le => x <= y,
                                Op::Gt => x > y,
                                Op::Ge => x >= y,
                                _ => unreachable!("numeric comparison opcode"),
                            });
                        } else {
                            self.compare(i.op, left, right, a)?;
                        }
                        if self.frames.len() == frame_index + 1
                            && self.hooks.mask & (hooks::LINE | hooks::COUNT) == 0
                            && let Some(next) = code.get(pc)
                        {
                            match next.op {
                                Op::Bool => {
                                    self.registers[base + usize::from(next.a)] = if next.c == 0 {
                                        self.registers[a]
                                    } else {
                                        Value::Boolean(!self.registers[a].is_truthy())
                                    };
                                    pc += 1;
                                }
                                Op::JumpFalse | Op::JumpTrue if next.b == COMPARE_BRANCH => {
                                    if self.registers[a].is_truthy() == (next.op == Op::JumpTrue) {
                                        pc = next.c as usize;
                                    } else {
                                        pc += 1;
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    Op::Concat => {
                        self.concatenate(self.registers[b], self.registers[base + c], a)?;
                        if self.frames.len() == frame_index + 1 {
                            self.maybe_gc()?;
                        }
                    }
                    Op::ConcatRange => {
                        self.concat_range(a, b, base + c)?;
                        if self.frames.len() == frame_index + 1 {
                            self.maybe_gc()?;
                        }
                    }
                    Op::Neg => {
                        if let Value::Number(x) = self.registers[b] {
                            self.registers[a] = Value::Number(-x);
                        } else {
                            self.arithmetic(Op::Neg, self.registers[b], self.registers[b], a)?;
                        }
                    }
                    Op::Not => self.registers[a] = Value::Boolean(!self.registers[b].is_truthy()),
                    Op::Len => self.length(self.registers[b], a)?,
                    Op::Jump => {
                        if i.b == NUMERIC_WHILE
                            && ignored_numeric_while != Some(pc - 1)
                            && !self.run_numeric_while(
                                code,
                                c,
                                pc - 1,
                                base,
                                program_index,
                                proto_index,
                            )
                        {
                            ignored_numeric_while = Some(pc - 1);
                        }
                        pc = c;
                    }
                    Op::JumpFalse => {
                        if !self.registers[a].is_truthy() {
                            pc = c;
                        }
                    }
                    Op::JumpTrue => {
                        if self.registers[a].is_truthy() {
                            pc = c;
                        }
                    }
                    Op::ForPrep => {
                        let start = self.number(self.registers[a]).ok_or_else(|| {
                            Error::new(
                                ErrorKind::Runtime,
                                0,
                                "'for' initial value must be a number",
                            )
                        })?;
                        let limit = self.number(self.registers[a + 1]).ok_or_else(|| {
                            Error::new(ErrorKind::Runtime, 0, "'for' limit must be a number")
                        })?;
                        let step = self.number(self.registers[a + 2]).ok_or_else(|| {
                            Error::new(ErrorKind::Runtime, 0, "'for' step must be a number")
                        })?;
                        self.registers[a] = Value::Number(start - step);
                        self.registers[a + 1] = Value::Number(limit);
                        self.registers[a + 2] = Value::Number(step);
                        if self.budget.is_some()
                            && let Some(reductions::Reduction::Applied(skipped)) = self
                                .reduce_numeric_loop(
                                    base,
                                    usize::from(i.a),
                                    c,
                                    prototype,
                                    program_index,
                                    proto_index,
                                )
                        {
                            self.remaining -= skipped;
                        }
                        pc = c;
                    }
                    Op::ForLoop => {
                        let (Value::Number(index), Value::Number(limit), Value::Number(step)) = (
                            self.registers[a],
                            self.registers[a + 1],
                            self.registers[a + 2],
                        ) else {
                            return Err(Error::new(
                                ErrorKind::Runtime,
                                0,
                                "invalid numeric for state",
                            ));
                        };
                        let next = index + step;
                        if if step > 0.0 {
                            next <= limit
                        } else {
                            next >= limit
                        } {
                            self.registers[a] = Value::Number(next);
                            self.registers[a + 3] = Value::Number(next);
                            pc = c;
                        }
                    }
                    Op::Call | Op::TailCall | Op::CallIter => {
                        let count = if i.b == OPEN_ARGS {
                            self.top.checked_sub(a + 1).ok_or_else(|| {
                                Error::new(ErrorKind::Runtime, 0, "invalid open argument range")
                            })?
                        } else {
                            usize::from(i.b)
                        };
                        if i.op == Op::CallIter
                            && (usize::from(self.frames[frame_index].barriers)
                                + usize::from(self.threads[slot_index(self.thread.0)].depth)
                                >= 197
                                || self.threads[slot_index(self.thread.0)].native_bias != 0
                                || !self.loads.is_empty())
                        {
                            self.check_iterator_call()?;
                        }
                        let actual = self.start_lua_call(
                            a,
                            count,
                            if i.op == Op::TailCall { OPEN } else { i.c },
                            i.op == Op::TailCall,
                        )?;
                        let Some(actual) = actual else {
                            if i.op == Op::CallIter {
                                self.frames.last_mut().expect("scheduled iterator").barriers += 1;
                            }
                            continue 'frames;
                        };
                        if i.op == Op::TailCall {
                            let frame = Frame {
                                pc: entry_pc,
                                ..self.frames[frame_index]
                            };
                            if let Some(count) = self.return_frame(frame, a, actual)? {
                                return Ok(Some(count));
                            }
                            continue 'frames;
                        }
                        self.finish_call(a, actual, i.c);
                        continue 'frames;
                    }
                    Op::Return => {
                        let count = if i.c == OPEN {
                            self.top.checked_sub(a).ok_or_else(|| {
                                Error::new(ErrorKind::Runtime, 0, "invalid open return range")
                            })?
                        } else {
                            c
                        };
                        let frame = Frame {
                            pc: entry_pc,
                            ..self.frames[frame_index]
                        };
                        if let Some(count) = self.return_frame(frame, a, count)? {
                            return Ok(Some(count));
                        }
                        continue 'frames;
                    }
                }
                self.frames[frame_index].pc = pc as u32;
                if self.frames.len() != frame_index + 1 {
                    continue 'frames;
                }
            }
        }
    }
}
