//! Retain empty object buffers after an unbudgeted sweep.
use super::{Buffer, Error, LoadedProgram, Memory, ProgramData, Value, fallible};
use crate::memory::recycled_buffers::RecycledBuffers;
use crate::vm::userdata::PayloadBuffers;

type NativeBuffers = RecycledBuffers<Value, 4>;

const MAX_VALUES: usize = 32;
const MAX_PER_SIZE: usize = 32;

struct Reclaimed {
    bindings: [Vec<Buffer<Value>>; MAX_VALUES + 1],
    native: NativeBuffers,
    userdata: PayloadBuffers,
}

#[derive(Default)]
pub(in crate::vm) struct BindingPool {
    buffers: Option<Box<Reclaimed>>,
}

impl BindingPool {
    #[cold]
    fn allocate_buffers() -> Option<Box<Reclaimed>> {
        fallible::boxed(Reclaimed {
            bindings: std::array::from_fn(|_| Vec::new()),
            native: NativeBuffers::default(),
            userdata: PayloadBuffers::default(),
        })
        .ok()
    }

    fn buffers_mut(&mut self) -> Option<&mut Reclaimed> {
        if self.buffers.is_none() {
            self.buffers = Self::allocate_buffers();
        }
        self.buffers.as_deref_mut()
    }

    #[inline(never)]
    pub(in crate::vm) fn take_native(
        &mut self,
        capacity: usize,
        memory: &Memory,
    ) -> Result<Buffer<Value>, Error> {
        match &mut self.buffers {
            Some(buffers) => buffers.native.take(capacity, memory),
            None => NativeBuffers::allocate(capacity, memory),
        }
    }

    #[inline(never)]
    pub(in crate::vm) fn recycle_native(&mut self, buffer: &mut Buffer<Value>) {
        if NativeBuffers::eligible(buffer)
            && let Some(buffers) = self.buffers_mut()
        {
            buffers.native.recycle(buffer);
        }
    }

    #[inline(never)]
    pub(in crate::vm) fn take_userdata(
        &mut self,
        capacity: usize,
        memory: &Memory,
    ) -> Result<Buffer<u8>, Error> {
        match &mut self.buffers {
            Some(buffers) => buffers.userdata.take(capacity, memory),
            None => PayloadBuffers::allocate(capacity, memory),
        }
    }

    #[inline(never)]
    pub(in crate::vm) fn recycle_userdata(&mut self, buffer: &mut Buffer<u8>) {
        if PayloadBuffers::eligible(buffer)
            && let Some(buffers) = self.buffers_mut()
        {
            buffers.userdata.recycle(buffer);
        }
    }

    pub(in crate::vm) fn take(
        &mut self,
        program: &ProgramData,
        memory: &Memory,
    ) -> Option<Buffer<Value>> {
        let [prototype] = &*program.prototypes else {
            return None;
        };
        if !prototype.debug.upvalue_names().is_empty()
            || memory.allocator().is_some()
            || memory.budget_usage().is_some()
        {
            return None;
        }
        self.buffers
            .as_mut()?
            .bindings
            .get_mut(prototype.constants().len())?
            .pop()
    }

    pub(in crate::vm) fn recycle(&mut self, program: &mut LoadedProgram) {
        let size = program.constants.capacity();
        if size == 0
            || size > MAX_VALUES
            || !program.upvalue_names.is_empty()
            || program.data.prototypes.len() != 1
        {
            return;
        }
        let Some(buffers) = self.buffers_mut() else {
            return;
        };
        let bin = &mut buffers.bindings[size];
        if bin.len() == MAX_PER_SIZE || fallible::reserve(bin, 1).is_err() {
            return;
        }
        let memory = program.constants.memory().clone();
        let mut values = std::mem::replace(&mut program.constants, Buffer::new_in(memory));
        // No bound Value may be retained outside the program arena.
        values.clear();
        bin.push(values);
    }
}

#[cfg(test)]
#[test]
fn a_collected_binding_reuses_storage_with_fresh_values() {
    use crate::{Vm, arena::index as slot_index, compile};

    let mut vm = Vm::new();
    let old = compile(b"return 'old', 41").unwrap();
    let old_function = vm.load_fresh(&old).unwrap();
    let old_program = vm.functions[slot_index(old_function.0)].program;
    let address = vm.programs[old_program].bound_constants(0).as_ptr();
    drop(old);
    vm.collect_garbage().unwrap();
    assert!(!vm.functions.contains(old_function.0));

    let new = compile(b"return 'new', 52").unwrap();
    let new_function = vm.load_fresh(&new).unwrap();
    let new_program = vm.functions[slot_index(new_function.0)].program;
    assert_eq!(
        vm.programs[new_program].bound_constants(0).as_ptr(),
        address
    );
    let results = vm.call(Value::Function(new_function), &[]).unwrap();
    let [Value::String(text), Value::Number(52.0)] = *results else {
        panic!("fresh binding returned an unexpected value");
    };
    assert_eq!(vm.string_bytes(text), Some(&b"new"[..]));
}
