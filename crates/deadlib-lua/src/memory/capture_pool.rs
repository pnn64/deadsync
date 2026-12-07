//! Stable backing storage for closure capture indices.
use super::{Buffer, Memory, shared::SharedOriginal};
use crate::Error;
use std::{
    alloc::Layout,
    cell::UnsafeCell,
    mem::MaybeUninit,
    ptr::{self, NonNull},
    slice,
    sync::atomic::{AtomicU64, Ordering},
};

const CELLS_PER_SLOT: usize = 5;
const SLOTS: usize = u64::BITS as usize;
type Cells = [MaybeUninit<u32>; CELLS_PER_SLOT];

struct Page {
    occupied: AtomicU64,
    cells: [UnsafeCell<Cells>; SLOTS],
}

// SAFETY: the bitmap gives each live handle exclusive ownership of one slot.
unsafe impl Sync for Page {}

impl Page {
    fn new() -> Self {
        Self {
            occupied: AtomicU64::new(0),
            cells: [const { UnsafeCell::new([MaybeUninit::uninit(); CELLS_PER_SLOT]) }; SLOTS],
        }
    }

    fn claim(&self) -> Option<u16> {
        let mut occupied = self.occupied.load(Ordering::Relaxed);
        while occupied != u64::MAX {
            let slot = (!occupied).trailing_zeros();
            match self.occupied.compare_exchange_weak(
                occupied,
                occupied | (1 << slot),
                Ordering::Acquire,
                Ordering::Relaxed,
            ) {
                Ok(_) => return Some(slot as u16),
                Err(actual) => occupied = actual,
            }
        }
        None
    }
}

#[derive(Debug)]
pub(crate) struct Captures {
    pointer: NonNull<u32>,
    page: Option<SharedOriginal<Page>>,
    memory: Memory,
    len: u16,
    // With a page, this is the slot number. Otherwise it is the allocated length.
    storage: u16,
    // The capture list is owned by a single closure; retain a conservative
    // call admission in its otherwise unused 64-bit trailing padding.
    #[cfg(target_pointer_width = "64")]
    pub(crate) ordinary_call: bool,
}

const _: () = assert!(size_of::<Captures>() <= size_of::<Buffer<u32>>());

// SAFETY: the owning capture list controls its allocation or exclusive page slot.
// Writes need an exclusive borrow. The allocation domain and page synchronize release.
unsafe impl Send for Captures {}
unsafe impl Sync for Captures {}

impl Captures {
    pub(crate) fn empty() -> Self {
        Self {
            pointer: NonNull::dangling(),
            page: None,
            memory: Memory::default(),
            len: 0,
            storage: 0,
            #[cfg(target_pointer_width = "64")]
            ordinary_call: false,
        }
    }

    fn from_page(page: &SharedOriginal<Page>) -> Option<Self> {
        let slot = page.claim()?;
        let pointer = NonNull::new(page.cells[usize::from(slot)].get().cast())
            .expect("capture slot has a stable address");
        Some(Self {
            pointer,
            page: Some(page.clone()),
            memory: Memory::default(),
            len: 0,
            storage: slot,
            #[cfg(target_pointer_width = "64")]
            ordinary_call: false,
        })
    }

    fn try_new(count: usize, memory: &Memory) -> Result<Self, Error> {
        let storage = u16::try_from(count).map_err(|_| Error::memory())?;
        let layout = Layout::array::<u32>(count).map_err(|_| Error::memory())?;
        let zero = Layout::array::<u32>(0).unwrap();
        // SAFETY: a null pointer and zero layout request a fresh allocation.
        let pointer = unsafe { memory.resize(ptr::null_mut(), zero, layout) }?;
        Ok(Self {
            pointer: NonNull::new(pointer.cast()).expect("nonempty capture storage"),
            page: None,
            memory: memory.clone(),
            len: 0,
            storage,
            #[cfg(target_pointer_width = "64")]
            ordinary_call: false,
        })
    }

    pub(crate) fn push(&mut self, cell: u32) {
        let capacity = self
            .page
            .as_ref()
            .map_or(usize::from(self.storage), |_| CELLS_PER_SLOT);
        assert!(usize::from(self.len) < capacity);
        // SAFETY: this is the next uninitialized element in our owned storage.
        unsafe { self.pointer.as_ptr().add(usize::from(self.len)).write(cell) };
        self.len += 1;
    }

    pub(crate) fn heap_bytes(&self) -> usize {
        self.page
            .as_ref()
            .map_or(usize::from(self.storage) * size_of::<u32>(), |_| 0)
    }
}

impl std::ops::Deref for Captures {
    type Target = [u32];

    #[inline]
    fn deref(&self) -> &[u32] {
        // SAFETY: len includes exactly the initialized cells. The pointer is
        // aligned and stable until this handle releases the slot or allocation.
        unsafe { slice::from_raw_parts(self.pointer.as_ptr(), usize::from(self.len)) }
    }
}

impl Drop for Captures {
    fn drop(&mut self) {
        if let Some(page) = &self.page {
            page.occupied
                .fetch_and(!(1u64 << self.storage), Ordering::Release);
        } else if self.storage != 0 {
            let old = Layout::array::<u32>(usize::from(self.storage)).unwrap();
            let zero = Layout::array::<u32>(0).unwrap();
            // SAFETY: this handle owns the initialized prefix and the complete
            // original allocation. There are no destructors for integer cells.
            unsafe { self.memory.resize(self.pointer.as_ptr().cast(), old, zero) }
                .expect("free capture storage");
        }
    }
}

#[derive(Debug)]
pub(crate) struct CapturePool {
    pages: Buffer<SharedOriginal<Page>>,
    first_available: usize,
    page_bytes: usize,
}

impl CapturePool {
    pub(crate) fn new(memory: Memory) -> Self {
        Self {
            pages: Buffer::new_in(memory),
            first_available: 0,
            page_bytes: 0,
        }
    }

    pub(crate) fn take(&mut self, count: usize) -> Result<Captures, Error> {
        if count == 0 {
            return Ok(Captures::empty());
        }
        if count > CELLS_PER_SLOT || !self.pages.memory().uses_global_allocator() {
            return Captures::try_new(count, self.pages.memory());
        }
        while let Some(page) = self.pages.get(self.first_available) {
            if let Some(captures) = Captures::from_page(page) {
                return Ok(captures);
            }
            self.first_available += 1;
        }
        let page = SharedOriginal::try_new_in(Page::new(), self.pages.memory().clone())?;
        self.pages.try_reserve(1)?;
        let captures = Captures::from_page(&page).expect("new capture page has free slots");
        self.page_bytes += page.heap_bytes();
        self.pages.push(page);
        Ok(captures)
    }

    pub(crate) fn sweep(&mut self) {
        let bytes = &mut self.page_bytes;
        self.pages.retain(|page| {
            if page.is_sole_owner() {
                *bytes -= page.heap_bytes();
                false
            } else {
                true
            }
        });
        self.first_available = 0;
    }

    pub(crate) fn heap_bytes(&self) -> usize {
        self.page_bytes + self.pages.capacity() * size_of::<SharedOriginal<Page>>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_captures_keep_their_storage_across_page_growth_and_sweep() {
        let mut pool = CapturePool::new(Memory::default());
        let mut keep = pool.take(CELLS_PER_SLOT).unwrap();
        for cell in 1..=CELLS_PER_SLOT as u32 {
            keep.push(cell);
        }
        let original = keep.as_ptr();

        let mut others = Vec::new();
        for i in 0..SLOTS * 3 {
            let mut list = pool.take(1).unwrap();
            list.push((i + 10) as u32);
            assert_ne!(list.as_ptr(), original);
            others.push(list);
        }
        assert_eq!(keep.as_ptr(), original);
        let peak = pool.heap_bytes();

        drop(others);
        pool.sweep();
        assert!(pool.heap_bytes() < peak);
        assert_eq!(&*keep, &[1, 2, 3, 4, 5]);

        let mut reused = pool.take(1).unwrap();
        reused.push(42);
        assert_ne!(reused.as_ptr(), original);
        assert_eq!(&*reused, &[42]);
        drop(pool);
        assert_eq!(&*keep, &[1, 2, 3, 4, 5]);
        assert_eq!(keep.as_ptr(), original);
    }

    #[test]
    fn longer_and_bounded_capture_lists_own_their_allocation() {
        for (length, memory) in [
            (CELLS_PER_SLOT + 1, Memory::default()),
            (CELLS_PER_SLOT, Memory::bounded(1024).unwrap()),
        ] {
            let mut pool = CapturePool::new(memory);
            let mut captures = pool.take(length).unwrap();
            assert_eq!(captures.heap_bytes(), length * size_of::<u32>());
            assert_eq!(pool.heap_bytes(), 0);
            for index in 0..length as u32 {
                captures.push(index);
            }
            assert!(captures.iter().copied().eq(0..length as u32));
        }
    }
}
