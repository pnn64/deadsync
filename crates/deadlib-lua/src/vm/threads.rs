//! Shared-heap Lua threads with vector context switches and an explicit scheduler.
use super::*;
pub(super) mod inline_resume;

pub(super) const CO_CREATE: u64 = 80;
pub(super) const CO_RESUME: u64 = 81;
pub(super) const CO_RUNNING: u64 = 82;
pub(super) const CO_STATUS: u64 = 83;
pub(super) const CO_WRAP: u64 = 84;
pub(super) const CO_YIELD: u64 = 85;
pub(super) const HOST_YIELDED: u32 = u32::MAX;
pub(super) const HOST_RESUME_RETURNED: u32 = u32::MAX - 1;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Status {
    Running,
    Suspended,
    Normal,
    Dead,
}

#[cfg(test)]
mod waiting_error_tests {
    use super::*;
    fn current(call: &mut HostCall<'_>) -> Result<(), Error> {
        let mut s = call.native_stack()?;
        s.push_thread()?;
        s.finish(1)
    }
    fn raise_waiting(call: &mut HostCall<'_>) -> Result<(), Error> {
        let mut s = call.native_stack()?;
        let thread = s.to_thread(1).unwrap();
        let value = s.value(2).unwrap();
        s.thread_stack(thread)?.push(value)?;
        let mut error = s.raise(value);
        error.target_thread = Some(thread);
        Err(error)
    }
    fn ignore_nested_error(call: &mut HostCall<'_>) -> Result<(), Error> {
        let function = call.arguments()[0];
        let _ = call.call(function, &[]);
        Ok(())
    }
    fn setup() -> Vm {
        let mut vm = Vm::new();
        for (name, callback) in [
            (b"current".as_slice(), current as HostFunction),
            (b"raise_waiting", raise_waiting),
            (b"ignore_nested_error", ignore_nested_error),
        ] {
            let f = vm.new_host_function(callback, &[]).unwrap();
            vm.set_global(name, f).unwrap();
        }
        vm
    }
    #[test]
    fn a_rust_protected_call_on_the_wrong_thread_cannot_swallow_a_nonlocal_error() {
        let mut vm = setup();
        vm.execute(&crate::compile(b"local parent=current();local token={};local after=false;local child=coroutine.create(function()ignore_nested_error(function()raise_waiting(parent,token)end);after=true end);local ok,e=pcall(function()return coroutine.resume(child)end);assert(not ok and e==token and not after and coroutine.status(child)=='normal');local weak=setmetatable({child},{__mode='v'});child=nil;collectgarbage();collectgarbage();assert(weak[1]==nil)").unwrap()).unwrap();
    }
    #[test]
    fn public_execution_errors_do_not_retain_an_internal_thread_destination() {
        let mut vm = setup();
        let e=vm.execute(&crate::compile(b"marker={};local parent=current();child=coroutine.create(function()raise_waiting(parent,marker)end);return coroutine.resume(child)").unwrap()).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::Runtime);
        assert_eq!(e.target_thread, None);
        assert_eq!(e.value(), Some(vm.get_global(b"marker").unwrap()));
        assert_eq!(vm.execute(&crate::compile(b"assert(coroutine.status(child)=='normal');child=nil;collectgarbage();return 42").unwrap()).unwrap(),&[Value::Number(42.)]);
    }
}
/// Lua 5.1 execution status retained by a thread, separate from coroutine.status.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum NativeThreadStatus {
    /// Fresh, running, normal or successfully completed execution.
    Ok = 0,
    /// Execution is suspended at a yield.
    Yielded = 1,
    /// The coroutine failed with an unprotected runtime error.
    RuntimeError = 2,
    /// Execution failed because a fallible VM allocation failed.
    MemoryError = 4,
    /// Execution failed while processing an error.
    ErrorHandler = 5,
}
impl NativeThreadStatus {
    pub(crate) fn for_error(error: &Error) -> Self {
        if error.kind() == ErrorKind::Memory {
            Self::MemoryError
        } else if error.bypass_handler {
            Self::ErrorHandler
        } else {
            Self::RuntimeError
        }
    }
}
impl Status {
    fn name(self) -> &'static [u8] {
        match self {
            Self::Running => b"running",
            Self::Suspended => b"suspended",
            Self::Normal => b"normal",
            Self::Dead => b"dead",
        }
    }
}

#[derive(Debug)]
pub(super) enum NativeKind {
    Builtin(u64),
    Match,
    Wrap,
    Lines,
    Host(host::Function),
    StandaloneMain,
    StandaloneTraceback,
}
#[derive(Debug)]
pub(super) struct NativeClosure {
    pub env: TableId,
    pub kind: NativeKind,
    pub captures: Buffer<Value>,
}
impl NativeClosure {
    pub(super) fn heap_bytes(&self) -> usize {
        let data = match &self.kind {
            NativeKind::Host(function) => function.heap_bytes(),
            _ => 0,
        };
        self.captures.capacity() * size_of::<Value>() + data
    }
}

#[derive(Debug)]
pub(super) enum Transition {
    Resume(ThreadId),
    Yield {
        source: usize,
        count: usize,
        native_level: Option<u16>,
    },
    HookYield {
        base: usize,
        top: usize,
    },
}

#[derive(Debug)]
pub(super) struct Thread {
    pub(super) registers: Buffer<Value>,
    pub(super) frames: Buffer<Frame>,
    pub(super) call_slots: u16,
    pub(super) open_upvalues: Buffer<u32>,
    pub(super) open_upvalue_limit: usize,
    pub(super) globals: TableId,
    pub(super) top: usize,
    pub(super) active_native: Option<usize>,
    pub(super) substitutions: Buffer<strings::Substitution>,
    pub(super) sorts: Buffer<tables::Sort>,
    pub(super) loads: Buffer<loads::Loading>,
    pub(super) tracebacks: Buffer<traces::Traceback>,
    pub(super) hooks: hooks::Hooks,
    pub(super) entry: Option<(usize, usize)>,
    pub(super) api_stack: std::ops::Range<usize>,
    pub(super) native_resumer: bool,
    pub(super) native_level: u16,
    pub(super) abandoned: bool,
    pub(super) native_bias: u16,
    pub(super) native_base_calls: u16,
    pub(super) resumed_values: Option<std::ops::Range<usize>>,
    pub(super) status: Status,
    pub(super) resume_status: NativeThreadStatus,
    pub(super) resumer: Option<ThreadId>,
    pub(super) depth: u16,
    pub(super) line: u32,
    pub(super) host_states: Buffer<host::ThreadData>,
}
impl Thread {
    fn plain_suspended_builtin(&self, builtin: u64) -> Option<(Frame, Frame)> {
        let [.., caller, frame] = &*self.frames else {
            return None;
        };
        if !matches!(caller.function(), FrameKind::Lua(_))
            || !matches!(frame.function(), FrameKind::Native(id) if id == builtin)
            || frame.pc != 1
            || self.active_native.is_some()
            || !self.open_upvalues.is_empty()
            || self.hooks.mask != 0
            || self.hooks.enter.is_some()
            || self.hooks.tail.is_some()
            || self.hooks.running.is_some()
            || self.hooks.host_running.is_some()
            || self.hooks.resumed_top.is_some()
            || self.hooks.yield_owner.is_some()
            || !self.hooks.popped.is_empty()
            || !self.hooks.hidden.is_empty()
        {
            return None;
        }
        Some((*caller, *frame))
    }

    /// Complete a suspended builtin before bringing this Lua stack active.
    /// Its real native frame remains visible for the entire suspension.
    fn finish_plain_builtin(
        &mut self,
        builtin: u64,
        first: Option<Value>,
        values: &[Value],
    ) -> bool {
        let Some((_, frame)) = self.plain_suspended_builtin(builtin) else {
            return false;
        };
        if builtin == CO_YIELD && self.api_stack.end + values.len() < frame.vararg_start {
            return false;
        }
        let actual = values.len() + usize::from(first.is_some());
        let wanted = if frame.wanted == FRAME_OPEN {
            actual
        } else {
            usize::from(frame.wanted)
        };
        let mut start = frame.result;
        let end = start + wanted;
        if end > self.registers.len() || frame.stack_start > self.registers.len() {
            return false;
        }
        if wanted != 0
            && let Some(first) = first
        {
            self.registers[start] = first;
            start += 1;
        }
        let output = &mut self.registers[start..end];
        let copied = output.len().min(values.len());
        output[..copied].copy_from_slice(&values[..copied]);
        output[copied..].fill(Value::Nil);
        self.registers.truncate(frame.stack_start.max(end));
        self.top = end;
        self.frames.pop();
        true
    }

    pub fn main(globals: TableId, memory: Memory) -> Self {
        Self {
            registers: Buffer::new_in(memory.clone()),
            frames: Buffer::new_in(memory.clone()),
            call_slots: 8,
            open_upvalues: Buffer::new_in(memory.clone()),
            open_upvalue_limit: 0,
            globals,
            top: 0,
            active_native: None,
            substitutions: Buffer::new_in(memory.clone()),
            sorts: Buffer::new_in(memory.clone()),
            loads: Buffer::new_in(memory.clone()),
            tracebacks: Buffer::new_in(memory.clone()),
            hooks: hooks::Hooks::new_in(memory.clone()),
            entry: None,
            api_stack: 0..0,
            native_resumer: false,
            native_level: 0,
            abandoned: false,
            native_bias: 0,
            native_base_calls: 0,
            resumed_values: None,
            status: Status::Running,
            resume_status: NativeThreadStatus::Ok,
            resumer: None,
            depth: 0,
            line: 0,
            host_states: Buffer::new_in(memory),
        }
    }
    fn new(entry: FunctionId, globals: TableId, memory: Memory) -> Result<Self, Error> {
        let mut registers = Buffer::new_in(memory.clone());
        registers.try_reserve_exact(1)?;
        registers.push(Value::Function(entry));
        Ok(Self {
            registers,
            top: 1,
            api_stack: 0..1,
            globals,
            status: Status::Suspended,
            ..Self::main(globals, memory)
        })
    }
}

impl Vm {
    pub(super) fn calling_function(&self, thread: ThreadId) -> Option<Value> {
        // Scheduler continuations do not replace Lua's current call identity.
        self.debug_frames(thread)
            .iter()
            .rev()
            .find(|f| f.is_call())
            .map(|frame| match frame.function() {
                FrameKind::Lua(id) => Value::Function(id),
                FrameKind::Native(id) => Value::Native(id),
            })
    }
    pub(super) fn closure_environment(&self, function: Value) -> Option<TableId> {
        match function {
            Value::Function(id) => Some(self.functions[slot_index(id.0)].env),
            Value::Native(id) => Some(self.native_environment(id)),
            _ => None,
        }
    }
    pub(super) fn set_closure_environment(
        &mut self,
        function: Value,
        env: TableId,
    ) -> Result<(), Error> {
        self.reserve_gc_barrier(function, Value::Table(env))?;
        match function {
            Value::Function(id) => {
                self.functions[slot_index(id.0)].env = env;
                self.gc_barrier(function, Value::Table(env));
            }
            Value::Native(id) => self.set_native_environment(id, env)?,
            _ => unreachable!("validated calling function"),
        }
        Ok(())
    }
    pub(super) fn calling_environment(&self, thread: ThreadId) -> TableId {
        self.calling_function(thread)
            .and_then(|f| self.closure_environment(f))
            .unwrap_or_else(|| self.thread_environment(thread))
    }
    pub(super) fn allocate_thread(&mut self) -> Result<ThreadId, Error> {
        self.reserve_gc_new_value()?;
        let id = ThreadId(
            self.threads
                .try_insert(Thread {
                    status: Status::Suspended,
                    hooks: self.hooks.inherited(),
                    ..Thread::main(self.globals, self.threads.memory().clone())
                })
                .map_err(|_| self.memory_failure())?,
        );
        self.gc_new_value(Value::Thread(id));
        Ok(id)
    }
    pub(super) fn coroutine_status(&self, id: ThreadId) -> Status {
        if id == self.thread {
            return Status::Running;
        }
        let state = &self.threads[slot_index(id.0)];
        if state.resume_status == NativeThreadStatus::Ok
            && state.frames.is_empty()
            && state.status != Status::Normal
        {
            if state.api_stack.is_empty() {
                Status::Dead
            } else {
                Status::Suspended
            }
        } else {
            state.status
        }
    }
    pub(super) fn open_threads(&mut self) -> Result<(), Error> {
        let table = self.try_new_table()?;
        for (i, name) in [
            b"create".as_slice(),
            b"resume",
            b"running",
            b"status",
            b"wrap",
            b"yield",
        ]
        .iter()
        .enumerate()
        {
            let name = self.try_intern(name)?;
            self.raw_set(table, name, Value::Native(CO_CREATE + i as u64))?;
        }
        self.set_global(b"coroutine", Value::Table(table))?;
        Ok(())
    }
    pub(super) fn new_native(
        &mut self,
        kind: NativeKind,
        captures: &[Value],
    ) -> Result<Value, Error> {
        let env = self.calling_environment(self.thread);
        let mut owned = self
            .compile_spare
            .bindings
            .take_native(captures.len(), self.native_closures.memory())
            .map_err(|_| self.memory_failure())?;
        owned.extend_from_slice(captures);
        let closure = NativeClosure {
            env,
            kind,
            captures: owned,
        };
        let bytes = closure.heap_bytes();
        self.reserve_gc_new_value()?;
        let id = self
            .native_closures
            .try_insert(closure)
            .map_err(|_| self.memory_failure())?;
        self.object_payload_bytes += bytes;
        self.native_closures.note_alloc(bytes);
        self.gc_new_value(Value::Native(id));
        Ok(Value::Native(id))
    }
    pub(super) fn scheduled_native(&self, id: u64) -> u8 {
        match id {
            host::stack::body::WRAP => return 1,
            host::stack::body::MAIN => return 2,
            host::stack::body::TRACEBACK => return 3,
            _ => {}
        }
        if id < strings::ITERATOR_FIRST {
            return 0;
        }
        match self.native_closures.get(id).map(|c| &c.kind) {
            Some(NativeKind::Wrap) => 1,
            Some(NativeKind::StandaloneMain) => 2,
            Some(NativeKind::StandaloneTraceback) => 3,
            _ => 0,
        }
    }
    pub(super) fn native_environment(&self, id: u64) -> TableId {
        if id >= strings::ITERATOR_FIRST {
            self.native_closures[slot_index(id)].env
        } else {
            self.builtin_envs
                .get(id as usize)
                .copied()
                .flatten()
                .unwrap_or(self.initial_globals)
        }
    }
    pub(super) fn set_native_environment(&mut self, id: u64, env: TableId) -> Result<(), Error> {
        self.reserve_gc_barrier(Value::Native(id), Value::Table(env))?;
        if id >= strings::ITERATOR_FIRST {
            self.native_closures[slot_index(id)].env = env;
        } else {
            self.builtin_envs[id as usize] = Some(env);
        }
        self.gc_barrier(Value::Native(id), Value::Table(env));
        Ok(())
    }
    pub(super) fn thread_environment(&self, id: ThreadId) -> TableId {
        if id == self.thread {
            self.globals
        } else {
            self.threads[slot_index(id.0)].globals
        }
    }
    pub(super) fn set_thread_environment(
        &mut self,
        id: ThreadId,
        env: TableId,
    ) -> Result<(), Error> {
        self.reserve_gc_barrier(Value::Thread(id), Value::Table(env))?;
        if id == self.thread {
            self.globals = env;
        } else {
            self.threads[slot_index(id.0)].globals = env;
        }
        self.gc_barrier(Value::Thread(id), Value::Table(env));
        Ok(())
    }
    pub(super) fn cell_value(&self, id: usize) -> Value {
        match self.upvalues[id] {
            Cell::Closed(value) => value,
            Cell::Open(thread, register) => {
                if thread == self.thread {
                    self.registers[register]
                } else {
                    self.threads[slot_index(thread.0)].registers[register]
                }
            }
        }
    }
    pub(super) fn set_cell(&mut self, id: usize, value: Value) -> Result<(), Error> {
        self.reserve_gc_cell(id, value)?;
        match self.upvalues[id] {
            Cell::Closed(_) => self.upvalues[id] = Cell::Closed(value),
            Cell::Open(thread, register) => {
                if thread == self.thread {
                    self.registers[register] = value;
                } else {
                    self.threads[slot_index(thread.0)].registers[register] = value;
                }
            }
        }
        self.gc_cell_barrier(id, value);
        Ok(())
    }
    // Active vectors stay directly in Vm for ordinary dispatch. Switching swaps
    // ownership with the inactive thread slots; it never copies stack contents.
    pub(super) fn switch_thread(&mut self, id: ThreadId, line: &mut u32) {
        if id == self.thread {
            return;
        }
        let (outgoing, incoming) = self
            .threads
            .distinct_slots_mut(slot_index(self.thread.0), slot_index(id.0));
        // Move each active field directly between disjoint locations. The
        // outgoing thread's placeholder becomes the incoming thread's.
        use crate::memory::rotate_thread_field;
        #[inline(always)]
        fn exchange<T: Copy>(active: &mut T, outgoing: &mut T, incoming: &mut T) {
            std::mem::swap(active, outgoing);
            std::mem::swap(active, incoming);
        }
        rotate_thread_field(
            &mut self.registers,
            &mut outgoing.registers,
            &mut incoming.registers,
        );
        rotate_thread_field(&mut self.frames, &mut outgoing.frames, &mut incoming.frames);
        exchange(
            &mut self.call_slots,
            &mut outgoing.call_slots,
            &mut incoming.call_slots,
        );
        rotate_thread_field(
            &mut self.open_upvalues,
            &mut outgoing.open_upvalues,
            &mut incoming.open_upvalues,
        );
        exchange(
            &mut self.open_upvalue_limit,
            &mut outgoing.open_upvalue_limit,
            &mut incoming.open_upvalue_limit,
        );
        exchange(
            &mut self.globals,
            &mut outgoing.globals,
            &mut incoming.globals,
        );
        exchange(&mut self.top, &mut outgoing.top, &mut incoming.top);
        exchange(
            &mut self.active_native,
            &mut outgoing.active_native,
            &mut incoming.active_native,
        );
        // Empty global vectors have no storage, no elements and no distinct
        // allocator domain to transfer. Most coroutine switches need only
        // the actual Lua registers/frames and the scalar control fields.
        let cold_capacity = self.substitutions.capacity()
            | outgoing.substitutions.capacity()
            | incoming.substitutions.capacity()
            | self.sorts.capacity()
            | outgoing.sorts.capacity()
            | incoming.sorts.capacity()
            | self.loads.capacity()
            | outgoing.loads.capacity()
            | incoming.loads.capacity()
            | self.tracebacks.capacity()
            | outgoing.tracebacks.capacity()
            | incoming.tracebacks.capacity();
        if cold_capacity != 0 || !self.registers.memory().uses_global_allocator() {
            rotate_thread_field(
                &mut self.substitutions,
                &mut outgoing.substitutions,
                &mut incoming.substitutions,
            );
            rotate_thread_field(&mut self.sorts, &mut outgoing.sorts, &mut incoming.sorts);
            rotate_thread_field(&mut self.loads, &mut outgoing.loads, &mut incoming.loads);
            rotate_thread_field(
                &mut self.tracebacks,
                &mut outgoing.tracebacks,
                &mut incoming.tracebacks,
            );
        } else {
            #[cfg(debug_assertions)]
            {
                debug_assert!(
                    self.substitutions.is_empty()
                        && self.substitutions.memory().uses_global_allocator()
                );
                debug_assert!(
                    outgoing.substitutions.is_empty()
                        && outgoing.substitutions.memory().uses_global_allocator()
                );
                debug_assert!(
                    incoming.substitutions.is_empty()
                        && incoming.substitutions.memory().uses_global_allocator()
                );
                debug_assert!(self.sorts.is_empty() && self.sorts.memory().uses_global_allocator());
                debug_assert!(
                    outgoing.sorts.is_empty() && outgoing.sorts.memory().uses_global_allocator()
                );
                debug_assert!(
                    incoming.sorts.is_empty() && incoming.sorts.memory().uses_global_allocator()
                );
                debug_assert!(self.loads.is_empty() && self.loads.memory().uses_global_allocator());
                debug_assert!(
                    outgoing.loads.is_empty() && outgoing.loads.memory().uses_global_allocator()
                );
                debug_assert!(
                    incoming.loads.is_empty() && incoming.loads.memory().uses_global_allocator()
                );
                debug_assert!(
                    self.tracebacks.is_empty() && self.tracebacks.memory().uses_global_allocator()
                );
                debug_assert!(
                    outgoing.tracebacks.is_empty()
                        && outgoing.tracebacks.memory().uses_global_allocator()
                );
                debug_assert!(
                    incoming.tracebacks.is_empty()
                        && incoming.tracebacks.memory().uses_global_allocator()
                );
            }
        }
        // Three untouched global records own no hook controls or storage.
        // Their placeholders are interchangeable; all used/custom records
        // retain their exact three-way ownership rotation.
        if !(self.hooks.untouched_global()
            && outgoing.hooks.untouched_global()
            && incoming.hooks.untouched_global())
        {
            rotate_thread_field(&mut self.hooks, &mut outgoing.hooks, &mut incoming.hooks);
        }
        exchange(line, &mut outgoing.line, &mut incoming.line);
        self.thread = id;
    }
    pub(super) fn apply_transition(&mut self, line: &mut u32) -> Result<Option<usize>, Error> {
        match self.transition.take() {
            None => {}
            Some(Transition::Resume(id)) => {
                self.switch_thread(id, line);
                if let Some((call, count)) = self.threads[slot_index(id.0)].entry.take()
                    && let Some(actual) = self.start_lua_call(call, count, OPEN, false)?
                {
                    self.top = call + actual;
                    return Ok(Some(self.top));
                }
            }
            Some(Transition::Yield {
                source,
                count,
                native_level,
            }) => {
                return self.yield_thread(source..source + count, native_level, line);
            }
            Some(Transition::HookYield { base, top }) => {
                return self.yield_thread(base..top, None, line);
            }
        }
        Ok(None)
    }
    fn yield_thread(
        &mut self,
        range: std::ops::Range<usize>,
        native_level: Option<u16>,
        line: &mut u32,
    ) -> Result<Option<usize>, Error> {
        if let Some(scope) = self
            .api_calls
            .iter_mut()
            .rev()
            .find(|s| s.thread == self.thread)
        {
            scope.yielded = Some(range.clone());
            let state = &mut self.threads[slot_index(self.thread.0)];
            state.resume_status = NativeThreadStatus::Yielded;
            state.status = Status::Suspended;
            self.top = range.end;
            state.api_stack = range;
            return Ok(Some(0));
        }
        Ok(self
            .finish_thread_range(range, false, true, native_level, line)?
            .then_some(0))
    }
    pub(super) fn finish_thread(
        &mut self,
        source: usize,
        count: usize,
        failed: bool,
        suspended: bool,
        line: &mut u32,
    ) -> Result<bool, Error> {
        self.finish_thread_range(source..source + count, failed, suspended, None, line)
    }
    fn finish_thread_range(
        &mut self,
        values: std::ops::Range<usize>,
        failed: bool,
        suspended: bool,
        native_level: Option<u16>,
        line: &mut u32,
    ) -> Result<bool, Error> {
        let source = values.start;
        let inverted = values.end < values.start;
        let count = if inverted { 1 } else { values.len() };
        let prefix = self.reserve_thread_return(count)?;
        let id = self.thread;
        let current_level = || {
            let host = self.frames.last().is_some_and(
                |f| matches!(f.function(), FrameKind::Native(id) if self.host_callback(id).is_some()),
            );
            self.native_calls_for(id, self.frames.len())
                .wrapping_sub(u16::from(host))
                .wrapping_sub(1)
        };
        debug_assert!(native_level.is_none_or(|level| level == current_level()));
        let level = native_level.unwrap_or_else(current_level);
        self.threads[slot_index(id.0)].native_level = level;
        let parent = self.threads[slot_index(id.0)]
            .resumer
            .take()
            .expect("resumed coroutine has a parent");
        if std::mem::take(&mut self.threads[slot_index(id.0)].native_resumer) {
            let state = &mut self.threads[slot_index(id.0)];
            state.status = if suspended {
                Status::Suspended
            } else {
                Status::Dead
            };
            state.resume_status = if failed {
                state.resume_status
            } else if suspended {
                NativeThreadStatus::Yielded
            } else {
                NativeThreadStatus::Ok
            };
            let base = if suspended {
                source
            } else if failed {
                state.api_stack.start
            } else {
                0
            };
            state.api_stack = base..values.end;
            self.top = values.end;
            self.threads[slot_index(parent.0)].status = Status::Running;
            self.switch_thread(parent, line);
            return Ok(true);
        }
        let parent_function = if inverted {
            self.calling_function(parent).unwrap_or(Value::Nil)
        } else {
            Value::Nil
        };
        let direct = suspended
            && !failed
            && !inverted
            && prefix == 1
            && self.sort_fast_context()
            && self.can_skip_gc_checkpoint();
        let caller = &mut self.threads[slot_index(parent.0)];
        if direct
            && caller.finish_plain_builtin(
                CO_RESUME,
                Some(Value::Boolean(true)),
                &self.registers[values.clone()],
            )
        {
            caller.status = Status::Running;
            let state = &mut self.threads[slot_index(id.0)];
            state.status = Status::Suspended;
            state.resume_status = NativeThreadStatus::Yielded;
            state.api_stack = source..source;
            self.top = source;
            self.gc.pending = false;
            self.switch_thread(parent, line);
            return Ok(false);
        }
        let frame = caller
            .frames
            .last_mut()
            .expect("resumer has an awaiting frame");
        let base = frame.base;
        let arguments = frame.argc();
        caller.registers.resize(
            caller
                .registers
                .len()
                .max(base + arguments + prefix + count),
            Value::Nil,
        );
        if prefix != 0 {
            caller.registers[base + arguments] = Value::Boolean(!failed && !inverted);
        }
        if inverted {
            // auxresume passes the signed offset to lua_xmove. A negative
            // count advances the source top and copies no values; coresume
            // then treats that offset as its failure flag. Its remaining C
            // slot is the thread argument (or the wrap closure below base).
            caller.registers[base + arguments + prefix] = if prefix != 0 {
                Value::Thread(id)
            } else {
                parent_function
            };
        } else {
            caller.registers[base + arguments + prefix..base + arguments + prefix + count]
                .copy_from_slice(&self.registers[values]);
        }
        caller.top = base + arguments + prefix + count;
        frame.vararg_start = base;
        frame.vararg_count = (arguments + prefix + count) as u32;
        // Low two bits select the continuation; higher bits retain the C
        // argument prefix below its results, including return-hook aliases.
        frame.pc = ((arguments as u32) << 2) | if failed || inverted { 3 } else { 2 };
        caller.status = Status::Running;
        self.threads[slot_index(id.0)].status = if suspended {
            Status::Suspended
        } else {
            Status::Dead
        };
        self.threads[slot_index(id.0)].resume_status = if failed {
            self.threads[slot_index(id.0)].resume_status
        } else if suspended {
            NativeThreadStatus::Yielded
        } else {
            NativeThreadStatus::Ok
        };
        if suspended {
            self.threads[slot_index(id.0)].api_stack = source..source;
            self.top = source;
        } else if !failed {
            self.threads[slot_index(id.0)].api_stack = 0..0;
            self.top = 0;
        }
        if !suspended && !failed {
            self.registers.clear();
        }
        self.switch_thread(parent, line);
        Ok(false)
    }
    fn reserve_thread_return(&mut self, count: usize) -> Result<usize, Error> {
        let child = &self.threads[slot_index(self.thread.0)];
        if child.native_resumer {
            return Ok(0);
        }
        let parent = child.resumer.expect("returning thread has a resumer");
        let index = self.threads[slot_index(parent.0)].frames.len() - 1;
        let body = self.body_code(parent, index);
        let caller = &mut self.threads[slot_index(parent.0)];
        let frame = caller.frames[index];
        let prefix = usize::from(
            body == Some(CO_RESUME) || matches!(frame.function(), FrameKind::Native(CO_RESUME)),
        );
        let needed = frame.base + frame.argc() + prefix + count;
        let before = caller.registers.capacity();
        let reserved = caller
            .registers
            .try_reserve(needed.saturating_sub(caller.registers.len()));
        let growth = (caller.registers.capacity() - before) * size_of::<Value>();
        self.threads.note_alloc(growth);
        reserved.map(|()| prefix).map_err(|_| self.memory_failure())
    }
    pub(super) fn fail_thread(&mut self, error: &Error, line: &mut u32) -> Result<(), Error> {
        let child = self.thread;
        let parent = self.threads[slot_index(child.0)]
            .resumer
            .expect("failed thread has a resumer");
        if let Err(error) = self.try_fail_thread(error, line) {
            // If delivery itself cannot reserve storage, propagate that failure
            // to the waiting caller. Close captures before releasing child slots.
            self.abort_threads_to(parent, line);
            self.threads[slot_index(child.0)].resume_status = NativeThreadStatus::for_error(&error);
            return Err(error);
        }
        Ok(())
    }
    fn try_fail_thread(&mut self, error: &Error, line: &mut u32) -> Result<(), Error> {
        let value = self.error_value(error, 1)?;
        let frame = self.frames.last().copied();
        let (base, count, raw, append) = match frame {
            Some(frame) => match frame.function() {
                FrameKind::Native(id) => {
                    let base = frame.vararg_start;
                    let count = if id == 1 {
                        frame.argc().min(1)
                    } else {
                        frame.argc()
                    };
                    let append = self.scheduled_native(id) != 1
                        && (id != 1
                            || self.registers[base..base + count].last().copied() != Some(value));
                    (base, count, None, append)
                }
                FrameKind::Lua(id) => {
                    let function = &self.functions[slot_index(id.0)];
                    let count = self.programs[function.program].data.prototypes[function.prototype]
                        .debug_registers();
                    let raw = self.try_intern(error.message_bytes())?;
                    (frame.base, count, Some(raw), true)
                }
            },
            None => (0, self.registers.len(), None, true),
        };
        let end = base + count + usize::from(raw.is_some()) + usize::from(append);
        self.reserve_registers(end + 1)?;
        self.reserve_thread_return(1)?;
        self.threads[slot_index(self.thread.0)].resume_status =
            NativeThreadStatus::for_error(error);
        self.discard_finalizers(0);
        self.resize_registers(self.registers.len().max(end + 1));
        if let Some(raw) = raw {
            self.registers[base + count] = raw;
        }
        if append {
            self.registers[end - 1] = value;
        }
        self.top = end;
        self.threads[slot_index(self.thread.0)].api_stack = base..end;
        if frame.is_some_and(|frame| matches!(frame.function(), FrameKind::Native(_))) {
            let frame = self.frames.last_mut().unwrap();
            frame.base = base;
            frame.stack_start = base;
            frame.vararg_count = (end - base) as u32;
        }
        self.truncate_registers(end);
        self.registers.push(value);
        // Healthy delivery retains faulting frames and captures for inspection.
        self.finish_thread(end, 1, true, false, line)?;
        Ok(())
    }
    pub(super) fn abort_threads(&mut self, line: &mut u32) {
        self.abort_threads_to(self.main, line);
    }
    pub(super) fn leave_threads_to(
        &mut self,
        target: ThreadId,
        line: &mut u32,
    ) -> Result<(), Error> {
        // A jump to another state abandons these invocations. Their frames and
        // open cells remain inspectable until the threads become unreachable.
        self.transition = None;
        while self.thread != target {
            let id = self.thread;
            let host=self.frames.last().is_some_and(|frame| {
                frame.pc!=HOST_RESUME_RETURNED && matches!(frame.function(),FrameKind::Native(id)if self.host_callback(id).is_some())
            });
            let level = self
                .native_calls_for(id, self.frames.len())
                .wrapping_sub(u16::from(host));
            let state = &mut self.threads[slot_index(id.0)];
            let parent = state
                .resumer
                .take()
                .ok_or_else(|| Error::runtime_static("invalid nonlocal error destination"))?;
            state.status = Status::Normal;
            state.abandoned = true;
            state.native_level = level;
            state.native_resumer = false;
            state.resumed_values = None;
            self.switch_thread(parent, line);
        }
        // A panic callback can reset this waiting owner before an error leaves
        // its child. Restoring the Rust invocation must not revive that state.
        let state = &mut self.threads[slot_index(target.0)];
        if state.status != Status::Dead || !self.frames.is_empty() {
            state.status = Status::Running;
        }
        Ok(())
    }
    pub(super) fn abort_threads_to(&mut self, target: ThreadId, line: &mut u32) {
        self.transition = None;
        while self.thread != target {
            let id = self.thread;
            let parent = self.threads[slot_index(id.0)]
                .resumer
                .take()
                .expect("active thread has a resumer");
            self.close_upvalues(0);
            self.discard_finalizers(0);
            self.frames.clear();
            self.restore_calls();
            self.trim_substitutions();
            self.sorts.clear();
            self.trim_loads();
            self.trim_tracebacks();
            self.trim_hooks();
            self.registers.clear();
            self.top = 0;
            self.threads[slot_index(id.0)].api_stack = 0..0;
            self.threads[slot_index(id.0)].native_resumer = false;
            self.threads[slot_index(id.0)].resumed_values = None;
            self.threads[slot_index(id.0)].status = Status::Dead;
            self.threads[slot_index(id.0)].resume_status = NativeThreadStatus::RuntimeError;
            self.switch_thread(parent, line);
        }
        self.threads[slot_index(target.0)].status = Status::Running;
    }
    #[inline(never)]
    pub(super) fn coroutine_native(
        &mut self,
        id: u64,
        base: usize,
        count: usize,
    ) -> Result<usize, Error> {
        let result = match id {
            CO_CREATE | CO_WRAP => {
                let Value::Function(entry) = self.argument(base, count, 0) else {
                    return Err(self.argument_error(0, b"Lua function expected"));
                };
                let state = Thread::new(entry, self.globals, self.threads.memory().clone())
                    .map_err(|_| self.memory_failure())?;
                self.reserve_gc_new_value()?;
                let thread = ThreadId(
                    self.threads
                        .try_insert(state)
                        .map_err(|_| self.memory_failure())?,
                );
                self.threads.note_alloc(size_of::<Value>());
                self.threads[slot_index(thread.0)].hooks = self.hooks.inherited();
                self.gc_new_value(Value::Thread(thread));
                if id == CO_WRAP {
                    self.new_native(NativeKind::Wrap, &[Value::Thread(thread)])?
                } else {
                    Value::Thread(thread)
                }
            }
            CO_RUNNING => {
                if self.thread == self.main {
                    Value::Nil
                } else {
                    Value::Thread(self.thread)
                }
            }
            CO_STATUS => {
                let Value::Thread(thread) = self.argument(base, count, 0) else {
                    return Err(self.argument_error(0, b"coroutine expected"));
                };
                let status = self.coroutine_status(thread);
                self.try_intern(status.name())?
            }
            _ => unreachable!("coroutine continuations are scheduled"),
        };
        self.registers[base] = result;
        Ok(1)
    }
    pub(super) fn native_depth(&self, end: usize) -> usize {
        usize::from(self.native_calls_for(self.thread, end).wrapping_sub(1))
    }
    pub(super) fn native_calls_for(&self, thread: ThreadId, end: usize) -> u16 {
        let frames = self.debug_frames(thread);
        let iterators = frames[..end]
            .windows(2)
            .filter(|pair| {
                if pair[1].barriers <= pair[0].barriers {
                    return false;
                }
                let FrameKind::Lua(id) = pair[0].function() else {
                    return false;
                };
                let closure = &self.functions[slot_index(id.0)];
                let prototype = &self.programs[closure.program].data.prototypes[closure.prototype];
                pair[0]
                    .pc
                    .checked_sub(1)
                    .and_then(|pc| prototype.code().get(pc as usize))
                    .is_some_and(|i| i.op == Op::CallIter)
            })
            .count();
        let boundaries = frames[..end]
            .iter().enumerate()
            .filter(|(index, f)| {
                // These frames add no C-call depth unless a host has
                // attached a builtin body. Iterator boundaries are counted
                // separately above even when they call a Lua function.
                if self.native_bodies.is_empty()
                    && matches!(f.function(), FrameKind::Lua(_) | FrameKind::Native(CO_RESUME | CO_YIELD))
                {
                    return false;
                }
                if f.pc == host::API_YIELDED && matches!(f.function(), FrameKind::Native(CONT_RAW | CONT_BOOL | CONT_NOT | CONT_IGNORE)) {
                    return false;
                }
                if frames.get(index + 1).is_some_and(|next| {
                    matches!(next.function(), FrameKind::Native(CONT_RETURN))
                        || (matches!(next.function(), FrameKind::Native(CONT_HOOK | CONT_NATIVE_HOOK)) && f.pc == 0)
                }) { return false; }
                // The standalone outer main is the implicit root C call,
                // already accounted for by the depth-limit convention.
                let host = f.pc!=HOST_RESUME_RETURNED && matches!(f.function(), FrameKind::Native(id) if self.host_callback(id).is_some())
                    && !frames[index + 1..end].iter()
                        .take_while(|next| !next.is_call())
                        .any(|next| matches!(next.function(), FrameKind::Native(CONT_GC)));
                let hook_call = matches!(f.function(), FrameKind::Native(CONT_NATIVE_HOOK))
                    && frames[index + 1..end].iter().take_while(|next| !next.is_call()).any(|next| {
                        matches!(next.function(), FrameKind::Native(CONT_HOST_META))
                            || (matches!(next.function(), FrameKind::Native(CONT_HOST_CALL | CONT_HOST_PCALL)) && next.wanted == FRAME_OPEN)
                    });
                let kind = self.body_code(thread, *index).map_or(f.function(), FrameKind::Native);
                matches!(
                    kind,
                    FrameKind::Native(
                        PCALL
                            | debug::CONSOLE
                            | XPCALL
                            | TOSTRING
                            | PRINT
                            | DO_FILE
                            | package::REQUIRE
                            | package::MODULE
                            | strings::STR_GSUB
                            | tables::TAB_FOREACH
                            | tables::TAB_FOREACHI
                            | tables::TAB_SORT
                            | CONT_RAW
                            | CONT_BOOL
                            | CONT_NOT
                            | CONT_IGNORE
                            | CONT_HANDLER
                            | CONT_GC
                            | CONT_HOOK
                            | CONT_STANDALONE
                    )
                ) || (matches!(f.function(), FrameKind::Native(id) if self.scheduled_native(id) == 3))
                    || host || hook_call
                    || (loads::protected(kind)
                        && !matches!(kind, FrameKind::Native(CONT_HOST_LOAD))
                        && matches!(f.pc, 1 | 3))
            })
            .count();
        ((usize::from(self.threads[slot_index(thread.0)].depth)
            + boundaries
            + iterators
            + self.parser_nesting_for(thread, end)
            + 1) as u16)
            .wrapping_add(self.threads[slot_index(thread.0)].native_bias)
    }

    pub(super) fn thread_call_level(&self, thread: ThreadId) -> u16 {
        let state = &self.threads[slot_index(thread.0)];
        if thread != self.thread && (state.status != Status::Normal || state.abandoned) {
            return state.native_level;
        }
        let (frames, active) = if thread == self.thread {
            (&self.frames, self.active_native)
        } else {
            (&state.frames, state.active_native)
        };
        let host = active.and_then(|i| frames.get(i)).is_some_and(|f| {
            f.pc != HOST_RESUME_RETURNED
                && matches!(f.function(), FrameKind::Native(id) if self.host_callback(id).is_some())
        });
        self.native_calls_for(thread, frames.len())
            .wrapping_sub(u16::from(host))
    }

    pub(super) fn set_thread_native_bias(&mut self, thread: ThreadId, bias: u16) {
        let state = &mut self.threads[slot_index(thread.0)];
        let change = bias.wrapping_sub(state.native_bias);
        state.native_bias = bias;
        let loads = if thread == self.thread {
            &mut self.loads
        } else {
            &mut state.loads
        };
        for job in loads {
            job.shift_native_depth(change);
        }
    }
    pub(super) fn resume_api_barriers(&mut self, thread: ThreadId) {
        let frames = &mut self.threads[slot_index(thread.0)].frames;
        if let Some(index) = frames.iter().rposition(|frame| {
            frame.pc == host::API_YIELDED
                && matches!(
                    frame.function(),
                    FrameKind::Native(
                        CONT_HOST_CALL | CONT_HOST_PCALL | CONT_HOST_LOAD | CONT_NATIVE_WINDOW
                    )
                )
        }) {
            let barriers = frames
                .get(index + 1)
                .filter(|frame| {
                    frame.pc == host::API_YIELDED
                        && matches!(
                            frame.function(),
                            FrameKind::Native(CONT_RAW | CONT_BOOL | CONT_NOT | CONT_IGNORE)
                        )
                })
                .map_or(frames[index].barriers, |frame| frame.barriers);
            // The API's C invocation has already returned. Resumed Lua keeps
            // only boundaries introduced above that escaped invocation.
            for frame in &mut frames[index..] {
                frame.barriers = frame.barriers.saturating_sub(barriers);
            }
        }
    }
    pub(super) fn take_resume_values(
        &mut self,
        frame: Frame,
    ) -> Result<std::ops::Range<usize>, Error> {
        let values = self.threads[slot_index(self.thread.0)]
            .resumed_values
            .take();
        let Some(values) = values.filter(|values| {
            self.top >= frame.vararg_start
                && values.start <= values.end
                && values.end <= self.registers.len()
        }) else {
            // An API can leave multiple native yields pending on one thread.
            // Only its topmost yielded call receives resume arguments. Reaching
            // an older call without a new resume is an invalid continuation.
            return Err(Error::runtime_static("invalid coroutine resume state"));
        };
        Ok(values)
    }
    pub(super) fn coroutine_step(&mut self, id: u64, frame: Frame) -> Result<Option<usize>, Error> {
        let base = frame.base;
        let owner = self.frames.len() - 1;
        if id == CO_YIELD {
            if frame.pc() == 0 {
                let level = (self.thread != self.main
                    && (frame.barriers <= 1 || self.api_yield_allowed(frame.barriers)))
                .then(|| self.thread_call_level(self.thread));
                let Some(level) = level.filter(|&level| {
                    level <= self.threads[slot_index(self.thread.0)].native_base_calls
                }) else {
                    let message = "attempt to yield across metamethod/C-call boundary";
                    let value = self.try_intern(message.as_bytes())?;
                    return Err(Error::raised_static(value, message));
                };
                // Plain yield contributes no native boundary in either phase.
                // A host-attached body can change the depth as it suspends.
                let native_level = self
                    .native_bodies
                    .is_empty()
                    .then_some(level.wrapping_sub(1));
                self.frames[owner].pc = 1;
                self.transition = Some(Transition::Yield {
                    source: frame.vararg_start,
                    count: frame.argc(),
                    native_level,
                });
                return Ok(None);
            }
            let values = self.take_resume_values(frame)?;
            self.frames[owner].vararg_count = (self.top - frame.vararg_start) as u32;
            return self.return_frame(self.frames[owner], values.start, values.len());
        }
        let wrapped = id != CO_RESUME;
        let phase = frame.pc & 3;
        if phase >= 2 {
            let source = base + (frame.pc >> 2) as usize;
            if wrapped && phase == 3 {
                use crate::memory::fallible::{self, SliceExt};
                let value = self.try_located_error(self.registers[source], 1)?;
                self.registers[source] = value;
                let message = match value {
                    Value::String(id) => self.string_bytes(id).unwrap().try_to_vec(),
                    _ => fallible::format(format_args!(
                        "error object is a {} value",
                        value.type_name()
                    ))
                    .map(String::into_bytes),
                };
                let error = self.runtime_message(message);
                return Err(if error.kind() == ErrorKind::Memory {
                    error
                } else {
                    error.with_value(value)
                });
            }
            return self.return_frame(frame, source, self.top - source);
        }
        let thread = if wrapped {
            let Value::Thread(thread) =
                self.native_closures[slot_index(self.builtin_closure(id))].captures[0]
            else {
                return Err(Error::runtime_static("invalid coroutine wrapper capture"));
            };
            thread
        } else {
            let Value::Thread(thread) = self.argument(frame.vararg_start - 1, frame.argc(), 0)
            else {
                return Err(self.argument_error(0, b"coroutine expected"));
            };
            thread
        };
        let mut status = self.coroutine_status(thread);
        let target = &self.threads[slot_index(thread.0)];
        if target.resume_status == NativeThreadStatus::Yielded && target.frames.is_empty() {
            // A protected parser can unwind the yielded reader's CallInfo
            // while retaining status 1. There is no frame left to resume.
            status = Status::Dead;
        }
        // A resumed thread inherits the caller's C-call count. Suspended native
        // callbacks and tag-method continuations each add one boundary; ordinary
        // Lua calls do not. The host's initial call accounts for the remaining one.
        let level = self.native_calls_for(self.thread, owner);
        if status != Status::Suspended || level >= 200 {
            let message = match status {
                Status::Running => "cannot resume running coroutine",
                Status::Normal => "cannot resume normal coroutine",
                Status::Dead => "cannot resume dead coroutine",
                Status::Suspended => "C stack overflow",
            };
            let value = self.try_intern(message.as_bytes())?;
            let arguments = frame.vararg_start..frame.vararg_start + frame.argc();
            let start = base + arguments.len();
            self.reserve_registers(start + 2)?;
            if status == Status::Suspended
                && level >= 200
                && self.threads[slot_index(thread.0)].frames.is_empty()
            {
                // lua_resume's initial-stack overflow error replaces the entry
                // function; auxresume removes that error, leaving a dead thread.
                let state = &mut self.threads[slot_index(thread.0)];
                state.entry = None;
                state.registers.clear();
                state.top = 0;
                state.api_stack = 0..0;
                state.status = Status::Dead;
            }
            self.resize_registers(self.registers.len().max(start + 2));
            self.registers.copy_within(arguments.clone(), base);
            if wrapped {
                self.registers[start] = value;
            } else {
                self.registers[start] = Value::Boolean(false);
                self.registers[start + 1] = value;
            }
            self.top = start + if wrapped { 1 } else { 2 };
            self.frames[owner].vararg_start = base;
            self.frames[owner].vararg_count = (self.top - base) as u32;
            self.frames[owner].pc = ((arguments.len() as u32) << 2) | 3;
            return Ok(None);
        }
        let offset = usize::from(!wrapped);
        let count = frame.argc() - offset;
        let state = &mut self.threads[slot_index(thread.0)];
        let capacity = state.registers.capacity();
        let needed = state.api_stack.end + count;
        state
            .registers
            .try_reserve(needed.saturating_sub(state.registers.len()))
            .map_err(|_| self.memory_failure())?;
        self.resume_api_barriers(thread);
        let direct = self.sort_fast_context() && self.can_skip_gc_checkpoint();
        let args =
            &self.registers[frame.vararg_start + offset..frame.vararg_start + offset + count];
        let state = &mut self.threads[slot_index(thread.0)];
        if direct
            && state.resumed_values.is_none()
            && state.finish_plain_builtin(CO_YIELD, None, args)
        {
            self.gc.pending = false;
        } else if state.frames.is_empty() {
            let call = state.api_stack.end - 1;
            state.registers.truncate(state.api_stack.end);
            state.registers.extend_from_slice(args);
            state.top = state.registers.len();
            state.entry = Some((call, count));
        } else {
            let call = state.api_stack.end;
            state
                .registers
                .resize(state.registers.len().max(call + count), Value::Nil);
            state.registers[call..call + count].copy_from_slice(args);
            state.top = call + count;
            state.resumed_values = Some(call..call + count);
        }
        state.resumer = Some(self.thread);
        state.status = Status::Running;
        state.resume_status = NativeThreadStatus::Ok;
        state.depth = level;
        state.native_level = level;
        state.native_bias = 0;
        state.native_base_calls = level.wrapping_add(1);
        let growth = (state.registers.capacity() - capacity) * std::mem::size_of::<Value>();
        self.threads.note_alloc(growth);
        // These are the caller's owned call temporaries. auxresume has moved
        // them away; the child now owns the values and the remaining C window
        // below retains only the explicit thread argument.
        self.registers[frame.vararg_start..frame.vararg_start + frame.argc()].fill(Value::Nil);
        self.threads[slot_index(self.thread.0)].status = Status::Normal;
        // auxresume has moved its arguments off the C window. Keep the thread
        // argument in its owned native result area while the child executes.
        if !wrapped {
            self.registers[frame.base] = Value::Thread(thread);
        }
        self.frames[owner].vararg_start = frame.base;
        self.frames[owner].vararg_count = usize::from(!wrapped) as u32;
        self.frames[owner].pc = 1;
        self.transition = Some(Transition::Resume(thread));
        Ok(None)
    }
}
