//! Spillable inline vector. The tag word is the inline length, or the heap
//! capacity when it exceeds the inline capacity. This keeps the layout and
//! growth policy of the previous union-backed vector without an extra tag.

use alloc::{
    alloc::{Layout, alloc, handle_alloc_error, realloc},
    boxed::Box,
    vec::Vec,
};
use core::{
    borrow::{Borrow, BorrowMut},
    cmp::Ordering,
    fmt,
    hash::{Hash, Hasher},
    iter::FusedIterator,
    marker::PhantomData,
    mem::{self, ManuallyDrop, MaybeUninit},
    ops::{Bound, Deref, DerefMut, RangeBounds},
    ptr::{self, NonNull},
    slice,
};

mod sealed {
    pub trait Sealed {}
    impl<T, const N: usize> Sealed for [T; N] {}
}

/// The inline element array. Sealing this trait ensures contiguous storage and
/// correct alignment for every implementation.
pub trait Array: sealed::Sealed {
    type Item;
    const SIZE: usize;
    fn size() -> usize {
        Self::SIZE
    }
}
impl<T, const N: usize> Array for [T; N] {
    type Item = T;
    const SIZE: usize = N;
}

struct Heap<T> {
    ptr: NonNull<T>,
    len: usize,
}
impl<T> Copy for Heap<T> {}
impl<T> Clone for Heap<T> {
    fn clone(&self) -> Self {
        *self
    }
}
union Storage<A: Array> {
    inline: ManuallyDrop<MaybeUninit<A>>,
    heap: Heap<A::Item>,
}
impl<A: Array> Storage<A> {
    #[inline]
    fn empty() -> Self {
        // SAFETY: ManuallyDrop<MaybeUninit<A>> admits uninitialized bits. Avoid
        // materializing a constant-sized zero buffer when returning a large array.
        Self {
            inline: unsafe { MaybeUninit::uninit().assume_init() },
        }
    }
    #[inline]
    unsafe fn inline_ptr(&self) -> *const A::Item {
        unsafe { self.inline.as_ptr().cast() }
    }
    #[inline]
    unsafe fn inline_mut(&mut self) -> *mut A::Item {
        unsafe { self.inline.as_mut_ptr().cast() }
    }
}

pub struct SmallVec<A: Array> {
    tag: usize,
    data: Storage<A>,
    _item: PhantomData<A::Item>,
}

// The sole logical owner of all initialized elements, inline or heap.
unsafe impl<A: Array> Send for SmallVec<A> where A::Item: Send {}
unsafe impl<A: Array> Sync for SmallVec<A> where A::Item: Sync {}

impl<A: Array> SmallVec<A> {
    #[inline]
    const fn inline_capacity() -> usize {
        if mem::size_of::<A::Item>() == 0 {
            usize::MAX
        } else {
            A::SIZE
        }
    }
    #[inline]
    pub fn new() -> Self {
        Self {
            tag: 0,
            data: Storage::empty(),
            _item: PhantomData,
        }
    }
    #[inline]
    pub fn with_capacity(n: usize) -> Self {
        let mut v = Self::new();
        v.reserve_exact(n);
        v
    }
    #[inline]
    pub const fn inline_size(&self) -> usize {
        Self::inline_capacity()
    }
    #[inline]
    pub const fn spilled(&self) -> bool {
        self.tag > Self::inline_capacity()
    }
    #[inline]
    pub fn len(&self) -> usize {
        if self.spilled() {
            unsafe { self.data.heap.len }
        } else {
            self.tag
        }
    }
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    #[inline]
    pub fn capacity(&self) -> usize {
        if self.spilled() {
            self.tag
        } else {
            Self::inline_capacity()
        }
    }

    #[inline]
    fn parts(&self) -> (*const A::Item, usize, usize) {
        unsafe {
            if self.spilled() {
                let heap = self.data.heap;
                (heap.ptr.as_ptr(), heap.len, self.tag)
            } else {
                (self.data.inline_ptr(), self.tag, Self::inline_capacity())
            }
        }
    }
    #[inline]
    fn parts_mut(&mut self) -> (*mut A::Item, &mut usize, usize) {
        unsafe {
            if self.spilled() {
                let h = &mut self.data.heap;
                (h.ptr.as_ptr(), &mut h.len, self.tag)
            } else {
                (
                    self.data.inline_mut(),
                    &mut self.tag,
                    Self::inline_capacity(),
                )
            }
        }
    }
    #[inline]
    pub fn as_ptr(&self) -> *const A::Item {
        self.parts().0
    }
    #[inline]
    pub fn as_mut_ptr(&mut self) -> *mut A::Item {
        self.parts_mut().0
    }
    #[inline]
    pub fn as_slice(&self) -> &[A::Item] {
        let (p, n, _) = self.parts();
        unsafe { slice::from_raw_parts(p, n) }
    }
    #[inline]
    pub fn as_mut_slice(&mut self) -> &mut [A::Item] {
        let (p, &mut n, _) = self.parts_mut();
        unsafe { slice::from_raw_parts_mut(p, n) }
    }
    /// Safety: the newly included elements must be initialized; len must fit capacity.
    #[inline]
    pub unsafe fn set_len(&mut self, len: usize) {
        let (_, n, cap) = self.parts_mut();
        debug_assert!(len <= cap);
        *n = len;
    }

    #[inline]
    pub fn push(&mut self, value: A::Item) {
        // The inline and heap paths are independently specialized: a normal
        // append requires only a capacity check and one store.
        unsafe {
            if self.spilled() {
                let h = &mut self.data.heap;
                if h.len == self.tag {
                    self.grow_one();
                }
                let h = &mut self.data.heap;
                h.ptr.as_ptr().add(h.len).write(value);
                h.len += 1;
            } else if self.tag == Self::inline_capacity() {
                self.grow_one();
                let h = &mut self.data.heap;
                h.ptr.as_ptr().add(h.len).write(value);
                h.len += 1;
            } else {
                self.data.inline_mut().add(self.tag).write(value);
                self.tag += 1;
            }
        }
    }
    #[cold]
    fn grow_one(&mut self) {
        let n = self
            .len()
            .checked_add(1)
            .and_then(usize::checked_next_power_of_two)
            .expect("capacity overflow");
        self.grow(n);
    }
    #[cold]
    fn grow(&mut self, new_cap: usize) {
        let len = self.len();
        debug_assert!(new_cap >= len && new_cap > Self::inline_capacity());
        let layout = Layout::array::<A::Item>(new_cap).expect("capacity overflow");
        unsafe {
            let p = if self.spilled() {
                let old = self.data.heap.ptr.as_ptr();
                let old_layout = Layout::array::<A::Item>(self.tag).expect("invalid capacity");
                realloc(old.cast(), old_layout, layout.size()).cast::<A::Item>()
            } else {
                let p = alloc(layout).cast::<A::Item>();
                if !p.is_null() {
                    ptr::copy_nonoverlapping(self.data.inline_ptr(), p, len);
                }
                p
            };
            let Some(p) = NonNull::new(p) else {
                handle_alloc_error(layout)
            };
            self.data.heap = Heap { ptr: p, len };
            self.tag = new_cap;
        }
    }
    #[inline]
    pub fn reserve(&mut self, additional: usize) {
        let (_, &mut len, cap) = self.parts_mut();
        if additional > cap - len {
            let new_cap = len
                .checked_add(additional)
                .and_then(usize::checked_next_power_of_two)
                .expect("capacity overflow");
            self.grow(new_cap);
        }
    }
    #[inline]
    pub fn reserve_exact(&mut self, additional: usize) {
        let (_, &mut len, cap) = self.parts_mut();
        if additional > cap - len {
            self.grow(len.checked_add(additional).expect("capacity overflow"));
        }
    }
    #[inline]
    pub fn pop(&mut self) -> Option<A::Item> {
        let (p, n, _) = self.parts_mut();
        if *n == 0 {
            return None;
        }
        *n -= 1;
        Some(unsafe { p.add(*n).read() })
    }
    #[inline]
    pub fn truncate(&mut self, len: usize) {
        let (p, n, _) = self.parts_mut();
        let old = *n;
        if len < old {
            *n = len;
            if mem::needs_drop::<A::Item>() {
                unsafe { ptr::drop_in_place(slice::from_raw_parts_mut(p.add(len), old - len)) }
            }
        }
    }
    #[inline]
    pub fn clear(&mut self) {
        self.truncate(0);
    }
    #[inline]
    pub fn remove(&mut self, index: usize) -> A::Item {
        let (p, n, _) = self.parts_mut();
        assert!(index < *n);
        unsafe {
            let q = p.add(index);
            let v = q.read();
            *n -= 1;
            ptr::copy(q.add(1), q, *n - index);
            v
        }
    }
    #[inline]
    pub fn swap_remove(&mut self, index: usize) -> A::Item {
        let last = self.len().checked_sub(1).expect("empty SmallVec");
        self.swap(index, last);
        self.pop().unwrap()
    }
    #[inline]
    pub fn insert(&mut self, index: usize, value: A::Item) {
        assert!(index <= self.len());
        self.reserve(1);
        let (p, n, _) = self.parts_mut();
        unsafe {
            let q = p.add(index);
            ptr::copy(q, q.add(1), *n - index);
            q.write(value);
            *n += 1;
        }
    }
    pub fn retain(&mut self, f: impl FnMut(&mut A::Item) -> bool) {
        let (p, n, _) = self.parts_mut();
        unsafe { crate::raw::retain(p, n, f) }
    }
    pub fn retain_mut(&mut self, f: impl FnMut(&mut A::Item) -> bool) {
        self.retain(f);
    }
    pub fn dedup(&mut self)
    where
        A::Item: PartialEq,
    {
        self.dedup_by(|a, b| a == b);
    }
    pub fn dedup_by(&mut self, mut same: impl FnMut(&mut A::Item, &mut A::Item) -> bool) {
        let len = self.len();
        if len <= 1 {
            return;
        }
        let p = self.as_mut_ptr();
        let mut write = 1;
        // All elements remain initialized through the pass, even if the
        // predicate panics. Kept elements are swapped forward in order.
        for read in 1..len {
            unsafe {
                if !same(&mut *p.add(read), &mut *p.add(write - 1)) {
                    if read != write {
                        ptr::swap(p.add(read), p.add(write));
                    }
                    write += 1;
                }
            }
        }
        self.truncate(write);
    }
    pub fn dedup_by_key<K: PartialEq>(&mut self, mut key: impl FnMut(&mut A::Item) -> K) {
        self.dedup_by(|a, b| key(a) == key(b));
    }
    pub fn append<B: Array<Item = A::Item>>(&mut self, other: &mut SmallVec<B>) {
        let count = other.len();
        self.reserve(count);
        let (p, n, _) = self.parts_mut();
        unsafe {
            ptr::copy_nonoverlapping(other.as_ptr(), p.add(*n), count);
            *n += count;
            other.set_len(0);
        }
    }
    #[inline]
    pub fn from_vec(mut v: Vec<A::Item>) -> Self {
        if v.capacity() <= Self::inline_capacity() {
            let len = v.len();
            let mut data = Storage::<A>::empty();
            unsafe {
                v.set_len(0);
                ptr::copy_nonoverlapping(v.as_ptr(), data.inline_mut(), len);
            }
            Self {
                tag: len,
                data,
                _item: PhantomData,
            }
        } else {
            let tag = v.capacity();
            let len = v.len();
            let ptr = NonNull::new(v.as_mut_ptr()).unwrap();
            mem::forget(v);
            Self {
                tag,
                data: Storage {
                    heap: Heap { ptr, len },
                },
                _item: PhantomData,
            }
        }
    }
    #[inline]
    pub fn from_buf(buf: A) -> Self {
        Self {
            tag: A::SIZE,
            data: Storage {
                inline: ManuallyDrop::new(MaybeUninit::new(buf)),
            },
            _item: PhantomData,
        }
    }
    pub fn into_vec(self) -> Vec<A::Item> {
        if self.spilled() {
            let v = ManuallyDrop::new(self);
            unsafe {
                let h = v.data.heap;
                Vec::from_raw_parts(h.ptr.as_ptr(), h.len, v.tag)
            }
        } else {
            self.into_iter().collect()
        }
    }
    pub fn into_boxed_slice(self) -> Box<[A::Item]> {
        self.into_vec().into_boxed_slice()
    }
    pub fn resize_with(&mut self, len: usize, mut f: impl FnMut() -> A::Item) {
        if len < self.len() {
            self.truncate(len);
        } else {
            self.reserve(len - self.len());
            while self.len() < len {
                self.push(f());
            }
        }
    }
    pub fn drain<R: RangeBounds<usize>>(&mut self, range: R) -> Drain<'_, A> {
        let len = self.len();
        let start = match range.start_bound() {
            Bound::Included(&n) => n,
            Bound::Excluded(&n) => n.checked_add(1).expect("Range start out of bounds"),
            Bound::Unbounded => 0,
        };
        let end = match range.end_bound() {
            Bound::Included(&n) => n.checked_add(1).expect("Range end out of bounds"),
            Bound::Excluded(&n) => n,
            Bound::Unbounded => len,
        };
        assert!(start <= end && end <= len);
        // Drain owns the removed range. Truncating without dropping prevents
        // double frees if the drain is forgotten or a destructor panics.
        unsafe { self.set_len(start) };
        Drain {
            vec: NonNull::from(self),
            start,
            front: start,
            end,
            tail_start: end,
            tail_len: len - end,
            _borrow: PhantomData,
        }
    }
}

impl<A: Array> SmallVec<A>
where
    A::Item: Copy,
{
    #[inline]
    pub fn from_slice(values: &[A::Item]) -> Self {
        if values.len() > Self::inline_capacity() {
            Self::from_vec(values.to_vec())
        } else {
            let mut data = Storage::<A>::empty();
            unsafe {
                ptr::copy_nonoverlapping(values.as_ptr(), data.inline_mut(), values.len());
            }
            Self {
                tag: values.len(),
                data,
                _item: PhantomData,
            }
        }
    }
    #[inline]
    pub fn extend_from_slice(&mut self, values: &[A::Item]) {
        self.reserve(values.len());
        let (p, n, _) = self.parts_mut();
        unsafe { ptr::copy_nonoverlapping(values.as_ptr(), p.add(*n), values.len()) };
        *n += values.len();
    }
    #[inline]
    pub fn insert_from_slice(&mut self, index: usize, values: &[A::Item]) {
        assert!(index <= self.len());
        self.reserve(values.len());
        let (p, n, _) = self.parts_mut();
        unsafe {
            let q = p.add(index);
            ptr::copy(q, q.add(values.len()), *n - index);
            ptr::copy_nonoverlapping(values.as_ptr(), q, values.len())
        };
        *n += values.len();
    }
}
impl<A: Array> SmallVec<A>
where
    A::Item: Clone,
{
    pub fn resize(&mut self, len: usize, value: A::Item) {
        if len < self.len() {
            self.truncate(len)
        } else {
            self.extend(core::iter::repeat(value).take(len - self.len()))
        }
    }
    pub fn from_elem(value: A::Item, n: usize) -> Self {
        if n > Self::inline_capacity() {
            Self::from_vec(alloc::vec![value;n])
        } else {
            let mut v = Self::new();
            v.extend(core::iter::repeat(value).take(n));
            v
        }
    }
}

impl<A: Array> Drop for SmallVec<A> {
    fn drop(&mut self) {
        unsafe {
            if self.spilled() {
                let h = self.data.heap;
                drop(Vec::from_raw_parts(h.ptr.as_ptr(), h.len, self.tag));
            } else if mem::needs_drop::<A::Item>() {
                ptr::drop_in_place(slice::from_raw_parts_mut(self.data.inline_mut(), self.tag));
            }
        }
    }
}
impl<A: Array> Default for SmallVec<A> {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}
impl<A: Array> Deref for SmallVec<A> {
    type Target = [A::Item];
    #[inline]
    fn deref(&self) -> &Self::Target {
        self.as_slice()
    }
}
impl<A: Array> DerefMut for SmallVec<A> {
    #[inline]
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.as_mut_slice()
    }
}
impl<A: Array> AsRef<[A::Item]> for SmallVec<A> {
    #[inline]
    fn as_ref(&self) -> &[A::Item] {
        self.as_slice()
    }
}
impl<A: Array> AsMut<[A::Item]> for SmallVec<A> {
    #[inline]
    fn as_mut(&mut self) -> &mut [A::Item] {
        self.as_mut_slice()
    }
}
impl<A: Array> Borrow<[A::Item]> for SmallVec<A> {
    #[inline]
    fn borrow(&self) -> &[A::Item] {
        self.as_slice()
    }
}
impl<A: Array> BorrowMut<[A::Item]> for SmallVec<A> {
    #[inline]
    fn borrow_mut(&mut self) -> &mut [A::Item] {
        self.as_mut_slice()
    }
}
impl<A: Array> Clone for SmallVec<A>
where
    A::Item: Clone,
{
    #[inline]
    fn clone(&self) -> Self {
        Self::from(self.as_slice())
    }
    fn clone_from(&mut self, source: &Self) {
        self.truncate(source.len());
        let (head, tail) = source.split_at(self.len());
        self.clone_from_slice(head);
        self.extend(tail.iter().cloned());
    }
}
impl<A: Array> From<&[A::Item]> for SmallVec<A>
where
    A::Item: Clone,
{
    #[inline]
    fn from(s: &[A::Item]) -> Self {
        s.iter().cloned().collect()
    }
}
impl<A: Array> From<Vec<A::Item>> for SmallVec<A> {
    #[inline]
    fn from(v: Vec<A::Item>) -> Self {
        Self::from_vec(v)
    }
}
impl<A: Array> From<A> for SmallVec<A> {
    #[inline]
    fn from(a: A) -> Self {
        Self::from_buf(a)
    }
}
impl<A: Array> FromIterator<A::Item> for SmallVec<A> {
    #[inline]
    fn from_iter<I: IntoIterator<Item = A::Item>>(it: I) -> Self {
        let mut v = Self::new();
        v.extend(it);
        v
    }
}
impl<A: Array> Extend<A::Item> for SmallVec<A> {
    fn extend<I: IntoIterator<Item = A::Item>>(&mut self, it: I) {
        let mut it = it.into_iter();
        self.reserve(it.size_hint().0);
        // Amortize the storage discriminator and length stores while filling
        // existing capacity, with a guard for iterators that panic.
        struct LenGuard<'a> {
            target: &'a mut usize,
            value: usize,
        }
        impl Drop for LenGuard<'_> {
            fn drop(&mut self) {
                *self.target = self.value;
            }
        }
        {
            let (p, n, cap) = self.parts_mut();
            let value = *n;
            let mut len = LenGuard { target: n, value };
            while len.value < cap {
                let Some(v) = it.next() else {
                    return;
                };
                unsafe {
                    p.add(len.value).write(v);
                }
                len.value += 1;
            }
        }
        for v in it {
            self.push(v);
        }
    }
}
impl<A: Array> fmt::Debug for SmallVec<A>
where
    A::Item: fmt::Debug,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.as_slice().fmt(f)
    }
}
impl<A: Array, B: Array> PartialEq<SmallVec<B>> for SmallVec<A>
where
    A::Item: PartialEq<B::Item>,
{
    #[inline]
    fn eq(&self, o: &SmallVec<B>) -> bool {
        self.as_slice() == o.as_slice()
    }
}
impl<A: Array> Eq for SmallVec<A> where A::Item: Eq {}
impl<A: Array> PartialOrd for SmallVec<A>
where
    A::Item: PartialOrd,
{
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        self.as_slice().partial_cmp(o.as_slice())
    }
}
impl<A: Array> Ord for SmallVec<A>
where
    A::Item: Ord,
{
    fn cmp(&self, o: &Self) -> Ordering {
        self.as_slice().cmp(o.as_slice())
    }
}
impl<A: Array> Hash for SmallVec<A>
where
    A::Item: Hash,
{
    fn hash<H: Hasher>(&self, h: &mut H) {
        self.as_slice().hash(h)
    }
}
impl<'a, A: Array> IntoIterator for &'a SmallVec<A> {
    type Item = &'a A::Item;
    type IntoIter = slice::Iter<'a, A::Item>;
    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}
impl<'a, A: Array> IntoIterator for &'a mut SmallVec<A> {
    type Item = &'a mut A::Item;
    type IntoIter = slice::IterMut<'a, A::Item>;
    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}

pub struct IntoIter<A: Array> {
    data: SmallVec<A>,
    front: usize,
    end: usize,
}
impl<A: Array> IntoIterator for SmallVec<A> {
    type Item = A::Item;
    type IntoIter = IntoIter<A>;
    #[inline]
    fn into_iter(mut self) -> Self::IntoIter {
        let end = self.len();
        unsafe { self.set_len(0) };
        IntoIter {
            data: self,
            front: 0,
            end,
        }
    }
}
impl<A: Array> IntoIter<A> {
    pub fn as_slice(&self) -> &[A::Item] {
        unsafe { slice::from_raw_parts(self.data.as_ptr().add(self.front), self.end - self.front) }
    }
}
impl<A: Array> Iterator for IntoIter<A> {
    type Item = A::Item;
    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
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
impl<A: Array> DoubleEndedIterator for IntoIter<A> {
    #[inline]
    fn next_back(&mut self) -> Option<Self::Item> {
        if self.front == self.end {
            return None;
        }
        self.end -= 1;
        Some(unsafe { self.data.as_ptr().add(self.end).read() })
    }
}
impl<A: Array> ExactSizeIterator for IntoIter<A> {}
impl<A: Array> FusedIterator for IntoIter<A> {}
impl<A: Array> Drop for IntoIter<A> {
    fn drop(&mut self) {
        if mem::needs_drop::<A::Item>() {
            unsafe {
                ptr::drop_in_place(slice::from_raw_parts_mut(
                    self.data.as_mut_ptr().add(self.front),
                    self.end - self.front,
                ))
            }
        }
    }
}

pub struct Drain<'a, A: Array> {
    vec: NonNull<SmallVec<A>>,
    start: usize,
    front: usize,
    end: usize,
    tail_start: usize,
    tail_len: usize,
    _borrow: PhantomData<&'a mut SmallVec<A>>,
}
impl<A: Array> Iterator for Drain<'_, A> {
    type Item = A::Item;
    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        if self.front == self.end {
            return None;
        }
        let i = self.front;
        self.front += 1;
        Some(unsafe { self.vec.as_mut().as_mut_ptr().add(i).read() })
    }
    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        let n = self.end - self.front;
        (n, Some(n))
    }
}
impl<A: Array> DoubleEndedIterator for Drain<'_, A> {
    #[inline]
    fn next_back(&mut self) -> Option<Self::Item> {
        if self.front == self.end {
            return None;
        }
        self.end -= 1;
        Some(unsafe { self.vec.as_mut().as_mut_ptr().add(self.end).read() })
    }
}
impl<A: Array> ExactSizeIterator for Drain<'_, A> {}
impl<A: Array> FusedIterator for Drain<'_, A> {}
impl<A: Array> Drop for Drain<'_, A> {
    fn drop(&mut self) {
        struct Tail<A: Array> {
            vec: NonNull<SmallVec<A>>,
            start: usize,
            from: usize,
            len: usize,
        }
        impl<A: Array> Drop for Tail<A> {
            fn drop(&mut self) {
                unsafe {
                    let v = self.vec.as_mut();
                    let p = v.as_mut_ptr();
                    ptr::copy(p.add(self.from), p.add(self.start), self.len);
                    v.set_len(self.start + self.len);
                }
            }
        }
        let _tail = Tail {
            vec: self.vec,
            start: self.start,
            from: self.tail_start,
            len: self.tail_len,
        };
        if mem::needs_drop::<A::Item>() {
            unsafe {
                let p = self.vec.as_mut().as_mut_ptr();
                ptr::drop_in_place(slice::from_raw_parts_mut(
                    p.add(self.front),
                    self.end - self.front,
                ));
            }
        }
    }
}
