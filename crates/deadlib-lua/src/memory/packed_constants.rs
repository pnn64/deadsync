//! Store a prototype's constant records and their string bytes together.
use super::fallible::{self, VecExt};
use crate::{Error, bytecode::Constant};
use std::{fmt, mem::MaybeUninit, ptr, slice};

#[derive(Default)]
pub(crate) struct PackedConstants {
    storage: Box<[MaybeUninit<Constant>]>,
    count: usize,
    string_bytes: usize,
}

impl PackedConstants {
    pub(crate) fn from_values(values: Box<[Constant]>) -> Self {
        let count = values.len();
        let pointer = Box::into_raw(values) as *mut [MaybeUninit<Constant>];
        // SAFETY: MaybeUninit has the same layout as Constant. The count
        // records the initialized elements whose destructors we now own.
        let storage = unsafe { Box::from_raw(pointer) };
        Self {
            storage,
            count,
            string_bytes: 0,
        }
    }

    fn reserve(&mut self, count: usize, string_bytes: usize) -> Result<(), Error> {
        let needed = count
            .checked_add(string_bytes.div_ceil(size_of::<Constant>()))
            .ok_or_else(Error::memory)?;
        if needed > self.storage.len() {
            let mut storage = fallible::with_capacity(needed)?;
            // SAFETY: each reserved element is MaybeUninit<Constant>.
            unsafe { storage.set_len(needed) };
            let storage = storage.try_into_boxed_slice()?;
            self.clear();
            self.storage = storage;
        } else {
            self.clear();
        }
        Ok(())
    }

    pub(crate) fn try_replace(
        &mut self,
        values: &mut Vec<Constant>,
        strings: &[u8],
    ) -> Result<(), Error> {
        self.reserve(values.len(), strings.len())?;
        self.count = values.len();
        // SAFETY: reserve made room for both ranges in a disjoint allocation.
        // Clearing the vector's length transfers ownership of its elements.
        unsafe {
            self.storage
                .as_mut_ptr()
                .cast::<Constant>()
                .copy_from_nonoverlapping(values.as_ptr(), self.count);
            values.set_len(0);
        }
        self.copy_strings(strings);
        Ok(())
    }

    pub(crate) fn try_replace_one(&mut self, value: Constant, strings: &[u8]) -> Result<(), Error> {
        self.reserve(1, strings.len())?;
        self.storage[0].write(value);
        self.count = 1;
        self.copy_strings(strings);
        Ok(())
    }

    fn copy_strings(&mut self, strings: &[u8]) {
        // SAFETY: callers reserve and initialize the leading constant range.
        // The remaining storage covers these bytes and cannot alias the input.
        unsafe {
            self.storage
                .as_mut_ptr()
                .add(self.count)
                .cast::<u8>()
                .copy_from_nonoverlapping(strings.as_ptr(), strings.len());
        }
        self.string_bytes = strings.len();
    }

    #[inline]
    pub(crate) fn values(&self) -> &[Constant] {
        // SAFETY: count covers exactly the initialized constant records.
        unsafe { slice::from_raw_parts(self.storage.as_ptr().cast(), self.count) }
    }

    #[inline]
    pub(crate) fn strings(&self) -> &[u8] {
        // SAFETY: the initialized string bytes immediately follow the records.
        unsafe {
            slice::from_raw_parts(
                self.storage.as_ptr().add(self.count).cast(),
                self.string_bytes,
            )
        }
    }

    fn clear(&mut self) {
        let count = std::mem::take(&mut self.count);
        self.string_bytes = 0;
        // SAFETY: these initialized constants are exclusively owned here.
        unsafe {
            ptr::drop_in_place(ptr::slice_from_raw_parts_mut(
                self.storage.as_mut_ptr().cast::<Constant>(),
                count,
            ));
        }
    }

    pub(crate) fn heap_bytes(&self) -> usize {
        size_of_val(self.storage.as_ref())
    }

    #[cfg(test)]
    pub(crate) fn values_mut(&mut self) -> &mut [Constant] {
        // SAFETY: only the leading count records are treated as Constants.
        unsafe { slice::from_raw_parts_mut(self.storage.as_mut_ptr().cast(), self.count) }
    }
}

impl Drop for PackedConstants {
    fn drop(&mut self) {
        self.clear();
    }
}

impl Clone for PackedConstants {
    fn clone(&self) -> Self {
        let mut result = Self {
            storage: Box::<[Constant]>::new_uninit_slice(self.storage.len()),
            ..Self::default()
        };
        for value in self.values() {
            result.storage[result.count].write(value.clone());
            result.count += 1;
        }
        result.copy_strings(self.strings());
        result
    }
}

impl fmt::Debug for PackedConstants {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PackedConstants")
            .field("values", &self.values())
            .field("strings", &self.strings())
            .finish()
    }
}

#[cfg(test)]
#[test]
fn replacement_keeps_both_pools_on_failure_and_reuses_the_block() {
    use crate::allocation_probe::probe;

    let mut pool = PackedConstants::default();
    pool.try_replace_one(Constant::PooledString { start: 0, end: 3 }, b"a\0b")
        .unwrap();
    let first = pool.values().as_ptr();
    let mut values = vec![Constant::String(b"owned".to_vec().into_boxed_slice()); 4];
    let (result, stats) = probe(1, || pool.try_replace(&mut values, b""));
    assert!(result.is_err());
    assert_eq!(stats.rejected, 1);
    assert_eq!(values.len(), 4);
    assert_eq!(pool.values()[0].string(pool.strings()), Some(&b"a\0b"[..]));

    let cloned = pool.clone();
    pool.try_replace_one(Constant::String(b"longer".to_vec().into_boxed_slice()), b"")
        .unwrap();
    assert_eq!(pool.values().as_ptr(), first);
    assert_eq!(
        pool.values()[0].string(pool.strings()),
        Some(&b"longer"[..])
    );
    assert_eq!(
        cloned.values()[0].string(cloned.strings()),
        Some(&b"a\0b"[..])
    );
}
