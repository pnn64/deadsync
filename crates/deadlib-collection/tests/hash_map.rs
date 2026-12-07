use deadlib_collection::{Equivalent, HashMap, HashSet, hash_map::EntryRef};
use std::{
    cell::Cell,
    hash::{BuildHasherDefault, DefaultHasher, Hash, Hasher},
    panic::{AssertUnwindSafe, catch_unwind},
    rc::Rc,
};

type Standard = BuildHasherDefault<DefaultHasher>;
type Map<K, V> = HashMap<K, V, Standard>;

#[derive(Default)]
struct Collision;
impl Hasher for Collision {
    fn write(&mut self, _: &[u8]) {}
    fn finish(&self) -> u64 {
        u32::MAX as u64 - 2
    }
}

#[derive(Default)]
struct Identity(u64);
impl Hasher for Identity {
    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 = self.0.rotate_left(7) ^ u64::from(byte);
        }
    }
    fn write_u64(&mut self, value: u64) {
        self.0 = value;
    }
    fn finish(&self) -> u64 {
        self.0
    }
}

fn rng(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}

fn exercise<S: Default + std::hash::BuildHasher + Clone>(rounds: usize, key_count: u64) {
    let mut native = HashMap::<u64, u64, S>::with_capacity(3);
    let mut reference =
        hashbrown::HashMap::<u64, u64, S>::with_capacity_and_hasher(3, S::default());
    let mut random = 0x18c9_343a_7d55_923bu64;
    for step in 0..rounds {
        let key = rng(&mut random) % key_count;
        let value = rng(&mut random);
        match value % 13 {
            0..=3 => assert_eq!(native.insert(key, value), reference.insert(key, value)),
            4 => assert_eq!(native.remove(&key), reference.remove(&key)),
            5 => assert_eq!(native.remove_entry(&key), reference.remove_entry(&key)),
            6 => {
                assert_eq!(native.get_key_value(&key), reference.get_key_value(&key));
                assert_eq!(native.contains_key(&key), reference.contains_key(&key));
            }
            7 => {
                let a = native
                    .entry(key)
                    .and_modify(|v| *v ^= value)
                    .or_insert(value);
                let b = reference
                    .entry(key)
                    .and_modify(|v| *v ^= value)
                    .or_insert(value);
                assert_eq!(a, b);
            }
            8 => {
                if let Some(v) = native.get_mut(&key) {
                    *v ^= value;
                }
                if let Some(v) = reference.get_mut(&key) {
                    *v ^= value;
                }
            }
            9 if step % 16 == 0 => {
                let mut a: Vec<_> = native
                    .extract_if(|k, v| {
                        *v = v.wrapping_add(1);
                        k % 7 == 0
                    })
                    .collect();
                let mut b: Vec<_> = reference
                    .extract_if(|k, v| {
                        *v = v.wrapping_add(1);
                        k % 7 == 0
                    })
                    .collect();
                a.sort_unstable();
                b.sort_unstable();
                assert_eq!(a, b);
            }
            10 if step % 16 == 0 => {
                native.retain(|k, v| {
                    *v ^= 1;
                    k % 3 != 0
                });
                reference.retain(|k, v| {
                    *v ^= 1;
                    k % 3 != 0
                });
            }
            11 if step % 16 == 0 => {
                native.reserve_index(native.len() * 2);
                native.reserve(80);
                reference.reserve(80);
                let cloned = native.clone();
                assert_eq!(native, cloned);
                assert_eq!(cloned.into_iter().count(), native.len());
            }
            12 if step % 512 == 0 => {
                native.clear();
                reference.clear();
            }
            _ => assert_eq!(native.get(&key), reference.get(&key)),
        }
        assert_eq!(native.len(), reference.len());
        if step % 23 == 0 {
            for (k, v) in &reference {
                assert_eq!(native.get(k), Some(v), "step {step}, key {k}");
            }
            assert_eq!(native.iter().len(), reference.len());
        }
    }
    let mut expected: Vec<_> = reference.into_iter().collect();
    expected.sort_unstable_by_key(|(k, _)| *k);
    assert_eq!(
        native.into_sorted_by_key(|k, _| *k).collect::<Vec<_>>(),
        expected
    );
}

#[test]
fn randomized_operations_match_hashbrown() {
    exercise::<Standard>(120_000, 4096);
    exercise::<BuildHasherDefault<Identity>>(30_000, 1024);
}

#[test]
fn all_keys_colliding_survive_wraparound_growth_and_removal() {
    exercise::<BuildHasherDefault<Collision>>(12_000, 128);
    let mut map = HashMap::<u64, u64, BuildHasherDefault<Collision>>::new();
    for k in 0..512 {
        assert_eq!(map.insert(k, k * 3), None);
    }
    for k in (0..512).step_by(2) {
        assert_eq!(map.remove(&k), Some(k * 3));
        assert_eq!(map.get(&k), None);
    }
    for k in (1..512).step_by(2) {
        assert_eq!(map.get(&k), Some(&(k * 3)));
    }
    for k in (0..512).rev() {
        map.insert(k, k * 7);
    }
    for k in 0..512 {
        assert_eq!(map.get(&k), Some(&(k * 7)));
    }
}

#[derive(Debug, Hash, PartialEq, Eq, Clone)]
struct Owned(String, String);
#[derive(Hash)]
struct Query<'a>(&'a str, &'a str);
impl Equivalent<Owned> for Query<'_> {
    fn equivalent(&self, key: &Owned) -> bool {
        self.0 == key.0 && self.1 == key.1
    }
}
impl hashbrown::Equivalent<Owned> for Query<'_> {
    fn equivalent(&self, key: &Owned) -> bool {
        self.0 == key.0 && self.1 == key.1
    }
}

#[test]
fn composite_borrowed_lookup_and_entry() {
    let mut native = Map::new();
    let mut reference =
        hashbrown::HashMap::<Owned, u32, Standard>::with_hasher(Standard::default());
    for i in 0..512u32 {
        let key = Owned(format!("{i:016x}"), "shared-key".to_owned());
        native.insert(key.clone(), i);
        reference.insert(key, i);
    }
    let query = Query("00000000000000ad", "shared-key");
    assert_eq!(native.get(&query), reference.get(&query));
    assert_eq!(
        native.get_key_value(&query),
        reference.get_key_value(&query)
    );
    assert_eq!(native.get_mut(&query), reference.get_mut(&query));
    match native.entry_ref(&query) {
        EntryRef::Occupied(mut e) => {
            assert_eq!(e.insert(999), 173);
        }
        EntryRef::Vacant(_) => panic!("existing key"),
    }
    assert_eq!(native.remove(&query), Some(999));
    match native.entry_ref(&query) {
        EntryRef::Occupied(_) => panic!("missing key"),
        EntryRef::Vacant(e) => {
            e.insert_with_key(Owned(query.0.into(), query.1.into()), 777);
        }
    }
    assert_eq!(native.get(&query), Some(&777));

    let mut strings = Map::<String, u32>::new();
    match strings.entry_ref("borrowed") {
        EntryRef::Occupied(_) => panic!("missing key"),
        EntryRef::Vacant(e) => {
            e.insert(42);
        }
    }
    assert_eq!(strings["borrowed"], 42);
    assert_eq!(strings.get("borrowed"), Some(&42));
}

#[test]
fn set_constructs_owned_key_only_on_missing_probe() {
    let mut set = HashSet::<String, Standard>::with_capacity(64);
    assert!(set.insert_ref("texture", str::to_owned));
    assert!(!set.insert_ref("texture", |_| panic!("hit must not allocate")));
    assert_eq!(
        set.get_or_insert_with("texture", |_| panic!("hit")),
        "texture"
    );
    assert_eq!(set.get_or_insert_with("other", str::to_owned), "other");
    assert!(!set.insert("texture".into()));
    assert!(set.contains("other"));
    assert!(set.remove("other"));
    assert!(!set.remove("other"));
    assert_eq!(set.len(), 1);
    assert_eq!(
        set.iter().map(String::as_str).collect::<Vec<_>>(),
        ["texture"]
    );
    assert!(
        catch_unwind(AssertUnwindSafe(|| {
            set.insert_ref("missing", |_| panic!("constructor"));
        }))
        .is_err()
    );
    assert!(set.contains("texture"));
    assert!(!set.contains("missing"));
}

#[test]
fn extract_if_is_lazy_and_leaves_unvisited_entries_on_drop() {
    let mut map: Map<u32, u32> = (0..100).map(|k| (k, k)).collect();
    let mut extracted = map.extract_if(|_, v| {
        *v += 1;
        true
    });
    let first = extracted.next().unwrap();
    assert_eq!(first.1, first.0 + 1);
    drop(extracted);
    assert_eq!(map.len(), 99);
    assert!(!map.contains_key(&first.0));
    for (k, v) in &map {
        assert_eq!(k, v);
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        let _ = map
            .extract_if(|_, v| {
                *v += 1;
                panic!("predicate")
            })
            .next();
    }));
    assert!(result.is_err());
    assert_eq!(map.len(), 99);
    for (k, v) in &map {
        assert!(*v == *k || *v == *k + 1);
    }
    assert_eq!(map.remove(&first.0), None);
}

struct DropValue {
    drops: Rc<Cell<usize>>,
    panic: bool,
}
impl Drop for DropValue {
    fn drop(&mut self) {
        self.drops.set(self.drops.get() + 1);
        assert!(!self.panic, "value destructor");
    }
}

#[test]
fn clear_and_partial_consumption_drop_exactly_once_even_after_panic() {
    let drops = Rc::new(Cell::new(0));
    let mut map = Map::new();
    for k in 0..128 {
        map.insert(
            k,
            DropValue {
                drops: drops.clone(),
                panic: k == 43,
            },
        );
    }
    let result = catch_unwind(AssertUnwindSafe(|| map.clear()));
    assert!(result.is_err());
    assert!(map.is_empty());
    assert_eq!(drops.get(), 128);
    for k in 0..256 {
        map.insert(
            k,
            DropValue {
                drops: drops.clone(),
                panic: false,
            },
        );
    }
    drop(map.remove(&17));
    let mut iter = map.into_iter();
    drop(iter.next());
    drop(iter);
    assert_eq!(drops.get(), 384);
}

#[test]
fn large_dense_sort_and_zero_sized_keys_and_values() {
    let mut map = Map::with_capacity(100_000);
    for n in (0..100_000u32).rev() {
        map.insert(n, n.wrapping_mul(19));
    }
    assert_eq!(map.len(), 100_000);
    assert!(map.capacity() >= map.len());
    for (n, (k, v)) in map.into_sorted_by_key(|k, _| *k).enumerate() {
        assert_eq!(k, n as u32);
        assert_eq!(v, k.wrapping_mul(19));
    }
    let mut zst = Map::new();
    assert_eq!(zst.insert((), ()), None);
    assert_eq!(zst.insert((), ()), Some(()));
    assert_eq!(zst.remove(&()), Some(()));
    assert!(zst.is_empty());
}
