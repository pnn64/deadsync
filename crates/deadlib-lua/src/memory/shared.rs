//! Immutable, explicitly allocated shared ownership, including projected views.
//!
//! The control header remembers the original value's destructor and layout.
//! A projected trait object or field retains that entire original allocation;
//! the final view drops the original value, never just its projected subobject.
use super::{Memory, Release};
use crate::Error;
use std::{
    alloc::Layout,
    ops::Deref,
    ptr::NonNull,
    sync::atomic::{AtomicUsize, Ordering},
};

struct Header {
    references: AtomicUsize,
    memory: Memory,
    layout: Layout,
    offset: usize,
    drop_value: unsafe fn(*mut u8),
}

// Requiring owned, thread-safe originals prevents projection from hiding a
// shorter lifetime or non-Send/Sync owner behind a Send/Sync field or trait.
pub(crate) struct Shared<T: ?Sized + Send + Sync + 'static, const SUFFIX: bool = false> {
    header: NonNull<Header>,
    value: NonNull<T>,
}
// SAFETY: every original allocation and every projected view is Send + Sync.
// Atomic references retain the original value and Memory serializes callbacks.
unsafe impl<T: ?Sized + Send + Sync + 'static, const SUFFIX: bool> Send for Shared<T, SUFFIX> {}
unsafe impl<T: ?Sized + Send + Sync + 'static, const SUFFIX: bool> Sync for Shared<T, SUFFIX> {}

impl<T: Send + Sync + 'static> Shared<T> {
    // Mutation is needed only by malformed-bytecode tests. Always copy into a
    // fresh original allocation: a projected Shared can point at an unrelated
    // static reference, so uniqueness of its header alone permits no mutation.
    #[cfg(test)]
    pub(crate) fn make_mut(this: &mut Self) -> &mut T
    where
        T: Clone,
    {
        Self::replace_mut(this, (**this).clone())
    }

    pub(crate) fn try_new_in(value: T, memory: Memory) -> Result<Self, Error> {
        Self::try_new_inner(value, &[], memory)
    }
}

impl<T: Send + Sync + 'static> Shared<T, true> {
    pub(crate) fn try_new_with_suffix_in(
        value: T,
        suffix: &[u8],
        memory: Memory,
    ) -> Result<Self, Error> {
        Self::try_new_inner(value, suffix, memory)
    }

    pub(crate) fn suffix(&self) -> &[u8] {
        // SAFETY: projection returns a plain Shared, so this handle always
        // owns the original T. Its unpadded allocation ends at the end of
        // the initialized suffix.
        unsafe {
            let header = self.header.as_ref();
            let start = header.offset + size_of::<T>();
            let data = self.header.as_ptr().cast::<u8>().add(start);
            std::slice::from_raw_parts(data, header.layout.size() - start)
        }
    }

    pub(crate) fn get_mut(&mut self) -> Option<&mut T> {
        if !self.is_sole_owner() {
            return None;
        }
        // SAFETY: suffix owners always refer to the unprojected value. The
        // Acquire uniqueness check follows the other owners' Release drops.
        // With no weak references, no new owner can appear through &mut self.
        Some(unsafe { self.value.as_mut() })
    }
}

impl<T: Send + Sync + 'static, const SUFFIX: bool> Shared<T, SUFFIX> {
    #[cfg(test)]
    pub(crate) fn replace_mut(this: &mut Self, value: T) -> &mut T {
        *this = Self::try_new_inner(value, &[], Memory::default()).unwrap();
        // SAFETY: the new block is unprojected and uniquely owned.
        unsafe { this.value.as_mut() }
    }

    #[inline]
    fn try_new_inner(value: T, suffix: &[u8], memory: Memory) -> Result<Self, Error> {
        let (layout, offset) = Layout::new::<Header>()
            .extend(Layout::new::<T>())
            .map_err(|_| Error::memory())?;
        let suffix_offset = layout.size();
        let layout = if SUFFIX {
            layout
                .extend(Layout::array::<u8>(suffix.len()).map_err(|_| Error::memory())?)
                .map_err(|_| Error::memory())?
                .0
        } else {
            layout.pad_to_align()
        };
        let empty = Layout::from_size_align(0, layout.align()).expect("shared alignment");
        // SAFETY: this is a new block with no prior allocation or initialized data.
        let pointer = unsafe { memory.resize(std::ptr::null_mut(), empty, layout) }?;
        let header = NonNull::new(pointer.cast::<Header>()).expect("nonempty shared header");
        // SAFETY: Layout::extend supplies an aligned value offset, including for
        // ZSTs. The successful allocation covers the header and original value.
        let value_pointer = unsafe { NonNull::new_unchecked(pointer.add(offset).cast::<T>()) };
        unsafe fn drop_value<T>(pointer: *mut u8) {
            // SAFETY: Header stores the destructor for the original initialized T.
            unsafe { std::ptr::drop_in_place(pointer.cast::<T>()) };
        }
        // SAFETY: both disjoint parts are aligned and uninitialized. These writes
        // cannot unwind; ownership transfers from the locals into the new block.
        unsafe {
            header.as_ptr().write(Header {
                references: AtomicUsize::new(1),
                memory,
                layout,
                offset,
                drop_value: drop_value::<T>,
            });
            value_pointer.as_ptr().write(value);
            if SUFFIX && !suffix.is_empty() {
                std::ptr::copy_nonoverlapping(
                    suffix.as_ptr(),
                    pointer.add(suffix_offset),
                    suffix.len(),
                );
            }
        }
        Ok(Self {
            header,
            value: value_pointer,
        })
    }
}

impl<T: ?Sized + Send + Sync + 'static, const SUFFIX: bool> Shared<T, SUFFIX> {
    pub(crate) fn ptr_eq(this: &Self, other: &Self) -> bool {
        std::ptr::eq(this.value.as_ptr(), other.value.as_ptr())
    }

    /// Retain the original owner while viewing a field, slice or trait object.
    /// The function's borrowed result cannot outlive its input independently.
    pub(crate) fn project<U: ?Sized + Send + Sync + 'static>(
        self,
        projection: impl FnOnce(&T) -> &U,
    ) -> Shared<U> {
        let value = NonNull::from(projection(&self));
        let header = self.header;
        std::mem::forget(self);
        Shared { header, value }
    }

    pub(crate) fn heap_bytes(&self) -> usize {
        // SAFETY: this owning reference retains the immutable header layout.
        unsafe { self.header.as_ref().layout.size() }
    }

    pub(crate) fn is_sole_owner(&self) -> bool {
        // SAFETY: self retains the header through the atomic load.
        unsafe { self.header.as_ref() }
            .references
            .load(Ordering::Acquire)
            == 1
    }
}

impl<T: ?Sized + Send + Sync + 'static, const SUFFIX: bool> Clone for Shared<T, SUFFIX> {
    fn clone(&self) -> Self {
        // SAFETY: self retains a live control block while increasing its count.
        if unsafe { self.header.as_ref() }
            .references
            .fetch_add(1, Ordering::Relaxed)
            >= isize::MAX as usize
        {
            std::process::abort();
        }
        Self {
            header: self.header,
            value: self.value,
        }
    }
}

impl<T: ?Sized + Send + Sync + 'static, const SUFFIX: bool> Deref for Shared<T, SUFFIX> {
    type Target = T;
    fn deref(&self) -> &T {
        // SAFETY: a projection is borrowed from the retained original owner;
        // shared views cannot move or mutate that owner's storage through &T.
        unsafe { self.value.as_ref() }
    }
}

impl<T: ?Sized + Send + Sync + 'static, const SUFFIX: bool> AsRef<T> for Shared<T, SUFFIX> {
    fn as_ref(&self) -> &T {
        self
    }
}

impl<T: ?Sized + Send + Sync + 'static, const SUFFIX: bool> std::fmt::Debug for Shared<T, SUFFIX> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Shared")
            .field("heap_bytes", &self.heap_bytes())
            .finish_non_exhaustive()
    }
}

impl<T: ?Sized + Send + Sync + 'static, const SUFFIX: bool> Drop for Shared<T, SUFFIX> {
    fn drop(&mut self) {
        // SAFETY: this owner retains the header through the atomic decrement.
        let header = unsafe { self.header.as_ref() };
        if header.references.fetch_sub(1, Ordering::Release) != 1 {
            return;
        }
        std::sync::atomic::fence(Ordering::Acquire);
        let (layout, offset, drop_value) = (header.layout, header.offset, header.drop_value);
        // SAFETY: no other owner remains. Move Memory out before invoking the
        // original destructor so the block and domain are freed even on unwind.
        let memory = unsafe { std::ptr::read(std::ptr::addr_of!((*self.header.as_ptr()).memory)) };
        let allocation = Release {
            pointer: self.header.cast(),
            layout,
            memory,
        };
        // SAFETY: the original T is still initialized at its recorded offset;
        // its exact destructor is independent of this last owner's projected T.
        unsafe { drop_value(allocation.pointer.as_ptr().add(offset)) };
        drop(allocation);
    }
}

/// A shared owner for its original, sized value. The address is recovered
/// from the allocation header instead of occupying a second pointer.
pub(crate) struct SharedOriginal<T: Send + Sync + 'static> {
    header: NonNull<Header>,
    marker: std::marker::PhantomData<Shared<T>>,
}

// SAFETY: this owns a Shared reference to an original Send and Sync value.
unsafe impl<T: Send + Sync + 'static> Send for SharedOriginal<T> {}
unsafe impl<T: Send + Sync + 'static> Sync for SharedOriginal<T> {}

impl<T: Send + Sync + 'static> SharedOriginal<T> {
    pub(crate) fn try_new_in(value: T, memory: Memory) -> Result<Self, Error> {
        let shared = std::mem::ManuallyDrop::new(Shared::try_new_in(value, memory)?);
        Ok(Self {
            header: shared.header,
            marker: std::marker::PhantomData,
        })
    }

    fn pointer(&self) -> NonNull<T> {
        // SAFETY: this reference owns the header and its original T. Neither
        // can move while any SharedOriginal handle is alive.
        unsafe {
            let offset = self.header.as_ref().offset;
            self.header.cast::<u8>().add(offset).cast()
        }
    }

    fn borrowed_shared(&self) -> std::mem::ManuallyDrop<Shared<T>> {
        std::mem::ManuallyDrop::new(Shared {
            header: self.header,
            value: self.pointer(),
        })
    }

    pub(crate) fn heap_bytes(&self) -> usize {
        self.borrowed_shared().heap_bytes()
    }

    pub(crate) fn is_sole_owner(&self) -> bool {
        self.borrowed_shared().is_sole_owner()
    }

    pub(crate) fn get_mut(&mut self) -> Option<&mut T> {
        if !self.is_sole_owner() {
            return None;
        }
        // SAFETY: this is the original value and the only owner. No weak
        // references can create another owner during the exclusive borrow.
        Some(unsafe { self.pointer().as_mut() })
    }
}

impl<T: Send + Sync + 'static> Clone for SharedOriginal<T> {
    fn clone(&self) -> Self {
        let shared = std::mem::ManuallyDrop::new(Shared::clone(&self.borrowed_shared()));
        Self {
            header: shared.header,
            marker: std::marker::PhantomData,
        }
    }
}

impl<T: Send + Sync + 'static> Deref for SharedOriginal<T> {
    type Target = T;

    fn deref(&self) -> &T {
        // SAFETY: this reference owns a count on the initialized T.
        unsafe { self.pointer().as_ref() }
    }
}

impl<T: Send + Sync + 'static> Drop for SharedOriginal<T> {
    fn drop(&mut self) {
        drop(std::mem::ManuallyDrop::into_inner(self.borrowed_shared()));
    }
}

impl<T: Send + Sync + 'static> std::fmt::Debug for SharedOriginal<T> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(&*self.borrowed_shared(), formatter)
    }
}
