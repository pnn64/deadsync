use deadlib_collection::{ArrayVec, SmallVec, smallvec};
use std::{
    mem,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

fn rng(s: &mut u64) -> usize {
    *s ^= *s << 13;
    *s ^= *s >> 7;
    *s ^= *s << 17;
    *s as usize
}

#[test]
fn layouts_match_the_previous_collections() {
    macro_rules! compare {
        ($ours:ty, $old:ty) => {
            assert_eq!(mem::size_of::<$ours>(), mem::size_of::<$old>());
            assert_eq!(mem::align_of::<$ours>(), mem::align_of::<$old>());
        };
    }
    compare!(SmallVec<[u8; 64]>, smallvec::SmallVec<[u8; 64]>);
    compare!(SmallVec<[u64; 0]>, smallvec::SmallVec<[u64; 0]>);
    compare!(SmallVec<[u64; 8]>, smallvec::SmallVec<[u64; 8]>);
    compare!(SmallVec<[Arc<str>; 4]>, smallvec::SmallVec<[Arc<str>; 4]>);
    compare!(ArrayVec<u64, 64>, arrayvec::ArrayVec<u64, 64>);
    compare!(ArrayVec<[u8;16],64>, arrayvec::ArrayVec<[u8;16],64>);
}

fn small_operations<const N: usize>() {
    let mut reference = smallvec::SmallVec::<[u32; N]>::new();
    let mut candidate = SmallVec::<[u32; N]>::new();
    let mut state = 0x3791_8572_42ab_cd01;
    for _ in 0..10_000 {
        let n = rng(&mut state);
        match n % 17 {
            0 | 1 => {
                reference.push(n as u32);
                candidate.push(n as u32);
            }
            2 => assert_eq!(reference.pop(), candidate.pop()),
            3 => {
                let index = n % (reference.len() + 1);
                reference.insert(index, 19);
                candidate.insert(index, 19);
            }
            4 if !reference.is_empty() => {
                let i = n % reference.len();
                assert_eq!(reference.remove(i), candidate.remove(i));
            }
            5 if !reference.is_empty() => {
                let i = n % reference.len();
                assert_eq!(reference.swap_remove(i), candidate.swap_remove(i));
            }
            6 => {
                let l = n % 32;
                reference.reserve(l);
                candidate.reserve(l);
            }
            7 => {
                let l = n % 32;
                reference.reserve_exact(l);
                candidate.reserve_exact(l);
            }
            8 => {
                reference.extend_from_slice(&[1, 2, 3, 4, 5]);
                candidate.extend_from_slice(&[1, 2, 3, 4, 5]);
            }
            9 => {
                reference.retain(|x| *x % 3 != 0);
                candidate.retain(|x| *x % 3 != 0);
            }
            10 => {
                let l = n % 32;
                reference.resize(l, 23);
                candidate.resize(l, 23);
            }
            11 => {
                let l = n % 32;
                reference.truncate(l);
                candidate.truncate(l);
            }
            12 => {
                let l = reference.len();
                let start = n % (l + 1);
                let end = start + (n / 19) % (l - start + 1);
                let a: Vec<_> = reference.drain(start..end).collect();
                let b: Vec<_> = candidate.drain(start..end).collect();
                assert_eq!(a, b);
            }
            13 => {
                reference.clear();
                candidate.clear();
            }
            14 => {
                reference.dedup();
                candidate.dedup();
            }
            15 => {
                reference.dedup_by_key(|x| *x % 5);
                candidate.dedup_by_key(|x| *x % 5);
            }
            _ => {
                let a = reference.clone();
                let b = candidate.clone();
                assert_eq!(a.as_slice(), b.as_slice());
                assert_eq!(a.capacity(), b.capacity());
            }
        }
        assert_eq!(reference.as_slice(), candidate.as_slice());
        assert_eq!(reference.capacity(), candidate.capacity());
        assert_eq!(reference.spilled(), candidate.spilled());
    }
    assert_eq!(reference.into_vec(), candidate.into_vec());
}

#[test]
fn small_vector_randomized_parity() {
    small_operations::<0>();
    small_operations::<1>();
    small_operations::<8>();
    small_operations::<64>();
}

#[test]
fn fixed_capacity_parity() {
    let mut a = arrayvec::ArrayVec::<u32, 16>::new();
    let mut b = ArrayVec::<u32, 16>::new();
    let mut state = 0x1324_5678_9876_5432;
    for _ in 0..10_000 {
        let n = rng(&mut state);
        match n % 7 {
            0 | 1 => assert_eq!(
                a.try_push(n as u32).err().map(|e| e.element()),
                b.try_push(n as u32).err().map(|e| e.element())
            ),
            2 => assert_eq!(a.pop(), b.pop()),
            3 if !a.is_empty() => {
                let i = n % a.len();
                assert_eq!(a.remove(i), b.remove(i));
            }
            4 if !a.is_empty() => {
                let i = n % a.len();
                assert_eq!(a.swap_remove(i), b.swap_remove(i));
            }
            5 => {
                a.retain(|x| *x % 2 == 0);
                b.retain(|x| *x % 2 == 0);
            }
            _ => {
                a.clear();
                b.clear();
            }
        }
        assert_eq!(a.as_slice(), b.as_slice());
        assert_eq!(a.remaining_capacity(), b.remaining_capacity());
    }
    assert_eq!(
        a.into_iter().collect::<Vec<_>>(),
        b.into_iter().collect::<Vec<_>>()
    );
}

#[test]
fn macro_and_zero_sized_values_match() {
    let a: smallvec::SmallVec<[String; 2]> =
        smallvec::smallvec![String::from("a"), String::from("b"), String::from("c")];
    let b: SmallVec<[String; 2]> =
        smallvec![String::from("a"), String::from("b"), String::from("c")];
    assert_eq!(a.as_slice(), b.as_slice());
    assert_eq!(a.capacity(), b.capacity());
    let a: smallvec::SmallVec<[(); 0]> = smallvec::smallvec![();1000];
    let b: SmallVec<[(); 0]> = smallvec![();1000];
    assert_eq!(a.len(), b.len());
    assert_eq!(a.capacity(), b.capacity());
    assert!(!b.spilled());
}

#[test]
fn repeated_elements_and_dedup_match() {
    for n in [0, 1, 4, 8, 9, 64] {
        let value = Arc::new(String::from("shared"));
        let reference = smallvec::SmallVec::<[Arc<String>; 8]>::from_elem(value.clone(), n);
        assert_eq!(Arc::strong_count(&value), n + 1);
        let candidate = SmallVec::<[Arc<String>; 8]>::from_elem(value.clone(), n);
        assert_eq!(Arc::strong_count(&value), 2 * n + 1);
        assert_eq!(reference.as_slice(), candidate.as_slice());
        assert_eq!(reference.capacity(), candidate.capacity());
    }
    let mut reference = smallvec::SmallVec::<[i32; 4]>::from_slice(&[1, 1, 2, 2, 3, 3, 4, 5]);
    let mut candidate = SmallVec::<[i32; 4]>::from_slice(&reference);
    let same = |a: &mut i32, b: &mut i32| {
        if *a == *b {
            *b += 10;
            true
        } else {
            false
        }
    };
    reference.dedup_by(same);
    candidate.dedup_by(same);
    assert_eq!(reference.as_slice(), candidate.as_slice());
}

struct Item(usize, Arc<AtomicUsize>);
impl Drop for Item {
    fn drop(&mut self) {
        self.1.fetch_add(1, Ordering::Relaxed);
    }
}

#[test]
fn drop_drain_and_panic_safety() {
    let drops = Arc::new(AtomicUsize::new(0));
    let mut v = SmallVec::<[Item; 2]>::new();
    for i in 0..10 {
        v.push(Item(i, drops.clone()));
    }
    {
        let mut drain = v.drain(2..7);
        assert_eq!(drain.next().unwrap().0, 2);
        assert_eq!(drain.next_back().unwrap().0, 6);
    }
    assert_eq!(drops.load(Ordering::Relaxed), 5);
    assert_eq!(v.iter().map(|x| x.0).collect::<Vec<_>>(), [0, 1, 7, 8, 9]);
    let caught = catch_unwind(AssertUnwindSafe(|| {
        v.retain(|x| {
            if x.0 == 7 {
                panic!("predicate")
            }
            x.0 != 0
        })
    }));
    assert!(caught.is_err());
    assert_eq!(v.iter().map(|x| x.0).collect::<Vec<_>>(), [1, 7, 8, 9]);
    let mut iter = v.into_iter();
    assert_eq!(iter.next().unwrap().0, 1);
    drop(iter);
    assert_eq!(drops.load(Ordering::Relaxed), 10);
    let mut fixed = ArrayVec::<Item, 8>::new();
    for i in 0..8 {
        fixed.push(Item(i, drops.clone()));
    }
    let caught = catch_unwind(AssertUnwindSafe(|| {
        fixed.retain(|x| {
            if x.0 == 3 {
                panic!("predicate")
            }
            x.0 % 2 == 0
        })
    }));
    assert!(caught.is_err());
    assert_eq!(
        fixed.iter().map(|x| x.0).collect::<Vec<_>>(),
        [0, 2, 3, 4, 5, 6, 7]
    );
    drop(fixed);
    assert_eq!(drops.load(Ordering::Relaxed), 18);
}
