//! Protected native calls use the shared error handler and child-call driver.
use super::*;

/// Lua 5.1 execution statuses returned by [`NativeStack::protected_call`].
/// Instruction/resource limits still escape as Rust errors.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum NativeCallStatus {
    /// The API call succeeded; a selected-thread call may have yielded.
    Ok = 0,
    /// Call failed; the error value is on the stack.
    RuntimeError = 2,
    /// A fallible VM allocation failed; error handlers are bypassed.
    MemoryError = 4,
    /// The error handler failed; its diagnostic is on the stack.
    ErrorHandler = 5,
}

impl Vm {
    pub(super) fn complete_native_protection(
        &mut self,
        base: usize,
        prefix: usize,
        range: std::ops::Range<usize>,
        results: Option<usize>,
    ) -> Result<(NativeCallStatus, usize), Error> {
        let status = match self.registers[range.start] {
            Value::Number(0.) => NativeCallStatus::Ok,
            Value::Number(2.) => NativeCallStatus::RuntimeError,
            Value::Number(4.) => NativeCallStatus::MemoryError,
            Value::Number(5.) => NativeCallStatus::ErrorHandler,
            _ => unreachable!("protected native status"),
        };
        let actual = range.len() - 1;
        let count = if status == NativeCallStatus::Ok {
            results.unwrap_or(actual)
        } else {
            1
        };
        if count > limits::MAX_CSTACK - prefix {
            self.truncate_registers(base + prefix);
            return Err(Error::new(ErrorKind::Runtime, 0, "native stack overflow"));
        }
        self.reserve_registers(base + prefix + count)?;
        self.relocate_native_error_functions(range.start + 1..range.end, base + prefix);
        self.registers
            .copy_within(range.start + 1..range.end, base + prefix);
        self.resize_registers(base + prefix + count);
        if count > actual {
            self.registers[base + prefix + actual..base + prefix + count].fill(Value::Nil);
        }
        Ok((status, prefix + count))
    }
}

impl NativeStack<'_, '_> {
    /// Invoke the function below the last `arguments` values, as Lua 5.1 pcall.
    /// Results replace function and arguments. `None` keeps all results. An
    /// error always leaves exactly one error value, regardless of `results`.
    ///
    /// An optional ordinary stack index selects the error function before the
    /// call. It runs while faulting frames and open locals are still present.
    /// The handler is ignored on success and allocation failure; on a runtime
    /// error it must be a function.
    ///
    /// # Errors
    /// Rejects invalid stack/count inputs, pending unprotected errors or fatal
    /// instruction/resource limits. Runtime failures instead return a status
    /// and leave the native callback usable.
    pub fn protected_call(
        &mut self,
        arguments: usize,
        results: Option<usize>,
        error_function: Option<isize>,
    ) -> Result<NativeCallStatus, Error> {
        self.check_error()?;
        let prefix = self
            .top()
            .checked_sub(
                arguments
                    .checked_add(1)
                    .ok_or_else(|| self.error(b"invalid native call count"))?,
            )
            .ok_or_else(|| self.error(b"native call stack underflow"))?;
        if results.is_some_and(|n| n > limits::MAX_CSTACK - prefix) {
            return Err(self.error(b"native stack overflow"));
        }
        let handler = error_function
            .map(|index| {
                self.position(index)
                    .ok_or_else(|| self.error(b"invalid native error function index"))
            })
            .transpose()?;
        if matches!(
            self.call.vm.frames[self.frame].function(),
            FrameKind::Native(CONT_NATIVE_WINDOW)
        ) {
            // A selected/root window has no C activation carrying luaD_call's
            // charge. Account for this API call just as the unprotected path.
            let thread = self.thread_id();
            let bias = self.call.vm.threads[slot_index(thread.0)].native_bias;
            self.call
                .vm
                .set_thread_native_bias(thread, bias.wrapping_add(1));
            let outcome =
                self.call
                    .vm
                    .run_thread_api(self.base + prefix, arguments, results, handler, true);
            if outcome.is_ok() {
                let bias = self.call.vm.threads[slot_index(thread.0)].native_bias;
                self.call
                    .vm
                    .set_thread_native_bias(thread, bias.wrapping_sub(1));
            }
            if let Err(error) = &outcome
                && (error.kind() == ErrorKind::Limit || error.target_thread.is_some())
            {
                self.call.abort = Some(error.clone());
            }
            let result = outcome?;
            if let Some(range) = result.yielded {
                self.base = range.start;
                self.set_window_end(range.end);
            } else {
                self.call.results = self.call.vm.top - self.base;
                self.restore_window_call_base();
            }
            self.sync();
            return Ok(result.status);
        }
        let function = self.call.vm.registers[self.base + prefix];
        let outcome = (|| {
            let values = self.call.vm.return_scratch(
                &self.call.vm.registers[self.base + prefix + 1..self.base + self.top()],
                0,
            )?;
            self.call.results = prefix;
            self.sync();
            let range = self
                .call
                .run_action(Action::ProtectedCall(function, &values, handler), true)?;
            self.call
                .vm
                .complete_native_protection(self.base, prefix, range, results)
        })();
        match outcome {
            Ok((status, top)) => {
                self.call.results = top;
                self.sync();
                self.restore_window_call_base();
                Ok(status)
            }
            Err(error) if error.kind() == ErrorKind::Memory && error.target_thread.is_none() => {
                // Protection covers argument copying, boundary setup and result
                // padding too. The original function slot provides error space.
                self.call.vm.resize_registers(self.base + prefix + 1);
                self.call.vm.registers[self.base + prefix] =
                    Value::String(self.call.vm.memory_error);
                self.call.results = prefix + 1;
                self.sync();
                self.restore_window_call_base();
                Ok(NativeCallStatus::MemoryError)
            }
            Err(error) => {
                self.call.results = self.call.vm.registers.len() - self.base;
                self.sync();
                Err(error)
            }
        }
    }
}
