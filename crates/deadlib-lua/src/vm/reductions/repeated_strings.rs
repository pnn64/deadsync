//! String-valued dense fills without extending the scalar reduction hot path.
use super::{Cell, Instruction, RK, Reduction, Value, Vm, dense_loop_store, integer, slot_index};

impl Vm {
    #[cold]
    #[inline(never)]
    pub(super) fn reduce_repeated_string_array(
        &mut self,
        base: usize,
        control: usize,
        body: &[Instruction],
        program: usize,
        prototype: usize,
    ) -> Option<Reduction> {
        let (store, loaded) = if let Some(store) = dense_loop_store(control, body) {
            (store, None)
        } else {
            let [load, tail @ ..] = body else { return None };
            let store = dense_loop_store(control, tail)?;
            if load.op != crate::bytecode::Op::Load
                || load.b != 0
                || usize::from(load.a) <= control + 3
                || store.c != u32::from(load.a)
            {
                return None;
            }
            (store, Some(*load))
        };
        let value = if let Some(load) = loaded {
            *self.programs[program]
                .bound_constants(prototype)
                .get(load.c as usize)?
        } else if store.c >= RK {
            *self.programs[program]
                .bound_constants(prototype)
                .get((store.c - RK) as usize)?
        } else if (store.c as usize) < control {
            self.registers[base + store.c as usize]
        } else {
            return None;
        };
        let Value::String(string) = value else {
            return None;
        };
        let Value::Table(table) = self.registers[base + usize::from(store.a)] else {
            return None;
        };
        if !self.sort_fast_context()
            || !self.registers.memory().uses_global_allocator()
            || self.open_upvalues.iter().any(|&id| {
                matches!(self.upvalues[id as usize], Cell::Open(thread, register)
                    if thread == self.thread && register >= base + control)
            })
        {
            return None;
        }
        let internal = base + control;
        let previous = integer(self.registers[internal])?;
        let limit = integer(self.registers[internal + 1])?;
        if integer(self.registers[internal + 2])? != 1 {
            return None;
        }
        let (start, end) = (
            u32::try_from(previous).ok()? as usize,
            u32::try_from(limit).ok()? as usize,
        );
        if end.saturating_sub(start) < 2 {
            return None;
        }
        let Some(growth) = self.dense_array_gc_growth() else {
            return Some(Reduction::Retry);
        };
        let target = &mut self.tables[slot_index(table.0)];
        let before = target.heap_bytes();
        let stop = if target.share_repeated_string_prefix(start, end, value) {
            end
        } else {
            let (stop, capacity) = target.dense_write_span(start, end, growth)?;
            if stop <= start {
                return Some(Reduction::Retry);
            }
            target
                .write_dense_span(start, stop, capacity, |_| value)
                .ok()?;
            stop
        };
        let after = target.heap_bytes();
        // Interned strings are strong even in weak tables; protect the one
        // repeated identity once for the complete allocation-bounded batch.
        self.strings.bytes.preserve_new_reference(string.0);
        self.note_table_resize(before, after);
        self.gc.pending = false;
        if let Some(load) = loaded {
            self.registers[base + usize::from(load.a)] = value;
        }
        let index = Value::Number(stop as f64);
        self.registers[internal] = index;
        self.registers[internal + 3] = index;
        if stop == end {
            Some(Reduction::Applied(
                (stop - start) as u64 * (body.len() + 1) as u64,
            ))
        } else {
            Some(Reduction::Partial)
        }
    }
}

#[cfg(test)]
#[test]
fn compiled_constant_string_fill_retains_identity_through_gc_and_mutation() {
    use crate::Value;
    let mut vm = crate::Vm::new();
    let program = crate::compile(b"local a={}; for i=1,3000 do a[i]='same' end; return a").unwrap();
    let Value::Table(id) = vm.execute(&program).unwrap()[0] else {
        unreachable!()
    };
    let root = vm.pin(Value::Table(id)).unwrap();
    let value = vm.raw_table_get(id, Value::Number(1.)).unwrap();
    let Value::String(string) = value else {
        unreachable!()
    };
    let table = &vm.tables[slot_index(id.0)];
    assert_eq!(table.repeated_string_range(1, 3000), Some((string, 3000)));
    assert_eq!(table.heap_bytes(), 0);
    vm.collect_garbage().unwrap();
    assert_eq!(vm.raw_table_get(id, Value::Number(3000.)).unwrap(), value);
    assert_eq!(vm.string_bytes(string), Some(b"same".as_slice()));
    vm.raw_table_set(id, Value::Number(1500.), Value::Boolean(true))
        .unwrap();
    assert_eq!(vm.raw_table_get(id, Value::Number(1499.)).unwrap(), value);
    assert_eq!(
        vm.raw_table_get(id, Value::Number(1500.)).unwrap(),
        Value::Boolean(true)
    );
    assert_eq!(vm.raw_table_get(id, Value::Number(1501.)).unwrap(), value);
    assert_eq!(vm.raw_table_len(id).unwrap(), 3000);
    vm.unpin(root).unwrap();
}
