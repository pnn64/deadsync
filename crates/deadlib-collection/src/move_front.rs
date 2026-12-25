use alloc::vec::Vec;
use core::ptr;

/// Moves the first `count` elements of `source` to the end of `target`.
///
/// `target.extend(source.drain(..count))` gives the same result, but copies one
/// element per call. This copies each side as one block.
///
/// # Panics
///
/// Panics if `source` has fewer than `count` elements.
#[inline]
pub fn move_front<T>(source: &mut Vec<T>, count: usize, target: &mut Vec<T>) {
    let rest = source
        .len()
        .checked_sub(count)
        .expect("the front must fit the source");
    target.reserve(count);
    let start = target.len();
    // SAFETY: `count <= source.len()`, `target` has room for `count` more
    // elements, and two exclusive borrows cannot overlap. Nothing in between can
    // panic, and each element ends up owned by exactly one vector.
    unsafe {
        source.set_len(0);
        ptr::copy_nonoverlapping(source.as_ptr(), target.as_mut_ptr().add(start), count);
        target.set_len(start + count);
        ptr::copy(source.as_ptr().add(count), source.as_mut_ptr(), rest);
        source.set_len(rest);
    }
}

#[cfg(test)]
mod tests {
    use super::move_front;
    use alloc::{rc::Rc, vec::Vec};

    #[test]
    fn matches_extending_from_a_drain() {
        for len in 0..9 {
            for count in 0..=len {
                let mut source: Vec<_> = (0..len).map(|i| Rc::new([i; 40])).collect();
                let all = source.clone();
                let mut expected = source.clone();
                let mut target = Vec::from([Rc::new([99; 40])]);
                let mut expected_target = target.clone();
                expected_target.extend(expected.drain(..count));

                move_front(&mut source, count, &mut target);
                assert_eq!(source, expected);
                assert_eq!(target, expected_target);

                drop((source, expected, target, expected_target));
                assert!(all.iter().all(|item| Rc::strong_count(item) == 1));
            }
        }
    }

    #[test]
    fn moves_zero_sized_elements() {
        let mut source = Vec::from([(); 5]);
        let mut target = Vec::from([(); 2]);
        move_front(&mut source, 3, &mut target);
        assert_eq!((source.len(), target.len()), (2, 5));
    }

    #[test]
    #[should_panic(expected = "the front must fit the source")]
    fn rejects_a_front_longer_than_the_source() {
        move_front(&mut Vec::from([1, 2]), 3, &mut Vec::new());
    }
}
