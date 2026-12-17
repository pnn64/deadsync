//! Shared script state around compiler probes. Actor state has its own capture.
use deadlib_hash::FxHashSet;
use deadlib_lua::{
    Error, FunctionId, HostCall, NativeStack, ParserPrototypeId, StringId, TableId, TableSnapshot,
    ThreadId, UserdataId, Value, Vm,
};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum KeptKey {
    String(StringId),
    Table(TableId),
    Function(FunctionId),
    Thread(ThreadId),
    Userdata(UserdataId),
    Native(u64),
    ParserPrototype(ParserPrototypeId),
}

struct SavedTable {
    table: TableId,
    snapshot: TableSnapshot,
    entries: Vec<(Value, Value)>,
    triplets: Option<Vec<(u32, [f64; 3])>>,
    nested: Option<Vec<[[f64; 3]; 3]>>,
}
struct SavedCell {
    function: Value,
    index: usize,
    value: Value,
}
pub(super) struct Snapshot {
    owner: TableId,
    retained: TableId,
    previous: Option<TableId>,
    count: i32,
    tables: Vec<SavedTable>,
    cells: Vec<SavedCell>,
}
impl Snapshot {
    /// The owner traces one private table containing every saved handle. Rust
    /// collections alone do not keep Lua allocations alive across a probe.
    pub(super) fn capture(vm: &mut Vm, owner: TableId, actors: &[TableId]) -> Result<Self, Error> {
        let functions = vm.with_native_stack(|stack| {
            let mut functions = Vec::new();
            let mut seen = FxHashSet::default();
            for &actor in actors {
                stack.push(Value::Table(actor))?;
                let index = stack.top_offset();
                stack.push(Value::Nil)?;
                while stack.next_table(index)? {
                    let value = stack.value(-1).unwrap();
                    if let Value::Function(id) = value
                        && seen.insert(id)
                    {
                        functions.push(value);
                    }
                    stack.set_top(stack.top() - 1)?;
                }
                stack.set_top(stack.top() - 1)?;
            }
            Ok(functions)
        })?;
        Self::capture_inputs(vm, owner, &functions, actors)
    }

    /// Capture the selected command roots, including their custom environments,
    /// referenced helper functions, shared cells and cyclic local tables.
    pub(super) fn capture_functions(
        vm: &mut Vm,
        owner: TableId,
        functions: &[Value],
    ) -> Result<Self, Error> {
        Self::capture_inputs(vm, owner, functions, &[])
    }

    fn capture_inputs(
        vm: &mut Vm,
        owner: TableId,
        functions: &[Value],
        actors: &[TableId],
    ) -> Result<Self, Error> {
        // Root inputs before allocating the attachment. A selected function can
        // have been removed from its source actor before the probe begins.
        let mut pins = Vec::new();
        let result = (|| {
            pins.push(vm.pin(Value::Table(owner))?);
            for &actor in actors {
                pins.push(vm.pin(Value::Table(actor))?);
            }
            for &function in functions {
                if !matches!(function, Value::Function(_) | Value::Native(_)) {
                    return vm.with_native_stack(|stack| Err(stack.error(b"function expected")));
                }
                pins.push(vm.pin(function)?);
            }
            Self::capture_rooted_functions(vm, owner, functions, actors)
        })();
        for pin in pins {
            vm.unpin(pin)?;
        }
        result
    }

    fn capture_rooted_functions(
        vm: &mut Vm,
        owner: TableId,
        functions: &[Value],
        actors: &[TableId],
    ) -> Result<Self, Error> {
        let previous = vm.table_host_state(owner)?;
        let retained = vm.try_new_table()?;
        let pin = vm.pin(Value::Table(retained))?;
        let attached = (|| {
            if let Some(previous) = previous {
                vm.raw_table_set(retained, Value::Number(1.), Value::Table(previous))?;
            }
            vm.set_table_host_state(owner, Some(retained))
        })();
        vm.unpin(pin)?;
        attached?;
        let mut saved = Self {
            owner,
            retained,
            previous,
            count: 1,
            tables: Vec::new(),
            cells: Vec::new(),
        };
        let result = vm.with_native_stack(|stack| {
            stack.set_top(0)?;
            stack.push(Value::Table(retained))?;
            saved.capture_stack(stack, functions, actors, true)
        });
        if let Err(error) = result {
            saved.release(vm)?;
            return Err(error);
        }
        Ok(saved)
    }

    /// Nested command calls preserve locals and referenced table contents,
    /// without taking the outer action scope's shallow global binding snapshot.
    pub(super) fn capture_locals(
        call: &mut HostCall<'_>,
        owner: TableId,
        function: Value,
    ) -> Result<Self, Error> {
        let output = Arc::new(Mutex::new(None::<Self>));
        let capture = call.new_host_function_with_data(
            Self::capture_locals_callback,
            &[Value::Table(owner), function],
            output.clone(),
        )?;
        if let Err(error) = call.call(capture, &[]) {
            if let Some(saved) = output.lock().unwrap().take() {
                saved.release_call(call)?;
            }
            return Err(error);
        }
        Ok(output.lock().unwrap().take().unwrap())
    }
    fn capture_locals_callback(call: &mut HostCall<'_>) -> Result<(), Error> {
        let Value::Table(owner) = call.captures()[0] else {
            unreachable!()
        };
        let function = call.captures()[1];
        let output = call
            .function_data::<Arc<Mutex<Option<Self>>>>()
            .unwrap()
            .clone();
        let previous = call.table_host_state(owner)?;
        let retained = call.try_new_table()?;
        call.with_roots(&[Value::Table(retained)], |call| {
            if let Some(previous) = previous {
                call.raw_table_set(retained, Value::Number(1.), Value::Table(previous))?;
            }
            call.set_table_host_state(owner, Some(retained))
        })?;
        let mut saved = Self {
            owner,
            retained,
            previous,
            count: 1,
            tables: Vec::new(),
            cells: Vec::new(),
        };
        let result = (|| {
            // This callback owns one stack lease; its caller may already have
            // taken another lease for actor-state inspection in the same probe.
            let mut stack = call.native_stack()?;
            stack.set_top(0)?;
            stack.push(Value::Table(retained))?;
            saved.capture_stack(&mut stack, &[function], &[], false)
        })();
        if let Err(error) = result {
            saved.release_call(call)?;
            return Err(error);
        }
        *output.lock().unwrap() = Some(saved);
        Ok(())
    }

    fn keep_buffered(
        kept: &mut FxHashSet<KeptKey>,
        to_retain: &mut Vec<Value>,
        value: Value,
    ) {
        let key = match value {
            Value::Nil | Value::Boolean(_) | Value::Number(_) | Value::LightUserdata(_) => {
                return;
            }
            Value::String(id) => KeptKey::String(id),
            Value::Table(id) => KeptKey::Table(id),
            Value::Function(id) => KeptKey::Function(id),
            Value::Thread(id) => KeptKey::Thread(id),
            Value::Userdata(id) => KeptKey::Userdata(id),
            Value::Native(id) => KeptKey::Native(id),
            Value::ParserPrototype(id) => KeptKey::ParserPrototype(id),
        };
        if kept.insert(key) {
            to_retain.push(value);
        }
    }

    fn capture_stack(
        &mut self,
        stack: &mut NativeStack<'_, '_>,
        roots: &[Value],
        actors: &[TableId],
        bindings: bool,
    ) -> Result<(), Error> {
        // Intern static lookup keys before buffering unrooted handles so no GC
        // allocation happens between collecting `to_retain` and publishing it.
        let actor_type_key = intern_key(stack, b"__songlua_actor_type")?;
        let env_target_key = intern_key(stack, b"__songlua_env_target")?;
        let initial_cap = if bindings { 512 } else { 64 };
        let mut kept = FxHashSet::with_capacity_and_hasher(initial_cap, Default::default());
        let mut to_retain = Vec::with_capacity(initial_cap);
        // Actor identities belong to this existing startup snapshot as well as
        // their command functions, even when no global or closure references them.
        for &actor in actors {
            Self::keep_buffered(&mut kept, &mut to_retain, Value::Table(actor));
        }
        let globals = stack.value(-10002).unwrap();
        Self::keep_buffered(&mut kept, &mut to_retain, globals);
        Self::keep_buffered(&mut kept, &mut to_retain, actor_type_key);
        Self::keep_buffered(&mut kept, &mut to_retain, env_target_key);
        let mut functions = Vec::new();
        let mut seen_functions = FxHashSet::default();
        for &value in roots {
            Self::keep_buffered(&mut kept, &mut to_retain, value);
            // Native host closures own binding data, not Lua upvalue cells.
            if let Value::Function(id) = value
                && seen_functions.insert(id)
            {
                functions.push(value);
            }
        }
        let Value::Table(global_id) = globals else {
            unreachable!()
        };
        let mut seen_tables = FxHashSet::default();
        seen_tables.insert(global_id);
        let mut targets = vec![global_id];
        if bindings {
            // Resolve every root environment before snapshotting shared bindings.
            for &function in &functions {
                let target = environment(stack, function, env_target_key)?;
                let Value::Table(id) = target else {
                    unreachable!()
                };
                if seen_tables.insert(id) {
                    Self::keep_buffered(&mut kept, &mut to_retain, target);
                    targets.push(id);
                }
            }
            for target_id in targets {
                self.save_table(stack, &mut kept, &mut to_retain, target_id)?;
            }
        }
        let mut seen_protos: FxHashSet<(usize, usize, TableId)> = FxHashSet::default();
        let mut matched = Vec::new();
        let mut pending = functions;
        while let Some(value) = pending.pop() {
            match value {
                Value::Function(fid) => {
                    let target = environment(stack, value, env_target_key)?;
                    Self::keep_buffered(&mut kept, &mut to_retain, target);
                    let Value::Table(target_id) = target else {
                        unreachable!()
                    };
                    if let Some((prog, proto)) = stack.function_prototype_key(fid)
                        && seen_protos.insert((prog, proto, target_id))
                    {
                        matched.clear();
                        stack.visit_function_string_constants(fid, |sid| {
                            for ns_id in [Some(global_id), (target_id != global_id).then_some(target_id)]
                                .into_iter()
                                .flatten()
                            {
                                if let Ok(entry_value) = stack.raw_table_get_string(ns_id, sid) {
                                    match entry_value {
                                        Value::Function(child_fid)
                                            if seen_functions.insert(child_fid) =>
                                        {
                                            matched.push(entry_value);
                                        }
                                        Value::Table(child_tid)
                                            if seen_tables.insert(child_tid) =>
                                        {
                                            matched.push(entry_value);
                                        }
                                        _ => {}
                                    }
                                }
                            }
                        });
                        for entry_value in matched.drain(..) {
                            Self::keep_buffered(&mut kept, &mut to_retain, entry_value);
                            pending.push(entry_value);
                        }
                    }
                    stack.push(value)?;
                    let function_index = stack.top_offset();
                    let mut index = 1;
                    while let Some(name) = stack.get_upvalue(function_index, index)? {
                        let name = name.strip_suffix(&[0]).unwrap_or(name);
                        let include = name != b"_ENV";
                        let invalid = std::str::from_utf8(name).err();
                        if let Some(error) = invalid {
                            return Err(stack.error(error.to_string().as_bytes()));
                        }
                        let captured = stack.value(-1).unwrap();
                        if include {
                            Self::keep_buffered(&mut kept, &mut to_retain, captured);
                            match captured {
                                Value::Function(fid) if seen_functions.insert(fid) => {
                                    pending.push(captured);
                                }
                                Value::Table(tid) if seen_tables.insert(tid) => {
                                    pending.push(captured);
                                }
                                _ => {}
                            }
                            self.cells.push(SavedCell {
                                function: value,
                                index,
                                value: captured,
                            });
                        }
                        stack.set_top(stack.top() - 1)?;
                        index += 1;
                    }
                    stack.set_top(stack.top() - 1)?;
                }
                Value::Table(tid) if stack.raw_table_get(tid, actor_type_key)? == Value::Nil => {
                    let table_idx = self.save_table(stack, &mut kept, &mut to_retain, tid)?;
                    for &(_, entry_value) in &self.tables[table_idx].entries {
                        match entry_value {
                            Value::Function(fid) if seen_functions.insert(fid) => {
                                pending.push(entry_value);
                            }
                            Value::Table(child_tid) if seen_tables.insert(child_tid) => {
                                pending.push(entry_value);
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        let start_index = (self.count as usize) + 1;
        let new_count = i32::try_from(to_retain.len())
            .ok()
            .and_then(|added| self.count.checked_add(added))
            .ok_or_else(|| stack.error(b"too many saved script values"))?;
        stack.extend_table_array(self.retained, start_index, &to_retain)?;
        self.count = new_count;
        Ok(())
    }

    fn save_table(
        &mut self,
        stack: &mut NativeStack<'_, '_>,
        kept: &mut FxHashSet<KeptKey>,
        to_retain: &mut Vec<Value>,
        table: TableId,
    ) -> Result<usize, Error> {
        Self::keep_buffered(kept, to_retain, Value::Table(table));
        let mut entries = Vec::new();
        let snapshot = stack.snapshot_table_entries(table, &mut entries)?;
        if entries.len() > 16 {
            kept.reserve(entries.len());
            to_retain.reserve(entries.len());
        }
        for &(key, value) in &entries {
            Self::keep_buffered(kept, to_retain, key);
            Self::keep_buffered(kept, to_retain, value);
        }
        let triplets = snapshot
            .unpublished_triplets
            .and_then(|(key, _)| stack.snapshot_unpublished_triplets(table, key));
        let nested = snapshot
            .unpublished_nested
            .and_then(|(key, _)| stack.snapshot_unpublished_nested(table, key));
        if let Some((key, _)) = snapshot.unpublished_triplets {
            Self::keep_buffered(kept, to_retain, Value::String(key));
        }
        if let Some((key, _)) = snapshot.unpublished_nested {
            Self::keep_buffered(kept, to_retain, Value::String(key));
        }
        let idx = self.tables.len();
        self.tables.push(SavedTable {
            table,
            snapshot,
            entries,
            triplets,
            nested,
        });
        Ok(idx)
    }

    pub(super) fn restore(self, vm: &mut Vm) -> Result<(), Error> {
        let result = vm.with_native_stack(|stack| {
            stack.set_top(0)?;
            stack.push(Value::Table(self.retained))?;
            // Restore cells first; aliases continue to point at the same cells
            // and tables, including cells owned by suspended Lua frames.
            for cell in &self.cells {
                stack.push(cell.function)?;
                stack.push(cell.value)?;
                stack.set_upvalue(2, cell.index)?;
                stack.set_top(1)?;
            }
            for saved in &self.tables {
                stack.restore_table_snapshot(
                    saved.table,
                    &saved.snapshot,
                    &saved.entries,
                    saved.triplets.as_deref(),
                    saved.nested.as_deref(),
                )?;
            }
            Ok(())
        });
        self.release(vm)?;
        result
    }
    pub(super) fn discard(self, vm: &mut Vm) -> Result<(), Error> {
        self.release(vm)
    }
    fn release_call(&self, call: &mut HostCall<'_>) -> Result<(), Error> {
        if call.table_host_state(self.owner)? == Some(self.retained) {
            call.set_table_host_state(self.owner, self.previous)?;
        } else {
            for index in 2..=self.count {
                call.raw_table_set(self.retained, Value::Number(f64::from(index)), Value::Nil)?;
            }
        }
        Ok(())
    }
    fn release(&self, vm: &mut Vm) -> Result<(), Error> {
        if vm.table_host_state(self.owner)? == Some(self.retained) {
            vm.set_table_host_state(self.owner, self.previous)?;
        } else {
            // A later capture may link this attachment into its own chain.
            // Keep that chain intact but release our saved objects.
            for index in 2..=self.count {
                vm.raw_table_set(self.retained, Value::Number(f64::from(index)), Value::Nil)?;
            }
        }
        Ok(())
    }
}

fn intern_key(stack: &mut NativeStack<'_, '_>, name: &[u8]) -> Result<Value, Error> {
    stack.push_bytes(name)?;
    let key = stack.value(-1).unwrap();
    stack.set_top(stack.top() - 1)?;
    Ok(key)
}

fn environment(
    stack: &mut NativeStack<'_, '_>,
    function: Value,
    env_target_key: Value,
) -> Result<Value, Error> {
    stack.push(function)?;
    stack.get_environment(-1)?;
    let env = stack.value(-1).unwrap();
    let target = if let Value::Table(env_id) = env {
        stack.raw_table_get(env_id, env_target_key)?
    } else {
        Value::Nil
    };
    stack.set_top(stack.top() - 2)?;
    match target {
        Value::Nil => Ok(env),
        Value::Table(_) => Ok(target),
        _ => Err(stack.error(b"__songlua_env_target: table expected")),
    }
}
