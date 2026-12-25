use deadsync_core::input::MAX_COLS;
use std::fmt::{self, Debug, Formatter};
use std::mem::MaybeUninit;
use std::ops::Deref;

/// Values for the lanes a field actually has.
///
/// `MAX_COLS` covers twenty lanes while a field usually has four, and some lane
/// values take hundreds of bytes. Filling the storage in place keeps the unused
/// lanes out of every frame.
#[derive(Clone, Copy)]
pub(crate) struct Lanes<T: Copy> {
    len: usize,
    slots: [MaybeUninit<T>; MAX_COLS],
}

impl<T: Copy> Lanes<T> {
    #[inline(always)]
    pub(crate) const fn empty() -> Self {
        Self {
            len: 0,
            slots: [const { MaybeUninit::uninit() }; MAX_COLS],
        }
    }

    /// Replace the contents with one sample for each of the first `count` lanes.
    #[inline(always)]
    pub(crate) fn fill(&mut self, count: usize, mut sample: impl FnMut(usize) -> T) {
        self.len = 0;
        for (lane, slot) in self.slots[..count].iter_mut().enumerate() {
            slot.write(sample(lane));
        }
        self.len = count;
    }
}

impl<T: Copy> Deref for Lanes<T> {
    type Target = [T];

    #[inline(always)]
    fn deref(&self) -> &[T] {
        // SAFETY: `fill` is the only writer of `len`, and sets it after
        // initializing every slot below it.
        unsafe { self.slots[..self.len].assume_init_ref() }
    }
}

impl<T: Copy + Debug> Debug for Lanes<T> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

/// Fixtures build every lane up front and then adjust single lanes.
#[cfg(test)]
impl<T: Copy> From<[T; MAX_COLS]> for Lanes<T> {
    fn from(values: [T; MAX_COLS]) -> Self {
        Self {
            len: MAX_COLS,
            slots: values.map(MaybeUninit::new),
        }
    }
}

#[cfg(test)]
impl<T: Copy> std::ops::DerefMut for Lanes<T> {
    fn deref_mut(&mut self) -> &mut [T] {
        // SAFETY: every slot below `len` is initialized; see `deref`.
        unsafe { self.slots[..self.len].assume_init_mut() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_replaces_the_active_lanes() {
        let mut lanes = Lanes::empty();
        assert!(lanes.is_empty());
        lanes.fill(4, |lane| lane * 10);
        assert_eq!(*lanes, [0, 10, 20, 30]);
        lanes.fill(2, |lane| lane + 1);
        assert_eq!(*lanes, [1, 2]);
        lanes.fill(MAX_COLS, |lane| lane);
        assert_eq!(lanes.len(), MAX_COLS);
        assert_eq!(lanes[MAX_COLS - 1], MAX_COLS - 1);
        assert_eq!(
            format!("{:?}", Lanes::from([7_u8; MAX_COLS])),
            format!("{:?}", [7_u8; MAX_COLS])
        );
    }
}
