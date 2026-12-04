//! Owned parser text with allocation-free storage for short tokens.
use super::fallible::{self, SliceExt, VecExt};
use crate::Error;
use std::{fmt, ops::Deref, ptr, ptr::NonNull, slice};

const INLINE: usize = size_of::<usize>() - 1;

pub(crate) struct Text(Data);
const _: () = assert!(size_of::<Text>() == size_of::<Box<[u8]>>());
enum Data {
    Inline { bytes: [u8; INLINE], len: u8 },
    Heap(Box<[u8]>),
}
impl Default for Text {
    fn default() -> Self {
        Self(Data::Inline {
            bytes: [0; INLINE],
            len: 0,
        })
    }
}
impl Text {
    pub(crate) const INLINE_CAPACITY: usize = INLINE;

    pub(crate) fn new(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() <= INLINE {
            let mut value = [0; INLINE];
            value[..bytes.len()].copy_from_slice(bytes);
            Ok(Self(Data::Inline {
                bytes: value,
                len: bytes.len() as u8,
            }))
        } else {
            Ok(Self(Data::Heap(bytes.try_boxed()?)))
        }
    }
    pub(crate) fn heap_bytes(&self) -> usize {
        match &self.0 {
            Data::Inline { .. } => 0,
            Data::Heap(bytes) => bytes.len(),
        }
    }
}
impl From<Box<[u8]>> for Text {
    fn from(bytes: Box<[u8]>) -> Self {
        Self(Data::Heap(bytes))
    }
}
impl Deref for Text {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        match &self.0 {
            Data::Inline { bytes, len } => &bytes[..usize::from(*len)],
            Data::Heap(bytes) => bytes,
        }
    }
}
impl AsRef<[u8]> for Text {
    fn as_ref(&self) -> &[u8] {
        self
    }
}
impl fmt::Debug for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_ref(), f)
    }
}

/// A pointer-sized owner for immutable bytecode strings. Storing the length
/// with the bytes keeps every numeric and pooled constant record small.
pub(crate) struct OwnedBytes(NonNull<u8>);

// SAFETY: the owner keeps an immutable byte allocation alive and can release
// it on any thread. Access through a shared reference is read-only.
unsafe impl Send for OwnedBytes {}
unsafe impl Sync for OwnedBytes {}

impl OwnedBytes {
    const HEADER: usize = size_of::<usize>();

    pub(crate) fn allocation_size(len: usize) -> Option<usize> {
        Self::HEADER.checked_add(len)
    }

    pub(crate) fn try_new(bytes: &[u8]) -> Result<Self, Error> {
        let size = Self::allocation_size(bytes.len()).ok_or_else(Error::memory)?;
        let mut storage = fallible::with_capacity(size)?;
        storage.extend_from_slice(&bytes.len().to_ne_bytes());
        storage.extend_from_slice(bytes);
        Ok(Self::from_block(storage.try_into_boxed_slice()?))
    }

    fn from_block(storage: Box<[u8]>) -> Self {
        Self(NonNull::new(Box::into_raw(storage).cast()).expect("non-null string allocation"))
    }

    pub(crate) fn heap_bytes(&self) -> usize {
        // SAFETY: the leading length is initialized for the owner's lifetime.
        // A byte array can read it even when the allocation has byte alignment.
        let length = unsafe { self.0.as_ptr().cast::<[u8; Self::HEADER]>().read() };
        Self::HEADER + usize::from_ne_bytes(length)
    }
}

impl Deref for OwnedBytes {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        // SAFETY: the immutable payload immediately follows its length and
        // shares this borrow of the owner.
        unsafe {
            slice::from_raw_parts(
                self.0.as_ptr().add(Self::HEADER),
                self.heap_bytes() - Self::HEADER,
            )
        }
    }
}

impl AsRef<[u8]> for OwnedBytes {
    fn as_ref(&self) -> &[u8] {
        self
    }
}

impl Clone for OwnedBytes {
    fn clone(&self) -> Self {
        // SAFETY: the complete allocation contains initialized bytes.
        let block = unsafe { slice::from_raw_parts(self.0.as_ptr(), self.heap_bytes()) };
        Self::from_block(block.into())
    }
}

impl PartialEq for OwnedBytes {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl Eq for OwnedBytes {}

impl fmt::Debug for OwnedBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_ref(), f)
    }
}

impl Drop for OwnedBytes {
    fn drop(&mut self) {
        let block = ptr::slice_from_raw_parts_mut(self.0.as_ptr(), self.heap_bytes());
        // SAFETY: from_block transferred this exact boxed slice to us.
        unsafe { drop(Box::from_raw(block)) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owned_bytes_clone_keeps_the_payload_after_drop() {
        for bytes in [b"".as_slice(), b"a\0\xffb", &[b'x'; 513]] {
            let original = OwnedBytes::try_new(bytes).unwrap();
            let cloned = original.clone();
            assert_eq!(cloned, original);
            assert_eq!(cloned.heap_bytes(), size_of::<usize>() + bytes.len());
            drop(original);
            assert_eq!(cloned.as_ref(), bytes);
        }
    }

    #[test]
    fn both_storage_forms_preserve_bytes_and_existing_debug_output() {
        for bytes in [
            b"".as_slice(),
            b"a\0name\xff",
            b"abcdefgh",
            b"abcdefghijklmno",
            b"abcdefghijklmnop",
        ] {
            let text = Text::new(bytes).unwrap();
            assert_eq!(text.as_ref(), bytes);
            assert_eq!(format!("{text:?}"), format!("{:?}", bytes));
            assert_eq!(
                text.heap_bytes(),
                if bytes.len() <= INLINE {
                    0
                } else {
                    bytes.len()
                }
            );
        }
    }
}
