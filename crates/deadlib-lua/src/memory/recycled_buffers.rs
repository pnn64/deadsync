//! A bounded cache for small buffers reclaimed by the default allocator's sweep.
use super::{Buffer, Memory};
use crate::Error;

const RETAINED: usize = 16;

#[derive(Debug)]
pub(crate) struct RecycledBuffers<T, const MAX_CAPACITY: usize> {
    buffers: [Option<Buffer<T>>; RETAINED],
    len: usize,
}

impl<T, const MAX_CAPACITY: usize> Default for RecycledBuffers<T, MAX_CAPACITY> {
    fn default() -> Self {
        Self {
            buffers: [const { None }; RETAINED],
            len: 0,
        }
    }
}

impl<T, const MAX_CAPACITY: usize> RecycledBuffers<T, MAX_CAPACITY> {
    #[inline(never)]
    pub(crate) fn take(&mut self, capacity: usize, memory: &Memory) -> Result<Buffer<T>, Error> {
        if capacity != 0
            && capacity <= MAX_CAPACITY
            && memory.uses_global_allocator()
            && let Some(index) = self.buffers[..self.len].iter().rposition(|entry| {
                entry
                    .as_ref()
                    .is_some_and(|buffer| buffer.capacity() == capacity)
            })
        {
            self.len -= 1;
            self.buffers.swap(index, self.len);
            return Ok(self.buffers[self.len].take().expect("cached buffer"));
        }
        Self::allocate(capacity, memory)
    }

    pub(crate) fn allocate(capacity: usize, memory: &Memory) -> Result<Buffer<T>, Error> {
        let mut buffer = Buffer::new_in(memory.clone());
        buffer.try_reserve_exact(capacity)?;
        Ok(buffer)
    }

    pub(crate) fn eligible(buffer: &Buffer<T>) -> bool {
        buffer.capacity() != 0
            && buffer.capacity() <= MAX_CAPACITY
            && buffer.memory().uses_global_allocator()
    }

    #[inline(never)]
    pub(crate) fn recycle(&mut self, buffer: &mut Buffer<T>) {
        if self.len == RETAINED || !Self::eligible(buffer) {
            return;
        }
        let mut spare = std::mem::replace(buffer, Buffer::new_in(Memory::default()));
        spare.clear();
        self.buffers[self.len] = Some(spare);
        self.len += 1;
    }
}
