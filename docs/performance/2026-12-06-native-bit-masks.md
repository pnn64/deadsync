# Native profile and player-option masks

Baseline `e47055575b642cca0d3bc535b295b1d8d8a15f61` (profile and
theme source unchanged in the other pending render/CRC migrations).
All 21 bitflags declarations in deadsync-profile and
deadsync-theme-simply-love use consecutive single-bit names with u8
or u16 storage. Native `deadlib_collection::bit_mask!` specializes
for that representation rather than reproducing general multi-bit
flag semantics that our masks do not require. It has no runtime
dependencies and compile-time checks ensure named bits are consecutive
and in declaration order.

Transparent storage, bit constants, const constructors, retaining and
truncating construction, bitwise operations, mutation, default values,
numeric formatting and named Debug spelling remain unchanged,
including unknown bits. The original bitflags crate remains a
dev-only independent differential oracle. The native iterator visits
only set bits in name order using trailing-zero or lowest-set-bit
operations; the unnamed remainder is retained and yielded once by
the values iterator. The native compact Debug path bypasses the
generic tuple builder (alternate/pretty formatting still uses it),
and sparse/dense named formatting visits only active bits. The
native setter computes a mask from the bool rather than branching.

The seven Step Statistics UI choices retain their old layout:
the two persisted pack-info flags collapse to choice bit 4, other
low bits stay in place, and the two high bits shift down one. The
inverse preserves its previous canonical PACK_BANNER representation
and discards unknown choice bits. Both the option screen and profile
Display use the shared packed mapping. Display visits active choices
directly and preserves the distinction between empty raw masks ("None")
and masks that contain only unknown bits (empty display text).

## Performance

Rust 1.100.0, Windows x86-64 MSVC, static CRT, fat LTO, Xeon E5-2696 v4,
logical CPU 8. The release harness includes all 21 actual original
declarations extracted from the saved profile/theme source, the
actual current declarations and the production native macro.
The actual previous and native Step Statistics presentation/mapping
functions are also imported. The independent prior reference is
bitflags 2.13.2. Reused input batches contain generated variable
booleans, raw known/unknown values, sparse/dense masks, and zero
masks; both builds check equality before timing. Basic operations
time construction, retaining/truncating, set, toggle, insert/remove,
contains/intersects, union, difference and complement (including the
intermediate setter result). Iteration consumes both the named and
value iterators; formatting uses reused String buffers and compares
compact/pretty strings. Setup and fixture generation are outside
timing; these are per-mask costs, not whole gameplay frame timings.

Nine alternating old/old pairs and three candidate trials of nine
alternating old/native pairs (the third confirms the retained source). Positive percentages indicate lower
elapsed time. Old/old paired median variation is about -3.8% to +4.0%.
Final-trial per-mask median nanoseconds and paired median reductions:

| Workload | Previous / native (ns) | Old/old | Native trials 1/2/3 |
| --- | ---: | ---: | ---: |
| ops-visual | 3.07 / 2.54 | +0.4% | +15.5% / +13.3% / +15.6% |
| ops-errorbar | 3.38 / 3.48 | +0.2% | -3.0% / +4.7% / -3.7% |
| encode-choice | 1.08 / 0.98 | -0.8% | +12.0% / +24.9% / +13.3% |
| decode-choice | 0.65 / 0.54 | +2.7% | +15.3% / +10.9% / +20.0% |
| iter-sparse | 23.57 / 4.91 | +0.9% | +80.0% / +80.2% / +79.6% |
| iter-dense | 95.50 / 20.54 | +0.5% | +77.9% / +77.6% / +78.2% |
| iter-unknown | 110.73 / 23.29 | -2.1% | +79.3% / +79.8% / +79.4% |
| iter-empty | 1.80 / 0.75 | -1.3% | +59.8% / +57.3% / +59.9% |
| debug-visual-sparse | 56.07 / 40.35 | -1.3% | +28.9% / +31.7% / +31.9% |
| debug-visual-dense | 129.30 / 91.22 | -0.7% | +26.9% / +28.2% / +28.8% |
| debug-visual-unknown | 173.07 / 130.50 | -1.3% | +25.6% / +23.9% / +23.8% |
| debug-visual-empty | 47.81 / 12.96 | -0.1% | +74.1% / +73.8% / +74.2% |
| debug-hide | 95.66 / 75.30 | +4.0% | +19.5% / +25.9% / +22.3% |
| debug-stepstats | 138.79 / 113.16 | -2.1% | +15.6% / +15.9% / +18.5% |
| display-stepstats-sparse | 35.17 / 21.93 | -0.0% | +32.1% / +32.3% / +39.7% |
| display-stepstats-dense | 100.08 / 61.34 | +3.2% | +41.1% / +40.0% / +39.9% |
| display-stepstats-unknown | 102.05 / 60.89 | -3.8% | +40.1% / +41.5% / +40.7% |
| display-stepstats-empty | 16.03 / 15.08 | -1.7% | +6.1% / -2.5% / +6.7% |

The wide operation sequence and packed row mapping improved, simple
Error Bar operations and empty human-readable displays are at parity
within measurement variation. Named iteration improved by 57?80%,
compact Debug by 16?74%, and nonempty Step Statistics Display 32?42%.
Primitive bitwise operations are still direct integer operations;
the improvement comes from eliminating work around them.

Three warm-dependency forced non-incremental
`cargo check --offline --locked -p deadsync-profile` runs each:
median previous 3.188 s, native 2.837 s (11.0% less check time).

Saved source snapshots, extracted declarations, executable and
samples: `target/bitflags-ab`, including `profile-baseline.rs`,
`state-baseline.rs`, `src/old.rs`, `src/new.rs`,
`control-final.csv`, `candidate-2.csv`, `candidate-3.csv`, `retained.csv`,
`check-baseline.txt`, and `check-candidate.txt`. Earlier
`candidate-1.csv` used a different basic operation sequence and
is not used for the retained comparison.

## Validation

- Native/reference differential tests enumerate every raw u8 and
  u16 value of representative full, sparse and wide masks; compare
  constructors, unknown-bit behavior, name and value iteration
  including remaining bits, compact/pretty/width/hex Debug,
  numeric formatting, Hash and collect/extend behavior.
  Exhaustive u8 operation pairs and wide boundary pairs also match.
- All 65,536 persisted Step Statistics mask values have identical
  packed choices and Display compared with the prior implementation.
  High choice bits are discarded as before.
- The 90-package workspace metadata reports no direct non-dev
  bitflags dependency; deadlib-collection's normal dependency graph
  is empty. bitflags remains in independent reference tests and
  transitive third-party renderer/driver dependencies.
- All eight collection integration tests passed (including the two
  new exhaustive differential tests). All 243 profile unit tests
  passed with one test thread. The default parallel run encountered
  an existing shared-runtime-state failure/Windows fail-fast
  (0xc0000409); the original profile source and dependency reproduced
  the same fail-fast, and all 242 original profile tests passed serially.
  The candidate source, manifest and lockfile were restored byte-for-byte
  after the baseline check. No unrelated fixtures were changed.
- 136 actual player-options tests passed, two existing opt-ins ignored.
  Three targeted architecture tests and locked offline workspace checking
  with all targets passed.
