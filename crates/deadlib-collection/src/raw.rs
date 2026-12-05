use core::ptr;

pub(crate) trait Length {
    fn get(&self) -> usize;
    fn set(&mut self, len: usize);
}

impl Length for usize {
    #[inline(always)]
    fn get(&self) -> usize {
        *self
    }
    #[inline(always)]
    fn set(&mut self, len: usize) {
        *self = len;
    }
}

impl Length for u32 {
    #[inline(always)]
    fn get(&self) -> usize {
        *self as usize
    }
    #[inline(always)]
    fn set(&mut self, len: usize) {
        *self = len as u32;
    }
}

/// Compact initialized elements in place, restoring the unvisited tail if a
/// predicate or destructor unwinds. The allocation and length field are disjoint.
///
/// Safety: `ptr` addresses the `len` initialized elements and remains valid
/// throughout the call; `len` is the owning collection's length field.
pub(crate) unsafe fn retain<T, L: Length>(
    ptr: *mut T,
    len: &mut L,
    mut f: impl FnMut(&mut T) -> bool,
) {
    struct Guard<'a, T, L: Length> {
        ptr: *mut T,
        len: &'a mut L,
        original: usize,
        read: usize,
        write: usize,
    }
    impl<T, L: Length> Drop for Guard<'_, T, L> {
        fn drop(&mut self) {
            let remaining = self.original - self.read;
            if self.read != self.write {
                // SAFETY: The unvisited tail is initialized; the gap starts at write.
                unsafe { ptr::copy(self.ptr.add(self.read), self.ptr.add(self.write), remaining) };
            }
            self.len.set(self.write + remaining);
        }
    }
    let original = len.get();
    len.set(0);
    let mut guard = Guard {
        ptr,
        len,
        original,
        read: 0,
        write: 0,
    };
    while guard.read < original {
        // SAFETY: read is in the unvisited initialized range.
        let item = unsafe { ptr.add(guard.read) };
        if f(unsafe { &mut *item }) {
            if guard.read != guard.write {
                // SAFETY: the destination is a hole and is disjoint (or ZST).
                unsafe { ptr::copy_nonoverlapping(item, ptr.add(guard.write), 1) };
            }
            guard.write += 1;
            guard.read += 1;
        } else {
            guard.read += 1;
            // Advance read before dropping: this slot is no longer owned even
            // if the element's destructor panics.
            unsafe { ptr::drop_in_place(item) };
        }
    }
}
