//! Reserve a complete trace item before consuming it or changing any marks.
use super::*;

const TABLE_SLICE_WORK: usize = 2 * TABLE_TRACE_SLOTS + 2;

impl Vm {
    pub(in crate::vm) fn reserve_gc_close_slot(&mut self) -> Result<(), Error> {
        let total = self
            .upvalues
            .live_len()
            .checked_add(1)
            .ok_or_else(|| self.memory_failure())?;
        let additional = total.saturating_sub(self.gc.closed.len());
        try_reserve_work(
            &mut self.gc.closed,
            additional,
            &mut self.gc.control_allocated,
            &self.allocation_debt,
        )
        .map_err(|_| self.memory_failure())
    }
    pub(super) fn transfer_closed_work(&mut self, work: &mut Work) -> Result<(), Error> {
        self.reserve_trace_work(work, self.gc.closed.len())?;
        work.extend(self.gc.closed.iter());
        self.gc.closed.clear();
        Ok(())
    }
    pub(super) fn reserve_trace_work(
        &mut self,
        work: &mut Work,
        additional: usize,
    ) -> Result<(), Error> {
        try_reserve_work(
            work,
            additional,
            &mut self.gc.control_allocated,
            &self.allocation_debt,
        )
        .map_err(|_| self.memory_failure())
    }
    pub(super) fn reserve_gc_work(&mut self, additional: usize) -> Result<(), Error> {
        try_reserve_work(
            &mut self.gc.work,
            additional,
            &mut self.gc.control_allocated,
            &self.allocation_debt,
        )
        .map_err(|_| self.memory_failure())
    }
    fn fixed_gc_root_count(&self) -> usize {
        4 + usize::from(self.io.file_tag.is_some())
            + self.meta_names.len()
            + self.type_metatables.iter().flatten().count()
            + usize::from(self.standalone != 0)
    }
    pub(super) fn seed_gc_root_count(&self, available: usize) -> usize {
        let fixed = self.fixed_gc_root_count();
        let upper = fixed
            .saturating_add(self.roots.live_len())
            .saturating_add(self.programs.live_len());
        if upper <= available {
            return upper;
        }
        fixed
            .saturating_add(self.roots.iter().copied().filter_map(edge).count())
            .saturating_add(
                self.programs
                    .iter()
                    .filter(|p| p.data.has_host_owner())
                    .count(),
            )
    }
    fn table_trace_count(
        &mut self,
        slot: u32,
        cursor: usize,
        restart: bool,
        direct_leaves: bool,
        work: &mut Work,
    ) -> usize {
        let table = &self.tables[slot as usize];
        let (cursor, weak_keys, weak_values) = match table.trace {
            TableTrace::Pending(wk, wv) if !restart => (cursor, wk, wv),
            _ => {
                let (wk, wv) = self.table_mode(table);
                (0, wk, wv)
            }
        };
        let (next, array, entries) = table.trace_slice(cursor, TABLE_TRACE_SLOTS);
        // Bounded steps often retain enough frontier space for a small
        // physical slice, but less than the universal two-edge-per-slot
        // bound. The current item supplies one slot. If every possible
        // edge fits, counting live keys and values cannot change the
        // reservation and only repeats the subsequent trace scan.
        if !direct_leaves {
            let upper = array.len()
                + 2 * entries.len()
                + usize::from(next.is_some())
                + usize::from(cursor == 0 && table.metatable().is_some())
                + usize::from(cursor == 0 && table.host_state().is_some());
            if upper.saturating_sub(1) <= work.capacity() - work.len() {
                return 0;
            }
        }
        // Full/direct marking can leave a smaller queue after marking leaves in
        // place. Make wide (>2 slice) scans reserve once instead of counting
        // every subsequent slice. An unsuccessful reservation falls back to the
        // actual edge count, which can fit in the existing queue.
        if direct_leaves
            && cursor != 0
            && next.is_some()
            && try_reserve_work(
                work,
                TABLE_SLICE_WORK,
                &mut self.gc.control_allocated,
                &self.allocation_debt,
            )
            .is_ok()
        {
            return 0;
        }
        if direct_leaves {
            let mut count = usize::from(next.is_some())
                + usize::from(cursor == 0 && table.metatable().is_some())
                + usize::from(cursor == 0 && table.host_state().is_some());
            if !weak_values {
                for &value in array {
                    count += usize::from(self.direct_leaf_pushes(value));
                }
            }
            for entry in entries.iter().filter(|entry| entry.value != Value::Nil) {
                count += usize::from(self.direct_leaf_pushes(entry.trace_key(weak_keys)));
                if !weak_values {
                    count += usize::from(self.direct_leaf_pushes(entry.value));
                }
            }
            return count;
        }
        let array_edges = if weak_values {
            array
                .iter()
                .filter(|v| matches!(v, Value::String(_)))
                .count()
        } else {
            array.iter().copied().filter_map(edge).count()
        };
        let mut count = usize::from(next.is_some())
            + usize::from(cursor == 0 && table.metatable().is_some())
            + usize::from(cursor == 0 && table.host_state().is_some())
            + array_edges;
        for entry in entries.iter().filter(|entry| entry.value != Value::Nil) {
            count += usize::from(edge(entry.trace_key(weak_keys)).is_some());
            count += usize::from(table_edge(entry.value, weak_values).is_some());
        }
        count
    }

    #[inline]
    fn direct_leaf_pushes(&self, value: Value) -> bool {
        match value {
            Value::Nil
            | Value::Boolean(_)
            | Value::Number(_)
            | Value::LightUserdata(_)
            | Value::String(_) => false,
            Value::Table(id) => !self.tables.marked(id.0),
            Value::Native(id) if id < 256 => {
                !self.marked_native(id) && !self.tables.marked(self.native_environment(id).0)
            }
            _ => true,
        }
    }
    pub(super) fn thread_trace_count(&self, id: ThreadId) -> (usize, usize) {
        let t = &self.threads[slot_index(id.0)];
        let (registers, frames, open, hooks, subs, sorts, loads) = if id == self.thread {
            (
                &self.registers,
                &self.frames,
                &self.open_upvalues,
                &self.hooks,
                &self.substitutions,
                &self.sorts,
                &self.loads,
            )
        } else {
            (
                &t.registers,
                &t.frames,
                &t.open_upvalues,
                &t.hooks,
                &t.substitutions,
                &t.sorts,
                &t.loads,
            )
        };
        // Register ranges can overlap, but register_roots queues each physical
        // slot once. Each frame contributes at most its own closure identity.
        let mut count = 1usize
            .saturating_add(registers.len())
            .saturating_add(frames.len())
            .saturating_add(open.len())
            .saturating_add(hooks.hidden.len())
            .saturating_add(usize::from(matches!(
                hooks.callback,
                hooks::Callback::Host(_)
            )))
            .saturating_add(usize::from(hooks.host_running.is_some()))
            .saturating_add(usize::from(t.resumer.is_some()));
        for state in &t.host_states {
            count = count.saturating_add(state.roots().len());
        }
        for job in subs {
            count = count.saturating_add(job.roots().count());
        }
        for job in sorts {
            count = count.saturating_add(job.roots().len());
        }
        for job in loads {
            count = count
                .saturating_add(usize::from(job.file.is_some()))
                .saturating_add(job.roots().count());
        }
        (count, registers.len().div_ceil(64))
    }
    #[cold]
    #[inline(never)]
    fn reserve_gc_live(&mut self, words: usize) -> Result<(), Error> {
        let before = self.gc.live.capacity();
        if words > before {
            let result = self.gc.live.try_reserve(words - self.gc.live.len());
            self.gc_note_control((self.gc.live.capacity() - before) * size_of::<u64>());
            result.map_err(|_| self.memory_failure())?;
        }
        Ok(())
    }

    #[inline]
    pub(super) fn reserve_trace_item(
        &mut self,
        item: Trace,
        work: &mut Work,
        direct_leaves: bool,
    ) -> Result<(), Error> {
        let slack = work.capacity() - work.len();
        match item {
            // A slice queues at most two edges per slot, a continuation, a
            // metatable, and host state. The current item frees one slot.
            Trace::Table(_, _) | Trace::TableAgain(_) | Trace::TableSlice(_, _)
                if slack >= TABLE_SLICE_WORK =>
            {
                return Ok(());
            }
            Trace::Function(id, _)
                if slack
                    >= self.functions[slot_index(id.0)]
                        .upvalues
                        .len()
                        .saturating_add(2) =>
            {
                return Ok(());
            }
            Trace::Thread(id, _) | Trace::ThreadAgain(id)
                if id == self.thread
                    && self.hooks.hidden.is_empty()
                    && self.substitutions.is_empty()
                    && self.sorts.is_empty()
                    && self.loads.is_empty()
                    && self.threads[slot_index(id.0)].host_states.is_empty() =>
            {
                let needed = self
                    .registers
                    .len()
                    .saturating_add(self.frames.len())
                    .saturating_add(self.open_upvalues.len())
                    .saturating_add(3);
                if slack >= needed {
                    let words = self.registers.len().div_ceil(64);
                    if words > self.gc.live.capacity() {
                        self.reserve_gc_live(words)?;
                    }
                    return Ok(());
                }
            }
            Trace::Native(id, _) if id < strings::ITERATOR_FIRST => return Ok(()),
            Trace::String(_) | Trace::Cell(_) | Trace::CellAgain(_) | Trace::File(_) => {
                return Ok(());
            }
            _ => {}
        }
        self.reserve_trace_item_slow(item, work, direct_leaves)
    }

    #[cold]
    #[inline(never)]
    fn reserve_trace_item_slow(
        &mut self,
        item: Trace,
        work: &mut Work,
        direct_leaves: bool,
    ) -> Result<(), Error> {
        let mut words = 0;
        let count = match item {
            Trace::Table(id, _) | Trace::TableAgain(id) => {
                self.table_trace_count(id.slot(), 0, true, direct_leaves, work)
            }
            Trace::TableSlice(id, cursor) => {
                self.table_trace_count(id, cursor, false, direct_leaves, work)
            }
            Trace::Thread(id, _) | Trace::ThreadAgain(id) => {
                let (count, needed) = self.thread_trace_count(id);
                words = needed;
                count
            }
            Trace::Function(id, _) => {
                let f = &self.functions[slot_index(id.0)];
                f.upvalues
                    .len()
                    .saturating_add(2)
                    .saturating_add(usize::from(
                        self.programs[f.program]
                            .parser_prototypes
                            .get(f.prototype)
                            .is_some(),
                    ))
            }
            Trace::Userdata(id, _) => {
                1 + usize::from(self.userdata[slot_index(id.0)].metatable.is_some())
            }
            Trace::ParserPrototype(id, _) if direct_leaves => {
                self.parser_prototypes[slot_index(id.0)].children.len()
            }
            Trace::ParserPrototype(id, _) => {
                let prototype = &self.parser_prototypes[slot_index(id.0)];
                // The current work item supplies space for the source edge.
                let additional = prototype.constant_strings.len()
                    + prototype.children.len()
                    + prototype.debug_strings.len();
                if additional <= work.capacity() - work.len() {
                    return Ok(());
                }
                prototype.roots().filter_map(edge).count()
            }
            Trace::Native(id, _) if id >= strings::ITERATOR_FIRST => {
                let captures = &self.native_closures[slot_index(id)].captures;
                // The current work item supplies space for the environment edge.
                if captures.len() <= work.capacity() - work.len() {
                    return Ok(());
                }
                captures
                    .iter()
                    .copied()
                    .filter_map(edge)
                    .count()
                    .saturating_add(1)
            }
            Trace::Program(i) if self.programs.contains_slot(i) => {
                let program = &self.programs[i];
                let names = program
                    .upvalue_names
                    .iter()
                    .fold(program.debug_strings.len(), |count, names| {
                        count.saturating_add(names.len())
                    });
                let upper = names.saturating_add(program.constants.len());
                if upper.saturating_sub(1) <= work.capacity() - work.len() {
                    return Ok(());
                }
                names.saturating_add(program.constants.iter().copied().filter_map(edge).count())
            }
            // Remaining items queue at most one edge, reusing their own slot.
            _ => return Ok(()),
        };
        let before = self.gc.live.capacity();
        if words > before {
            let result = self.gc.live.try_reserve(words - self.gc.live.len());
            self.gc_note_control((self.gc.live.capacity() - before) * size_of::<u64>());
            result.map_err(|_| self.memory_failure())?;
        }
        // The current item still occupies its slot until both reservations
        // succeed. Popping it makes one slot available for its children.
        self.reserve_trace_work(work, count.saturating_sub(1))
    }
}

fn try_reserve_work(
    work: &mut Work,
    additional: usize,
    debt: &mut usize,
    combined: &crate::arena::AllocationDebt,
) -> Result<(), Error> {
    let before = work.capacity();
    if additional <= before - work.len() {
        return Ok(());
    }
    let result = work.try_reserve(additional);
    let bytes = (work.capacity() - before) * Work::ITEM_BYTES;
    *debt = debt.saturating_add(bytes);
    if bytes != 0 {
        combined.add(bytes);
    }
    result
}
