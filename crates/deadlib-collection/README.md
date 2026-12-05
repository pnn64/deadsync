# deadlib-collection

The inline collections used by DeadSync, with no third-party production dependencies.

- `SmallVec<[T; N]>` keeps up to `N` values inline and grows into heap storage when necessary. Its length, capacity, and spill policies match the former union-backed `smallvec` configuration.
- `ArrayVec<T, N>` keeps a fixed-size inline buffer with a 32-bit length. `try_push` and `try_extend_from_slice` report capacity errors without writing beyond the buffer.

The implementation uses `core` and `alloc`; the old crates are retained only as development dependencies for independent comparisons. The supported API is the subset required by DeadSync, not a general-purpose drop-in replacement for every upstream feature.

## Verification

```powershell
cargo test -p deadlib-collection --locked
cargo +nightly miri test -p deadlib-collection --test parity --locked
cargo run --release -p deadlib-collection --example compare --locked
```

The comparison emits per-operation nanoseconds and checksums for 15 alternating baseline/candidate pairs per workload. Run it on a quiet host, compare paired medians and variation, and check real application workloads before drawing performance conclusions.
