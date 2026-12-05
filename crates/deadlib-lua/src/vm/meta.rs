//! Lua 5.1 tag-method lookup and callback scheduling.
use super::*;
use std::cmp::Ordering;

pub(super) const STRING_METATABLE_SLOT: usize = 3;

pub(super) enum TableRead {
    Value(Value),
    Call(Value, Value),
}
pub(super) enum TableWrite {
    Slot(TableId),
    Call(Value, Value),
}

impl Vm {
    #[inline]
    pub(super) fn number_op(op: Op, x: f64, y: f64) -> f64 {
        match op {
            Op::Add => x + y,
            Op::Sub => x - y,
            Op::Mul => x * y,
            Op::Div => x / y,
            Op::Mod => x - (x / y).floor() * y,
            Op::Pow => x.powf(y),
            Op::Neg => -x,
            _ => unreachable!("arithmetic opcode"),
        }
    }
    fn type_slot(value: Value) -> usize {
        match value {
            Value::Nil => 0,
            Value::Boolean(_) => 1,
            Value::Number(_) => 2,
            Value::String(_) => STRING_METATABLE_SLOT,
            Value::Function(_) | Value::Native(_) => 4,
            Value::Table(_) => 5,
            Value::Thread(_) => 6,
            Value::Userdata(_) => 7,
            Value::LightUserdata(_) => 8,
            Value::ParserPrototype(_) => {
                unreachable!("private parser prototype has no type metatable")
            }
        }
    }
    pub(super) fn metatable(&self, value: Value) -> Option<TableId> {
        match value {
            Value::ParserPrototype(_) => None,
            Value::Table(id) => self.tables.get(id.0).and_then(|t| t.metatable()),
            Value::Userdata(id) => self.userdata.get(id.0).and_then(|u| u.metatable),
            _ => self.type_metatables[Self::type_slot(value)],
        }
    }
    pub(super) fn set_metatable(
        &mut self,
        value: Value,
        table: Option<TableId>,
    ) -> Result<(), Error> {
        self.reserve_gc_metatable(value, table)?;
        match value {
            Value::ParserPrototype(_) => return Ok(()),
            Value::Table(id) => {
                let index = slot_index(id.0);
                self.tables[index].set_metatable(table);
                if table.is_some() {
                    self.gc.metatable_table_end = self.gc.metatable_table_end.max(index as u32 + 1);
                }
            }
            Value::Userdata(id) => self.userdata[slot_index(id.0)].metatable = table,
            _ => self.type_metatables[Self::type_slot(value)] = table,
        }
        self.gc_metatable_write(value, table);
        Ok(())
    }
    pub(super) fn metafield(&self, value: Value, event: Meta) -> Value {
        self.metatable(value).map_or(Value::Nil, |mt| {
            self.tables[slot_index(mt.0)].get_string(self.meta_names[event as usize])
        })
    }
    pub(super) fn metatable_result(&self, target: Value, protect: bool) -> Value {
        let Some(table) = self.metatable(target) else {
            return Value::Nil;
        };
        if protect {
            let value = self.tables[slot_index(table.0)]
                .get_string(self.meta_names[Meta::Protected as usize]);
            if value != Value::Nil {
                return value;
            }
        }
        Value::Table(table)
    }
    fn binary_handler(&self, left: Value, right: Value, event: Meta) -> Value {
        let first = self.metafield(left, event);
        if first == Value::Nil {
            self.metafield(right, event)
        } else {
            first
        }
    }
    fn shared_handler(&self, left: Value, right: Value, event: Meta) -> Value {
        let Some(left_mt) = self.metatable(left) else {
            return Value::Nil;
        };
        let name = self.meta_names[event as usize];
        let first = self.tables[slot_index(left_mt.0)].get_string(name);
        if first == Value::Nil {
            return Value::Nil;
        }
        let Some(right_mt) = self.metatable(right) else {
            return Value::Nil;
        };
        // The same metatable already supplies both values. Preserve the raw
        // equality rule for NaN handlers, which are not equal to themselves.
        let second = if left_mt == right_mt {
            first
        } else {
            self.tables[slot_index(right_mt.0)].get_string(name)
        };
        if first == second { first } else { Value::Nil }
    }
    pub(super) fn get_table(
        &mut self,
        target: Value,
        key: Value,
        result: usize,
    ) -> Result<(), Error> {
        match self.resolve_table_read(target, key)? {
            TableRead::Value(value) => {
                self.registers[result] = value;
                Ok(())
            }
            TableRead::Call(handler, target) => {
                self.meta_call(handler, &[target, key], result, CONT_RAW)
            }
        }
    }
    pub(super) fn resolve_table_read(
        &mut self,
        mut target: Value,
        key: Value,
    ) -> Result<TableRead, Error> {
        for step in 0..100 {
            let handler = if let Value::Table(id) = target {
                let value = self.tables[slot_index(id.0)].get(key);
                if value != Value::Nil {
                    return Ok(TableRead::Value(value));
                }
                let handler = self.metafield(target, Meta::Index);
                if handler == Value::Nil {
                    return Ok(TableRead::Value(Value::Nil));
                }
                handler
            } else {
                let handler = self.metafield(target, Meta::Index);
                if handler == Value::Nil {
                    return Err(self.type_error(
                        target,
                        "index",
                        if step == 0 {
                            self.error_register(false)
                        } else {
                            None
                        },
                    ));
                }
                handler
            };
            if matches!(handler, Value::Function(_) | Value::Native(_)) {
                return Ok(TableRead::Call(handler, target));
            }
            target = handler;
        }
        let error = Error::new(ErrorKind::Runtime, 0, "loop in gettable");
        Err(self.operand_error(error))
    }
    pub(super) fn set_table(
        &mut self,
        target: Value,
        key: Value,
        value: Value,
    ) -> Result<(), Error> {
        match self.resolve_table_write(target, key)? {
            TableWrite::Slot(table) => self.raw_set(table, key, value),
            TableWrite::Call(handler, target) => {
                self.meta_call(handler, &[target, key, value], 0, CONT_IGNORE)
            }
        }
    }
    pub(super) fn resolve_table_write(
        &mut self,
        mut target: Value,
        key: Value,
    ) -> Result<TableWrite, Error> {
        for step in 0..100 {
            let handler = if let Value::Table(id) = target {
                // Lua checks invalid keys before consulting __newindex on tables.
                if key == Value::Nil || matches!(key,Value::Number(n) if n.is_nan()) {
                    return Ok(TableWrite::Slot(id));
                }
                if self.tables[slot_index(id.0)].get(key) != Value::Nil {
                    return Ok(TableWrite::Slot(id));
                }
                let handler = self.metafield(target, Meta::NewIndex);
                if handler == Value::Nil {
                    return Ok(TableWrite::Slot(id));
                }
                handler
            } else {
                let handler = self.metafield(target, Meta::NewIndex);
                if handler == Value::Nil {
                    return Err(self.type_error(
                        target,
                        "index",
                        if step == 0 {
                            self.error_register(false)
                        } else {
                            None
                        },
                    ));
                }
                handler
            };
            if matches!(handler, Value::Function(_) | Value::Native(_)) {
                return Ok(TableWrite::Call(handler, target));
            }
            target = handler;
        }
        let error = Error::new(ErrorKind::Runtime, 0, "loop in settable");
        Err(self.operand_error(error))
    }
    pub(super) fn arithmetic(
        &mut self,
        op: Op,
        left: Value,
        right: Value,
        result: usize,
    ) -> Result<(), Error> {
        if let (Some(x), Some(y)) = (self.number(left), self.number(right)) {
            self.registers[result] = Value::Number(Self::number_op(op, x, y));
            return Ok(());
        }
        let event = match op {
            Op::Add => Meta::Add,
            Op::Sub => Meta::Sub,
            Op::Mul => Meta::Mul,
            Op::Div => Meta::Div,
            Op::Mod => Meta::Mod,
            Op::Pow => Meta::Pow,
            Op::Neg => Meta::Unm,
            _ => unreachable!("arithmetic opcode"),
        };
        let handler = self.binary_handler(left, right, event);
        if handler != Value::Nil {
            return self.meta_call(handler, &[left, right], result, CONT_RAW);
        }
        let right_is_bad = self.number(left).is_some();
        Err(self.type_error(
            if right_is_bad { right } else { left },
            "perform arithmetic on",
            self.error_register(right_is_bad),
        ))
    }
    fn concat_string(&mut self, register: usize) -> Result<Option<StringId>, Error> {
        Ok(match self.registers[register] {
            Value::String(id) => Some(id),
            Value::Number(n) => {
                let value = self.intern_number(n)?;
                self.registers[register] = value;
                let Value::String(id) = value else {
                    unreachable!()
                };
                Some(id)
            }
            _ => None,
        })
    }

    #[inline(never)]
    fn concat_short_strings(
        &mut self,
        result: usize,
        first: usize,
        last: usize,
    ) -> Result<bool, Error> {
        let memory = self.registers.memory();
        if memory.allocator().is_some() || memory.budget_usage().is_some() {
            return Ok(false);
        }
        let mut bytes = [0u8; 128];
        let mut count = 0;
        for value in &self.registers[first..=last] {
            let Value::String(id) = *value else {
                return Ok(false);
            };
            let string = &self.strings.bytes[slot_index(id.0)];
            let end = count + string.len();
            let Some(destination) = bytes.get_mut(count..end) else {
                return Ok(false);
            };
            destination.copy_from_slice(string);
            count = end;
        }
        let joined = self.try_intern(&bytes[..count])?;
        self.registers[first] = joined;
        self.registers[result] = joined;
        Ok(true)
    }

    pub(super) fn concat_range(
        &mut self,
        result: usize,
        first: usize,
        mut last: usize,
    ) -> Result<(), Error> {
        if (2..=23).contains(&last.saturating_sub(first))
            && self.concat_short_strings(result, first, last)?
        {
            return Ok(());
        }
        while last > first {
            // Coercions modify their original slots, in the native VM's order.
            let left_ok = matches!(
                self.registers[last - 1],
                Value::String(_) | Value::Number(_)
            );
            let right = if left_ok {
                self.concat_string(last)?
            } else {
                None
            };
            if let Some(right) = right {
                let right_len = self.strings.bytes[slot_index(right.0)].len();
                if right_len == 0 {
                    self.concat_string(last - 1)?;
                    last -= 1;
                    continue;
                }
                let mut start = last;
                let mut size = right_len;
                while start > first {
                    let Some(id) = self.concat_string(start - 1)? else {
                        break;
                    };
                    size = size
                        .checked_add(self.strings.bytes[slot_index(id.0)].len())
                        .ok_or_else(|| {
                            Error::new(ErrorKind::Runtime, 0, "string length overflow")
                        })?;
                    start -= 1;
                }
                self.registers[start] = if size == right_len
                    && self.buffers.len() < self.buffers.capacity()
                    && self
                        .buffers
                        .last()
                        .is_some_and(|bytes| bytes.capacity() >= size)
                {
                    // Empty prefixes leave the existing string intact, with no
                    // scratch allocation required by the ordinary path.
                    self.strings.bytes.preserve_new_reference(right.0);
                    Value::String(right)
                } else if size >= Strings::REPEATED_HASH_MIN
                    && self.registers.memory().uses_global_allocator()
                {
                    let ids = self.registers[start..=last].iter().map(|value| {
                        let Value::String(id) = *value else {
                            unreachable!("coerced concatenation operand");
                        };
                        id
                    });
                    self.strings
                        .try_join_large(size, ids)
                        .map(Value::String)
                        .map_err(|_| self.memory_failure())?
                } else {
                    let mut bytes = self.try_take_buffer(size)?;
                    for r in start..=last {
                        let Value::String(id) = self.registers[r] else {
                            unreachable!()
                        };
                        bytes.extend_from_slice(&self.strings.bytes[slot_index(id.0)]);
                    }
                    self.try_finish_buffer(bytes)?
                };
                last = start;
            } else {
                let left = self.registers[last - 1];
                let right = self.registers[last];
                let handler = self.binary_handler(left, right, Meta::Concat);
                if handler == Value::Nil {
                    let r = if matches!(left, Value::String(_) | Value::Number(_)) {
                        last
                    } else {
                        last - 1
                    };
                    return Err(self.type_error(self.registers[r], "concatenate", Some(r)));
                }
                let base = self.registers.len();
                self.push_record(frame! {
                    function: FrameKind::Native(CONT_CONCAT),
                    pc: self.top as u32,
                    base,
                    stack_start: base,
                    result,
                    wanted: 0,
                    barriers: self.frames.last().map_or(0, |f| f.barriers),
                    vararg_start: first,
                    vararg_count: (last - first) as u32,
                    tail_calls: 0,
                    c_level_bias: 0,
                });
                return self.meta_call(handler, &[left, right], last - 1, CONT_RAW);
            }
        }
        self.registers[result] = self.registers[first];
        Ok(())
    }
    pub(super) fn concatenate(
        &mut self,
        left: Value,
        right: Value,
        result: usize,
    ) -> Result<(), Error> {
        if let (Value::String(left), Value::String(right)) = (left, right) {
            let left_bytes = self.string_bytes(left).unwrap_or_default();
            let right_bytes = self.string_bytes(right).unwrap_or_default();
            let left_len = left_bytes.len();
            let size = left_len
                .checked_add(right_bytes.len())
                .ok_or_else(|| self.memory_failure())?;
            if size <= 24 && self.registers.memory().uses_global_allocator() {
                let mut joined = [0; 24];
                joined[..left_len].copy_from_slice(left_bytes);
                joined[left_len..size].copy_from_slice(right_bytes);
                self.registers[result] = self.try_intern(&joined[..size])?;
                return Ok(());
            }
            if size >= Strings::REPEATED_HASH_MIN && self.registers.memory().uses_global_allocator()
            {
                self.registers[result] = self
                    .strings
                    .try_join_large(size, [left, right].into_iter())
                    .map(Value::String)
                    .map_err(|_| self.memory_failure())?;
                return Ok(());
            }
            let mut bytes = self.try_take_buffer(size)?;
            bytes.extend_from_slice(self.string_bytes(left).unwrap_or_default());
            bytes.extend_from_slice(self.string_bytes(right).unwrap_or_default());
            self.registers[result] = self.try_finish_buffer(bytes)?;
            return Ok(());
        }
        if matches!(left, Value::String(_) | Value::Number(_))
            && matches!(right, Value::String(_) | Value::Number(_))
        {
            let mut bytes = self.try_take_buffer(0)?;
            for value in [left, right] {
                match value {
                    Value::String(id) => bytes
                        .try_extend_from_slice(self.string_bytes(id).unwrap_or_default())
                        .map_err(|_| self.memory_failure())?,
                    Value::Number(n) => {
                        let start = bytes.len();
                        bytes
                            .try_extend_from_slice(native::number_text(n).as_bytes())
                            .map_err(|_| self.memory_failure())?;
                        crate::locale::try_localize_owned_from(&mut bytes, start)
                            .map_err(|_| self.memory_failure())?;
                    }
                    _ => unreachable!("primitive concatenation operands"),
                }
            }
            self.registers[result] = self.try_finish_buffer(bytes)?;
            return Ok(());
        }
        let handler = self.binary_handler(left, right, Meta::Concat);
        if handler != Value::Nil {
            return self.meta_call(handler, &[left, right], result, CONT_RAW);
        }
        let right_is_bad = matches!(left, Value::String(_) | Value::Number(_));
        Err(self.type_error(
            if right_is_bad { right } else { left },
            "concatenate",
            self.error_register(right_is_bad),
        ))
    }
    pub(super) fn length(&mut self, value: Value, result: usize) -> Result<(), Error> {
        let n = match value {
            Value::Table(id) => self.tables[slot_index(id.0)].len(),
            Value::String(id) => self.string_bytes(id).unwrap_or_default().len(),
            _ => {
                let handler = self.binary_handler(value, Value::Nil, Meta::Len);
                if handler != Value::Nil {
                    return self.meta_call(handler, &[value, Value::Nil], result, CONT_RAW);
                }
                return Err(self.type_error(value, "get length of", self.error_register(false)));
            }
        };
        self.registers[result] = Value::Number(n as f64);
        Ok(())
    }
    pub(super) fn compare(
        &mut self,
        op: Op,
        mut left: Value,
        mut right: Value,
        result: usize,
    ) -> Result<(), Error> {
        if matches!(op, Op::Eq | Op::Ne) {
            if left != right
                && matches!(
                    (left, right),
                    (Value::Table(_), Value::Table(_)) | (Value::Userdata(_), Value::Userdata(_))
                )
            {
                let handler = self.shared_handler(left, right, Meta::Eq);
                if handler != Value::Nil {
                    return self.meta_call(
                        handler,
                        &[left, right],
                        result,
                        if op == Op::Eq { CONT_BOOL } else { CONT_NOT },
                    );
                }
            }
            self.registers[result] = Value::Boolean((left == right) == (op == Op::Eq));
            return Ok(());
        }
        if matches!(op, Op::Gt | Op::Ge) {
            std::mem::swap(&mut left, &mut right);
        }
        let equal = matches!(op, Op::Le | Op::Ge);
        let order = match (left, right) {
            (Value::Number(x), Value::Number(y)) => Some(x.partial_cmp(&y)),
            (Value::String(x), Value::String(y)) => Some(Some(
                crate::locale::compare(
                    self.string_bytes(x).unwrap(),
                    self.string_bytes(y).unwrap(),
                )
                .map_err(|_| self.memory_failure())?,
            )),
            _ => None,
        };
        if let Some(order) = order {
            self.registers[result] = Value::Boolean(
                order == Some(Ordering::Less) || (equal && order == Some(Ordering::Equal)),
            );
            return Ok(());
        }
        if std::mem::discriminant(&left) == std::mem::discriminant(&right)
            || matches!(
                (left, right),
                (Value::Function(_), Value::Native(_)) | (Value::Native(_), Value::Function(_))
            )
        {
            let handler = self.shared_handler(left, right, if equal { Meta::Le } else { Meta::Lt });
            if handler != Value::Nil {
                return self.meta_call(handler, &[left, right], result, CONT_BOOL);
            }
            if equal {
                let handler = self.shared_handler(right, left, Meta::Lt);
                if handler != Value::Nil {
                    return self.meta_call(handler, &[right, left], result, CONT_NOT);
                }
            }
        }
        let error = Error::new(
            ErrorKind::Runtime,
            0,
            if left.type_name().as_bytes()[2] == right.type_name().as_bytes()[2] {
                format!("attempt to compare two {} values", left.type_name())
            } else {
                format!(
                    "attempt to compare {} with {}",
                    left.type_name(),
                    right.type_name()
                )
            },
        );
        Err(self.operand_error(error))
    }
}
