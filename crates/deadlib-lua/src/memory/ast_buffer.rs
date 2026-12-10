//! Fallible syntax arenas with optional scoped caller-owned storage.
use super::fallible;
use crate::Error;
use std::{
    fmt,
    mem::ManuallyDrop,
    ops::{Deref, DerefMut},
    ptr::{self, NonNull},
    slice,
};

/// Nonempty owned storage has the same layout and allocator as Vec. The high
/// capacity bit is spare for non-ZST vectors and marks a borrowed workspace.
/// This keeps the ordinary parser's arena header at three machine words.
pub(crate) struct AstBuffer<T> {
    pointer: NonNull<T>,
    len: usize,
    capacity: usize,
}
const _: () = assert!(size_of::<AstBuffer<u32>>() == size_of::<Vec<u32>>());

// SAFETY: initialized items and owned backing storage have a single owner;
// a scoped attachment cannot outlive or leave its exclusive caller storage.
unsafe impl<T: Send> Send for AstBuffer<T> {}
unsafe impl<T: Sync> Sync for AstBuffer<T> {}

impl<T> Default for AstBuffer<T> {
    fn default() -> Self {
        Self::new()
    }
}
impl<T: fmt::Debug> fmt::Debug for AstBuffer<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.deref().fmt(f)
    }
}

impl<T> AstBuffer<T> {
    const BORROWED: usize = 1 << (usize::BITS - 1);
    pub(crate) const fn new() -> Self {
        const { assert!(size_of::<T>() != 0) };
        Self {
            pointer: NonNull::dangling(),
            len: 0,
            capacity: 0,
        }
    }
    #[inline]
    fn borrowed(&self) -> bool {
        self.capacity & Self::BORROWED != 0
    }
    #[inline]
    pub(crate) fn capacity(&self) -> usize {
        self.capacity & !Self::BORROWED
    }
    pub(crate) fn allocated_capacity(&self) -> usize {
        if self.borrowed() { 0 } else { self.capacity }
    }
    pub(crate) fn allocation_ptr(&mut self) -> *mut T {
        self.pointer.as_ptr()
    }

    pub(crate) fn from_vec(values: Vec<T>) -> Self {
        debug_assert_ne!(size_of::<T>(), 0);
        debug_assert!(values.capacity() < Self::BORROWED);
        let mut values = ManuallyDrop::new(values);
        Self {
            pointer: NonNull::new(values.as_mut_ptr()).unwrap(),
            len: values.len(),
            capacity: values.capacity(),
        }
    }
    /// Transfer an owned allocation. Scoped storage must be detached first.
    pub(crate) fn into_vec(self) -> Vec<T> {
        assert!(!self.borrowed());
        let this = ManuallyDrop::new(self);
        // SAFETY: owned storage originated from Vec with these exact parts.
        unsafe { Vec::from_raw_parts(this.pointer.as_ptr(), this.len, this.capacity) }
    }
    /// Publish the initialized values, allocating only their exact size
    /// when the temporary storage belongs to the caller.
    pub(crate) fn try_into_owned(self) -> Result<Vec<T>, Error> {
        if !self.borrowed() {
            return Ok(self.into_vec());
        }
        let mut this = self;
        let mut values = Vec::new();
        fallible::reserve_exact(&mut values, this.len)?;
        // SAFETY: the allocation is disjoint and covers all initialized
        // elements. Move their ownership before returning the owned vector.
        unsafe {
            ptr::copy_nonoverlapping(this.pointer.as_ptr(), values.as_mut_ptr(), this.len);
            values.set_len(this.len);
        }
        this.len = 0;
        Ok(values)
    }

    /// Reserve an exact capacity, preserving the original allocation policy
    /// of ordinary vectors and the lifetime of borrowed workspace values.
    pub(crate) fn try_reserve_exact(&mut self, capacity: usize) -> Result<(), Error> {
        if capacity <= self.capacity() {
            return Ok(());
        }
        if self.borrowed() {
            return self.grow(capacity - self.len);
        }
        let mut values = std::mem::take(self).into_vec();
        let result = fallible::reserve_exact(&mut values, capacity);
        *self = Self::from_vec(values);
        result
    }

    /// Transfer owned storage after reserving a complete logical capacity.
    /// A scoped allocation is never eligible for publication.
    pub(crate) fn try_take_owned_reserving(&mut self, capacity: usize) -> Result<Vec<T>, Error> {
        assert!(!self.borrowed());
        let mut values = std::mem::take(self).into_vec();
        if let Err(error) = fallible::reserve_exact(&mut values, capacity) {
            *self = Self::from_vec(values);
            return Err(error);
        }
        Ok(values)
    }
    #[inline]
    pub(crate) fn try_reserve(&mut self, additional: usize) -> Result<(), Error> {
        if additional <= self.capacity() - self.len {
            return Ok(());
        }
        self.grow(additional)
    }
    #[cold]
    fn grow(&mut self, additional: usize) -> Result<(), Error> {
        if !self.borrowed() {
            // Preserve the same allocation and bounded compilation charges as
            // an ordinary Vec, even if allocation fails.
            let mut values = std::mem::take(self).into_vec();
            let result = fallible::reserve(&mut values, additional);
            *self = Self::from_vec(values);
            return result;
        }
        let needed = self.len.checked_add(additional).ok_or_else(Error::memory)?;
        let capacity = needed.max(self.capacity().saturating_mul(2));
        let mut values = Vec::new();
        fallible::reserve_exact(&mut values, capacity)?;
        // SAFETY: reservation covers the initialized source; the allocation is
        // disjoint from the borrowed workspace. Transfer every live value.
        unsafe {
            ptr::copy_nonoverlapping(self.pointer.as_ptr(), values.as_mut_ptr(), self.len);
            values.set_len(self.len);
        }
        self.len = 0;
        *self = Self::from_vec(values);
        Ok(())
    }
    pub(crate) fn try_resize_copy(&mut self, len: usize, value: T) -> Result<(), Error>
    where
        T: Copy,
    {
        if len <= self.len {
            self.truncate(len);
            return Ok(());
        }
        let additional = len - self.len;
        self.try_reserve(additional)?;
        // SAFETY: the reserved tail consists of uninitialized exclusive slots.
        let tail = unsafe {
            slice::from_raw_parts_mut(
                self.pointer
                    .as_ptr()
                    .add(self.len)
                    .cast::<std::mem::MaybeUninit<T>>(),
                additional,
            )
        };
        tail.fill(std::mem::MaybeUninit::new(value));
        self.len = len;
        Ok(())
    }
    pub(crate) fn try_extend_from_slice(&mut self, values: &[T]) -> Result<(), Error>
    where
        T: Copy,
    {
        self.try_reserve(values.len())?;
        // SAFETY: the cleared tail is exclusive and adequately reserved;
        // Copy elements need no ownership transfer from the source slice.
        unsafe {
            ptr::copy_nonoverlapping(
                values.as_ptr(),
                self.pointer.as_ptr().add(self.len),
                values.len(),
            );
        }
        self.len += values.len();
        Ok(())
    }
    #[inline]
    pub(crate) fn try_push(&mut self, element: T) -> Result<(), Error> {
        if self.len == self.capacity() {
            self.grow(1)?;
        }
        // SAFETY: the successful reservation covers the exclusive next slot.
        unsafe {
            self.pointer.as_ptr().add(self.len).write(element);
        }
        self.len += 1;
        Ok(())
    }
    #[inline]
    pub(crate) fn push(&mut self, element: T) {
        assert!(self.len < self.capacity());
        // SAFETY: the reserved tail slot is uninitialized and exclusive.
        unsafe { self.pointer.as_ptr().add(self.len).write(element) };
        self.len += 1;
    }
    /// Transfer a completed tail without allocating another intermediate list.
    pub(crate) fn move_tail_from(&mut self, source: &mut Self, mark: usize) -> Result<(), Error> {
        let len = source.len().checked_sub(mark).expect("scratch tail");
        self.try_reserve(len)?;
        // SAFETY: the destination has enough uninitialized, disjoint capacity,
        // and the source tail consists of len initialized values. Transfer their
        // ownership by shortening the source before publishing the new length.
        unsafe {
            ptr::copy_nonoverlapping(
                source.as_ptr().add(mark),
                self.pointer.as_ptr().add(self.len),
                len,
            );
            source.len = mark;
        }
        self.len += len;
        Ok(())
    }
    #[inline]
    pub(crate) fn pop(&mut self) -> Option<T> {
        if self.len == 0 {
            return None;
        }
        self.len -= 1;
        // SAFETY: the removed initialized value is transferred to the caller.
        Some(unsafe { self.pointer.as_ptr().add(self.len).read() })
    }

    pub(crate) fn clear(&mut self) {
        self.truncate(0);
    }

    /// Retire initialized values whose owners have no resources to release.
    /// Like forgetting a value, this may leak resources if misused.
    pub(crate) fn forget_all(&mut self) {
        self.len = 0;
    }
    pub(crate) fn truncate(&mut self, len: usize) {
        if len >= self.len {
            return;
        }
        let removed = self.len - len;
        self.len = len;
        // SAFETY: remove the initialized tail before dropping it, so unwind
        // or destruction never drops it a second time.
        unsafe {
            ptr::drop_in_place(slice::from_raw_parts_mut(
                self.pointer.as_ptr().add(len),
                removed,
            ))
        };
    }

    /// The exclusive, uninitialized workspace must outlive the attachment,
    /// including any unwinding cleanup. Only synchronous compilation uses it.
    pub(crate) unsafe fn attach(&mut self, pointer: NonNull<T>, capacity: usize) {
        assert_eq!(self.capacity, 0);
        assert!(capacity < Self::BORROWED);
        self.pointer = pointer;
        self.capacity = capacity | Self::BORROWED;
    }
    pub(crate) fn detach(&mut self) {
        if self.borrowed() {
            self.clear();
            self.pointer = NonNull::dangling();
            self.capacity = 0;
        }
    }
}
impl<T> Drop for AstBuffer<T> {
    fn drop(&mut self) {
        if self.borrowed() {
            self.clear();
        } else {
            // SAFETY: return the sole owned allocation to its original Vec
            // representation exactly once, including its initialized items.
            unsafe {
                drop(Vec::from_raw_parts(
                    self.pointer.as_ptr(),
                    self.len,
                    self.capacity,
                ))
            };
        }
    }
}
impl<T> Deref for AstBuffer<T> {
    type Target = [T];
    #[inline]
    fn deref(&self) -> &[T] {
        // SAFETY: only len initialized elements are exposed.
        unsafe { slice::from_raw_parts(self.pointer.as_ptr(), self.len) }
    }
}
impl<T> DerefMut for AstBuffer<T> {
    #[inline]
    fn deref_mut(&mut self) -> &mut [T] {
        // SAFETY: the exclusive borrow covers every initialized item.
        unsafe { slice::from_raw_parts_mut(self.pointer.as_ptr(), self.len) }
    }
}
impl<'a, T> IntoIterator for &'a AstBuffer<T> {
    type Item = &'a T;
    type IntoIter = slice::Iter<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}
impl<'a, T> IntoIterator for &'a mut AstBuffer<T> {
    type Item = &'a mut T;
    type IntoIter = slice::IterMut<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::allocation_probe::probe;
    use std::mem::MaybeUninit;

    #[test]
    fn scoped_storage_can_spill_without_losing_live_values() {
        let mut storage = [const { MaybeUninit::<u32>::uninit() }; 2];
        let mut arena = AstBuffer::default();
        // SAFETY: this test retains the exclusive array until after detach.
        unsafe {
            arena.attach(
                NonNull::new(storage.as_mut_ptr().cast()).unwrap(),
                storage.len(),
            )
        };
        let (result, stats) = probe(1, || -> Result<(), Error> {
            arena.try_push(11)?;
            arena.try_push(22)?;
            Ok(())
        });
        result.unwrap();
        assert_eq!(stats.attempts, 0);
        assert_eq!(arena.allocated_capacity(), 0);
        let (result, stats) = probe(1, || arena.try_push(33));
        assert!(result.is_err());
        assert_eq!(stats.attempts, 1);
        assert_eq!(&*arena, &[11, 22]);
        arena.try_push(33).unwrap();
        assert!(arena.allocated_capacity() >= 3);
        arena.detach();
        assert_eq!(&*arena, &[11, 22, 33]);
    }

    #[test]
    fn detaching_drops_initialized_syntax_and_releases_the_borrow() {
        use std::cell::Cell;
        struct Item<'a>(&'a Cell<u32>);
        impl Drop for Item<'_> {
            fn drop(&mut self) {
                self.0.set(self.0.get() + 1);
            }
        }
        let dropped = Cell::new(0);
        let mut storage = [const { MaybeUninit::<Item<'_>>::uninit() }; 2];
        let mut arena = AstBuffer::default();
        // SAFETY: both initialized items are dropped by detach before the
        // exclusive stack workspace goes out of scope.
        unsafe {
            arena.attach(
                NonNull::new(storage.as_mut_ptr().cast()).unwrap(),
                storage.len(),
            )
        };
        arena.try_push(Item(&dropped)).unwrap();
        arena.try_push(Item(&dropped)).unwrap();
        arena.detach();
        assert_eq!(dropped.get(), 2);
        assert_eq!(arena.capacity(), 0);
        assert!(arena.is_empty());
    }
}
