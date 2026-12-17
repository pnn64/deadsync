//! Native table operations share VM lookup, metamethod and collector paths.
use super::*;
use crate::table::{NumberRows, same_value_bits};

/// Structural metadata for a table snapshot captured without publishing
/// unread private spline arrays.
#[derive(Clone, Copy, Debug)]
pub struct TableSnapshot {
    pub fields_version: u32,
    pub array_len: usize,
    pub array_entries: usize,
    pub unpublished_triplets: Option<(StringId, u64)>,
    pub unpublished_nested: Option<(StringId, u64)>,
}

impl NativeStack<'_, '_> {
    /// Direct raw lookup on a live table handle without moving values through the stack.
    pub fn raw_table_get(&self, table: TableId, key: Value) -> Result<Value, Error> {
        self.call.raw_table_get(table, key)
    }

    /// Direct raw assignment on a live table handle without moving values through the stack.
    pub fn raw_table_set(&mut self, table: TableId, key: Value, value: Value) -> Result<(), Error> {
        self.check_error()?;
        self.call.raw_table_set(table, key, value)
    }

    /// Bulk raw assignment of `values` at contiguous 1-based array indices
    /// `start_index..start_index + values.len()`.
    pub fn extend_table_array(
        &mut self,
        table: TableId,
        start_index: usize,
        values: &[Value],
    ) -> Result<(), Error> {
        self.check_error()?;
        if values.is_empty() {
            return Ok(());
        }
        self.call.vm.validate_value(Value::Table(table))?;
        for &value in values {
            self.call.vm.validate_value(value)?;
        }
        self.call.vm.reserve_gc_table_array_values(table, values)?;
        let tbl = &mut self.call.vm.tables[slot_index(table.0)];
        let before = tbl.heap_bytes();
        let bulk = tbl.try_extend_dense_array(start_index, values);
        let after = tbl.heap_bytes();
        self.call.vm.note_table_resize(before, after);
        match bulk {
            Ok(true) => {
                self.call.vm.gc_table_write_array_values(table, values);
                Ok(())
            }
            Ok(false) => {
                for (offset, &value) in values.iter().enumerate() {
                    let index = start_index + offset;
                    self.call
                        .vm
                        .raw_set(table, Value::Number(index as f64), value)?;
                }
                Ok(())
            }
            Err(error) => Err(if error.kind() == ErrorKind::Memory {
                self.call.vm.memory_failure()
            } else {
                error
            }),
        }
    }

    /// Direct raw lookup of an interned string key without moving values through the stack.
    pub fn raw_table_get_string(&self, table: TableId, key: StringId) -> Result<Value, Error> {
        self.call.raw_table_get(table, Value::String(key))
    }

    /// Snapshot every live entry of `table` into `entries` without publishing
    /// unread private triplet or nested number-row fields.
    pub fn snapshot_table_entries(
        &self,
        table: TableId,
        entries: &mut Vec<(Value, Value)>,
    ) -> Result<TableSnapshot, Error> {
        let tbl = self.call.vm.table(Value::Table(table))?;
        let triplets = tbl
            .unread_unpublished_rows(NumberRows::Triplets)
            .map(|(k, _, v)| (k, v));
        let nested = tbl
            .unread_unpublished_rows(NumberRows::Nested)
            .map(|(k, _, v)| (k, v));
        let skip_a = triplets.map(|(k, _)| k);
        let skip_b = nested.map(|(k, _)| k);
        let array_entries =
            tbl.visit_live_entries_skipping(skip_a, skip_b, |k, v| entries.push((k, v)));
        Ok(TableSnapshot {
            fields_version: tbl.fields_version(),
            array_len: tbl.array_len_raw(),
            array_entries,
            unpublished_triplets: triplets,
            unpublished_nested: nested,
        })
    }

    /// Snapshot populated one-based triplet entries for an unread field without publishing it.
    pub fn snapshot_unpublished_triplets(
        &self,
        table: TableId,
        key: StringId,
    ) -> Option<Vec<(u32, [f64; 3])>> {
        self.call
            .snapshot_unpublished_triplets(table, Value::String(key))
    }

    /// Snapshot nested number rows for an unread field without publishing it.
    pub fn snapshot_unpublished_nested(
        &self,
        table: TableId,
        key: StringId,
    ) -> Option<Vec<[[f64; 3]; 3]>> {
        let tbl = self.call.vm.tables.get(table.0)?;
        let root = tbl.unpublished_rows(key, NumberRows::Nested)?;
        let len = self.call.vm.tables[slot_index(root.0)]
            .array_values()
            .map_or(0, <[Value]>::len);
        let mut out = Vec::with_capacity(len);
        let copied = self.call.copy_unpublished_number_rows(
            table,
            Value::String(key),
            len,
            |_, row| out.push(row),
        );
        copied.then_some(out)
    }

    /// Restore a table to a previously captured [`TableSnapshot`], skipping
    /// unmodified tables and keeping unmodified unread spline arrays unpublished.
    pub fn restore_table_snapshot(
        &mut self,
        table: TableId,
        snapshot: &TableSnapshot,
        entries: &[(Value, Value)],
        saved_triplets: Option<&[(u32, [f64; 3])]>,
        saved_nested: Option<&[[[f64; 3]; 3]]>,
    ) -> Result<(), Error> {
        self.check_error()?;
        let tbl = self.call.vm.table(Value::Table(table))?;
        let keep_triplets = snapshot.unpublished_triplets.and_then(|(k, v)| {
            tbl.unpublished_rows_version(k, NumberRows::Triplets)
                .is_some_and(|(_, cur)| cur == v)
                .then_some(k)
        });
        let keep_nested = snapshot.unpublished_nested.and_then(|(k, v)| {
            tbl.unpublished_rows_version(k, NumberRows::Nested)
                .is_some_and(|(_, cur)| cur == v)
                .then_some(k)
        });
        let triplets_unchanged = keep_triplets.is_some() == snapshot.unpublished_triplets.is_some();
        let nested_unchanged = keep_nested.is_some() == snapshot.unpublished_nested.is_some();
        if triplets_unchanged
            && nested_unchanged
            && tbl.fields_version() == snapshot.fields_version
            && tbl.array_len_raw() == snapshot.array_len
            && (snapshot.array_len == 0
                || tbl.array_matches_prefix(&entries[..snapshot.array_entries]))
        {
            return Ok(());
        }
        // Check if every saved entry already has the exact bit-identical value
        // and no extra live keys exist (e.g., _G after matched set/restore pairs).
        let live_count = tbl.live_entry_count_skipping(keep_triplets, keep_nested);
        if triplets_unchanged
            && nested_unchanged
            && live_count == entries.len()
            && entries
                .iter()
                .all(|&(k, v)| same_value_bits(tbl.get(k), v))
        {
            return Ok(());
        }
        // Write back any saved entry whose current value differs.
        for &(k, v) in entries {
            let cur = self.call.vm.tables[slot_index(table.0)].get(k);
            if !same_value_bits(cur, v) {
                self.call.vm.raw_set(table, k, v)?;
            }
        }
        // Delete any keys added during the probe (skipping kept unpublished keys).
        let after_count = self.call.vm.tables[slot_index(table.0)]
            .live_entry_count_skipping(keep_triplets, keep_nested);
        if after_count != entries.len() {
            let mut all_keys = Vec::with_capacity(after_count);
            self.call.vm.tables[slot_index(table.0)].visit_live_entries_skipping(
                keep_triplets,
                keep_nested,
                |k, _| all_keys.push(k),
            );
            for k in all_keys {
                self.call.vm.raw_set(table, k, Value::Nil)?;
            }
            for &(k, v) in entries {
                self.call.vm.raw_set(table, k, v)?;
            }
        }
        if !triplets_unchanged
            && let Some((key, _)) = snapshot.unpublished_triplets
            && let Some(rows) = saved_triplets
        {
            let base = self.top();
            let root = self.call.vm.try_new_table()?;
            self.push(Value::Table(root))?;
            self.call
                .vm
                .raw_table_set(table, Value::String(key), Value::Table(root))?;
            let watch = self.call.vm.tables[slot_index(table.0)]
                .metatable()
                .is_none()
                && self.call.vm.tables.memory().allocator().is_none();
            if watch {
                self.call
                    .vm
                    .watch_unpublished_rows(table, key, root, NumberRows::Triplets);
            }
            for &(index, values) in rows {
                self.call.raw_table_set_number_array(root, index, &values)?;
            }
            if watch {
                self.call
                    .vm
                    .bump_unpublished_rows(table, NumberRows::Triplets);
            }
            self.set_top(base)?;
        }
        if !nested_unchanged
            && let Some((key, _)) = snapshot.unpublished_nested
            && let Some(rows) = saved_nested
        {
            let base = self.top();
            let watch = self.call.vm.tables[slot_index(table.0)]
                .metatable()
                .is_none()
                && self.call.vm.sort_fast_context()
                && self.call.vm.tables.memory().allocator().is_none();
            self.create_nested_number_arrays(rows.iter().copied())?;
            let value = self.indexed_value(-1)?;
            self.call
                .vm
                .raw_table_set(table, Value::String(key), value)?;
            if watch && let Value::Table(root) = value {
                self.call
                    .vm
                    .watch_unpublished_rows(table, key, root, NumberRows::Nested);
            }
            self.set_top(base)?;
        }
        Ok(())
    }

    fn indexed_value(&self, index: isize) -> Result<Value, Error> {
        self.value(index)
            .ok_or_else(|| self.error(b"invalid native stack index"))
    }
    /// Create and push a table with array and record capacity hints.
    ///
    /// # Errors
    /// Rejects a pending error, full native stack, table overflow or allocation failure.
    pub fn create_table(&mut self, array: usize, records: usize) -> Result<(), Error> {
        self.push_new_table(|vm| vm.try_table_with_capacity(array, records))
            .map(|_| ())
    }

    /// Create and push a table holding the supplied numbers at indices 1 onward.
    ///
    /// # Errors
    /// Rejects a pending error, full native stack, table overflow or allocation failure.
    pub fn create_number_array(&mut self, numbers: &[f64]) -> Result<(), Error> {
        self.push_new_table(|vm| vm.try_allocate_number_array(numbers))
            .map(|_| ())
    }

    /// Read a numeric row without placing its table on the stack.
    pub fn read_unpublished_triplet(
        &mut self,
        owner: isize,
        field: &'static [u8],
        index: usize,
    ) -> Result<Option<[f64; 3]>, Error> {
        self.check_error()?;
        let Value::Table(owner) = self.indexed_value(owner)? else {
            return Ok(None);
        };
        let key = self.call.intern_static(field)?;
        Ok(self
            .call
            .unpublished_triplets(owner, key)
            .map(|read| read(index)))
    }

    /// Push a dense table of fresh row tables, each containing fresh number arrays.
    ///
    /// # Errors
    /// Returns an error for a full stack, oversized table, pending error, or allocation failure.
    pub fn create_nested_number_arrays<const AXES: usize, const NUMBERS: usize>(
        &mut self,
        rows: impl ExactSizeIterator<Item = [[f64; NUMBERS]; AXES]>,
    ) -> Result<(), Error> {
        let count = rows.len();
        let root = self.push_new_table(|vm| vm.try_allocate_dense_table(count))?;
        let vm = &mut self.call.vm;
        // This builds only fresh tables, with no collection or Lua reentry between
        // allocations. Allocation already marks each new table during propagation.
        for (index, row) in rows.take(count).enumerate() {
            let row_id = vm.try_allocate_dense_table(AXES)?;
            vm.tables[slot_index(root.0)].set_grown_list(index, Value::Table(row_id));
            for (axis, values) in row.into_iter().enumerate() {
                let leaf = vm.try_allocate_dense_table(NUMBERS)?;
                vm.tables[slot_index(leaf.0)].initialize_number_array(&values);
                vm.tables[slot_index(row_id.0)].set_grown_list(axis, Value::Table(leaf));
            }
        }
        Ok(())
    }

    /// Assign fresh numeric row tables to a field of a plain table. Its
    /// storage can be reused until Lua or the host reads the field.
    /// Leaves the native stack at its original height on success.
    ///
    /// # Errors
    /// Rejects an invalid index or a target with a metatable. Propagates
    /// table assignment, stack and allocation errors.
    pub fn set_number_rows<T>(
        &mut self,
        index: usize,
        name: &'static [u8],
        rows: &[T],
        encode: impl Fn(&T) -> [[f64; 3]; 3],
    ) -> Result<(), Error> {
        let index = isize::try_from(index)
            .ok()
            .filter(|index| *index > 0)
            .ok_or_else(|| self.error(b"invalid native stack index"))?;
        let Value::Table(owner) = self.indexed_value(index)? else {
            return Err(self.error(b"number rows require a table"));
        };
        let vm = &self.call.vm;
        if vm.table(Value::Table(owner))?.metatable().is_some() {
            return Err(self.error(b"number rows require a table without a metatable"));
        }
        let watch = vm.sort_fast_context() && vm.tables.memory().allocator().is_none();
        self.create_nested_number_arrays(rows.iter().map(encode))?;
        let value = self.indexed_value(-1)?;
        self.push_bytes(name)?;
        let key = self.indexed_value(-1)?;
        self.push(value)?;
        self.set_table(index, true)?;
        self.set_top(self.top() - 1)?;
        if watch && let (Value::String(key), Value::Table(root)) = (key, value) {
            // No Lua or host code received the root from the construction
            // stack. The raw field assignment is its only reference.
            self.call
                .vm
                .watch_unpublished_rows(owner, key, root, crate::table::NumberRows::Nested);
        }
        Ok(())
    }

    fn push_new_table(
        &mut self,
        allocate: impl FnOnce(&mut Vm) -> Result<TableId, Error>,
    ) -> Result<TableId, Error> {
        self.check_error()?;
        if self.top() == limits::MAX_CSTACK {
            return Err(self.error(b"native stack overflow"));
        }
        self.call.vm.reserve_registers(self.end() + 1)?;
        let table = allocate(self.call.vm)?;
        self.call.vm.gc.pending = true;
        self.push(Value::Table(table))?;
        Ok(table)
    }
    fn read_table(
        &mut self,
        target: Value,
        key: Value,
        raw: bool,
    ) -> Result<(Value, Option<std::ops::Range<usize>>), Error> {
        self.check_error()?;
        if raw {
            return Ok((self.call.vm.table(target)?.get(key), None));
        }
        if let meta::TableRead::Value(value) = self.call.vm.resolve_table_read(target, key)? {
            return Ok((value, None));
        }
        let TagResult {
            range,
            called,
            yielded,
        } = self.run_tag_action(Action::Get([target, key]))?;
        let value = self.call.vm.registers[range.start];
        if called {
            self.restore_window_call_base();
        }
        Ok((value, yielded))
    }
    fn write_table(
        &mut self,
        target: Value,
        key: Value,
        value: Value,
        raw: bool,
    ) -> Result<Option<std::ops::Range<usize>>, Error> {
        self.check_error()?;
        if raw {
            let Value::Table(table) = target else {
                return Err(self.error(b"raw native access requires a table"));
            };
            self.call.vm.raw_set(table, key, value)?;
            return Ok(None);
        }
        if let meta::TableWrite::Slot(table) = self.call.vm.resolve_table_write(target, key)? {
            self.call.vm.raw_set(table, key, value)?;
            return Ok(None);
        }
        let TagResult {
            called, yielded, ..
        } = self.run_tag_action(Action::Set([target, key, value]))?;
        if called {
            self.restore_window_call_base();
        }
        Ok(yielded)
    }
    /// Replace the top key with a table lookup; raw access bypasses metamethods.
    ///
    /// # Errors
    /// Runtime/metamethod errors propagate without unwinding the fault stack.
    /// Raw access requires a table. Rejects missing keys or invalid indexes.
    pub fn get_table(&mut self, index: isize, raw: bool) -> Result<(), Error> {
        self.check_error()?;
        let target = self.indexed_value(index)?;
        let key = self.indexed_value(-1)?;
        let destination = self.end() - 1;
        let (value, yielded) = self.read_table(target, key, raw)?;
        self.call.vm.reserve_gc_value(value)?;
        self.call.vm.registers[destination] = value;
        self.call.vm.gc_new_value(value);
        if let Some(yielded) = yielded {
            self.base = yielded.start;
            self.set_window_end(yielded.end - 1);
            self.call.vm.top = yielded.end - 1;
        } else {
            self.call.vm.truncate_registers(self.end());
        }
        Ok(())
    }
    /// Push a field lookup without adding its key to the visible native stack.
    ///
    /// # Errors
    /// Propagates lookup/metamethod errors and rejects a full stack or invalid index.
    pub fn get_field(&mut self, index: isize, name: &[u8]) -> Result<(), Error> {
        self.check_error()?;
        if self.top() == limits::MAX_CSTACK {
            return Err(self.error(b"native stack overflow"));
        }
        let target = self.indexed_value(index)?;
        let key = self.try_intern(name)?;
        let destination = self.end();
        let (value, yielded) = self.read_table(target, key, false)?;
        if let Some(yielded) = yielded {
            self.call.vm.reserve_gc_value(value)?;
            self.call.vm.registers[destination] = value;
            self.call.vm.gc_new_value(value);
            self.base = yielded.start;
            self.set_window_end(yielded.end);
            self.call.vm.top = yielded.end;
            Ok(())
        } else {
            self.push(value)
        }
    }
    /// Pop a key and value after successful assignment to the indexed target.
    /// Raw access bypasses metamethods.
    ///
    /// # Errors
    /// Propagates table/metamethod errors, retaining original inputs on failure.
    pub fn set_table(&mut self, index: isize, raw: bool) -> Result<(), Error> {
        self.check_error()?;
        let target = self.indexed_value(index)?;
        let key = self.indexed_value(-2)?;
        let value = self.indexed_value(-1)?;
        if let Some(yielded) = self.write_table(target, key, value, raw)? {
            self.base = yielded.start;
            self.set_window_end(yielded.end - 2);
            self.call.vm.top = yielded.end - 2;
            Ok(())
        } else {
            self.set_top(self.top() - 2)
        }
    }
    /// Pop the top value after successful field assignment.
    ///
    /// # Errors
    /// Propagates table/metamethod errors, retaining original inputs on failure.
    pub fn set_field(&mut self, index: isize, name: &[u8]) -> Result<(), Error> {
        self.check_error()?;
        let target = self.indexed_value(index)?;
        let value = self.indexed_value(-1)?;
        let key = self.try_intern(name)?;
        if let Some(yielded) = self.write_table(target, key, value, false)? {
            self.base = yielded.start;
            self.set_window_end(yielded.end - 1);
            self.call.vm.top = yielded.end - 1;
            Ok(())
        } else {
            self.set_top(self.top() - 1)
        }
    }
    /// Assign `value` to the field a literal names in the indexed table,
    /// without invoking metamethods. This is the assignment a raw
    /// [`Self::set_table`] makes for a pushed name and value, without moving
    /// either through the stack. The name is found as [`Vm::intern_static`]
    /// finds it.
    ///
    /// # Errors
    /// Rejects a pending error, an invalid value or index, and a target that
    /// is not a table.
    pub fn raw_set_static(
        &mut self,
        index: isize,
        name: &'static [u8],
        value: Value,
    ) -> Result<(), Error> {
        self.check_error()?;
        let key = self.call.vm.intern_static(name)?;
        self.call.vm.validate_value(value)?;
        let target = self.indexed_value(index)?;
        self.write_table(target, key, value, true).map(|_| ())
    }
    /// A counter that changes whenever a string-keyed entry of the table is
    /// added, replaced or removed. See [`HostCall::raw_fields_version`].
    ///
    /// # Errors
    /// Rejects an invalid or collected table handle.
    pub fn raw_fields_version(&self, table: TableId) -> Result<u32, Error> {
        self.call.raw_fields_version(table)
    }
    /// Push a raw integer-key lookup.
    ///
    /// # Errors
    /// Rejects non-tables, invalid indexes, pending errors or a full stack.
    pub fn raw_get_integer(&mut self, index: isize, key: i32) -> Result<(), Error> {
        self.check_error()?;
        let target = self.indexed_value(index)?;
        let (value, _) = self.read_table(target, Value::Number(f64::from(key)), true)?;
        self.push(value)
    }
    /// Pop the top value after raw integer-key assignment.
    ///
    /// # Errors
    /// Rejects non-tables, invalid indexes, pending errors or missing values.
    pub fn raw_set_integer(&mut self, index: isize, key: i32) -> Result<(), Error> {
        self.check_error()?;
        let target = self.indexed_value(index)?;
        let value = self.indexed_value(-1)?;
        self.write_table(target, Value::Number(f64::from(key)), value, true)?;
        self.set_top(self.top() - 1)
    }
    /// Push the actual metatable, bypassing `__metatable`; false leaves the stack unchanged.
    ///
    /// # Errors
    /// Rejects a pending error, invalid index or a full stack when pushing a result.
    pub fn get_metatable(&mut self, index: isize) -> Result<bool, Error> {
        self.check_error()?;
        let value = self.indexed_value(index)?;
        let Some(table) = self.call.vm.metatable(value) else {
            return Ok(false);
        };
        self.push(Value::Table(table))?;
        Ok(true)
    }
    /// Pop a table or nil and set the actual metatable, bypassing `__metatable`.
    /// Primitive values update their shared type metatable.
    ///
    /// # Errors
    /// Rejects pending errors, invalid indexes or a top value other than table/nil.
    pub fn set_metatable(&mut self, index: isize) -> Result<(), Error> {
        self.check_error()?;
        let value = self.indexed_value(index)?;
        let table = match self.indexed_value(-1)? {
            Value::Nil => None,
            Value::Table(table) => Some(table),
            _ => return Err(self.error(b"native metatable must be a table or nil")),
        };
        self.call.vm.set_metatable(value, table)?;
        self.set_top(self.top() - 1)
    }
    /// Replace a traversal key with the next key/value pair, or pop it at the end.
    ///
    /// # Errors
    /// Rejects non-tables, invalid traversal keys, missing values or a full stack.
    pub fn next_table(&mut self, index: isize) -> Result<bool, Error> {
        self.check_error()?;
        let target = self.indexed_value(index)?;
        let key = self.indexed_value(-1)?;
        let next = self
            .call
            .vm
            .table(target)?
            .next(key)
            .map_err(|error| self.call.vm.operand_error(error))?;
        if let Some((key, value)) = next {
            if self.top() == limits::MAX_CSTACK {
                return Err(self.error(b"native stack overflow"));
            }
            self.set(-1, key)?;
            self.push(value)?;
            Ok(true)
        } else {
            self.set_top(self.top() - 1)?;
            Ok(false)
        }
    }
}
