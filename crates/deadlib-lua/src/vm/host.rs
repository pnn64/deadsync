//! Direct Rust function pointers over the native register call boundary.
use super::*;
use crate::memory::Shared;
use crate::table::NumberRows;
use std::any::Any;
mod api;
pub(in crate::vm) mod stack;
#[cfg(test)]
mod tests;
mod thread;
pub(super) use api::ApiCall;
pub(in crate::vm) use stack::Body;
pub use stack::{
    NativeBuiltinBody, NativeCallStatus, NativeDebugFrame, NativeDebugInfo, NativeDebugString,
    NativeHook, NativeHookEvent, NativeHookInfo, NativeLoadStatus, NativeStack, NativeThreadStack,
    TableSnapshot,
};
pub use thread::HostThreadState;
pub(super) use thread::ThreadData;
pub(super) const API_YIELDED: u32 = 8;
pub(super) const API_TAG_CALL: u32 = 9;

enum Action<'a> {
    Call(Value, &'a [Value]),
    ProtectedCall(Value, &'a [Value], Option<usize>),
    Get([Value; 2]),
    Set([Value; 3]),
    Compare(Op, [Value; 2]),
    ConcatPair([Value; 2]),
    Concat { first: usize, last: usize },
    Finalize,
    GcCheck,
}
impl Action<'_> {
    fn arguments(&self) -> &[Value] {
        match self {
            Self::Call(_, values) | Self::ProtectedCall(_, values, _) => values,
            Self::Get(values) => values,
            Self::Set(values) => values,
            Self::Compare(..)
            | Self::ConcatPair(..)
            | Self::Concat { .. }
            | Self::Finalize
            | Self::GcCheck => &[],
        }
    }
}

/// A synchronous Rust callback. Append results through [`HostCall::push`].
///
/// Arguments and captures borrow VM storage. Callbacks may allocate Lua values
/// and return Lua errors. [`HostCall::call`] invokes Lua through a protected
/// nested boundary. A callback cannot suspend its Rust stack.
/// Rust panics follow the build's panic strategy. After unwinding, discard the
/// VM; its Lua finalizers are skipped because execution was interrupted.
pub type HostFunction = fn(&mut HostCall<'_>) -> Result<(), Error>;

/// A pure fast path for a host function installed as an `__index` handler.
///
/// The interpreter calls the resolver with the table whose metatable holds the
/// handler and the key that table lacks. `Some(value)` is the result of the
/// index operation and the handler is not called; `None` calls the handler.
/// A resolver must return `Some` only where the handler would return the same
/// value with no other effect, because the two are used interchangeably: the
/// handler still answers whenever a debug hook or instruction limit is active.
///
/// A resolver reads through [`IndexView`], so it cannot allocate, raise an
/// error, run Lua or change any table.
pub type IndexResolver = fn(&IndexView<'_>, TableId, Value) -> Option<Value>;

/// Resolve a pure host call on a fresh numeric triplet into a raw array write.
/// This applies to bound callbacks that ignore their first argument. The
/// resolver receives the second argument and the coordinates from the third.
/// Return a table, one-based index and replacement coordinates only if the
/// ordinary binding would perform exactly that write with no other effects.
/// Returning `None` runs the ordinary binding with its Lua table argument.
/// The fast call is only used when the caller discards all results.
pub type TripletResolver = fn(&IndexView<'_>, Value, [f64; 3]) -> Option<(TableId, u32, [f64; 3])>;

/// Resolve a triplet write through a raw field on an owning table.
/// Visits the same binding as [TripletResolver], but leaves the VM to
/// resolve the destination and check whether it is still private.
pub type TripletFieldResolver =
    fn(&IndexView<'_>, Value, [f64; 3]) -> Option<(TableId, StringId, u32, [f64; 3])>;

#[derive(Clone, Copy)]
enum TripletResolution {
    Table(TripletResolver),
    Field(TripletFieldResolver),
}

/// Read-only access to VM tables for an [`IndexResolver`].
pub struct IndexView<'a> {
    tables: &'a Arena<Table>,
    strings: &'a Arena<ByteString>,
    index_name: StringId,
    captures: &'a [Value],
    data: Option<&'a (dyn Any + Send + Sync)>,
}
impl<'a> IndexView<'a> {
    pub(super) fn new(
        tables: &'a Arena<Table>,
        strings: &'a Arena<ByteString>,
        index_name: StringId,
        captures: &'a [Value],
        data: Option<&'a (dyn Any + Send + Sync)>,
    ) -> Self {
        Self {
            tables,
            strings,
            index_name,
            captures,
            data,
        }
    }

    /// The handler's captured values, which the collector keeps alive.
    pub fn captures(&self) -> &'a [Value] {
        self.captures
    }

    /// The handler's private binding data, if it has data of type `T`.
    pub fn function_data<T: Any + Send + Sync>(&self) -> Option<&'a T> {
        self.data?.downcast_ref()
    }

    /// The bytes of a live string.
    pub fn string_bytes(&self, id: StringId) -> Option<&'a [u8]> {
        self.strings.get(id.0).map(AsRef::as_ref)
    }

    /// Whether a live table has no metatable. A collected table returns false.
    pub fn has_no_metatable(&self, table: TableId) -> bool {
        self.tables
            .get(table.0)
            .is_some_and(|table| table.metatable().is_none())
    }

    /// Read a table without consulting metatables. A collected table reads as empty.
    pub fn raw_get(&self, table: TableId, key: Value) -> Value {
        self.tables
            .get(table.0)
            .map_or(Value::Nil, |table| table.get(key))
    }

    /// Read `table[key]` through table-valued `__index` handlers only.
    ///
    /// Returns `None` where Lua would call a function handler, including
    /// another resolver's handler, or for a collected table.
    pub fn get(&self, table: TableId, key: Value) -> Option<Value> {
        let entries = self.tables.get(table.0)?;
        match (entries.get(key), entries.metatable()) {
            (Value::Nil, Some(metatable)) => simple::inherited(
                self.tables,
                self.index_name,
                None,
                table,
                metatable,
                key,
                None,
            ),
            (value, _) => Some(value),
        }
    }
}

#[derive(Clone)]
pub(super) struct Function {
    callback: HostFunction,
    data: Option<Shared<dyn Any + Send + Sync>>,
    resolver: Option<IndexResolver>,
    triplet_resolver: Option<TripletResolution>,
}
impl std::fmt::Debug for Function {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostFunction")
            .field("has_data", &self.data.is_some())
            .finish_non_exhaustive()
    }
}
impl Function {
    pub(super) fn heap_bytes(&self) -> usize {
        self.data.as_ref().map_or(0, Shared::heap_bytes)
    }
    pub(super) fn resolver(&self) -> Option<IndexResolver> {
        self.resolver
    }
    pub(super) fn data(&self) -> Option<&(dyn Any + Send + Sync)> {
        self.data.as_deref()
    }
}

/// A fixed sequence of raw number field names and their VM-specific hints.
pub struct NumberFields<const N: usize> {
    names: &'static [&'static [u8]; N],
    binding: Option<NumberFieldBinding<N>>,
}

struct NumberFieldBinding<const N: usize> {
    owner: u64,
    keys: [StringId; N],
    hints: [u32; N],
}

impl<const N: usize> NumberFields<N> {
    /// The names follow their raw insertion order.
    pub const fn new(names: &'static [&'static [u8]; N]) -> Self {
        Self {
            names,
            binding: None,
        }
    }
}

/// A native callback's arguments, captured values and result writer.
///
/// Indices are zero-based. Arguments stay unchanged when results are appended.
/// Values copied out of this context follow the ordinary [`Value`] rooting
/// rules. Results and captures remain collector roots during Lua execution.
pub struct HostCall<'vm> {
    vm: &'vm mut Vm,
    hook: Option<NativeHookEvent>,
    id: u64,
    // Native body/hook contexts can supply private data independently of the
    // closure arena. Ordinary host functions borrow directly from that arena.
    data: Option<Shared<dyn Any + Send + Sync>>,
    activation: Option<Value>,
    arguments: usize,
    count: usize,
    output: usize,
    results: usize,
    abort: Option<Error>,
    stack_opened: bool,
    // Expanded scalar slices are visible only for this callback.
    array_views: std::sync::Mutex<Buffer<Buffer<Value>>>,
}

impl Vm {
    /// Install the embedding's state for this VM, returning any previous state.
    ///
    /// Host callbacks borrow the state through [`HostCall::host_state`] and
    /// [`HostCall::host_state_mut`], so one value can serve every callback
    /// without shared ownership or locking. A borrow ends before the callback
    /// can reenter Lua, which makes nested callbacks see a consistent value.
    ///
    /// The VM owns the state until it is replaced, taken or the VM is dropped;
    /// it remains available to callbacks run by closing finalizers. The state
    /// is opaque to the collector: keep retained Lua values in traced captures
    /// or roots. Its destructor must not reenter Lua or panic.
    ///
    /// ```
    /// use deadlib_lua::{Error, HostCall, Value, Vm, compile};
    /// struct Counter(u32);
    /// fn next(call: &mut HostCall<'_>) -> Result<(), Error> {
    ///     let counter = call.host_state_mut::<Counter>().expect("installed state");
    ///     counter.0 += 1;
    ///     let value = counter.0;
    ///     call.push(Value::Number(f64::from(value)))
    /// }
    /// let mut vm = Vm::new();
    /// vm.set_host_state(Box::new(Counter(40)));
    /// let next = vm.new_host_function(next, &[])?;
    /// vm.set_global(b"next", next)?;
    /// assert_eq!(vm.execute(&compile(b"next() return next()")?)?, &[Value::Number(42.0)]);
    /// assert_eq!(vm.host_state::<Counter>().map(|counter| counter.0), Some(42));
    /// # Ok::<(), Error>(())
    /// ```
    pub fn set_host_state<T: Any + Send + Sync>(
        &mut self,
        state: Box<T>,
    ) -> Option<Box<dyn Any + Send + Sync>> {
        self.host_state.replace(state)
    }

    /// Remove and return the state installed with [`Self::set_host_state`].
    pub fn take_host_state(&mut self) -> Option<Box<dyn Any + Send + Sync>> {
        self.host_state.take()
    }

    /// Borrow the installed state, or `None` if it is absent or of another type.
    #[inline]
    pub fn host_state<T: Any + Send + Sync>(&self) -> Option<&T> {
        self.host_state.as_deref()?.downcast_ref()
    }

    /// Mutably borrow the installed state, or `None` if it is absent or of another type.
    #[inline]
    pub fn host_state_mut<T: Any + Send + Sync>(&mut self) -> Option<&mut T> {
        self.host_state.as_deref_mut()?.downcast_mut()
    }

    pub(super) fn set_native_capture(
        &mut self,
        function: u64,
        index: usize,
        value: Value,
    ) -> Result<(), Error> {
        self.validate_value(value)?;
        let slot = self
            .native_closures
            .get_mut(function)
            .and_then(|closure| closure.captures.get_mut(index))
            .ok_or_else(|| Error::new(ErrorKind::Runtime, 0, "invalid host capture index"))?;
        *slot = value;
        self.gc_barrier(Value::Native(function), value);
        Ok(())
    }
    /// Create a native Lua function backed by a Rust function pointer.
    ///
    /// Captures must originate in this VM. They are copied once and traced with
    /// the closure. Each registration
    /// has a distinct identity. Store or pin the result before executing Lua or
    /// collecting. The function inherits the current native/Lua environment.
    /// Calls use existing register storage and need no argument/result vectors.
    ///
    /// ```
    /// use deadlib_lua::{Error, HostCall, Value, Vm, compile};
    /// fn add(call: &mut HostCall<'_>) -> Result<(), Error> {
    ///     let sum = call.number(0)? + call.number(1)?;
    ///     call.push(Value::Number(sum))
    /// }
    /// let mut vm = Vm::new();
    /// let add = vm.new_host_function(add, &[])?;
    /// vm.set_global(b"add", add)?;
    /// assert_eq!(vm.execute(&compile(b"return add(17, 25)")?)?, &[Value::Number(42.0)]);
    /// # Ok::<(), Error>(())
    /// ```
    ///
    /// # Errors
    /// Returns an error for invalid/collected captures or more than 255 captures.
    pub fn new_host_function(
        &mut self,
        callback: HostFunction,
        captures: &[Value],
    ) -> Result<Value, Error> {
        self.publish_host_function(callback, captures, None)
    }

    /// Create a host closure with private owned binding data and Lua captures.
    ///
    /// Data is inaccessible to Lua and does not count as an upvalue. Retained
    /// Lua values must be in `captures`; opaque data is not traced. Data drops
    /// when the closure is collected, or after Lua shutdown finalizers. Its
    /// destructor must not reenter Lua or panic. Heap accounting includes the
    /// owned object's size and shared control storage, excluding allocations it
    /// owns indirectly.
    ///
    /// # Errors
    /// Rejects invalid/collected captures or more than 255 captures.
    pub fn new_host_function_with_data<T: Any + Send + Sync>(
        &mut self,
        callback: HostFunction,
        captures: &[Value],
        data: T,
    ) -> Result<Value, Error> {
        self.validate_host_captures(captures)?;
        let data = Shared::try_new_in(data, self.native_closures.memory().clone())
            .map_err(|_| self.memory_failure())?
            .project(|value| value as &(dyn Any + Send + Sync));
        self.publish_host_function(callback, captures, Some(data))
    }

    fn publish_host_function(
        &mut self,
        callback: HostFunction,
        captures: &[Value],
        data: Option<Shared<dyn Any + Send + Sync>>,
    ) -> Result<Value, Error> {
        self.validate_host_captures(captures)?;
        let function = Function {
            callback,
            data,
            resolver: None,
            triplet_resolver: None,
        };
        self.new_native(threads::NativeKind::Host(function), captures)
    }

    /// Attach a pure fast path to a host function used as an `__index` handler.
    ///
    /// With no debug hook and no instruction limit active, an index operation
    /// that reaches `function` as its handler asks `resolver` first and calls
    /// the handler only when the resolver returns `None`. See
    /// [`IndexResolver`] for the contract between the two. The resolver reads
    /// the function's captures and binding data, so keep every value it uses
    /// there.
    ///
    /// ```
    /// use deadlib_lua::{Error, HostCall, IndexView, TableId, Value, Vm, compile};
    /// // The handler reads fields from its captured class table.
    /// fn index(call: &mut HostCall<'_>) -> Result<(), Error> {
    ///     let value = call.table_get(call.captures()[0], call.arguments()[1])?;
    ///     call.push(value)
    /// }
    /// // Plain fields of that class need no call at all.
    /// fn resolve(view: &IndexView<'_>, _: TableId, key: Value) -> Option<Value> {
    ///     let Value::Table(class) = view.captures()[0] else { return None };
    ///     view.get(class, key)
    /// }
    /// let mut vm = Vm::new();
    /// let class = vm.execute(&compile(b"return {answer = 42}")?)?[0];
    /// let handler = vm.new_host_function(index, &[class])?;
    /// vm.set_index_resolver(handler, resolve)?;
    /// vm.set_global(b"handler", handler)?;
    /// let program = compile(b"return setmetatable({}, {__index = handler}).answer")?;
    /// assert_eq!(vm.execute(&program)?, &[Value::Number(42.0)]);
    /// # Ok::<(), Error>(())
    /// ```
    ///
    /// # Errors
    /// Returns an error if `function` is not a live host function of this VM.
    pub fn set_index_resolver(
        &mut self,
        function: Value,
        resolver: IndexResolver,
    ) -> Result<(), Error> {
        self.validate_value(function)?;
        let Value::Native(id) = function else {
            return Err(Error::new(ErrorKind::Runtime, 0, "host function expected"));
        };
        match self.native_closures.get_mut(id).map(|f| &mut f.kind) {
            Some(threads::NativeKind::Host(function)) => {
                function.resolver = Some(resolver);
                Ok(())
            }
            _ => Err(Error::new(ErrorKind::Runtime, 0, "host function expected")),
        }
    }

    /// Install a raw-write fast path for a host callback whose third argument
    /// is a fresh numeric triplet. See [`TripletResolver`] for the contract.
    ///
    /// # Errors
    /// Returns an error if `function` is not a live host function.
    pub fn set_triplet_resolver(
        &mut self,
        function: Value,
        resolver: TripletResolver,
    ) -> Result<(), Error> {
        self.register_triplet_resolver(function, TripletResolution::Table(resolver))
    }

    /// Register a triplet resolver that locates its array through a raw field.
    pub fn set_triplet_field_resolver(
        &mut self,
        function: Value,
        resolver: TripletFieldResolver,
    ) -> Result<(), Error> {
        self.register_triplet_resolver(function, TripletResolution::Field(resolver))
    }

    fn register_triplet_resolver(
        &mut self,
        function: Value,
        resolver: TripletResolution,
    ) -> Result<(), Error> {
        self.validate_value(function)?;
        if let Value::Native(id) = function
            && let Some(closure) = self.native_closures.get_mut(id)
            && let threads::NativeKind::Host(function) = &mut closure.kind
        {
            function.triplet_resolver = Some(resolver);
            return Ok(());
        }
        Err(Error::new(ErrorKind::Runtime, 0, "host function expected"))
    }

    pub(super) fn has_triplet_resolver(&self, value: Value) -> bool {
        let Value::Native(id) = value else {
            return false;
        };
        self.host_binding(id)
            .is_some_and(|binding| binding.triplet_resolver.is_some())
    }

    pub(super) fn resolve_triplet_write(
        &self,
        callee: Value,
        index: Value,
        numbers: [f64; 3],
    ) -> Option<(TableId, u32, [f64; 3], Option<TableId>)> {
        let Value::Native(id) = callee else {
            return None;
        };
        let closure = self.native_closures.get(id)?;
        let threads::NativeKind::Host(binding) = &closure.kind else {
            return None;
        };
        let view = IndexView::new(
            &self.tables,
            &self.strings.bytes,
            self.meta_names[Meta::Index as usize],
            &closure.captures,
            binding.data(),
        );
        match binding.triplet_resolver? {
            TripletResolution::Table(resolve) => {
                let (table, index, numbers) = resolve(&view, index, numbers)?;
                Some((table, index, numbers, None))
            }
            TripletResolution::Field(resolve) => {
                let (owner_id, key, index, numbers) = resolve(&view, index, numbers)?;
                let owner = self.tables.get(owner_id.0)?;
                if let Some(target) = owner.unpublished_rows(key, NumberRows::Triplets) {
                    return Some((target, index, numbers, Some(owner_id)));
                }
                let Value::Table(target) = owner.get_string(key) else {
                    return None;
                };
                Some((target, index, numbers, None))
            }
        }
    }

    #[inline]
    pub(super) fn next_unpublished_version(&mut self) -> u64 {
        self.unpublished_seq = self.unpublished_seq.wrapping_add(1);
        self.unpublished_seq
    }

    #[inline]
    pub(super) fn bump_unpublished_rows(&mut self, owner: TableId, kind: NumberRows) {
        let version = self.next_unpublished_version();
        self.tables[slot_index(owner.0)].set_unpublished_rows_version(kind, version);
    }

    pub(super) fn watch_unpublished_rows(
        &mut self,
        owner: TableId,
        key: StringId,
        root: TableId,
        kind: NumberRows,
    ) {
        let version = self.next_unpublished_version();
        let table = &mut self.tables[slot_index(owner.0)];
        let before = table.heap_bytes();
        // The assignment already succeeded. If reserving metadata fails,
        // the field remains valid and uses the ordinary access path.
        let _ = table.register_unpublished_rows(key, root, kind, version);
        let after = table.heap_bytes();
        self.note_table_resize(before, after);
    }

    // Host-initiated reads may use resolvers under the interpreter's condition:
    // nothing is installed that could observe or count the skipped handler call.
    fn index_resolvers(&self) -> Option<simple::Resolvers<'_>> {
        (self.hooks.mask == 0 && self.budget.is_none()).then_some(simple::Resolvers {
            natives: &self.native_closures,
            strings: &self.strings.bytes,
        })
    }

    fn validate_host_captures(&self, captures: &[Value]) -> Result<(), Error> {
        if captures.len() > 255 {
            return Err(Error::new(
                ErrorKind::Limit,
                0,
                "too many host function captures",
            ));
        }
        for &value in captures {
            self.validate_value(value)?;
        }
        Ok(())
    }

    #[inline]
    pub(super) fn host_callback(&self, id: u64) -> Option<HostFunction> {
        if let Some(callback) = io::callback(id) {
            return Some(callback);
        }
        if id < strings::ITERATOR_FIRST {
            return None;
        }
        match self.native_closures.get(id).map(|f| &f.kind) {
            Some(threads::NativeKind::Host(function)) => Some(function.callback),
            Some(threads::NativeKind::Builtin(code)) => io::callback(*code),
            Some(threads::NativeKind::Lines) => Some(stack::io_callbacks::readline),
            _ => None,
        }
    }

    pub(super) fn host_native(
        &mut self,
        id: u64,
        base: usize,
        count: usize,
        callback: HostFunction,
    ) -> Result<(usize, usize), Error> {
        let arguments = self.frames[self.active_native.expect("native host frame")].vararg_start;
        let activation = self.builtin_context(id);
        let hook = self.builtin_hook(id);
        let mut context = HostCall {
            vm: self,
            hook,
            id,
            data: None,
            activation,
            arguments,
            count,
            output: base,
            results: 0,
            abort: None,
            stack_opened: false,
            array_views: Default::default(),
        };
        let outcome =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| callback(&mut context)));
        let result = match outcome {
            Ok(result) => result,
            Err(payload) => {
                // A Rust panic bypasses the Lua driver. Reuse the shutdown
                // state to prevent Drop from executing interrupted Lua frames.
                context.vm.gc.begin_close();
                std::panic::resume_unwind(payload);
            }
        };
        if let Some(error) = context.abort.take() {
            return Err(error);
        }
        result?;
        Ok((context.output, context.results))
    }

    fn host_binding(&self, id: u64) -> Option<&Function> {
        let threads::NativeKind::Host(function) = &self.native_closures.get(id)?.kind else {
            return None;
        };
        Some(function)
    }

    pub(super) fn host_error(&self, value: Value) -> Error {
        use crate::memory::fallible::SliceExt;
        let bytes = match value {
            Value::String(id) => self.string_bytes(id).unwrap().try_to_vec(),
            Value::Number(n) => native::try_format_number(n),
            _ => return Error::raised_static(value, "Lua error"),
        };
        let error = self.runtime_message(bytes);
        if error.kind() == ErrorKind::Memory {
            error
        } else {
            error.with_value(value)
        }
    }

    pub(super) fn host_return(&mut self, frame: Frame) -> Result<Option<usize>, Error> {
        self.frames.pop();
        if frame.pc == 2 {
            Err(self.host_error(self.registers[frame.base + 1]))
        } else {
            Ok(Some(if frame.wanted == FRAME_OPEN {
                self.top - frame.base
            } else {
                usize::from(frame.wanted)
            }))
        }
    }

    pub(super) fn host_protected_return(&mut self, frame: Frame) -> Option<usize> {
        self.frames.pop();
        if frame.pc == API_YIELDED {
            // The C API invocation already returned at a yield. Continue the
            // retained Lua computation without reactivating its protection.
            return self.frames.is_empty().then_some(self.top);
        }
        let status = match frame.pc {
            2 => 2,
            4 => 4,
            5 => 5,
            _ => 0,
        };
        if status != 0 {
            self.registers[frame.base] = self.registers[frame.base + 1];
            self.top = frame.base + 1;
        }
        if frame.base == frame.stack_start {
            let scope = self.api_calls.last_mut().expect("active C API call");
            debug_assert_eq!(scope.thread, self.thread);
            scope.status = match status {
                2 => NativeCallStatus::RuntimeError,
                4 => NativeCallStatus::MemoryError,
                5 => NativeCallStatus::ErrorHandler,
                _ => NativeCallStatus::Ok,
            };
            return Some(self.top - frame.base);
        }
        // Status occupies a hidden slot preceding results.
        self.registers[frame.stack_start] = Value::Number(f64::from(status));
        Some(self.top - frame.stack_start)
    }

    pub(super) fn relocate_native_error_functions(
        &mut self,
        source: std::ops::Range<usize>,
        destination: usize,
    ) {
        if !self.native_protected {
            return;
        }
        for frame in &mut self.frames {
            if matches!(frame.function(), FrameKind::Native(CONT_HOST_PCALL))
                && frame.argc() != 0
                && source.contains(&frame.vararg_start)
            {
                frame.vararg_start = destination + frame.vararg_start - source.start;
            }
        }
    }

    pub(super) fn discard_native_error_function_slots(&mut self, source: std::ops::Range<usize>) {
        if !self.native_protected {
            return;
        }
        for frame in &self.frames {
            if matches!(frame.function(), FrameKind::Native(CONT_HOST_PCALL))
                && frame.argc() != 0
                && source.contains(&frame.vararg_start)
            {
                self.registers[frame.vararg_start] = Value::Nil;
            }
        }
    }

    fn drive_host(
        &mut self,
        owner: ThreadId,
        depth: usize,
        start: Result<Option<usize>, Error>,
        wanted: u32,
    ) -> Result<usize, Error> {
        let mut line = 0;
        let mut pending = match start {
            Ok(Some(count)) => {
                let base = self.frames[depth].base;
                self.finish_call(base, count, wanted);
                None
            }
            Ok(None) => None,
            Err(error) => Some(Err(error)),
        };
        loop {
            let result = pending.take().unwrap_or_else(|| self.run(&mut line));
            if self
                .api_calls
                .last()
                .is_some_and(|s| s.thread == owner && s.frame == depth && s.yielded.is_some())
            {
                return Ok(0);
            }
            match result {
                Ok(count) if self.thread == owner && self.frames.len() == depth => {
                    return Ok(count);
                }
                Ok(count) if self.thread != owner => {
                    if let Err(error) = self.finish_thread(0, count, false, false, &mut line) {
                        pending = Some(Err(error));
                    }
                }
                Err(error) if self.thread == owner && self.frames.len() == depth => {
                    return Err(error.at_line(line));
                }
                Err(error) if error.catchable() => {
                    if error.target_thread.is_some_and(|target| target != owner) {
                        return Err(error);
                    }
                    if error.target_thread == Some(owner) {
                        self.leave_threads_to(owner, &mut line)?;
                    }
                    let floor = if self.thread == owner { depth } else { 0 };
                    match self.catch_error_from(&error, floor) {
                        Ok(true) => {}
                        Ok(false) if self.thread != owner => {
                            if let Err(error) = self.fail_thread(&error, &mut line) {
                                pending = Some(Err(error));
                            }
                        }
                        Ok(false) => return Err(error.at_line(line)),
                        Err(error) if error.target_thread.is_some() => pending = Some(Err(error)),
                        Err(error) => return Err(error.at_line(line)),
                    }
                }
                Err(error) => return Err(error.at_line(line)),
                Ok(_) => {
                    return Err(Error::new(
                        ErrorKind::Runtime,
                        0,
                        "invalid host call boundary",
                    ));
                }
            }
        }
    }
}

// The handles of one `HostCall::with_roots` scope. Nearly every scope holds
// a value or two, so those stay on the Rust stack.
struct RootScope {
    few: [Option<Root>; Self::FEW],
    many: Option<Buffer<Root>>,
}
impl RootScope {
    const FEW: usize = 4;
}

impl HostCall<'_> {
    /// Event being delivered by an external native hook, without a Lua call frame.
    pub fn hook_event(&self) -> Option<NativeHookEvent> {
        self.hook
    }
    /// Borrow the state installed with [`Vm::set_host_state`].
    ///
    /// Returns `None` if no state is installed or it has another type.
    #[inline]
    pub fn host_state<T: Any + Send + Sync>(&self) -> Option<&T> {
        self.vm.host_state()
    }

    /// Mutably borrow the state installed with [`Vm::set_host_state`].
    ///
    /// The borrow ends before this callback can reenter Lua, so a nested
    /// callback observes every change made here. Returns `None` if no state
    /// is installed or it has another type.
    #[inline]
    pub fn host_state_mut<T: Any + Send + Sync>(&mut self) -> Option<&mut T> {
        self.vm.host_state_mut()
    }

    /// Borrow private binding data of the executing host callback.
    /// Direct body invocation keeps this binding separate from the caller's
    /// Lua environment and captured values.
    /// The borrow ends before a mutable operation can reenter Lua.
    pub fn function_data<T: Any + Send + Sync>(&self) -> Option<&T> {
        // The executing native closure is kept alive by its active VM frame,
        // including while nested Lua calls collect garbage. Borrow its owned
        // data directly to avoid cloning a shared pointer on every host call.
        self.data
            .as_deref()
            .or_else(|| self.vm.host_binding(self.id)?.data.as_deref())?
            .downcast_ref()
    }

    /// Invoke a Lua/native function or callable value without leaving this callback.
    ///
    /// Results borrow register storage and remain rooted until another call or
    /// result write reuses it. Retain objects in captures/results before then.
    /// The call shares the outer instruction quota and cannot yield across this
    /// native boundary; child coroutines may resume/yield normally.
    ///
    /// ```
    /// use deadlib_lua::{Error, HostCall, Value, Vm, compile};
    /// fn invoke(call: &mut HostCall<'_>) -> Result<(), Error> {
    ///     let function = call.arguments()[0];
    ///     call.call_and_return(function, &[Value::Number(42.)])
    /// }
    /// let mut vm = Vm::new();
    /// let host = vm.new_host_function(invoke, &[])?;
    /// vm.set_global(b"host", host)?;
    /// let program = compile(b"return host(function(x) return x, nil, false end)")?;
    /// assert_eq!(vm.execute(&program)?, &[Value::Number(42.), Value::Nil, Value::Boolean(false)]);
    /// # Ok::<(), Error>(())
    /// ```
    ///
    /// # Errors
    /// Returns child Lua errors with their original error value. Runtime errors
    /// can be handled in Rust. Instruction/resource limits remain fatal to the
    /// outer entry even if this callback ignores the returned error.
    pub fn call(&mut self, function: Value, arguments: &[Value]) -> Result<&[Value], Error> {
        let range = self.call_range(function, arguments, true)?;
        Ok(&self.vm.registers[range])
    }

    /// Invoke a callable and append all of its results without an intermediate vector.
    ///
    /// # Errors
    /// Returns the errors from [`Self::call`] or the native result-count limit.
    pub fn call_and_return(&mut self, function: Value, arguments: &[Value]) -> Result<(), Error> {
        let range = self.call_range(function, arguments, true)?;
        let count = range.len();
        let arguments = if self.stack_opened { 0 } else { self.count };
        if count > limits::MAX_CSTACK.saturating_sub(arguments + self.results) {
            return Err(self.error(b"too many host function results"));
        }
        self.results += count;
        Ok(())
    }

    fn call_range(
        &mut self,
        function: Value,
        arguments: &[Value],
        protected: bool,
    ) -> Result<std::ops::Range<usize>, Error> {
        self.run_action(Action::Call(function, arguments), protected)
    }

    fn run_action(
        &mut self,
        action: Action<'_>,
        protected: bool,
    ) -> Result<std::ops::Range<usize>, Error> {
        self.run_action_with_call(action, protected)
            .map(|(range, _)| range)
    }
    // A completed tag-method call restores ci->base. A primitive operation or
    // table-valued metamethod chain does not, even though both use this driver.
    fn run_action_with_call(
        &mut self,
        action: Action<'_>,
        protected: bool,
    ) -> Result<(std::ops::Range<usize>, bool), Error> {
        if let Some(error) = &self.abort {
            return Err(error.clone());
        }
        if let Action::Call(function, _) | Action::ProtectedCall(function, _, _) = action {
            self.vm.validate_value(function)?;
        }
        if let Action::Compare(_, values) | Action::ConcatPair(values) = action {
            for value in values {
                self.vm.validate_value(value)?;
            }
        }
        let handler = match action {
            Action::ProtectedCall(_, _, handler) => handler,
            _ => None,
        };
        if let Some(handler) = handler {
            self.vm.validate_value(self.vm.registers[handler])?;
        }
        let c_protected = matches!(action, Action::ProtectedCall(..));
        let arguments = action.arguments();
        for &value in arguments {
            self.vm.validate_value(value)?;
        }
        if let Action::Get([Value::Table(id), key]) = action {
            let table = &self.vm.tables[slot_index(id.0)];
            let value = match (table.get(key), table.metatable()) {
                (Value::Nil, Some(metatable)) => simple::inherited(
                    &self.vm.tables,
                    self.vm.meta_names[Meta::Index as usize],
                    self.vm.index_resolvers().as_ref(),
                    id,
                    metatable,
                    key,
                    None,
                ),
                (value, _) => Some(value),
            };
            if let Some(value) = value {
                // Ordinary and inherited field reads need no continuation frame
                // or driver cleanup. Keep the result in the same scratch register as the
                // slow path, so it stays rooted until the next call/result write.
                let scratch = self.output + self.results;
                self.vm.reserve_registers(scratch + 1)?;
                self.vm.truncate_registers(scratch);
                self.vm.registers.push(value);
                return Ok((scratch..scratch + 1, false));
            }
        }
        if arguments.len() > u32::MAX as usize {
            let error = Error::new(ErrorKind::Limit, 0, "too many host call arguments");
            self.abort = Some(error.clone());
            return Err(error);
        }
        // A nested Lua execution may unwind its waiting native frame through
        // a nonlocal coroutine error. Retain private binding data only when
        // entering that boundary, so Rust can still inspect it after the
        // nested call fails. Ordinary callbacks need no shared-pointer clone.
        if self.data.is_none() {
            self.data = self.vm.host_binding(self.id).and_then(|f| f.data.clone());
        }
        let owner = self.vm.thread;
        let depth = self.vm.frames.len();
        let top = self.vm.top;
        let active = self.vm.active_native;
        let scratch = self.output + self.results;
        let base = scratch + usize::from(c_protected);
        self.vm.reserve_registers(base + 1 + arguments.len())?;
        self.vm.reserve_frames(1)?;
        if c_protected {
            self.vm
                .relocate_native_error_functions(scratch..self.vm.registers.len(), base);
        }
        self.vm.truncate_registers(scratch);
        self.vm.resize_registers(base + 1 + arguments.len());
        if c_protected {
            self.vm.registers[scratch] = Value::Nil;
        }
        self.vm.registers[base] = match action {
            Action::Call(function, _) | Action::ProtectedCall(function, _, _) => function,
            _ => Value::Nil,
        };
        self.vm.registers[base + 1..].copy_from_slice(arguments);
        let selected_tag =
            matches!(
                action,
                Action::Get(..) | Action::Set(..) | Action::Compare(..)
            ) && self.vm.frames.last().is_some_and(|frame| {
                matches!(frame.function(), FrameKind::Native(CONT_NATIVE_WINDOW))
            });
        self.vm.push_record(frame! {
            function: FrameKind::Native(match action {
                Action::Concat { .. } => CONT_HOST_CONCAT,
                _ if c_protected => CONT_HOST_PCALL,
                _ => CONT_HOST_CALL,
            }),
            // A selected window has no real C callback to account for the tag
            // method's luaD_call. Keep that call's ordinary counted continuation.
            pc: if selected_tag {
                API_TAG_CALL
            } else {
                u32::from(protected)
            },
            base,
            stack_start: scratch,
            result: base,
            wanted: match action {
                Action::Call(..) | Action::ProtectedCall(..) => FRAME_OPEN,
                Action::Get(..)
                | Action::Compare(..)
                | Action::ConcatPair(..)
                | Action::Concat { .. } => 1,
                Action::Set(..) | Action::Finalize | Action::GcCheck => 0,
            },
            // A bare thread still enters Lua through this C API boundary.
            barriers: self.vm.frames.last().map_or(1, |f| f.barriers),
            vararg_start: match action {
                Action::Concat { first, .. } => first,
                _ if c_protected => {
                    handler.map_or(scratch, |slot| slot + usize::from(slot >= scratch))
                }
                _ => base + 1,
            },
            vararg_count: match action {
                Action::Concat { first, last, .. } => (last - first + 1) as u32,
                _ if c_protected => u32::from(handler.is_some()),
                _ => arguments.len() as u32,
            },
            tail_calls: 0,
            c_level_bias: 0,
        });
        let previous_protection = self.vm.native_protected;
        self.vm.native_protected |= c_protected;
        let start = match action {
            Action::Call(..) | Action::ProtectedCall(..) => {
                self.vm.start_call(base, arguments.len(), OPEN, false)
            }
            Action::Get([target, key]) => self.vm.get_table(target, key, base).map(|()| None),
            Action::Set([target, key, value]) => {
                self.vm.set_table(target, key, value).map(|()| None)
            }
            Action::Compare(op, [left, right]) => {
                self.vm.compare(op, left, right, base).map(|()| None)
            }
            Action::ConcatPair([left, right]) => {
                self.vm.concatenate(left, right, base).map(|()| None)
            }
            Action::Concat { first, last, .. } => {
                self.vm.concat_range(base, first, last).map(|()| None)
            }
            Action::Finalize => self.vm.push_finalizers(false).map(|()| None),
            Action::GcCheck => self.vm.maybe_gc().map(|()| None),
        }
        .map_err(|error| {
            // There is no Lua call-site location for failure to enter a value
            // supplied by Rust. Preserve the native-boundary diagnostic.
            if error.kind() == ErrorKind::Runtime && error.value().is_none() {
                let value = self.vm.intern(error.message_bytes());
                error.with_value(value)
            } else {
                error
            }
        });
        if selected_tag
            && matches!(action, Action::Set(..))
            && let Some(frame) = self.vm.frames.get_mut(depth + 1)
        {
            // A setter's C call requested no results. If it yields and is
            // resumed later, its return still leaves the original operands
            // below the tag-function slot, rather than resetting top to zero.
            frame.result = scratch;
        }
        let synchronous = matches!(
            action,
            Action::Get(..) | Action::Set(..) | Action::Compare(..) | Action::ConcatPair(..)
        ) && self.vm.thread == owner
            && self.vm.frames.len() == depth + 1
            && matches!(start, Ok(None));
        // A raw result needs no interpreter entry. Entering the driver here
        // would run an unrelated GC check inside the still-active C callback.
        let result = if synchronous {
            self.vm
                .host_return(self.vm.frames[depth])
                .map(|count| count.expect("completed synchronous host action"))
        } else {
            self.vm.drive_host(owner, depth, start, OPEN)
        };
        self.vm.native_protected = previous_protection;
        if let Err(error) = &result
            && error.target_thread.is_some_and(|target| target != owner)
        {
            let mut line = 0;
            self.vm.leave_threads_to(owner, &mut line)?;
            self.vm.active_native = active;
            self.abort = Some(error.clone());
            return Err(error.clone());
        }
        if matches!(
            action,
            Action::Get(..) | Action::Set(..) | Action::Compare(..) | Action::ConcatPair(..)
        ) && let Some(range) = self
            .vm
            .api_calls
            .last()
            .filter(|scope| scope.thread == owner && scope.frame == depth)
            .and_then(|scope| scope.yielded.clone())
        {
            // luaD_call can return while a selected thread remains yielded.
            // callTMres still consumes the last physical slot as its result.
            self.vm.active_native = active;
            self.vm.frames[depth].pc = API_YIELDED;
            self.vm.frames[depth].vararg_count = 0;
            if selected_tag {
                // luaD_call has returned, although the tag method's Lua frame
                // remains pending. Its C-call charge has already been removed.
                self.vm.frames[depth + 1].pc = API_YIELDED;
            }
            let first = if matches!(action, Action::Set(..)) {
                range.end
            } else {
                range.end - 1
            };
            return Ok((first..range.end, false));
        }
        if !protected
            && self.vm.thread == owner
            && let Err(error) = &result
            && error.catchable()
        {
            // Return through Rust/C first, retaining the Lua fault stack for
            // an enclosing handler. This callback cannot resume execution.
            self.vm.active_native = active;
            self.abort = Some(error.clone());
            return Err(error.clone());
        }
        let mut line = 0;
        self.vm.abort_threads_to(owner, &mut line);
        self.vm.close_upvalues(scratch);
        self.vm.discard_finalizers(depth);
        self.vm.frames.truncate(depth);
        self.vm.restore_calls();
        self.vm.trim_substitutions();
        self.vm.trim_sorts();
        self.vm.trim_loads();
        self.vm.trim_tracebacks();
        if result.is_err() {
            self.vm.trim_hooks();
        }
        self.vm.active_native = active;
        self.vm.top = top;
        match result {
            Ok(count) => {
                self.vm.truncate_registers(scratch + count);
                Ok((scratch..scratch + count, !synchronous))
            }
            Err(error) => {
                self.vm.truncate_registers(scratch);
                if let Some(value) = error.value() {
                    self.vm.registers.push(value);
                }
                if error.kind() == ErrorKind::Limit {
                    self.abort = Some(error.clone());
                }
                Err(error)
            }
        }
    }

    /// Borrow positional arguments, including explicit nil values. After opening
    /// a native stack, this borrows its current complete window instead.
    pub fn arguments(&self) -> &[Value] {
        let (start, count) = self.argument_window();
        &self.vm.registers[start..start + count]
    }
    fn argument_window(&self) -> (usize, usize) {
        if self.stack_opened {
            let frame = self.vm.frames[self.vm.active_native.expect("active host callback")];
            (frame.vararg_start, frame.argc())
        } else {
            (self.arguments, self.count)
        }
    }

    /// Borrow the closure's captured values.
    pub fn captures(&self) -> &[Value] {
        let function = self.activation.unwrap_or(Value::Native(self.id));
        let Value::Native(id) = function else {
            return &[];
        };
        self.vm.native_closures.get(id).map_or(&[], |f| &f.captures)
    }

    /// Replace a captured value without changing its slot or closure identity.
    ///
    /// # Errors
    /// Returns an error for a missing slot or invalid/collected value.
    pub fn set_capture(&mut self, index: usize, value: Value) -> Result<(), Error> {
        let Value::Native(id) = self.activation.unwrap_or(Value::Native(self.id)) else {
            return Err(self.error(b"invalid host capture index"));
        };
        self.vm.set_native_capture(id, index, value)
    }

    /// Read a number, accepting Lua numeric strings.
    ///
    /// # Errors
    /// Returns a native argument error for a missing or nonnumeric value.
    pub fn number(&self, index: usize) -> Result<f64, Error> {
        if index >= limits::MAX_CSTACK {
            return Err(Error::new(
                ErrorKind::Runtime,
                0,
                "invalid host argument index",
            ));
        }
        self.arguments()
            .get(index)
            .and_then(|&value| self.vm.number(value))
            .ok_or_else(|| {
                let (start, count) = self.argument_window();
                self.vm
                    .argument_type_error(start - 1, count, index, "number")
            })
    }

    /// Append a result without copying or replacing the arguments.
    ///
    /// # Errors
    /// Returns an error for invalid/collected values or the 8,000-slot native
    /// stack bound, including the original arguments.
    pub fn push(&mut self, value: Value) -> Result<(), Error> {
        if let Some(error) = &self.abort {
            return Err(error.clone());
        }
        self.vm.validate_value(value)?;
        let arguments = if self.stack_opened { 0 } else { self.count };
        if self.results >= limits::MAX_CSTACK.saturating_sub(arguments) {
            return Err(Error::new(
                ErrorKind::Runtime,
                0,
                "too many host function results",
            ));
        }
        let position = self.output + self.results;
        self.vm.reserve_registers(position + 1)?;
        self.vm.reserve_gc_value(value)?;
        self.vm
            .resize_registers(self.vm.registers.len().max(position + 1));
        self.vm.registers[position] = value;
        self.vm.gc_new_value(value);
        self.results += 1;
        Ok(())
    }

    /// Intern an arbitrary byte string in this VM.
    pub fn intern(&mut self, bytes: &[u8]) -> Value {
        self.vm.intern(bytes)
    }

    /// Fallibly intern a byte string in this VM.
    pub fn try_intern(&mut self, bytes: &[u8]) -> Result<Value, Error> {
        self.vm.try_intern(bytes)
    }

    /// Intern a literal, finding it again by its address. See [`Vm::intern_static`].
    ///
    /// # Errors
    /// Returns the fixed Lua memory error if the string cannot be stored.
    #[inline]
    pub fn intern_static(&mut self, bytes: &'static [u8]) -> Result<Value, Error> {
        self.vm.intern_static(bytes)
    }

    /// Borrow the bytes of a live string in this VM.
    pub fn string_bytes(&self, id: StringId) -> Option<&[u8]> {
        self.vm.string_bytes(id)
    }

    /// Return the VM's stable opaque identity for a live object. This does not
    /// allocate or root the object; the token must never be dereferenced.
    pub fn object_pointer(&mut self, value: Value) -> Option<usize> {
        self.vm.object_pointer(value)
    }

    /// Coerce strings and numbers without invoking `__tostring`.
    /// Retain the result before reentering Lua.
    pub fn coerce_string(&mut self, value: Value) -> Result<Option<StringId>, Error> {
        self.vm.coerce_string(value)
    }

    /// Create a Lua table. Store, capture or return it before leaving this call.
    pub fn new_table(&mut self) -> TableId {
        self.vm.new_table()
    }

    /// Fallibly create a table. Store, capture or return it before reentering Lua.
    pub fn try_new_table(&mut self) -> Result<TableId, Error> {
        self.vm.try_new_table()
    }

    /// Fallibly create a dense array of numbers. Store, capture or return it before reentering Lua.
    pub fn try_new_number_array(&mut self, values: &[f64]) -> Result<TableId, Error> {
        self.vm.try_allocate_number_array(values)
    }

    /// Store a fresh dense number array at a raw integer index.
    ///
    /// # Errors
    /// Returns an error for an invalid table or a failed allocation.
    pub fn raw_table_set_number_array(
        &mut self,
        table: TableId,
        index: u32,
        numbers: &[f64],
    ) -> Result<(), Error> {
        let value = Value::Table(self.try_new_number_array(numbers)?);
        self.vm.validate_value(Value::Table(table))?;
        let owner = &mut self.vm.tables[slot_index(table.0)];
        // The key is scalar and the new array is already protected in either
        // collector phase. Overwriting an existing array slot adds no work.
        if index != 0 && owner.replace_array_value((index - 1) as usize, value) {
            return Ok(());
        }
        self.vm
            .raw_set(table, Value::Number(f64::from(index)), value)
    }

    fn unpublished_rows_with_version(
        &self,
        owner: TableId,
        key: Value,
        kind: NumberRows,
    ) -> Option<(TableId, u64)> {
        let Value::String(key) = key else {
            return None;
        };
        self.vm
            .tables
            .get(owner.0)?
            .unpublished_rows_version(key, kind)
    }

    fn unpublished_number_rows(
        &self,
        owner: TableId,
        key: Value,
        kind: NumberRows,
    ) -> Option<TableId> {
        self.unpublished_rows_with_version(owner, key, kind)
            .map(|(root, _)| root)
    }

    /// Monotonic version token for an unread triplet array. Changes on every
    /// mutation and returns `None` once Lua or the host reads the field.
    pub fn unpublished_triplets_version(&self, owner: TableId, key: Value) -> Option<u64> {
        self.unpublished_rows_with_version(owner, key, NumberRows::Triplets)
            .map(|(_, version)| version)
    }

    /// Monotonic version token for an unread nested number-row array. Changes
    /// on every overwrite and returns `None` once Lua or the host reads the field.
    pub fn unpublished_number_rows_version(&self, owner: TableId, key: Value) -> Option<u64> {
        self.unpublished_rows_with_version(owner, key, NumberRows::Nested)
            .map(|(_, version)| version)
    }

    /// Snapshot all populated one-based triplet entries without publishing the field.
    pub fn snapshot_unpublished_triplets(
        &self,
        owner: TableId,
        key: Value,
    ) -> Option<Vec<(u32, [f64; 3])>> {
        let root = self.unpublished_number_rows(owner, key, NumberRows::Triplets)?;
        let table = &self.vm.tables[slot_index(root.0)];
        let mut entries = Vec::with_capacity(table.array_values().map_or(0, <[Value]>::len));
        table.visit_live_positive_u32_entries(|index, value| {
            let Value::Table(row) = value else {
                unreachable!("private numeric row");
            };
            let Some([Value::Number(x), Value::Number(y), Value::Number(z)]) =
                self.vm.tables[slot_index(row.0)].array_values()
            else {
                unreachable!("private numeric triplet");
            };
            entries.push((index, [*x, *y, *z]));
        });
        Some(entries)
    }

    fn writable_number_rows(
        &self,
        owner: TableId,
        key: Value,
        kind: NumberRows,
    ) -> Option<TableId> {
        if self.vm.sort_fast_context() && self.vm.tables.memory().allocator().is_none() {
            self.unpublished_number_rows(owner, key, kind)
        } else {
            None
        }
    }

    /// Whether an unread field installed by [NativeStack::set_number_rows]
    /// can be reused under the current call, hook, and allocator settings.
    pub fn has_unpublished_number_rows(&self, owner: TableId, key: Value) -> bool {
        self.writable_number_rows(owner, key, NumberRows::Nested)
            .is_some()
    }

    /// Install a fresh empty array whose rows can only be written through
    /// the triplet API until the field is read.
    pub fn set_empty_triplet_array(
        &mut self,
        owner: TableId,
        name: &'static [u8],
    ) -> Result<(), Error> {
        let key = self.intern_static(name)?;
        let root = self.vm.try_new_table()?;
        self.vm.raw_table_set(owner, key, Value::Table(root))?;
        if let Value::String(key) = key
            && self.vm.tables.memory().allocator().is_none()
        {
            self.vm
                .watch_unpublished_rows(owner, key, root, NumberRows::Triplets);
        }
        Ok(())
    }

    /// Whether the field still owns an unread triplet array.
    pub fn has_unpublished_triplets(&self, owner: TableId, key: Value) -> bool {
        self.writable_number_rows(owner, key, NumberRows::Triplets)
            .is_some()
    }

    /// Set a row on an unread triplet array. Returns false once Lua can
    /// access the array, so the caller can use its ordinary assignment.
    pub fn set_unpublished_triplet(
        &mut self,
        owner: TableId,
        key: Value,
        index: u32,
        numbers: [f64; 3],
    ) -> Result<bool, Error> {
        let Some(root) = self.unpublished_number_rows(owner, key, NumberRows::Triplets) else {
            return Ok(false);
        };
        if self.vm.sort_fast_context()
            && self.vm.tables.memory().allocator().is_none()
            && let Some(index) = index.checked_sub(1)
            && self
                .vm
                .overwrite_private_triplet_at(root, index as usize, numbers)
        {
            self.vm.bump_unpublished_rows(owner, NumberRows::Triplets);
            return Ok(true);
        }
        self.raw_table_set_number_array(root, index, &numbers)?;
        self.vm.bump_unpublished_rows(owner, NumberRows::Triplets);
        Ok(true)
    }

    /// Clear a range of rows without publishing the unread array.
    pub fn clear_unpublished_triplets(
        &mut self,
        owner: TableId,
        key: Value,
        indices: std::ops::RangeInclusive<u32>,
    ) -> Result<bool, Error> {
        let Some(root) = self.writable_number_rows(owner, key, NumberRows::Triplets) else {
            return Ok(false);
        };
        let mut cleared = false;
        for index in indices {
            self.vm
                .raw_set(root, Value::Number(f64::from(index)), Value::Nil)?;
            cleared = true;
        }
        if cleared {
            self.vm.bump_unpublished_rows(owner, NumberRows::Triplets);
        }
        Ok(true)
    }

    /// Borrow indexed reads of an unread array. Indices are one-based and
    /// absent rows read as zeros. The reader exposes coordinates only.
    pub fn unpublished_triplets(
        &self,
        owner: TableId,
        key: Value,
    ) -> Option<impl Fn(usize) -> [f64; 3] + '_> {
        let root = self.unpublished_number_rows(owner, key, NumberRows::Triplets)?;
        let table = &self.vm.tables[slot_index(root.0)];
        let array = table.array_values();
        Some(move |index: usize| {
            let value = array
                .and_then(|values| values.get(index.wrapping_sub(1)))
                .copied()
                .unwrap_or_else(|| table.get_integer(index as i64));
            match value {
                Value::Nil => [0.; 3],
                Value::Table(row) => {
                    let Some([Value::Number(x), Value::Number(y), Value::Number(z)]) =
                        self.vm.tables[slot_index(row.0)].array_values()
                    else {
                        unreachable!("private numeric triplet");
                    };
                    [*x, *y, *z]
                }
                _ => unreachable!("private numeric row"),
            }
        })
    }

    /// Copy the numeric coordinates without publishing the table handles.
    pub fn copy_unpublished_triplets(
        &self,
        owner: TableId,
        key: Value,
        count: usize,
        mut row: impl FnMut([f64; 3]),
    ) -> bool {
        let Some(read) = self.unpublished_triplets(owner, key) else {
            return false;
        };
        for index in 1..=count {
            row(read(index));
        }
        true
    }

    // set_number_rows is the only constructor. No other Lua reference to an
    // inner table can exist before the sole reference to the root is read.
    fn number_row_axes(&self, root: TableId, row: usize) -> [TableId; 3] {
        let Some(&Value::Table(row)) = self.vm.tables[slot_index(root.0)]
            .array_values()
            .and_then(|values| values.get(row))
        else {
            unreachable!("fresh number row");
        };
        let Some([Value::Table(x), Value::Table(y), Value::Table(z)]) =
            self.vm.tables[slot_index(row.0)].array_values()
        else {
            unreachable!("three fresh axis tables");
        };
        [*x, *y, *z]
    }

    /// Update the numerical contents of an unread field installed by
    /// [NativeStack::set_number_rows] when it already holds this many rows.
    /// Returns false if the caller needs to create new tables.
    pub fn overwrite_unpublished_number_rows<T>(
        &mut self,
        owner: TableId,
        key: Value,
        rows: &[T],
        encode: impl Fn(&T) -> [[f64; 3]; 3],
    ) -> bool {
        let Some(root) = self.writable_number_rows(owner, key, NumberRows::Nested) else {
            return false;
        };
        if self.vm.tables[slot_index(root.0)]
            .array_values()
            .is_none_or(|values| values.len() != rows.len())
        {
            return false;
        }
        for (index, row) in rows.iter().enumerate() {
            for (axis, numbers) in self
                .number_row_axes(root, index)
                .into_iter()
                .zip(encode(row))
            {
                self.vm.tables[slot_index(axis.0)].initialize_number_array(&numbers);
            }
        }
        self.vm.bump_unpublished_rows(owner, NumberRows::Nested);
        true
    }

    /// Read the coordinates of a verified private graph without publishing
    /// any Lua table handles.
    pub fn copy_unpublished_number_rows(
        &self,
        owner: TableId,
        key: Value,
        count: usize,
        mut row: impl FnMut(usize, [[f64; 3]; 3]),
    ) -> bool {
        let Some(root) = self.unpublished_number_rows(owner, key, NumberRows::Nested) else {
            return false;
        };
        let length = self.vm.tables[slot_index(root.0)]
            .array_values()
            .map_or(0, <[Value]>::len);
        if length == 0 || length < count {
            return false;
        }
        for index in 0..count {
            let numbers = self.number_row_axes(root, index).map(|axis| {
                let Some([Value::Number(x), Value::Number(y), Value::Number(z)]) =
                    self.vm.tables[slot_index(axis.0)].array_values()
                else {
                    unreachable!("fresh numeric triplet");
                };
                [*x, *y, *z]
            });
            row(index, numbers);
        }
        true
    }

    /// Create a Rust callback with traced Lua captures in this VM.
    /// Store, capture or return the result before reentering Lua.
    pub fn new_host_function(
        &mut self,
        callback: HostFunction,
        captures: &[Value],
    ) -> Result<Value, Error> {
        self.vm.new_host_function(callback, captures)
    }

    /// Create a callback with owned Rust binding data during a host call.
    /// The data and capture contracts are the same as
    /// [`Vm::new_host_function_with_data`]. Store, root or return the result
    /// before reentering Lua; values in opaque Rust data are not traced.
    pub fn new_host_function_with_data<T: Any + Send + Sync>(
        &mut self,
        callback: HostFunction,
        captures: &[Value],
        data: T,
    ) -> Result<Value, Error> {
        self.vm
            .new_host_function_with_data(callback, captures, data)
    }

    /// Give a host function a pure fast path as an `__index` handler, from
    /// inside a host call. See [`Vm::set_index_resolver`].
    ///
    /// # Errors
    /// Returns an error if `function` is not a live host function of this VM.
    pub fn set_index_resolver(
        &mut self,
        function: Value,
        resolver: IndexResolver,
    ) -> Result<(), Error> {
        self.vm.set_index_resolver(function, resolver)
    }

    /// Install the pure triplet fast path for a host function in this VM.
    ///
    /// # Errors
    /// Returns an error if `function` is not a live host function.
    pub fn set_triplet_resolver(
        &mut self,
        function: Value,
        resolver: TripletResolver,
    ) -> Result<(), Error> {
        self.vm.set_triplet_resolver(function, resolver)
    }

    /// Register a triplet field resolver on a host function.
    pub fn set_triplet_field_resolver(
        &mut self,
        function: Value,
        resolver: TripletFieldResolver,
    ) -> Result<(), Error> {
        self.vm.set_triplet_field_resolver(function, resolver)
    }

    /// Keep temporary values alive across nested calls for the duration of `run`.
    ///
    /// Roots are released on both success and error, including partial setup
    /// failure. Returned values follow the ordinary rooting contract once this
    /// scope ends. A Rust panic requires discarding the VM, as for any callback.
    pub fn with_roots<T>(
        &mut self,
        values: &[Value],
        run: impl FnOnce(&mut Self) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let mut scope = RootScope {
            few: [None; RootScope::FEW],
            many: None,
        };
        let result = self.pin_scope(values, &mut scope).and_then(|()| run(self));
        self.unpin_scope(&scope);
        result
    }
    // Pinning stops at the first invalid value; `unpin_scope` releases the rest.
    fn pin_scope(&mut self, values: &[Value], scope: &mut RootScope) -> Result<(), Error> {
        if values.len() <= RootScope::FEW {
            for (root, &value) in scope.few.iter_mut().zip(values) {
                *root = Some(self.vm.pin(value)?);
            }
            return Ok(());
        }
        let mut roots = Buffer::new_in(self.vm.roots.memory().clone());
        roots
            .try_reserve(values.len())
            .map_err(|_| self.vm.memory_failure())?;
        let roots = scope.many.insert(roots);
        for &value in values {
            roots.push(self.vm.pin(value)?);
        }
        Ok(())
    }
    fn unpin_scope(&mut self, scope: &RootScope) {
        // These handles are private to their scope, so user code cannot unpin
        // them while it is active.
        for root in scope.few.iter().flatten() {
            self.vm.unpin(*root).expect("temporary host root");
        }
        for root in scope.many.iter().flat_map(|roots| roots.iter()) {
            self.vm.unpin(*root).expect("temporary host root");
        }
    }

    /// Read a value's field, honoring Lua's `__index` semantics.
    ///
    /// The result remains rooted until the next nested call or result write.
    /// Runtime errors are protected and preserve their original Lua value.
    /// Instruction limits still abort the outer entry, as with [`Self::call`].
    pub fn table_get(&mut self, target: Value, key: Value) -> Result<Value, Error> {
        let range = self.run_action(Action::Get([target, key]), true)?;
        Ok(self.vm.registers[range.start])
    }

    /// Read a table field without entering Lua when its `__index` chain contains only tables.
    ///
    /// Returns `None` when a Lua/native metamethod, a non-table handler, or a
    /// long chain requires [`Self::table_get`]. Unlike that method, a returned
    /// value is **not rooted** in the callback's scratch registers. The caller
    /// must keep it reachable or append it to the results before any operation
    /// that may collect garbage. This is useful for class methods whose owner
    /// tables are already rooted by the embedding's global namespace.
    ///
    /// # Errors
    /// Returns an error for invalid or collected object handles.
    pub fn peek_table_get(&self, target: Value, key: Value) -> Result<Option<Value>, Error> {
        self.vm.validate_value(target)?;
        self.vm.validate_value(key)?;
        let Value::Table(id) = target else {
            return Ok(None);
        };
        let table = &self.vm.tables[slot_index(id.0)];
        let value = table.get(key);
        if value != Value::Nil {
            return Ok(Some(value));
        }
        Ok(match table.metatable() {
            Some(metatable) => simple::inherited(
                &self.vm.tables,
                self.vm.meta_names[Meta::Index as usize],
                self.vm.index_resolvers().as_ref(),
                id,
                metatable,
                key,
                None,
            ),
            None => Some(Value::Nil),
        })
    }

    /// Write a value's field, honoring Lua's `__newindex` semantics.
    /// Errors follow the same protected boundary as [`Self::table_get`].
    pub fn table_set(&mut self, target: Value, key: Value, value: Value) -> Result<(), Error> {
        self.run_action(Action::Set([target, key, value]), true)?;
        Ok(())
    }

    /// Return Lua's raw sequence boundary for a live table.
    pub fn raw_table_len(&self, table: TableId) -> Result<usize, Error> {
        self.vm.raw_table_len(table)
    }

    /// Read a table without invoking metamethods.
    ///
    /// # Errors
    /// Returns an error for invalid/collected table or key handles.
    pub fn raw_table_get(&self, table: TableId, key: Value) -> Result<Value, Error> {
        self.vm.validate_value(Value::Table(table))?;
        self.vm.validate_value(key)?;
        Ok(self.vm.tables[slot_index(table.0)].get(key))
    }

    /// Borrow the table's array values. Integer keys past the returned
    /// slice may still be present in the keyed part of the table.
    ///
    /// # Errors
    /// Returns an error when the table handle is invalid or collected, or
    /// when a compact array cannot be expanded for this call.
    pub fn raw_table_array_values(&self, table: TableId) -> Result<&[Value], Error> {
        self.vm.validate_value(Value::Table(table))?;
        let table = &self.vm.tables[slot_index(table.0)];
        if let Some(values) = table.array_values() {
            return Ok(values);
        }
        let values = table
            .copy_array_values()
            .map_err(|_| self.vm.memory_failure())?;
        self.keep_array_view(values)
    }

    #[allow(unsafe_code)]
    fn keep_array_view(&self, values: Buffer<Value>) -> Result<&[Value], Error> {
        let slice = std::ptr::slice_from_raw_parts(values.as_ptr(), values.len());
        self.array_views
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .try_push(values)
            .map_err(|_| self.vm.memory_failure())?;
        // SAFETY: this call owns the immutable buffer until it is dropped.
        // Appending more views can move owners but leaves their data in place.
        Ok(unsafe { &*slice })
    }

    /// Read the first N one-based integer keys without invoking metamethods.
    ///
    /// # Errors
    /// Returns an error for an invalid or collected table handle.
    #[inline]
    pub fn raw_table_read_array<const N: usize>(
        &self,
        table: TableId,
    ) -> Result<[Value; N], Error> {
        self.vm.validate_value(Value::Table(table))?;
        let table = &self.vm.tables[slot_index(table.0)];
        if let Some(values) = table.array_values().and_then(<[Value]>::first_chunk::<N>) {
            return Ok(*values);
        }
        Ok(std::array::from_fn(|index| {
            table.get_integer(index as i64 + 1)
        }))
    }

    /// A counter that changes whenever a string-keyed entry of the table is
    /// added, replaced or removed, and possibly at other times. While it is
    /// unchanged, raw reads of string keys return what they returned before,
    /// so an embedding can remember such reads per table and repeat them only
    /// after a change. The counter wraps after 2^32 changes.
    ///
    /// # Errors
    /// Returns an error for an invalid or collected table handle.
    #[inline]
    pub fn raw_fields_version(&self, table: TableId) -> Result<u32, Error> {
        self.vm.validate_value(Value::Table(table))?;
        Ok(self.vm.tables[slot_index(table.0)].fields_version())
    }

    /// Track previously absent raw string fields for the same table handle.
    /// A change can mark a string key becoming present or a table layout
    /// being restored. An unchanged counter below `u32::MAX` means previously
    /// absent raw string keys are still absent.
    ///
    /// # Errors
    /// Returns an error for an invalid or collected table handle.
    #[inline]
    pub fn raw_string_keys_added(&self, table: TableId) -> Result<u32, Error> {
        self.vm.validate_value(Value::Table(table))?;
        Ok(self.vm.tables[slot_index(table.0)].string_keys_added())
    }

    /// Read a field named by a literal without invoking metamethods. The
    /// name is found as [`Vm::intern_static`] finds it.
    ///
    /// # Errors
    /// Returns an error for an invalid or collected table handle, or if the
    /// name cannot be stored.
    #[inline]
    pub fn raw_table_get_static(
        &mut self,
        table: TableId,
        name: &'static [u8],
    ) -> Result<Value, Error> {
        let Value::String(key) = self.vm.intern_static(name)? else {
            unreachable!("an interned name is a string")
        };
        self.vm.validate_value(Value::Table(table))?;
        Ok(self.vm.tables[slot_index(table.0)].get_string(key))
    }

    /// Set a table entry without invoking metamethods.
    ///
    /// # Errors
    /// Returns an error for invalid handles, nil keys or NaN keys.
    pub fn raw_table_set(&mut self, table: TableId, key: Value, value: Value) -> Result<(), Error> {
        self.vm.raw_table_set(table, key, value)
    }

    /// Write a fixed sequence of raw numeric fields, preserving insertion order.
    ///
    /// Hints cache entry positions. They may be reused with other tables or
    /// stale shapes because each cached position is checked against its key.
    ///
    /// # Errors
    /// Returns an error for an invalid table or when an insertion fails.
    pub fn raw_table_set_cached_numbers<const N: usize>(
        &mut self,
        table: TableId,
        fields: &[(&'static [u8], f64); N],
        hints: &mut [u32; N],
    ) -> Result<(), Error> {
        self.vm.validate_value(Value::Table(table))?;
        let slot = slot_index(table.0);
        for ((name, number), hint) in fields.iter().zip(hints) {
            let Value::String(key) = self.vm.intern_static(name)? else {
                unreachable!("interned literal");
            };
            let value = Value::Number(*number);
            if !self.vm.tables[slot].set_string_scalar_cached(key, value, hint) {
                self.vm.raw_set(table, Value::String(key), value)?;
            }
        }
        Ok(())
    }

    /// Write a fixed group of raw numeric fields. Strings are interned once
    /// per VM, and the cached entry positions are checked before every write.
    ///
    /// # Errors
    /// Returns an error for an invalid table or when a raw insertion fails.
    pub fn raw_table_write_number_fields<const N: usize>(
        &mut self,
        table: TableId,
        fields: &mut NumberFields<N>,
        numbers: &[f64; N],
    ) -> Result<(), Error> {
        self.vm.validate_value(Value::Table(table))?;
        let slot = slot_index(table.0);
        if let Some(binding) = fields
            .binding
            .as_mut()
            .filter(|binding| binding.owner == self.vm.identity)
        {
            let written = self.vm.tables[slot].overwrite_cached_number_prefix(
                &binding.keys,
                numbers,
                &binding.hints,
            );
            for (index, &number) in numbers.iter().enumerate().skip(written) {
                let key = binding.keys[index];
                let value = Value::Number(number);
                if !self.vm.tables[slot].set_string_scalar_cached(
                    key,
                    value,
                    &mut binding.hints[index],
                ) {
                    self.vm.raw_set(table, Value::String(key), value)?;
                }
            }
            return Ok(());
        }

        let mut binding = NumberFieldBinding {
            owner: self.vm.identity,
            keys: [StringId(0); N],
            hints: [0; N],
        };
        for (index, &name) in fields.names.iter().enumerate() {
            // Keep initialization and writes interleaved on an allocation
            // failure. Every cached key is pinned by the static string index.
            let Value::String(key) = self.vm.intern_static(name)? else {
                unreachable!("interned field name");
            };
            binding.keys[index] = key;
            let value = Value::Number(numbers[index]);
            if !self.vm.tables[slot].set_string_scalar_cached(key, value, &mut binding.hints[index])
            {
                self.vm.raw_set(table, Value::String(key), value)?;
            }
        }
        fields.binding = Some(binding);
        Ok(())
    }

    /// Return a table's actual metatable, ignoring any `__metatable` field.
    ///
    /// # Errors
    /// Returns an error for an invalid or collected table handle.
    pub fn raw_metatable(&self, table: TableId) -> Result<Option<TableId>, Error> {
        self.vm.validate_value(Value::Table(table))?;
        Ok(self.vm.tables[slot_index(table.0)].metatable())
    }

    /// Whether calling `function` with a table and a key is exactly
    /// [`Self::raw_table_next`]: true for the standard library's `next` and
    /// for the iterator `pairs` returns, whatever the globals now hold.
    #[inline]
    pub fn is_raw_next(&self, function: Value) -> bool {
        matches!(function, Value::Native(NEXT | PAIRS_NEXT))
    }

    /// Return the entry after `key` in a table's traversal order, as Lua's
    /// `next` does. `Value::Nil` starts a traversal and `None` ends it.
    ///
    /// Like `next`, the order is unspecified and a traversal is only valid
    /// while no new key is added to the table.
    ///
    /// # Errors
    /// Returns an error for invalid handles or a key the table does not hold.
    pub fn raw_table_next(
        &self,
        table: TableId,
        key: Value,
    ) -> Result<Option<(Value, Value)>, Error> {
        self.vm.validate_value(Value::Table(table))?;
        self.vm.validate_value(key)?;
        self.vm.tables[slot_index(table.0)].next(key)
    }

    /// Read private embedding state attached to a table. See `Vm::table_host_state`.
    pub fn table_host_state(&self, table: TableId) -> Result<Option<TableId>, Error> {
        self.vm.table_host_state(table)
    }

    /// Attach a strongly traced private state table. See `Vm::set_table_host_state`.
    pub fn set_table_host_state(
        &mut self,
        table: TableId,
        state: Option<TableId>,
    ) -> Result<(), Error> {
        self.vm.set_table_host_state(table, state)
    }

    /// Allocate zero-initialized userdata in this native function's environment.
    pub fn new_userdata(&mut self, size: usize) -> Value {
        Value::Userdata(
            self.vm
                .allocate_userdata(size, self.vm.native_environment(self.id)),
        )
    }

    /// Try to allocate zeroed userdata in this native function's environment.
    /// Store or root the result before executing Lua or collecting.
    ///
    /// # Errors
    /// Returns a memory error if payload or arena allocation fails, including
    /// when the VM's memory limit is exceeded. Requests beyond Lua 5.1's
    /// block-size guard return a runtime error.
    pub fn try_new_userdata(&mut self, size: usize) -> Result<Value, Error> {
        self.vm
            .try_allocate_userdata(size, self.vm.native_environment(self.id))
            .map(Value::Userdata)
    }

    /// Borrow live userdata storage.
    pub fn userdata_bytes(&self, id: UserdataId) -> Option<&[u8]> {
        self.vm.userdata_bytes(id)
    }

    /// Mutably borrow live userdata storage, preserving its size and identity.
    pub fn userdata_bytes_mut(&mut self, id: UserdataId) -> Option<&mut [u8]> {
        self.vm.userdata_bytes_mut(id)
    }

    /// Construct a Lua runtime error with exact message bytes.
    pub fn error(&self, message: &[u8]) -> Error {
        use crate::memory::fallible::SliceExt;
        self.vm.runtime_message(message.try_to_vec())
    }

    /// Construct a Lua error preserving the supplied value's identity.
    /// Invalid or collected handles become ordinary invalid-handle errors.
    pub fn raise(&self, value: Value) -> Error {
        if let Err(error) = self.vm.validate_value(value) {
            return error;
        }
        self.vm.host_error(value)
    }
}
