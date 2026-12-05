//! Keep a bounded amount of retired prototype storage in the VM compiler spare.
use crate::bytecode::{ProgramOwner, RecycledPrototype};
use crate::memory::fallible::VecExt;
use std::num::NonZeroU16;

const MIN_INSTRUCTIONS: usize = 1;
const MAX_INSTRUCTIONS: usize = 256;
const MAX_PER_SIZE: usize = 64;
const MAX_RETAINED_BYTES: usize = 1024 * 1024;
const SIZE_CLASSES: usize = MAX_INSTRUCTIONS - MIN_INSTRUCTIONS + 1;

struct Entries {
    slots: [Option<NonZeroU16>; SIZE_CLASSES],
    buffers: Vec<Vec<RecycledPrototype>>,
}

#[derive(Default)]
pub(super) struct Pool {
    entries: Option<Box<Entries>>,
    retained: usize,
}

impl Pool {
    pub(super) fn take(&mut self, capacity: usize) -> Option<RecycledPrototype> {
        let index = capacity.checked_sub(MIN_INSTRUCTIONS)?;
        let entries = self.entries.as_mut()?;
        let slot = entries.slots.get(index)?.as_ref()?.get() as usize - 1;
        let buffers = entries.buffers[slot].pop()?;
        self.retained -= buffers.bytes;
        Some(buffers)
    }

    pub(super) fn recycle(&mut self, program: &mut ProgramOwner) {
        let Some(data) = program.get_mut() else {
            return;
        };
        let [prototype] = &*data.prototypes else {
            return;
        };
        let capacity = prototype.code().len();
        if !(MIN_INSTRUCTIONS..=MAX_INSTRUCTIONS).contains(&capacity)
            || prototype.metadata().len() != capacity
        {
            return;
        }
        let index = capacity - MIN_INSTRUCTIONS;
        if self
            .entries
            .as_ref()
            .is_some_and(|entries| {
                entries.slots[index].is_some_and(|slot| {
                    entries.buffers[usize::from(slot.get()) - 1].len() == MAX_PER_SIZE
                })
            })
        {
            return;
        }
        let Some(recycled) = data.take_reusable_prototype(MAX_RETAINED_BYTES - self.retained)
        else {
            return;
        };
        if self.entries.is_none() {
            self.entries = crate::memory::fallible::boxed(Entries {
                slots: [None; SIZE_CLASSES],
                buffers: Vec::new(),
            })
            .ok();
        }
        let Some(entries) = &mut self.entries else {
            return;
        };
        let slot = match entries.slots[index] {
            Some(slot) => usize::from(slot.get()) - 1,
            None => {
                let slot = entries.buffers.len();
                if entries.buffers.try_push(Vec::new()).is_err() {
                    return;
                }
                entries.slots[index] = NonZeroU16::new((slot + 1) as u16);
                slot
            }
        };
        let bytes = recycled.bytes;
        if entries.buffers[slot].try_push(recycled).is_ok() {
            self.retained += bytes;
        }
    }
}

#[cfg(test)]
#[test]
fn recycles_buffers_only_from_the_last_program_owner() {
    let program = crate::compile(&b"total = 1;".repeat(24)).unwrap();
    let prototype = &program.data.prototypes[0];
    let count = prototype.code().len();
    let code_address = prototype.code().as_ptr();
    let metadata_address = prototype.metadata().as_ptr();
    let constants_address = prototype.constants().as_ptr();
    assert!((32..=256).contains(&count));
    let mut retired = program.data.clone();

    let mut pool = Pool::default();
    pool.recycle(&mut retired);
    assert!(pool.take(count).is_none());
    drop(program);
    pool.recycle(&mut retired);

    let (slot, body, _) = pool.take(count).unwrap().into_parts();
    assert!(slot.is_empty());
    assert_eq!(slot.capacity(), 1);
    assert_eq!(body.code().as_ptr(), code_address);
    assert_eq!(body.metadata().as_ptr(), metadata_address);
    assert_eq!(body.constant_pool.values().as_ptr(), constants_address);
}

#[cfg(test)]
#[test]
fn retiring_a_chunk_with_children_allocates_no_pool_storage() {
    let program = crate::compile(b"return function() return 1 end").unwrap();
    let mut retired = program.data.clone();
    drop(program);
    let mut pool = Pool::default();
    let ((), stats) = crate::allocation_probe::probe(usize::MAX, || pool.recycle(&mut retired));
    assert_eq!(stats.attempts, 0);
    assert_eq!(retired.prototypes.len(), 2);
}

#[cfg(test)]
#[test]
fn ordinary_vm_compilation_reuses_retired_short_code() {
    let mut vm = crate::Vm::new();
    let first = vm.compile_source(b"return 11", b"=first").unwrap();
    let prototype = &first.data.prototypes[0];
    assert!(prototype.code().len() < 32);
    let code = prototype.code().as_ptr();
    let metadata = prototype.metadata().as_ptr();
    assert_eq!(vm.execute(&first).unwrap(), &[crate::Value::Number(11.0)]);
    drop(first);
    vm.collect_garbage().unwrap();

    let second = vm.compile_source(b"return 47", b"=other").unwrap();
    assert_eq!(second.data.name(), b"=other");
    let prototype = &second.data.prototypes[0];
    assert_eq!(prototype.code().as_ptr(), code);
    assert_eq!(prototype.metadata().as_ptr(), metadata);
    assert_eq!(vm.execute(&second).unwrap(), &[crate::Value::Number(47.0)]);
}
