//! Stable slots for small, terminated Lua strings.
use super::{Buffer, Memory, Shared};
use crate::Error;
use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::{ptr, slice};

const SLOT_BYTES: usize = 16;
const SLOTS: usize = u64::BITS as usize;
const PAGE_BYTES: usize = SLOT_BYTES * SLOTS;
const WIDTHS: [usize; 5] = [8, SLOT_BYTES, 64, 128, 192];

struct Page {
    occupied: [AtomicU64; 2],
    width: usize,
    bytes: UnsafeCell<[u8; PAGE_BYTES]>,
}

// SAFETY: a successful claim gives exclusive write access to a slot. A live
// ShortString retains that slot and exposes only immutable bytes. Its final
// drop releases the slot before another claimant can write it.
unsafe impl Sync for Page {}

impl Page {
    fn new(width: usize) -> Self {
        // Mark the bits above the physical slot count as permanently occupied.
        let slots = PAGE_BYTES / width;
        Self {
            occupied: std::array::from_fn(|word| {
                let count = slots.saturating_sub(word * SLOTS).min(SLOTS);
                AtomicU64::new(u64::MAX.checked_shl(count as u32).unwrap_or(0))
            }),
            width,
            bytes: UnsafeCell::new([0; PAGE_BYTES]),
        }
    }

    fn claim(slots: &AtomicU64) -> Option<usize> {
        let mut occupied = slots.load(Ordering::Relaxed);
        while occupied != u64::MAX {
            let slot = (!occupied).trailing_zeros() as usize;
            match slots.compare_exchange_weak(
                occupied,
                occupied | (1 << slot),
                Ordering::Acquire,
                Ordering::Relaxed,
            ) {
                Ok(_) => return Some(slot),
                Err(actual) => occupied = actual,
            }
        }
        None
    }

    fn try_copy(&self, bytes: &[u8]) -> Option<(usize, usize)> {
        debug_assert!(bytes.len() < self.width);
        let slot = Self::claim(&self.occupied[0])
            .or_else(|| Self::claim(&self.occupied[1]).map(|slot| SLOTS + slot))?;
        let offset = slot * self.width;
        // SAFETY: this claim owns only its slot. Other handles or writers can
        // access disjoint slots in the same byte array.
        unsafe {
            let output = self.bytes.get().cast::<u8>().add(offset);
            ptr::copy_nonoverlapping(bytes.as_ptr(), output, bytes.len());
            output.add(bytes.len()).write(0);
        }
        Some((slot, offset))
    }
}

#[derive(Debug)]
pub(crate) struct ShortString {
    page: Shared<Page>,
    offset: u16,
    slot: u8,
    len: u8,
}

impl ShortString {
    fn copy(page: &Shared<Page>, bytes: &[u8]) -> Option<Self> {
        let (slot, offset) = page.try_copy(bytes)?;
        Some(Self {
            page: page.clone(),
            offset: offset as u16,
            slot: slot as u8,
            len: (bytes.len() + 1) as u8,
        })
    }

    pub(crate) fn c_bytes(&self) -> &[u8] {
        // SAFETY: the retained claim owns exactly this initialized range.
        // Read only that range while other slots remain writable.
        unsafe {
            let bytes = self.page.bytes.get().cast::<u8>().add(self.offset as usize);
            slice::from_raw_parts(bytes, self.len as usize)
        }
    }
}

impl Drop for ShortString {
    fn drop(&mut self) {
        let slot = usize::from(self.slot);
        self.page.occupied[slot / SLOTS].fetch_and(!(1u64 << (slot % SLOTS)), Ordering::Release);
    }
}

#[derive(Debug, Default)]
pub(crate) struct ShortStrings {
    pages: Buffer<Shared<Page>>,
    first_available: [usize; WIDTHS.len()],
}

impl ShortStrings {
    pub(crate) const MAX_LEN: usize = WIDTHS[WIDTHS.len() - 1] - 1;

    pub(crate) fn new_in(memory: Memory) -> Self {
        Self {
            pages: Buffer::new_in(memory),
            first_available: [0; WIDTHS.len()],
        }
    }

    pub(crate) fn fits(bytes: &[u8]) -> bool {
        bytes.len() <= Self::MAX_LEN
    }

    /// Return an owned slot and the newly allocated bytes to charge to the VM.
    pub(crate) fn insert(&mut self, bytes: &[u8]) -> Result<(ShortString, usize), Error> {
        let class = WIDTHS
            .iter()
            .position(|&width| bytes.len() < width)
            .expect("pooled string length");
        let width = WIDTHS[class];
        let first_available = &mut self.first_available[class];
        while let Some(page) = self.pages.get(*first_available) {
            if page.width == width
                && let Some(string) = ShortString::copy(page, bytes)
            {
                return Ok((string, 0));
            }
            *first_available += 1;
        }
        let page = Shared::try_new_in(Page::new(width), self.pages.memory().clone())?;
        let before = self.pages.capacity();
        self.pages.try_reserve(1)?;
        let allocated = page.heap_bytes();
        self.pages.push(page);
        let growth = allocated + (self.pages.capacity() - before) * size_of::<Shared<Page>>();
        let string = ShortString::copy(&self.pages[*first_available], bytes)
            .expect("a new string page has free slots");
        Ok((string, growth))
    }

    pub(crate) fn sweep(&mut self) {
        self.pages.retain(|page| !page.is_sole_owner());
        // Some older pages may now have reusable slots.
        self.first_available.fill(0);
    }

    pub(crate) fn heap_bytes(&self) -> usize {
        // All pages have the same allocation layout, independent of slot width.
        let page_bytes = self.pages.first().map_or(0, |page| page.heap_bytes());
        page_bytes * self.pages.len() + self.pages.capacity() * size_of::<Shared<Page>>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_short_strings_keep_their_addresses_across_growth_and_reuse() {
        let mut pool = ShortStrings::default();
        let (kept, growth) = pool.insert(b"a\0b").unwrap();
        assert!(growth >= SLOT_BYTES * SLOTS);
        let address = kept.c_bytes().as_ptr();
        let filled: Vec<_> = (0..SLOTS * 3)
            .map(|_| pool.insert(b"next").unwrap().0)
            .collect();
        assert_eq!(kept.c_bytes(), b"a\0b\0");
        assert_eq!(kept.c_bytes().as_ptr(), address);
        let peak = pool.heap_bytes();
        drop(filled);
        pool.sweep();
        assert!(pool.heap_bytes() < peak);
        let (replacement, growth) = pool.insert(b"reused").unwrap();
        assert_eq!(growth, 0);
        assert_eq!(replacement.c_bytes(), b"reused\0");
        assert_eq!(kept.c_bytes().as_ptr(), address);
        assert_eq!(kept.c_bytes(), b"a\0b\0");
    }

    #[test]
    fn seven_byte_strings_use_both_halves_of_a_page() {
        let mut pool = ShortStrings::default();
        let mut live = Vec::new();
        for index in 0..PAGE_BYTES / WIDTHS[0] {
            let (string, growth) = pool.insert(b"1234567").unwrap();
            assert_eq!(growth != 0, index == 0);
            live.push(string);
        }
        let released = live.swap_remove(SLOTS + 3);
        let address = released.c_bytes().as_ptr();
        drop(released);
        pool.sweep();
        let (replacement, growth) = pool.insert(b"abcdefg").unwrap();
        assert_eq!(growth, 0);
        assert_eq!(replacement.c_bytes().as_ptr(), address);
        assert_eq!(replacement.c_bytes(), b"abcdefg\0");
        assert!(live.iter().all(|string| string.c_bytes() == b"1234567\0"));
    }

    #[test]
    fn wider_strings_share_pages_and_keep_live_slots_stable() {
        for widths in WIDTHS.windows(2) {
            let (minimum, width) = (widths[0], widths[1]);
            let mut pool = ShortStrings::default();
            let mut bytes = vec![b'x'; width - 1];
            bytes[minimum - 1] = 0;
            let (short, _) = pool.insert(b"short").unwrap();
            let (kept, growth) = pool.insert(&bytes).unwrap();
            assert!(growth >= PAGE_BYTES);
            let kept_bytes = kept.c_bytes();
            let mut filled = Vec::new();
            for _ in 1..PAGE_BYTES / width {
                let (string, growth) = pool.insert(&bytes[..minimum]).unwrap();
                assert_eq!(growth, 0);
                filled.push(string);
            }
            let (failed, stats) = crate::allocation_probe::probe(1, || pool.insert(&bytes));
            assert!(failed.is_err());
            assert_eq!(stats.rejected, 1);
            let (overflow, growth) = pool.insert(&bytes).unwrap();
            assert!(growth >= PAGE_BYTES);
            let peak = pool.heap_bytes();
            drop(overflow);
            drop(filled);
            pool.sweep();
            assert!(pool.heap_bytes() < peak);
            let (replacement, growth) = pool.insert(&bytes[..minimum]).unwrap();
            assert_eq!(growth, 0);
            assert_eq!(replacement.c_bytes()[minimum], 0);
            assert_eq!(kept_bytes[..bytes.len()], bytes);
            assert_eq!(kept_bytes[bytes.len()], 0);
            drop(pool);
            assert_eq!(short.c_bytes(), b"short\0");
            assert_eq!(kept.c_bytes().as_ptr(), kept_bytes.as_ptr());
        }
        assert!(!ShortStrings::fits(&[b'x'; ShortStrings::MAX_LEN + 1]));
    }
}
