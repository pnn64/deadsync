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

    fn storage_len(count: usize, string_bytes: usize) -> Result<usize, Error> {
        count
            .checked_add(string_bytes.div_ceil(size_of::<Constant>()))
            .ok_or_else(Error::memory)
    }

    fn reserve(&mut self, count: usize, string_bytes: usize) -> Result<(), Error> {
        let needed = Self::storage_len(count, string_bytes)?;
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

    /// Reuse a compiler vector whose workspace can be released at publication.
    pub(crate) fn try_take_values<const ALLOW_SPARE: bool>(
        &mut self,
        values: &mut Vec<Constant>,
        strings: &[u8],
    ) -> Result<bool, Error> {
        let needed = Self::storage_len(values.len(), strings.len())?;
        let limit = if ALLOW_SPARE {
            needed.saturating_add(needed / 2)
        } else {
            needed
        };
        if self.storage.len() >= needed || values.capacity() > limit || super::compilation::active()
        {
            return Ok(false);
        }
        values
            .try_reserve_exact(needed - values.len())
            .map_err(|_| Error::memory())?;
        if values.capacity() > limit {
            return Ok(false);
        }
        let (pointer, count, capacity) = std::mem::take(values).into_raw_parts();
        self.clear();
        // SAFETY: MaybeUninit has the same layout as Constant. The box owns
        // the vector's complete allocation, including its uninitialized tail.
        // Only the first count elements are dropped as constants.
        self.storage =
            unsafe { Box::from_raw(ptr::slice_from_raw_parts_mut(pointer.cast(), capacity)) };
        self.count = count;
        self.copy_strings(strings);
        Ok(true)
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
        if count != 0 {
            self.drop_values(count);
        }
    }

    #[cold]
    #[inline(never)]
    fn drop_values(&mut self, count: usize) {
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
fn taking_values_preserves_both_pools_on_failure_and_moves_the_allocation() {
    use crate::allocation_probe::probe;

    let mut pool = PackedConstants::from_values(Box::new([Constant::Boolean(true)]));
    let mut values = Vec::with_capacity(2);
    values.push(Constant::try_string(b"owned").unwrap());
    values.push(Constant::PooledString { start: 0, end: 3 });
    let (result, stats) = probe(1, || pool.try_take_values::<false>(&mut values, b"a\0b"));
    assert!(result.is_err());
    assert_eq!(stats.rejected, 1);
    assert!(matches!(pool.values(), [Constant::Boolean(true)]));
    assert_eq!(values.len(), 2);

    values.try_reserve_exact(1).unwrap();
    let pointer = values.as_ptr();
    let (result, stats) = probe(1, || pool.try_take_values::<false>(&mut values, b"a\0b"));
    assert!(result.unwrap());
    assert_eq!(stats.rejected, 0);
    assert_eq!(values.capacity(), 0);
    assert_eq!(pool.values().as_ptr(), pointer);
    assert_eq!(pool.values()[0].string(pool.strings()), Some(&b"owned"[..]));
    assert_eq!(pool.values()[1].string(pool.strings()), Some(&b"a\0b"[..]));
}

#[cfg(test)]
#[test]
fn replacement_keeps_both_pools_on_failure_and_reuses_the_block() {
    use crate::allocation_probe::probe;

    let mut pool = PackedConstants::default();
    pool.try_replace_one(Constant::PooledString { start: 0, end: 3 }, b"a\0b")
        .unwrap();
    let first = pool.values().as_ptr();
    let mut values = vec![Constant::try_string(b"owned").unwrap(); 4];
    let (result, stats) = probe(1, || pool.try_replace(&mut values, b""));
    assert!(result.is_err());
    assert_eq!(stats.rejected, 1);
    assert_eq!(values.len(), 4);
    assert_eq!(pool.values()[0].string(pool.strings()), Some(&b"a\0b"[..]));

    let cloned = pool.clone();
    pool.try_replace_one(Constant::try_string(b"longer").unwrap(), b"")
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

#[cfg(test)]
#[test]
fn transfer_keeps_a_bounded_unused_constant_tail() {
    let mut constants = Vec::with_capacity(12);
    constants.extend((0..8).map(|value| Constant::Number(f64::from(value))));
    let pointer = constants.as_ptr();
    let mut packed = PackedConstants::default();
    assert!(
        !packed
            .try_take_values::<false>(&mut constants, b"")
            .unwrap()
    );
    assert!(packed.try_take_values::<true>(&mut constants, b"").unwrap());
    assert_eq!(packed.values().as_ptr(), pointer);
    assert_eq!(packed.values().len(), 8);
    assert!(matches!(packed.values()[7], Constant::Number(7.0)));
}
