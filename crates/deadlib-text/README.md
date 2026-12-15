# deadlib-text

Dependency-free, `no_std` text primitives (using `alloc` only where an
owned Unicode normalization result is necessary).

- ASCII comparisons and parsing, integer-to-decimal formatting.
- `bytes`: one-, two-, three- or fixed-set byte search, reverse search,
  retained-mask match iterators and counts, and exact short substring
  search for needles up to 16 bytes. SSE2 / runtime-checked AVX2 on
  x86, NEON on little-endian AArch64, and scalar/SWAR elsewhere.
  All offsets are byte offsets; no UTF-8 or ASCII input assumption.
- `unicode::canonical_ascii_base`: first scalar of a full canonical
  decomposition when that scalar is ASCII; otherwise the original scalar.
  This is intentionally not transliteration.
- `unicode::is_combining_mark` and `unicode::canonical_combining_class`:
  Unicode properties, pinned to Unicode 18.0.0.
- `unicode::nfkc`: full compatibility composition, with allocation-free
  ASCII and normalization quick-check paths returning a borrowed string.

The generated Unicode tables preserve the former unicode-normalization
0.1.26 data version. See the Unicode and MIT notices in this directory.
The standalone generation tool is excluded from the application
workspace and does not run during builds. To reproduce the checked-in
tables from the pinned reference (with its Cargo dependencies cached):

```powershell
cargo run --offline --locked --release --manifest-path tools/unicode-tablegen/Cargo.toml -- crates/deadlib-text/src/unicode/tables.rs
```

The consumers retain the reference as a dev-dependency only.
`python tools/reference-tests/run.py test --locked -p deadsync-simfile --test native_unicode` checks
the generated data and algorithm against that independent reference.
See [the performance report](../../docs/performance/2026-12-07-native-unicode.md).

The byte-search reference is a dev-dependency of deadsync-simfile only.
See [the byte-search performance report](../../docs/performance/2026-12-07-native-byte-search.md).
