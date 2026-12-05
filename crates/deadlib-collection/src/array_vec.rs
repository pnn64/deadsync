//! Fixed-capacity vector. The length is stored as a 32-bit integer, keeping
//! the inline layout compatible with the previous ArrayVec representation.

use core::{
    fmt,
    hash::{Hash, Hasher},
    iter::FusedIterator,
    mem::{self, MaybeUninit},
    ops::{Deref, DerefMut},
    ptr, slice,
};

#[repr(C)]
pub struct ArrayVec<T, const N: usize> {
    len: u32,
    data: MaybeUninit<[T; N]>,
}

/// An insertion that could not fit in the fixed buffer, retaining its value.
pub struct CapacityError<T = ()> {
    element: T,
}
impl<T> CapacityError<T> {
    pub const fn new(element: T) -> Self {
        Self { element }
    }
    pub fn element(self) -> T {
        self.element
    }
    pub fn simplify(self) -> CapacityError {
        CapacityError::new(())
    }
}
impl<T> fmt::Debug for CapacityError<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("CapacityError: insufficient capacity")
    }
}
impl<T> fmt::Display for CapacityError<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("insufficient capacity")
    }
}
impl<T> core::error::Error for CapacityError<T> {}

impl<T, const N: usize> ArrayVec<T, N> {
    #[inline]
    pub const fn new() -> Self {
        assert!(
            N <= u32::MAX as usize,
            "ArrayVec: largest supported capacity is u32::MAX"
        );
        Self {
            len: 0,
            data: MaybeUninit::uninit(),
        }
    }
    #[inline]
    pub const fn len(&self) -> usize {
        self.len as usize
    }
    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }
    #[inline]
    pub const fn capacity(&self) -> usize {
        N
    }
    #[inline]
    pub const fn remaining_capacity(&self) -> usize {
        N - self.len()
    }
    #[inline]
    pub const fn is_full(&self) -> bool {
        self.len() == N
    }
    #[inline]
    pub fn as_ptr(&self) -> *const T {
        self.data.as_ptr().cast()
    }
    #[inline]
    pub fn as_mut_ptr(&mut self) -> *mut T {
        self.data.as_mut_ptr().cast()
    }
    #[inline]
    pub fn as_slice(&self) -> &[T] {
        unsafe { slice::from_raw_parts(self.as_ptr(), self.len()) }
    }
    #[inline]
    pub fn as_mut_slice(&mut self) -> &mut [T] {
        let len = self.len();
        unsafe { slice::from_raw_parts_mut(self.as_mut_ptr(), len) }
    }

    #[inline]
    pub fn push(&mut self, value: T) {
        if self.is_full() {
            panic!("ArrayVec capacity exceeded");
        }
        // SAFETY: len < N, so this slot is uninitialized and allocated.
        unsafe {
            self.push_unchecked(value);
        }
    }
    #[inline]
    pub fn try_push(&mut self, value: T) -> Result<(), CapacityError<T>> {
        if self.is_full() {
            return Err(CapacityError::new(value));
        }
        unsafe {
            self.push_unchecked(value);
        }
        Ok(())
    }
    /// Safety: the buffer must have a free slot.
    #[inline]
    pub unsafe fn push_unchecked(&mut self, value: T) {
        let len = self.len();
        unsafe { self.as_mut_ptr().add(len).write(value) };
        self.len += 1;
    }
    #[inline]
    pub fn pop(&mut self) -> Option<T> {
        if self.len == 0 {
            return None;
        }
        self.len -= 1;
        Some(unsafe { self.as_ptr().add(self.len()).read() })
    }
    #[inline]
    pub fn truncate(&mut self, len: usize) {
        let old = self.len();
        if len < old {
            self.len = len as u32;
            if mem::needs_drop::<T>() {
                unsafe {
                    ptr::drop_in_place(slice::from_raw_parts_mut(
                        self.as_mut_ptr().add(len),
                        old - len,
                    ))
                };
            }
        }
    }
    #[inline]
    pub fn clear(&mut self) {
        self.truncate(0);
    }
    #[inline]
    pub fn insert(&mut self, index: usize, value: T) {
        let len = self.len();
        assert!(index <= len);
        assert!(len < N, "ArrayVec capacity exceeded");
        unsafe {
            let p = self.as_mut_ptr().add(index);
            ptr::copy(p, p.add(1), len - index);
            p.write(value);
        }
        self.len += 1;
    }
    #[inline]
    pub fn remove(&mut self, index: usize) -> T {
        let len = self.len();
        assert!(index < len);
        self.len -= 1;
        unsafe {
            let p = self.as_mut_ptr().add(index);
            let value = p.read();
            ptr::copy(p.add(1), p, len - index - 1);
            value
        }
    }
    #[inline]
    pub fn swap_remove(&mut self, index: usize) -> T {
        assert!(index < self.len());
        let last = self.len() - 1;
        self.swap(index, last);
        self.pop().unwrap()
    }
    pub fn retain(&mut self, f: impl FnMut(&mut T) -> bool) {
        let ptr = self.as_mut_ptr();
        // SAFETY: ptr covers all initialized elements and length is disjoint.
        unsafe { crate::raw::retain(ptr, &mut self.len, f) };
    }
    /// Safety: all elements in the new length must be initialized and owned.
    #[inline]
    pub unsafe fn set_len(&mut self, len: usize) {
        debug_assert!(len <= N);
        self.len = len as u32;
    }
}

impl<T: Copy, const N: usize> ArrayVec<T, N> {
    #[inline]
    pub fn try_extend_from_slice(&mut self, values: &[T]) -> Result<(), CapacityError> {
        let len = self.len();
        if values.len() > N - len {
            return Err(CapacityError::new(()));
        }
        unsafe {
            ptr::copy_nonoverlapping(values.as_ptr(), self.as_mut_ptr().add(len), values.len())
        };
        self.len = (len + values.len()) as u32;
        Ok(())
    }
}
impl<T, const N: usize> Drop for ArrayVec<T, N> {
    fn drop(&mut self) {
        if mem::needs_drop::<T>() {
            self.clear();
        }
    }
}
impl<T, const N: usize> Default for ArrayVec<T, N> {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}
impl<T, const N: usize> Deref for ArrayVec<T, N> {
    type Target = [T];
    #[inline]
    fn deref(&self) -> &[T] {
        self.as_slice()
    }
}
impl<T, const N: usize> DerefMut for ArrayVec<T, N> {
    #[inline]
    fn deref_mut(&mut self) -> &mut [T] {
        self.as_mut_slice()
    }
}
impl<T, const N: usize> AsRef<[T]> for ArrayVec<T, N> {
    #[inline]
    fn as_ref(&self) -> &[T] {
        self.as_slice()
    }
}
impl<T, const N: usize> AsMut<[T]> for ArrayVec<T, N> {
    #[inline]
    fn as_mut(&mut self) -> &mut [T] {
        self.as_mut_slice()
    }
}
impl<T: Clone, const N: usize> Clone for ArrayVec<T, N> {
    #[inline]
    fn clone(&self) -> Self {
        self.iter().cloned().collect()
    }
    fn clone_from(&mut self, source: &Self) {
        self.truncate(source.len());
        let (head, tail) = source.split_at(self.len());
        self.clone_from_slice(head);
        self.extend(tail.iter().cloned());
    }
}
impl<T: fmt::Debug, const N: usize> fmt::Debug for ArrayVec<T, N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.as_slice().fmt(f)
    }
}
impl<T: PartialEq, const N: usize, const M: usize> PartialEq<ArrayVec<T, M>> for ArrayVec<T, N> {
    fn eq(&self, o: &ArrayVec<T, M>) -> bool {
        self.as_slice() == o.as_slice()
    }
}
impl<T: Eq, const N: usize> Eq for ArrayVec<T, N> {}
impl<T: Hash, const N: usize> Hash for ArrayVec<T, N> {
    fn hash<H: Hasher>(&self, h: &mut H) {
        self.as_slice().hash(h)
    }
}
impl<T, const N: usize> Extend<T> for ArrayVec<T, N> {
    #[inline]
    fn extend<I: IntoIterator<Item = T>>(&mut self, it: I) {
        for x in it {
            self.push(x)
        }
    }
}
impl<T, const N: usize> FromIterator<T> for ArrayVec<T, N> {
    #[inline]
    fn from_iter<I: IntoIterator<Item = T>>(it: I) -> Self {
        let mut v = Self::new();
        v.extend(it);
        v
    }
}
impl<T, const N: usize> From<[T; N]> for ArrayVec<T, N> {
    #[inline]
    fn from(data: [T; N]) -> Self {
        assert!(N <= u32::MAX as usize);
        Self {
            len: N as u32,
            data: MaybeUninit::new(data),
        }
    }
}
impl<'a, T, const N: usize> IntoIterator for &'a ArrayVec<T, N> {
    type Item = &'a T;
    type IntoIter = slice::Iter<'a, T>;
    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}
impl<'a, T, const N: usize> IntoIterator for &'a mut ArrayVec<T, N> {
    type Item = &'a mut T;
    type IntoIter = slice::IterMut<'a, T>;
    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}
pub struct IntoIter<T, const N: usize> {
    data: ArrayVec<T, N>,
    front: usize,
    end: usize,
}
impl<T, const N: usize> IntoIterator for ArrayVec<T, N> {
    type Item = T;
    type IntoIter = IntoIter<T, N>;
    #[inline]
    fn into_iter(mut self) -> Self::IntoIter {
        let end = self.len();
        self.len = 0;
        IntoIter {
            data: self,
            front: 0,
            end,
        }
    }
}
impl<T, const N: usize> Iterator for IntoIter<T, N> {
    type Item = T;
    #[inline]
    fn next(&mut self) -> Option<T> {
        if self.front == self.end {
            return None;
        }
        let i = self.front;
        self.front += 1;
        Some(unsafe { self.data.as_ptr().add(i).read() })
    }
    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        let n = self.end - self.front;
        (n, Some(n))
    }
}
impl<T, const N: usize> DoubleEndedIterator for IntoIter<T, N> {
    #[inline]
    fn next_back(&mut self) -> Option<T> {
        if self.front == self.end {
            return None;
        }
        self.end -= 1;
        Some(unsafe { self.data.as_ptr().add(self.end).read() })
    }
}
impl<T, const N: usize> ExactSizeIterator for IntoIter<T, N> {}
impl<T, const N: usize> FusedIterator for IntoIter<T, N> {}
impl<T, const N: usize> Drop for IntoIter<T, N> {
    fn drop(&mut self) {
        if mem::needs_drop::<T>() {
            unsafe {
                ptr::drop_in_place(slice::from_raw_parts_mut(
                    self.data.as_mut_ptr().add(self.front),
                    self.end - self.front,
                ))
            }
        }
    }
}
