# deadlib-collection

The inline and dense collections used by DeadSync, with no runtime dependencies.

- `SmallVec<[T; N]>` keeps up to `N` values inline and grows into heap storage when necessary. Its length, capacity, and spill policies match the former union-backed `smallvec` configuration.
- `ArrayVec<T, N>` keeps a fixed-size inline buffer with a 32-bit length. `try_push` and `try_extend_from_slice` report capacity errors without writing beyond the buffer.

- `HashMap<K, V, S>` and `HashSet<K, S>` use a dense record vector and a
  separate 64-bit probe index (cached 32-bit hash + one-based index).
  Linear probing stays at or below 75% load and uses backward-shift deletion,
  without tombstones. Dense iteration, cloning and consuming sorted
  iteration avoid scanning unoccupied records.
- `Equivalent<K>` supports borrowed composite keys, including `entry_ref`
  and `HashSet::insert_ref` for constructing owned keys on misses only.
  `with_capacity_and_index` and `reserve_index` choose extra probe
  headroom independently of record capacity.

The hash tables take an explicit `BuildHasher` parameter. DeadSync uses
the separate dependency-free `deadlib-hash` builders (deterministic Fx
for trusted in-process keys, per-table randomized non-cryptographic Fx
for migrated default-hash maps). Iteration order is unspecified;
`into_sorted_by_key` consumes the map and sorts its dense records
directly. The compact index caps entry/index capacity at 2^30 (platform
allocation limits may be lower). Equal or equivalent keys must hash
identically, as with other hash map APIs.

The implementation uses `core` and `alloc`; the old crates are retained only as development dependencies for independent comparisons. The supported API is the subset required by DeadSync, not a general-purpose drop-in replacement for every upstream feature.

## Verification

```powershell
python tools/reference-tests/run.py test -p deadlib-collection --locked
python tools/reference-tests/run.py +nightly miri test -p deadlib-collection --test parity --locked
python tools/reference-tests/run.py test -p deadlib-collection --test hash_map --locked
python tools/reference-tests/run.py run --release -p deadlib-collection --example compare --locked
```

The comparison emits per-operation nanoseconds and checksums for 15 alternating baseline/candidate pairs per workload. Run it on a quiet host, compare paired medians and variation, and check real application workloads before drawing performance conclusions.

See [the native hash table performance report](../../docs/performance/2026-12-07-native-hash-tables.md) for production migration benchmarks.
