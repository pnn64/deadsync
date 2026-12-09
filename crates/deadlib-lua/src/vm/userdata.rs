//! Full userdata storage and the Lua 5.1 proxy constructor.
use super::*;
use std::mem::align_of;

// C userdata must support the target's pointer/double alignment. Select an
// aligned subslice of an ordinary byte allocation, without casting Rust slices.
const ALIGNMENT: usize = if align_of::<usize>() > align_of::<f64>() {
    align_of::<usize>()
} else {
    align_of::<f64>()
};

pub(super) type PayloadBuffers =
    crate::memory::recycled_buffers::RecycledBuffers<u8, { ALIGNMENT + 2 * size_of::<usize>() }>;

#[derive(Debug)]
pub(super) struct Bytes(Buffer<u8>);
impl Bytes {
    fn new(size: usize, memory: &Memory, buffers: &mut loads::BindingPool) -> Result<Self, Error> {
        let failed = Error::memory;
        // Keep even a zero-sized payload address inside its own allocation,
        // so it cannot coincide with the next allocation's first address.
        let total = size.checked_add(ALIGNMENT).ok_or_else(failed)?;
        let mut bytes = buffers.take_userdata(total, memory)?;
        // A reused payload starts zeroed just like a new allocation.
        bytes.resize(total, 0);
        Ok(Self(bytes))
    }
    fn offset(&self) -> usize {
        (self.0.as_ptr() as usize).wrapping_neg() & (ALIGNMENT - 1)
    }
    fn payload_len(&self) -> usize {
        self.0.len() - ALIGNMENT
    }
    pub(super) fn len(&self) -> usize {
        self.payload_len()
    }
    pub(super) fn storage_bytes(&self) -> usize {
        self.0.capacity()
    }
    pub(super) fn recycle(&mut self, buffers: &mut loads::BindingPool) {
        buffers.recycle_userdata(&mut self.0);
    }
}
impl AsRef<[u8]> for Bytes {
    fn as_ref(&self) -> &[u8] {
        let start = self.offset();
        &self.0[start..start + self.payload_len()]
    }
}
impl AsMut<[u8]> for Bytes {
    fn as_mut(&mut self) -> &mut [u8] {
        let start = self.offset();
        let len = self.payload_len();
        &mut self.0[start..start + len]
    }
}

#[derive(Debug)]
pub(super) struct Userdata {
    pub file: Option<std::num::NonZeroU64>,
    pub env: TableId,
    pub metatable: Option<TableId>,
    pub bytes: Bytes,
    pub finalized: bool,
    pub order: u64,
}

impl Vm {
    fn reserve_finalizer_storage(&mut self) -> Result<(), Error> {
        let total = self
            .userdata
            .live_len()
            .checked_add(1)
            .ok_or_else(|| self.memory_failure())?;
        let before = self.gc.candidates.capacity() * size_of::<(u64, UserdataId)>()
            + self.gc.finalizers.capacity() * size_of::<UserdataId>();
        let result = (|| {
            self.gc
                .candidates
                .try_reserve(total.saturating_sub(self.gc.candidates.len()))?;
            self.gc.finalizers.try_reserve_total(total)
        })();
        let after = self.gc.candidates.capacity() * size_of::<(u64, UserdataId)>()
            + self.gc.finalizers.capacity() * size_of::<UserdataId>();
        self.gc_note_control(after - before);
        result.map_err(|_| self.memory_failure())
    }

    fn userdata_finalizer(
        &self,
        metatable: Option<TableId>,
        cached: &mut (Option<TableId>, Value),
    ) -> Value {
        if cached.0 != metatable {
            let handler = metatable
                .and_then(|id| self.tables.get(id.0))
                .map_or(Value::Nil, |table| {
                    table.get_string(self.meta_names[Meta::Gc as usize])
                });
            *cached = (metatable, handler);
        }
        cached.1
    }

    pub(super) fn separate_userdata(&mut self, all: bool) {
        if self.userdata.live_len() == 0 || (!all && !self.userdata.has_unmarked()) {
            return;
        }
        let mut candidates = std::mem::take(&mut self.gc.candidates);
        candidates.clear();
        let mut cached = (None, Value::Nil);
        let len = self.userdata.len();
        for (word, base) in (0..len).step_by(64).enumerate() {
            let width = (len - base).min(64);
            let mut slots = u64::MAX >> (64 - width);
            if !all {
                slots &= !self.userdata.marked_word(word);
            }
            while slots != 0 {
                let i = base + slots.trailing_zeros() as usize;
                slots &= slots - 1;
                let Some(key) = self.userdata.key(i) else {
                    continue;
                };
                if self.userdata[i].finalized {
                    continue;
                }
                let finalizer = self.userdata_finalizer(self.userdata[i].metatable, &mut cached);
                self.userdata[i].finalized = true;
                if finalizer != Value::Nil {
                    candidates.push((self.userdata[i].order, UserdataId(key)));
                }
            }
        }
        candidates.sort_unstable_by_key(|a| std::cmp::Reverse(a.0));
        for &(_, id) in &candidates {
            self.gc.finalizers.push_back(id);
        }
        candidates.clear();
        self.gc.candidates = candidates;
    }

    pub(super) fn push_finalizers(&mut self, host: bool) -> Result<(), Error> {
        let base = self.registers.len();
        let top = self.top;
        self.reserve_registers(base + 3)?;
        self.reserve_frames(1)?;
        self.resize_registers(base + 3);
        self.push_record(frame! {
            function: FrameKind::Native(CONT_GC),
            pc: 0,
            base,
            stack_start: base,
            result: top,
            wanted: if host { FRAME_OPEN } else { 0 },
            barriers: self.frames.last().map_or(1, |f| f.barriers + 1),
            vararg_start: 0,
            vararg_count: 0,
            tail_calls: 0,
            c_level_bias: 0,
        });
        self.gc.add_running(1);
        self.hooks.mark_used();
        self.hooks.finalizers += 1;
        Ok(())
    }

    pub(super) fn discard_finalizers(&mut self, first: usize) {
        let count = self.frames[first..]
            .iter()
            .filter(|f| matches!(f.function(), FrameKind::Native(CONT_GC)))
            .count();
        self.gc.remove_running(count);
        self.hooks.finalizers -= count as u16;
    }

    #[cold]
    #[inline(never)]
    pub(super) fn finalizer_step(&mut self, frame: Frame) -> Result<Option<usize>, Error> {
        let base = frame.base;
        let owner = self.frames.len() - 1;
        if frame.pc != 0 {
            // Native Lua restores controls only after a successful tag method.
            // Error unwinding skips this continuation and retains its changes.
            self.leave_gc_finalizer(owner, frame);
        }
        // A tag method can start another cycle with an explicit step. Finish
        // its sweep before dispatching the newly separated tag methods.
        self.prepare_gc_finalizers()?;
        // The ordinary file callback uses an argument, the environment and
        // its close function. Dispatching that built-in body duplicates those
        // three values and needs its function slot and four control slots.
        const FILE_CLOSE_SLOTS: usize = 3 + 1 + 3 + 3 + 4;
        let fast_files = (!self.gc.finalizers.is_empty()
            && self.native_bodies.len() < self.native_bodies.capacity()
            && self.frames.len() < self.frames.capacity()
            && self.frames.len() + 1 < usize::from(self.call_slots)
            && self.registers.capacity() - self.registers.len() >= FILE_CLOSE_SLOTS
            && usize::from(frame.barriers)
                + usize::from(self.threads[slot_index(self.thread.0)].depth)
                < 198
            && self.threads[slot_index(self.thread.0)].native_bias == 0
            && self.loads.is_empty())
        .then(|| self.builtin_file_finalizer())
        .flatten();
        // A callback that can change the metatable returns to dispatch. The
        // next visit starts with a fresh lookup.
        let mut cached = (None, Value::Nil);
        while let Some(id) = self.gc.finalizers.pop_front() {
            let value = Value::Userdata(id);
            let metatable = self.userdata.get(id.0).and_then(|object| object.metatable);
            let finalizer = self.userdata_finalizer(metatable, &mut cached);
            if finalizer == Value::Nil {
                continue;
            }
            if let Some(metatable) = fast_files
                && self.try_finalize_file(id, finalizer, metatable)
            {
                // These callbacks cannot allocate, run Lua, or observe the
                // saved collector controls. Only the call count is retained.
                self.gc.tag_calls = self.gc.tag_calls.wrapping_add(1);
                self.top = base;
                self.registers[base] = finalizer;
                self.registers[base + 1] = Value::Nil;
                continue;
            }
            self.registers[base] = finalizer;
            self.registers[base + 1] = value;
            self.enter_gc_finalizer(owner);
            self.gc.tag_calls = self.gc.tag_calls.wrapping_add(1);
            if let Some(actual) = self.start_call(base, 1, 0, false)? {
                self.finish_call(base, actual, 0);
            }
            return Ok(None);
        }
        self.finish_gc_cycle();
        self.frames.pop();
        self.truncate_registers(frame.stack_start);
        self.top = frame.result;
        self.gc.remove_running(1);
        self.hooks.finalizers -= 1;
        Ok((frame.wanted == FRAME_OPEN).then_some(0))
    }

    #[inline(never)]
    pub(super) fn collect_step(&mut self, frame: Frame) -> Result<Option<usize>, Error> {
        let index = self.frames.len() - 1;
        if frame.pc == 0 {
            self.resize_registers(self.registers.len().max(frame.base + frame.argc() + 1));
            self.registers.copy_within(
                frame.vararg_start..frame.vararg_start + frame.argc(),
                frame.base + 1,
            );
            let dispatch = self.gc_native(COLLECT_GARBAGE, frame.base, frame.argc())?;
            self.frames[index].pc = 1;
            if dispatch && !self.gc.finalizers.is_empty() {
                self.push_finalizers(false)?;
            }
            return Ok(None);
        }
        // The C builtin pushes its result after its arguments before the call
        // moves it to the destination. A later Lua hook can see that spare
        // slot, including the boolean returned by collectgarbage('step').
        let pushed = frame.vararg_start + frame.argc();
        if pushed < frame.stack_start
            && self
                .frames
                .get(index.wrapping_sub(1))
                .is_some_and(|caller| matches!(caller.function(), FrameKind::Lua(_)))
        {
            self.registers[pushed] = self.registers[frame.base];
        }
        self.return_frame(frame, frame.base, 1)
    }

    fn run_host_finalizers(&mut self) -> Result<(), Error> {
        self.reset_budget();
        let len = self.registers.len();
        let top = self.top;
        let standalone = self.standalone != 0 && self.frames.is_empty();
        // Reserve both parked-main and dispatcher storage before installing
        // either frame. An allocation failure leaves the idle host VM usable.
        self.reserve_registers(len + 3 + usize::from(standalone))?;
        self.reserve_frames(1 + usize::from(standalone))?;
        if standalone {
            self.standalone_main(self.standalone, 0);
        }
        self.push_finalizers(true)?;
        let result = self.drive();
        self.close_upvalues(len);
        self.discard_finalizers(0);
        self.frames.clear();
        self.restore_calls();
        self.trim_substitutions();
        self.sorts.clear();
        self.trim_loads();
        self.trim_tracebacks();
        self.trim_hooks();
        self.truncate_registers(len);
        self.top = top;
        result.map(|_| ())
    }

    /// Complete a tracing cycle and run pending Lua userdata finalizers.
    /// Host values that must survive need a root. Full collection is synchronous;
    /// automatic and explicit-step sweeping can run in slices.
    ///
    /// # Errors
    /// Returns a finalizer's Lua error or an instruction-limit error. Remaining
    /// finalizers stay pending for a later collection or VM destruction.
    pub fn collect_garbage(&mut self) -> Result<HeapStats, Error> {
        self.collect_cycle()?;
        self.finish_gc_cycle();
        if !self.gc.finalizers.is_empty() {
            self.run_host_finalizers()?;
        }
        Ok(self.heap_stats())
    }

    fn finalize_on_close(&mut self) {
        self.gc.begin_close();
        self.budget = self.budget.map(|n| n.max(1));
        self.separate_userdata(true);
        while !self.gc.finalizers.is_empty() {
            let first = self.gc.finalizers.front().copied();
            if self.run_host_finalizers().is_err() && self.gc.finalizers.front().copied() == first {
                // An error before the dispatcher was installed cannot consume
                // its first callback. Closing still advances after that error,
                // including when every further allocation is rejected.
                self.gc.finalizers.pop_front();
            }
        }
    }

    pub(super) fn allocate_userdata(&mut self, size: usize, env: TableId) -> UserdataId {
        self.try_allocate_userdata(size, env)
            .expect("allocate userdata")
    }

    pub(super) fn try_allocate_userdata(
        &mut self,
        size: usize,
        env: TableId,
    ) -> Result<UserdataId, Error> {
        // Match the public C ABI's userdata size guard before asking Rust for
        // backing storage. PUC's header contains four pointers/sizes and the
        // two tag bytes, rounded to its maximum pointer/double alignment.
        let header = (5 * std::mem::size_of::<usize>()).next_multiple_of(ALIGNMENT);
        if size > usize::MAX - 2 - header {
            return Err(Error::new(
                ErrorKind::Runtime,
                0,
                "memory allocation error: block too big",
            ));
        }
        self.reserve_finalizer_storage()?;
        let bytes = Bytes::new(
            size,
            self.userdata.memory(),
            &mut self.compile_spare.bindings,
        )
        .map_err(|_| self.memory_failure())?;
        let order = self
            .userdata_order
            .checked_add(1)
            .expect("userdata creation order exhausted");
        let storage = bytes.storage_bytes();
        let id = UserdataId(
            self.userdata
                .try_insert(Userdata {
                    file: None,

                    env,
                    metatable: None,
                    bytes,
                    finalized: false,
                    order,
                })
                .map_err(|_| self.memory_failure())?,
        );
        self.userdata_order = order;
        self.object_payload_bytes += storage;
        self.userdata.note_alloc(storage);
        // PUC luaC_link creates a white object during marking. Keep a fresh
        // userdata eligible for this cycle if it becomes unreachable before
        // the atomic root refresh. Root insertion and mutation barriers retain
        // it when published; the arena protects new allocations during sweep.
        Ok(id)
    }

    /// Allocate zero-initialized userdata in this thread's environment.
    /// Pin the returned value if the host retains it across executions/collections.
    pub fn new_userdata(&mut self, size: usize) -> Value {
        Value::Userdata(self.allocate_userdata(size, self.globals))
    }

    /// Try to allocate zeroed userdata in this thread's environment.
    /// Store or pin the result before executing Lua or collecting.
    ///
    /// # Errors
    /// Returns a memory error if payload or arena allocation
    /// fails. Requests beyond Lua 5.1's block-size guard return a runtime error.
    pub fn try_new_userdata(&mut self, size: usize) -> Result<Value, Error> {
        self.try_allocate_userdata(size, self.globals)
            .map(Value::Userdata)
    }

    /// Borrow the byte storage of live userdata, or `None` for a collected handle.
    pub fn userdata_bytes(&self, id: UserdataId) -> Option<&[u8]> {
        self.userdata.get(id.0).map(|u| u.bytes.as_ref())
    }

    /// Mutably borrow live userdata storage without changing its size or identity.
    pub fn userdata_bytes_mut(&mut self, id: UserdataId) -> Option<&mut [u8]> {
        self.userdata.get_mut(id.0).map(|u| u.bytes.as_mut())
    }

    #[cold]
    #[inline(never)]
    pub(super) fn proxy_native(
        &mut self,
        closure: u64,
        base: usize,
        count: usize,
    ) -> Result<usize, Error> {
        let arg = self.argument(base, count, 0);
        let env = self.native_environment(closure);
        let id = self.try_allocate_userdata(0, env)?;
        let metatable = if !arg.is_truthy() {
            None
        } else if arg == Value::Boolean(true) {
            let table = self.try_new_table()?;
            let valid = self.native_closures[slot_index(closure)].captures[0];
            let Value::Table(valid) = valid else {
                return Err(Error::runtime_static("invalid newproxy capture"));
            };
            self.raw_set(valid, Value::Table(table), Value::Boolean(true))?;
            Some(table)
        } else {
            Some(
                self.metatable(arg)
                    .filter(
                        |m| match self.native_closures[slot_index(closure)].captures[0] {
                            Value::Table(valid) => self.tables[slot_index(valid.0)]
                                .get(Value::Table(*m))
                                .is_truthy(),
                            _ => false,
                        },
                    )
                    .ok_or_else(|| self.argument_error(0, b"boolean or proxy expected"))?,
            )
        };
        self.set_metatable(Value::Userdata(id), metatable)?;
        self.registers[base] = Value::Userdata(id);
        Ok(1)
    }
}

impl Drop for Vm {
    fn drop(&mut self) {
        if self.initializing {
            return;
        }
        if !self.gc.closing() {
            self.finalize_on_close();
        }
        let _ = self.io.flush_stdout();
    }
}

#[cfg(test)]
mod allocation_tests {
    use super::*;

    #[test]
    fn failed_payload_allocation_reuses_a_fixed_diagnostic_and_preserves_the_heap() {
        let mut vm = Vm::new_bare();
        let value = Value::String(vm.memory_error);
        let live = vm.userdata.live_len();
        let order = vm.userdata_order;
        for _ in 0..3 {
            vm.collect_cycle().unwrap();
            let error = vm
                .try_allocate_userdata(usize::MAX - 255, vm.globals)
                .unwrap_err();
            assert_eq!(error.kind(), ErrorKind::Memory);
            assert_eq!(error.value(), Some(value));
            assert_eq!(error.clone().at_line(42).line(), 0);
            assert_eq!(error.message_bytes(), b"not enough memory");
            assert_eq!(vm.userdata.live_len(), live);
            assert_eq!(vm.userdata_order, order);
        }
        let id = vm.try_allocate_userdata(16, vm.globals).unwrap();
        assert_eq!(vm.userdata_bytes(id).unwrap(), &[0; 16]);
    }
}
