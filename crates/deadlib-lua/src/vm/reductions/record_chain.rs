//! Complete a numeric loop that constructs a chain of distinct one-field tables.
use super::{Cell, Instruction, Op, RK, Reduction, Value, Vm, integer, integer_loop_bounds};
use crate::{TableId, table::Table};

impl Vm {
    #[cold]
    #[inline(never)]
    pub(super) fn reduce_record_chain(
        &mut self,
        base: usize,
        control: usize,
        body: &[Instruction],
        program: usize,
        prototype: usize,
    ) -> Option<Reduction> {
        let [make, store, assign, rest @ ..] = body else {
            return None;
        };
        let temp = usize::from(make.a);
        let target = usize::from(assign.a);
        if make.op != Op::NewTable
            || make.b != 0
            || make.c != 1
            || store.op != Op::SetTable
            || store.a != make.a
            || u32::from(store.b) < RK
            || assign.op != Op::Move
            || assign.c != 0
            || usize::from(assign.b) != temp
            || store.c as usize != target
            || target >= control
            || temp <= control + 3
            || !(rest.is_empty()
                || matches!(rest, [close] if close.op == Op::Close && usize::from(close.a) == control + 3))
            || self.lua51_table_order
            || !self.tables.memory().uses_global_allocator()
            || !self.sort_fast_context()
            // Unrelated lower locals can stay captured. Only the assigned
            // head and the loop scratch/control window are changed here.
            || self.open_upvalues.iter().any(|&id| {
                matches!(self.upvalues[id as usize], Cell::Open(thread, register)
                    if thread == self.thread && (register == base + target || register >= base + control))
            })
        {
            return None;
        }
        let Value::String(key) = *self.programs[program]
            .bound_constants(prototype)
            .get((u32::from(store.b) - RK) as usize)?
        else {
            return None;
        };
        let internal = base + control;
        let previous = integer(self.registers[internal])?;
        let limit = integer(self.registers[internal + 1])?;
        let step = integer(self.registers[internal + 2])?;
        let (_, count) = integer_loop_bounds(previous, limit, step)?;
        // Each iteration constructs a distinct strong table with only
        // the interned key and the preceding head as references. The first
        // store can mark those references using already reserved frontier
        // space; every later head then remains marked during propagation.
        let value = self.registers[base + target];
        if !self.can_batch_strong_record_chain(key, value) {
            return (count >= 64).then_some(Reduction::Deferred);
        }
        // Leave capacity growth, threshold crossing and all collector
        // callbacks to ordinary dispatch, and retry after its checkpoint.
        let Some(growth) = self.dense_array_gc_growth() else {
            return (count >= 64).then_some(Reduction::Deferred);
        };
        let written = (count as u64)
            .min((growth / size_of::<Table>()) as u64)
            .min(self.tables.reserved_insertions() as u64);
        if written == 0 {
            return (count >= 64).then_some(Reduction::Deferred);
        }
        self.mark_record_chain_seed(key, value);
        let mark_new = self.record_chain_mark_new();
        // Every outgoing edge is marked before publication during propagation.
        // The reserved arena preserves each identity and accounts for the
        // complete logical allocation debt in one update.
        let tail = self
            .tables
            .insert_reserved_chain(written as usize, mark_new, |last| {
                Table::with_inline_string_field(
                    key,
                    last.map_or(value, |id| Value::Table(TableId(id))),
                )
            })
            .expect("nonempty chain");
        let value = Value::Table(TableId(tail));
        self.registers[base + target] = value;
        self.registers[base + temp] = value;
        let last = Value::Number((previous + i128::from(written) * step) as f64);
        self.registers[internal] = last;
        self.registers[internal + 3] = last;
        self.gc.pending = false;
        if i128::from(written) == count {
            Some(Reduction::Applied(written * (body.len() + 1) as u64))
        } else {
            Some(Reduction::Partial)
        }
    }
}

#[cfg(test)]
#[test]
fn linked_record_reduction_preserves_all_identities_during_incremental_collection() {
    let program = crate::compile(
        br#"
        local unrelated = 7
        local read = function() return unrelated end
        local head = nil
        collectgarbage('setpause', 120)
        collectgarbage('setstepmul', 100)
        for i = 1, 12000 do head = {previous = head} end
        collectgarbage()
        assert(read() == 7)
        local count = 0
        while head do
            local previous = head.previous
            assert(previous ~= head)
            head.changed = true
            assert(head.changed and head.previous == previous)
            head = previous
            count = count + 1
        end
        return count
    "#,
    )
    .unwrap();
    for create in [Vm::try_new, Vm::try_new_with_lua51_table_order] {
        let mut vm = create().unwrap();
        assert_eq!(vm.execute(&program).unwrap(), [Value::Number(12000.0)]);
    }
}
