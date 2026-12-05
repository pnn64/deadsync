//! Protected synchronous text/binary loading from native reader callbacks.
use super::*;
use crate::memory::fallible::SliceExt;

/// Lua 5.1 parser outcomes. Instruction limits escape as Rust errors.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum NativeLoadStatus {
    /// Parsing succeeded. A reader yield can change the visible stack window.
    Ok = 0,
    /// The reader or an initial collector callback raised a Lua error.
    RuntimeError = 2,
    /// Text syntax or native-bytecode validation failed.
    SyntaxError = 3,
    /// A fallible VM allocation failed, including in the reader.
    MemoryError = 4,
    /// An inherited error handler failed.
    ErrorHandler = 5,
    /// A file could not be opened, reopened or read.
    FileError = 6,
}
#[derive(Clone, Copy)]
struct Scope {
    owner: ThreadId,
    depth: usize,
    top: usize,
    active: Option<usize>,
    base: usize,
    call_base: usize,
    native_bias: u16,
}

impl NativeStack<'_, '_> {
    /// Compile text or native Lua 5.1 bytes through a synchronous reader.
    /// None/empty blocks signal EOF; the initial empty lookahead is not sticky.
    /// Readers use this same native stack and may reenter Lua. Success appends
    /// a function at the parser's final top. A permitted reader yield can leave
    /// that function below the newly selected window. Parser/runtime failure
    /// restores the entry top and CallInfo base before appending its error.
    /// Changes to caller slots remain visible. Names use the prefix
    /// before the first NUL; None selects `?`.
    /// Text readers also see the active constants-table/prototype pairs; native
    /// bytecode readers see each unfinished prototype, matching Lua 5.1's roots.
    ///
    /// # Errors
    /// Rejects pending unprotected errors and stack overflow. Instruction limits
    /// escape rather than becoming a recoverable parser status.
    pub fn load_reader(
        &mut self,
        name: Option<&[u8]>,
        reader: impl FnMut(&mut Self) -> Result<Option<Vec<u8>>, Error>,
    ) -> Result<NativeLoadStatus, Error> {
        self.load_reader_impl(name, None, reader)
    }
    pub(super) fn load_reader_impl(
        &mut self,
        name: Option<&[u8]>,
        file: Option<loads::FileReader>,
        mut reader: impl FnMut(&mut Self) -> Result<Option<Vec<u8>>, Error>,
    ) -> Result<NativeLoadStatus, Error> {
        let (scope, depth) = self.begin_load()?;
        let name = io::c_bytes(name.unwrap_or(b"?"));
        // The first reader runs before parser state or roots exist. In
        // particular, returning an existing memory error must not require a
        // new parser allocation merely to deliver that protected error.
        let mut index = None;
        let mut first = true;
        loop {
            if let Some(index) = index {
                let result = self.call.vm.resume_native_load(index);
                let end = match self.apply_load_roots(index) {
                    Ok(end) => end,
                    Err(error) => return self.catch_load_error(scope, error),
                };
                match result {
                    Ok(Some(program)) => {
                        let bound = self.call.vm.load(&program).and_then(|function| {
                            self.call.vm.retain_load_prototypes(index, function)?;
                            self.call.vm.reserve_registers(end + 1)?;
                            Ok(function)
                        });
                        let function = match bound {
                            Ok(function) => function,
                            Err(error) => return self.catch_load_error(scope, error),
                        };
                        return self.finish_loaded_program(scope, end, function);
                    }
                    Err(error) => {
                        let value = self
                            .call
                            .vm
                            .native_load_message(index, &error)
                            .and_then(|message| self.call.vm.try_intern(&message));
                        return self.finish_load_syntax(scope, value);
                    }
                    Ok(None) => {}
                }
            }
            let outcome = reader(self);
            let outcome = self.call.abort.take().map_or(outcome, Err);
            let bytes = match outcome {
                Ok(bytes) => bytes,
                Err(error) => {
                    if index.is_none()
                        && let Some(file) = file
                    {
                        self.call.vm.close_file_reader(file);
                    }
                    return self.catch_load_error(scope, error);
                }
            };
            let active = if let Some(index) = index {
                index
            } else {
                match self
                    .call
                    .vm
                    .start_native_load(scope.depth, name, depth, file)
                {
                    Ok(created) => {
                        index = Some(created);
                        created
                    }
                    Err(error) => return self.catch_load_error(scope, error),
                }
            };
            if let Err(error) = self.call.vm.feed_native_load(active, bytes.as_deref()) {
                return self.catch_load_error(scope, error);
            }
            if first {
                first = false;
                if let Err(error) = self.check_gc() {
                    self.call.abort = None;
                    return self.catch_load_error(scope, error);
                }
            }
        }
    }
    fn begin_load(&mut self) -> Result<(Scope, usize), Error> {
        self.check_error()?;
        if !self.check_stack(1) {
            return Err(self.error(b"native stack overflow"));
        }
        // The protected frame delivers status and error in two internal slots,
        // even though the public loader leaves only one value on this stack.
        self.call.vm.reserve_registers(self.end() + 2)?;
        let scope = Scope {
            owner: self.call.vm.thread,
            depth: self.call.vm.frames.len(),
            top: self.call.vm.top,
            active: self.call.vm.active_native,
            base: self.base + self.top(),
            call_base: self.native_call_base(),
            native_bias: self.call.vm.threads[slot_index(self.call.vm.thread.0)].native_bias,
        };
        let depth = if matches!(
            self.call.vm.frames[self.frame].function(),
            FrameKind::Native(CONT_NATIVE_WINDOW)
        ) {
            // There is no current host callback to subtract in an idle or
            // selected stack window. The parser starts at its actual nCcalls.
            usize::from(self.call.vm.thread_call_level(scope.owner))
        } else {
            self.call.vm.native_depth(scope.depth)
        };
        self.call.vm.reserve_frames(1)?;
        self.call.vm.push_record(frame! {
            function: FrameKind::Native(CONT_HOST_LOAD),
            pc: 1,
            base: scope.base,
            stack_start: scope.base,
            result: scope.base,
            wanted: 2,
            barriers: self.call.vm.frames.last().unwrap().barriers,
            vararg_start: 0,
            vararg_count: 0,
            tail_calls: 0,
            c_level_bias: 0,
        });
        Ok((scope, depth))
    }

    fn finish_loaded_program(
        &mut self,
        scope: Scope,
        end: usize,
        function: FunctionId,
    ) -> Result<NativeLoadStatus, Error> {
        // A reader's Lua/C frames can remain suspended after
        // lua_load itself has finished. Keep their stack and
        // expire the parser's protection without unwinding them.
        let pending = self.call.vm.frames.len() > scope.depth + 1;
        self.finish_load_scope(scope, end, pending);
        let top = end + 1;
        self.call.vm.resize_registers(top);
        self.call.vm.registers[end] = Value::Function(function);
        self.call.vm.gc_new_value(Value::Function(function));
        self.call.results = top
            .checked_sub(self.base)
            .ok_or_else(|| self.error(b"native parser stack underflow"))?;
        if pending {
            self.call.vm.top = top;
        }
        self.sync();
        Ok(NativeLoadStatus::Ok)
    }

    fn finish_load_syntax(
        &mut self,
        scope: Scope,
        value: Result<Value, Error>,
    ) -> Result<NativeLoadStatus, Error> {
        let value = match value {
            Ok(value) => value,
            Err(error) => return self.catch_load_error(scope, error),
        };
        self.call
            .vm
            .set_thread_native_bias(scope.owner, scope.native_bias);
        self.restore_load_base(scope);
        self.finish_load_scope(scope, scope.base, false);
        self.set_top(scope.base - self.base)?;
        self.push(value)?;
        Ok(NativeLoadStatus::SyntaxError)
    }

    /// Compile a fixed text/native buffer, preserving native loader statuses.
    ///
    /// # Errors
    /// Follows the pending-error, stack and quota rules of [`Self::load_reader`].
    pub fn load_buffer(
        &mut self,
        bytes: &[u8],
        name: Option<&[u8]>,
    ) -> Result<NativeLoadStatus, Error> {
        // A text reader can push a constants table and prototype for each
        // open function. Near the stack limit preserve that overflow check.
        let parser_slots = 2 * (crate::parser::MAX_SYNTAX_DEPTH as usize + 2);
        if bytes.first() == Some(&27)
            || self.top() > limits::MAX_CSTACK - parser_slots
            || self.call.vm.hooks.mask != 0
            || self.call.vm.budget.is_some()
            || !self.call.vm.registers.memory().uses_global_allocator()
        {
            let mut bytes = Some(bytes);
            return self.load_reader(name, move |_| {
                bytes.take().map(SliceExt::try_to_vec).transpose()
            });
        }

        // A fixed buffer has no reader callbacks between parser steps.
        // Keep the protected frame and its initial collector checkpoint.
        let (scope, depth) = self.begin_load()?;
        if let Err(error) = self.check_gc() {
            self.call.abort = None;
            return self.catch_load_error(scope, error);
        }
        let name = io::c_bytes(name.unwrap_or(b"?"));
        let compiled = crate::memory::compilation::Workspace::new(self.call.vm.registers.memory())
            .and_then(|workspace| {
                workspace
                    .run(|| loads::compile(bytes, name, depth, &mut self.call.vm.compile_spare))
            });
        match compiled {
            Ok(program) => {
                let function = match self.call.vm.load_fresh(&program) {
                    Ok(function) => function,
                    Err(error) => return self.catch_load_error(scope, error),
                };
                let end = self.end();
                if let Err(error) = self.call.vm.reserve_registers(end + 1) {
                    return self.catch_load_error(scope, error);
                }
                self.finish_loaded_program(scope, end, function)
            }
            Err(error) => {
                let value = loads::message(name, &error, false)
                    .and_then(|message| self.call.vm.try_intern(&message));
                self.finish_load_syntax(scope, value)
            }
        }
    }
    fn restore_load_base(&mut self, scope: Scope) {
        if matches!(
            self.call.vm.frames[self.frame].function(),
            FrameKind::Native(CONT_NATIVE_WINDOW)
        ) {
            self.base = scope.call_base;
            self.call.output = self.base;
        }
    }
    fn finish_load_scope(&mut self, scope: Scope, end: usize, pending: bool) {
        let mut line = 0;
        self.call.vm.abort_threads_to(scope.owner, &mut line);
        self.call.vm.end_native_load(scope.depth);
        if pending {
            self.call.vm.frames[scope.depth].pc = host::API_YIELDED;
            self.call.vm.frames[scope.depth].vararg_count = 0;
        } else {
            self.call.vm.discard_finalizers(scope.depth);
            self.call.vm.frames.truncate(scope.depth);
        }
        self.call.vm.restore_calls();
        self.call.vm.trim_substitutions();
        self.call.vm.trim_sorts();
        self.call.vm.trim_loads();
        self.call.vm.trim_tracebacks();
        self.call.vm.trim_hooks();
        self.call.vm.top = if pending { end } else { scope.top };
        self.call.vm.active_native = scope.active;
        self.call.results = end.saturating_sub(self.base);
        self.call.vm.truncate_registers(end);
        self.sync();
    }
    fn catch_load_error(&mut self, scope: Scope, error: Error) -> Result<NativeLoadStatus, Error> {
        if error.kind() == ErrorKind::Limit {
            self.call
                .vm
                .set_thread_native_bias(scope.owner, scope.native_bias);
            self.restore_load_base(scope);
            self.finish_load_scope(scope, scope.base, false);
            self.call.abort = Some(error.clone());
            return Err(error);
        }
        let outcome = self
            .call
            .vm
            .drive_host(scope.owner, scope.depth, Err(error), OPEN);
        let (status, value) = match outcome {
            Ok(2) => {
                let status = match self.call.vm.registers[scope.base] {
                    Value::Number(4.) => NativeLoadStatus::MemoryError,
                    Value::Number(5.) => NativeLoadStatus::ErrorHandler,
                    _ => NativeLoadStatus::RuntimeError,
                };
                (status, self.call.vm.registers[scope.base + 1])
            }
            Ok(_) => unreachable!("native parser error outcome"),
            Err(error) => {
                self.restore_load_base(scope);
                self.finish_load_scope(scope, scope.base, false);
                self.call.abort = Some(error.clone());
                return Err(error);
            }
        };
        self.restore_load_base(scope);
        self.finish_load_scope(scope, scope.base, false);
        self.set_top(scope.base - self.base)?;
        self.push(value)?;
        Ok(status)
    }
}
