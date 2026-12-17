//! Native writer callbacks share the Lua 5.1 serializer's exact block plan.
use super::*;

impl NativeStack<'_, '_> {
    /// Identity of the compiled prototype backing a Lua closure.
    pub fn function_prototype_key(&self, function: FunctionId) -> Option<(usize, usize)> {
        let closure = self.call.vm.functions.get(function.0)?;
        Some((closure.program, closure.prototype))
    }

    /// Visit every interned string constant reachable from a Lua closure's
    /// prototype tree without serializing bytecode or allocating strings.
    pub fn visit_function_string_constants(
        &self,
        function: FunctionId,
        mut visit: impl FnMut(StringId),
    ) -> Option<(usize, usize)> {
        let closure = self.call.vm.functions.get(function.0)?;
        let program_id = closure.program;
        let entry = closure.prototype;
        let program = &self.call.vm.programs[program_id];
        let mut inline_stack = [0usize; 16];
        let mut inline_len = 1usize;
        inline_stack[0] = entry;
        let mut overflow_stack = Vec::new();
        let mut inline_seen = [0usize; 16];
        let mut seen_len = 0usize;
        let mut overflow_seen = Vec::new();
        loop {
            let proto_id = if let Some(id) = overflow_stack.pop() {
                id
            } else if inline_len > 0 {
                inline_len -= 1;
                inline_stack[inline_len]
            } else {
                break;
            };
            if inline_seen[..seen_len].contains(&proto_id) || overflow_seen.contains(&proto_id) {
                continue;
            }
            if seen_len < inline_seen.len() {
                inline_seen[seen_len] = proto_id;
                seen_len += 1;
            } else {
                overflow_seen.push(proto_id);
            }
            for &value in program.bound_constants(proto_id) {
                if let Value::String(id) = value {
                    visit(id);
                }
            }
            let p = &program.data.prototypes[proto_id];
            let mut push_child = |child: usize| {
                if inline_len < inline_stack.len() {
                    inline_stack[inline_len] = child;
                    inline_len += 1;
                } else {
                    overflow_stack.push(child);
                }
            };
            if let Some(native) = p.debug.native.as_ref() {
                for &child in &native.wire.children {
                    push_child(child);
                }
            } else {
                for ins in p.code() {
                    if ins.op == crate::bytecode::Op::Closure {
                        let child = if ins.b == 0 {
                            ins.c as usize
                        } else {
                            p.bindings[ins.c as usize].prototype as usize
                        };
                        push_child(child);
                    }
                }
            }
        }
        Some((program_id, entry))
    }

    /// Serialize the Lua function on top without changing this stack.
    /// A non-Lua function/value returns 1 without invoking the writer. Writer
    /// statuses are returned unchanged; the first nonzero status stops callbacks.
    /// Blocks follow Lua 5.1 field/vector/string boundaries, including empty
    /// debug vectors. Their bytes are borrowed only during each callback.
    /// Writers use this same native window and may reenter Lua or collect.
    ///
    /// # Errors
    /// Rejects pending unprotected errors and unsupported export limits.
    /// Writer errors and instruction limits escape unprotected and stay pending,
    /// even if the caller ignores the returned Result.
    pub fn dump(
        &mut self,
        mut writer: impl FnMut(&mut Self, &[u8]) -> Result<i32, Error>,
    ) -> Result<i32, Error> {
        self.check_error()?;
        let Some(Value::Function(function)) = self.value(-1) else {
            return Ok(1);
        };
        let closure = &self.call.vm.functions[slot_index(function.0)];
        let (bytes, ends) = crate::chunk51::dump_blocks(
            &self.call.vm.programs[closure.program].data,
            closure.prototype,
        )?;
        let mut start = 0;
        for end in ends {
            let result = writer(self, &bytes[start..end]);
            if let Some(error) = self
                .call
                .abort
                .clone()
                .or_else(|| result.as_ref().err().cloned())
            {
                self.call.abort = Some(error.clone());
                return Err(error);
            }
            let status = result.expect("writer outcome without error");
            if status != 0 {
                return Ok(status);
            }
            start = end;
        }
        Ok(0)
    }
}
