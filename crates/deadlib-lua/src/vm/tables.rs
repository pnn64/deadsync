//! Raw table operations and resumable traversal and sorting callbacks.
use super::*;
use crate::memory::fallible;
#[cfg(test)]
mod allocation_tests;
mod scalar;

pub(super) const TAB_FIRST: u64 = 96;
pub(super) const TAB_CONCAT: u64 = 96;
pub(super) const TAB_FOREACH: u64 = 97;
pub(super) const TAB_FOREACHI: u64 = 98;
pub(super) const TAB_GETN: u64 = 99;
pub(super) const TAB_MAXN: u64 = 100;
pub(super) const TAB_INSERT: u64 = 101;
pub(super) const TAB_REMOVE: u64 = 102;
pub(super) const TAB_SETN: u64 = 103;
pub(super) const TAB_SORT: u64 = 104;

#[derive(Clone, Copy, Debug)]
enum SortStage {
    Next,
    Edge,
    MiddleLow,
    MiddleHigh,
    Left,
    Right,
}

#[derive(Debug)]
pub(super) struct Sort {
    pub owner: usize,
    ranges: [(i64, i64); 32],
    range_count: usize,
    stage: SortStage,
    low: i64,
    high: i64,
    i: i64,
    j: i64,
    pivot: Value,
    saved: [Value; 2],
    // A weak identity hint: always compare against the live argument before use.
    scalar: Option<FunctionId>,
}
impl Sort {
    pub(super) fn roots(&self) -> [Value; 3] {
        [self.pivot, self.saved[0], self.saved[1]]
    }
}

fn failure(message: &'static str) -> Error {
    Error::runtime_static(message)
}
fn key(index: i64) -> Value {
    Value::Number(index as f64)
}

impl Vm {
    pub(super) fn open_tables(&mut self) -> Result<(), Error> {
        let table = self.try_new_table()?;
        for (i, name) in [
            b"concat".as_slice(),
            b"foreach",
            b"foreachi",
            b"getn",
            b"maxn",
            b"insert",
            b"remove",
            b"setn",
            b"sort",
        ]
        .iter()
        .enumerate()
        {
            let name = self.try_intern(name)?;
            self.raw_set(table, name, Value::Native(TAB_FIRST + i as u64))?;
        }
        self.set_global(b"table", Value::Table(table))?;
        Ok(())
    }
    pub(super) fn table_argument(&self, base: usize, count: usize) -> Result<TableId, Error> {
        if let Value::Table(table) = self.argument(base, count, 0) {
            Ok(table)
        } else {
            Err(self.argument_type_error(base, count, 0, "table"))
        }
    }
    fn raw_index(&self, table: TableId, index: i64) -> Value {
        self.tables[slot_index(table.0)].get_integer(index)
    }
    fn set_index(&mut self, table: TableId, index: i64, value: Value) -> Result<(), Error> {
        self.raw_set(table, key(index), value)
    }
    #[inline(never)]
    pub(super) fn table_native(
        &mut self,
        id: u64,
        base: usize,
        count: usize,
    ) -> Result<usize, Error> {
        // concat checks its separator before checking the table, as Lua 5.1 does.
        let separator = if id == TAB_CONCAT {
            Some(if self.argument(base, count, 1) == Value::Nil {
                self.strings.try_intern(b"")?
            } else {
                self.string_argument(base, count, 1)?
            })
        } else {
            None
        };
        let table = self.table_argument(base, count)?;
        let storage = &self.tables[slot_index(table.0)];
        let value = match id {
            TAB_GETN => Value::Number(storage.len() as f64),
            TAB_SETN => return Err(failure("'setn' is obsolete")),
            TAB_MAXN => Value::Number(storage.max_numeric_key()),
            TAB_INSERT => {
                let len = storage.len() as i64;
                let position = match count {
                    2 => len + 1,
                    3 => self.integer_argument(base, count, 1, None)? as i32 as i64,
                    _ => return Err(failure("wrong number of arguments to 'insert'")),
                };
                let end = (len + 1).max(position);
                let v = self.argument(base, count, count - 1);
                if end - position >= 32
                    && self.tables[slot_index(table.0)]
                        .shift_scalar_array(position, end, Some(v))
                        .is_some()
                {
                    return Ok(0);
                }
                for index in (position + 1..=end).rev() {
                    let moved = self.raw_index(table, index - 1);
                    self.set_index(table, index, moved)?;
                }
                self.set_index(table, position, v)?;
                return Ok(0);
            }
            TAB_REMOVE => {
                let len = storage.len() as i64;
                let position = self.integer_argument(base, count, 1, Some(len))? as i32 as i64;
                if position < 1 || position > len {
                    return Ok(0);
                }
                if len - position >= 32
                    && let Some(value) =
                        self.tables[slot_index(table.0)].shift_scalar_array(position, len, None)
                {
                    value
                } else {
                    let value = self.raw_index(table, position);
                    for index in position..len {
                        let v = self.raw_index(table, index + 1);
                        self.set_index(table, index, v)?;
                    }
                    self.set_index(table, len, Value::Nil)?;
                    value
                }
            }
            TAB_CONCAT => {
                let len = storage.len() as i64;
                let first = self.integer_argument(base, count, 2, Some(1))? as i32 as i64;
                let last = self.integer_argument(base, count, 3, Some(len))? as i32 as i64;
                let separator = separator.expect("concat has a separator");
                let mut output = self.try_take_buffer(0)?;
                let separator = &self.strings.bytes[slot_index(separator.0)];
                let storage = &self.tables[slot_index(table.0)];
                if let Some((id, count)) = storage.repeated_string_range(first, last) {
                    self.fill_repeated_concat(&mut output, separator, id, count)?;
                } else if let Some(array) = storage.array_slice(first, last) {
                    if !self.concat_repeated_string(&mut output, separator, array)? {
                        self.concat_values(&mut output, separator, first, array.iter().copied())?;
                    }
                } else {
                    let values = (first..=last).map(|index| storage.get(key(index)));
                    self.concat_values(&mut output, separator, first, values)?;
                }
                self.try_finish_buffer(output)?
            }
            _ => unreachable!("resumable table function dispatched separately"),
        };
        self.registers[base] = value;
        Ok(1)
    }
    #[cold]
    #[inline(never)]
    fn concat_repeated_string(
        &self,
        output: &mut Buffer<u8>,
        separator: &[u8],
        values: &[Value],
    ) -> Result<bool, Error> {
        if values.len() < 32 || !output.memory().uses_global_allocator() {
            return Ok(false);
        }
        let Value::String(id) = values[0] else {
            return Ok(false);
        };
        if !values[1..].iter().all(|&value| value == Value::String(id)) {
            return Ok(false);
        }
        self.fill_repeated_concat(output, separator, id, values.len())?;
        Ok(true)
    }

    #[cold]
    #[inline(never)]
    fn fill_repeated_concat(
        &self,
        output: &mut Buffer<u8>,
        separator: &[u8],
        id: StringId,
        count: usize,
    ) -> Result<(), Error> {
        if count == 0 {
            return Ok(());
        }
        let bytes = &self.strings.bytes[slot_index(id.0)];
        if count == 1 {
            return output.try_extend_from_slice(bytes);
        }
        let unit = bytes
            .len()
            .checked_add(separator.len())
            .ok_or_else(Error::memory)?;
        let length = unit
            .checked_mul(count - 1)
            .and_then(|prefix| prefix.checked_add(bytes.len()))
            .ok_or_else(Error::memory)?;
        if length == 0 {
            return Ok(());
        }
        output.try_reserve_exact(length)?;
        output.extend_from_slice(bytes);
        output.extend_from_slice(separator);
        output.resize(length, 0);
        // The first complete unit is the seed. Double the initialized prefix
        // until the final (separator-free) string is copied.
        let mut copied = unit;
        while copied < length {
            let count = copied.min(length - copied);
            output.copy_within(..count, copied);
            copied += count;
        }
        Ok(())
    }

    fn concat_values(
        &self,
        output: &mut Buffer<u8>,
        separator: &[u8],
        first: i64,
        values: impl Iterator<Item = Value>,
    ) -> Result<(), Error> {
        for (index, value) in (first..).zip(values) {
            if index != first && !separator.is_empty() {
                output.try_extend_from_slice(separator)?;
            }
            match value {
                Value::String(id) => {
                    output.try_extend_from_slice(&self.strings.bytes[slot_index(id.0)])?;
                }
                Value::Number(n) => {
                    let start = output.len();
                    output.try_extend_from_slice(native::number_text(n).as_bytes())?;
                    crate::locale::try_localize_owned_from(output, start)?;
                }
                _ => {
                    return Err(fallible::diagnostic(
                        ErrorKind::Runtime,
                        0,
                        format_args!(
                            "invalid value ({}) at index {index} in table for 'concat'",
                            value.type_name()
                        ),
                    ));
                }
            }
        }
        Ok(())
    }
    pub(super) fn foreach_step(&mut self, id: u64, frame: Frame) -> Result<Option<usize>, Error> {
        let base = frame.base;
        if frame.pc() != 0 {
            self.truncate_registers(base + 4);
            if self.registers[base + 3] != Value::Nil {
                return self.return_frame(frame, base + 3, 1);
            }
            if id == TAB_FOREACH {
                self.registers[base + 2] = Value::Nil;
            }
        }
        let owner = self.frames.len() - 1;
        let args = frame.vararg_start - 1;
        let table = self.table_argument(args, frame.argc())?;
        let callback = self.argument(args, frame.argc(), 1);
        if frame.pc() == 0 {
            if !matches!(callback, Value::Function(_) | Value::Native(_)) {
                return Err(self.argument_type_error(args, frame.argc(), 1, "function"));
            }
            self.registers[base + 1] = if id == TAB_FOREACHI {
                key(0)
            } else {
                Value::Nil
            };
            self.registers[base + 2] = key(self.tables[slot_index(table.0)].len() as i64);
            self.frames[owner].pc = 1;
        }
        let pair = if id == TAB_FOREACHI {
            let Value::Number(index) = self.registers[base + 1] else {
                unreachable!("foreachi index is numeric")
            };
            let Value::Number(limit) = self.registers[base + 2] else {
                unreachable!("foreachi bound is numeric")
            };
            if index >= limit {
                None
            } else {
                Some((
                    Value::Number(index + 1.0),
                    self.raw_index(table, index as i64 + 1),
                ))
            }
        } else {
            self.tables[slot_index(table.0)]
                .next(self.registers[base + 1])
                .map_err(|error| self.operand_error(error))?
        };
        let Some((k, v)) = pair else {
            return self.return_frame(frame, base, 0);
        };
        // Persistent state precedes the callback area. Callable replacements
        // insert self, and immediate native callbacks can produce open results.
        self.registers[base + 1] = k;
        if id == TAB_FOREACH {
            self.registers[base + 2] = v;
        }
        self.resize_registers(self.registers.len().max(base + 6));
        self.registers[base + 3] = callback;
        self.registers[base + 4] = k;
        self.registers[base + 5] = v;
        if let Some(actual) = self.start_call(base + 3, 2, 1, false)? {
            self.finish_call(base + 3, actual, 1);
        }
        Ok(None)
    }
    pub(super) fn trim_sorts(&mut self) {
        while self
            .sorts
            .last()
            .is_some_and(|s| s.owner >= self.frames.len())
        {
            self.sorts.pop();
        }
    }
    fn sort_table(&self, index: usize) -> Result<TableId, Error> {
        let frame = self.frames[self.sorts[index].owner];
        self.table_argument(frame.vararg_start - 1, frame.argc())
    }
    fn sort_compare(
        &mut self,
        index: usize,
        left: Value,
        right: Value,
        stage: SortStage,
        base: usize,
        error_line: &mut Option<u32>,
    ) -> Result<Option<usize>, Error> {
        self.sorts[index].stage = stage;
        let frame = self.frames[self.sorts[index].owner];
        let comparator = self.registers[frame.vararg_start + 1];
        if comparator == Value::Nil {
            self.compare(Op::Lt, left, right, base)?;
        } else {
            self.registers[base] = comparator;
            self.registers[base + 1] = left;
            self.registers[base + 2] = right;
            if let Some(function) = self.sorts[index].scalar
                && comparator == Value::Function(function)
                && let Some(actual) = self.try_sort_leaf(function, base, error_line)?
            {
                self.finish_call(base, actual, 1);
            } else if let Some(actual) = self.start_call(base, 2, 1, false)? {
                self.finish_call(base, actual, 1);
            }
        }
        Ok(None)
    }
    fn sort_partition(&mut self, index: usize) -> Result<(), Error> {
        let sort = &self.sorts[index];
        let (low, high) = (sort.low, sort.high);
        if high - low == 2 {
            self.sorts[index].stage = SortStage::Next;
            return Ok(());
        }
        let table = self.sort_table(index)?;
        let mid = (low + high) / 2;
        let pivot = self.raw_index(table, mid);
        let other = self.raw_index(table, high - 1);
        self.set_index(table, mid, other)?;
        self.set_index(table, high - 1, pivot)?;
        let sort = &mut self.sorts[index];
        sort.pivot = pivot;
        sort.i = low;
        sort.j = high - 1;
        Ok(())
    }
    fn sort_left(
        &mut self,
        index: usize,
        base: usize,
        error_line: &mut Option<u32>,
    ) -> Result<Option<usize>, Error> {
        self.sorts[index].i += 1;
        let sort = &self.sorts[index];
        let (i, pivot) = (sort.i, sort.pivot);
        let table = self.sort_table(index)?;
        let value = self.raw_index(table, i);
        self.sorts[index].saved[0] = value;
        self.sort_compare(index, value, pivot, SortStage::Left, base, error_line)
    }
    fn sort_right(
        &mut self,
        index: usize,
        base: usize,
        error_line: &mut Option<u32>,
    ) -> Result<Option<usize>, Error> {
        self.sorts[index].j -= 1;
        let sort = &self.sorts[index];
        let (j, pivot) = (sort.j, sort.pivot);
        let table = self.sort_table(index)?;
        let value = self.raw_index(table, j);
        self.sorts[index].saved[1] = value;
        self.sort_compare(index, pivot, value, SortStage::Right, base, error_line)
    }
    #[inline(never)]
    pub(super) fn sort_step(
        &mut self,
        mut frame: Frame,
        error_line: &mut Option<u32>,
    ) -> Result<Option<usize>, Error> {
        let owner = self.frames.len() - 1;
        loop {
            let result = self.sort_step_once(frame, error_line)?;
            if result.is_some()
                || self.frames.len() != owner + 1
                || !matches!(self.frames[owner].function(), FrameKind::Native(TAB_SORT))
                || self.transition.is_some()
                || !self.sort_fast_context()
                || !self.sort_gc_ready()
            {
                return Ok(result);
            }
            frame = self.frames[owner];
        }
    }
    fn sort_step_once(
        &mut self,
        mut frame: Frame,
        error_line: &mut Option<u32>,
    ) -> Result<Option<usize>, Error> {
        let owner = self.frames.len() - 1;
        let mut base = frame.base;
        let index = if frame.pc() == 0 {
            let args = frame.vararg_start - 1;
            let count = frame.argc();
            let table = self.table_argument(args, count)?;
            let len = self.tables[slot_index(table.0)].len() as i64;
            if count > limits::MAX_CSTACK - 40 {
                return Err(failure("stack overflow ()"));
            }
            let comparator = self.argument(args, count, 1);
            if !matches!(
                comparator,
                Value::Nil | Value::Function(_) | Value::Native(_)
            ) {
                return Err(self.argument_type_error(args, count, 1, "function"));
            }
            // Numeric permutations cannot change collector roots. Run before
            // allocating continuation state, but retain ordinary argument and
            // C-stack validation and every observer/GC-work boundary.
            if comparator == Value::Nil
                && self.sort_fast_context()
                && self.gc_checkpoint_idle()
                && self.tables[slot_index(table.0)].sort_finite_numbers(len as usize)
            {
                return self.return_frame(frame, base, 0);
            }
            if self.try_bulk_sort(table, len as usize, comparator, error_line)? {
                return self.return_frame(frame, base, 0);
            }
            let before = self.sorts.capacity();
            let reserved = self.sorts.try_reserve(1);
            self.gc_note_control((self.sorts.capacity() - before) * size_of::<Sort>());
            reserved.map_err(|_| self.memory_failure())?;
            // lua_settop(L, 2) discards extras before the first comparator and
            // pads a missing comparator with nil. Drop their roots as well as
            // their visible native argument slots.
            if count < 2 {
                let padding = frame.vararg_start + 1;
                self.registers[padding] = Value::Nil;
                if padding >= base {
                    base = padding + 1;
                    frame.base = base;
                    self.frames[owner].base = base;
                    self.resize_registers(self.registers.len().max(base + 6));
                }
            } else {
                self.registers[frame.vararg_start + 2..frame.vararg_start + count].fill(Value::Nil);
            }
            frame.vararg_count = 2;
            self.frames[owner].vararg_count = 2;
            let index = self.sorts.len();
            let mut ranges = [(0, 0); 32];
            ranges[0] = (1, len);
            self.sorts.push(Sort {
                owner,
                ranges,
                range_count: 1,
                stage: SortStage::Next,
                low: 1,
                high: len,
                i: 0,
                j: 0,
                pivot: Value::Nil,
                saved: [Value::Nil; 2],
                scalar: self.sort_leaf_candidate(comparator),
            });
            self.frames[owner].pc = (index + 1) as u32;
            index
        } else {
            frame.pc() - 1
        };
        loop {
            let sort = &self.sorts[index];
            let (low, high, i, j) = (sort.low, sort.high, sort.i, sort.j);
            let saved = sort.saved;
            let result = self.registers[base].is_truthy();
            match sort.stage {
                SortStage::Next => {
                    if self.sorts[index].range_count == 0 {
                        self.sorts.pop();
                        return self.return_frame(frame, base, 0);
                    }
                    self.sorts[index].range_count -= 1;
                    let (low, high) = self.sorts[index].ranges[self.sorts[index].range_count];
                    if low >= high {
                        continue;
                    }
                    let table = self.sort_table(index)?;
                    let a = self.raw_index(table, low);
                    let b = self.raw_index(table, high);
                    let sort = &mut self.sorts[index];
                    sort.low = low;
                    sort.high = high;
                    sort.saved = [a, b];
                    return self.sort_compare(index, b, a, SortStage::Edge, base, error_line);
                }
                SortStage::Edge => {
                    if result {
                        let table = self.sort_table(index)?;
                        self.set_index(table, low, saved[1])?;
                        self.set_index(table, high, saved[0])?;
                    }
                    if high - low == 1 {
                        self.sorts[index].stage = SortStage::Next;
                        continue;
                    }
                    let table = self.sort_table(index)?;
                    let a = self.raw_index(table, (low + high) / 2);
                    let b = self.raw_index(table, low);
                    self.sorts[index].saved = [a, b];
                    return self.sort_compare(index, a, b, SortStage::MiddleLow, base, error_line);
                }
                SortStage::MiddleLow => {
                    let table = self.sort_table(index)?;
                    if result {
                        self.set_index(table, (low + high) / 2, saved[1])?;
                        self.set_index(table, low, saved[0])?;
                    } else {
                        let b = self.raw_index(table, high);
                        self.sorts[index].saved[1] = b;
                        return self.sort_compare(
                            index,
                            b,
                            saved[0],
                            SortStage::MiddleHigh,
                            base,
                            error_line,
                        );
                    }
                    self.sort_partition(index)?;
                    if high - low == 2 {
                        continue;
                    }
                    return self.sort_left(index, base, error_line);
                }
                SortStage::MiddleHigh => {
                    if result {
                        let table = self.sort_table(index)?;
                        self.set_index(table, (low + high) / 2, saved[1])?;
                        self.set_index(table, high, saved[0])?;
                    }
                    self.sort_partition(index)?;
                    if high - low == 2 {
                        continue;
                    }
                    return self.sort_left(index, base, error_line);
                }
                SortStage::Left => {
                    if result {
                        if i > high {
                            return Err(failure("invalid order function for sorting"));
                        }
                        return self.sort_left(index, base, error_line);
                    }
                    return self.sort_right(index, base, error_line);
                }
                SortStage::Right => {
                    if result {
                        if j < low {
                            return Err(failure("invalid order function for sorting"));
                        }
                        return self.sort_right(index, base, error_line);
                    }
                    let table = self.sort_table(index)?;
                    if j >= i {
                        self.set_index(table, i, saved[1])?;
                        self.set_index(table, j, saved[0])?;
                        return self.sort_left(index, base, error_line);
                    }
                    let a = self.raw_index(table, high - 1);
                    let b = self.raw_index(table, i);
                    self.set_index(table, high - 1, b)?;
                    self.set_index(table, i, a)?;
                    let sort = &mut self.sorts[index];
                    let left = (low, i - 1);
                    let right = (i + 1, high);
                    let count = sort.range_count;
                    if count + 2 > sort.ranges.len() {
                        return Err(Error::new(
                            ErrorKind::Limit,
                            0,
                            "sort partition limit exceeded",
                        ));
                    }
                    if i - low < high - i {
                        sort.ranges[count..count + 2].copy_from_slice(&[right, left]);
                    } else {
                        sort.ranges[count..count + 2].copy_from_slice(&[left, right]);
                    }
                    sort.range_count += 2;
                    sort.stage = SortStage::Next;
                }
            }
        }
    }
}
