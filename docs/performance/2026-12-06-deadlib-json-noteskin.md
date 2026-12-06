# Native noteskin JSON

Noteskin pack manifests and the JSON strings carrying parent actor commands
now use `deadlib-serialize`. The normal dependency graph of
`deadsync-noteskin` no longer has direct Serde or serde_json dependencies.
serde_json remains a development-only reference for the existing fixture
tests. The native serializer stays dependency-free.

The mixed-field schema macro gains a strict unknown-field policy; required
fields, defaulted choice metrics, positional input, duplicate rejection,
and the manifest's field order and pretty output are unchanged. Workshop
manifest generation writes the same bytes, so installed pack fingerprints
and cache identities are unchanged. All file and selection validation
continues to use the existing code.

The native writer supports standard hash maps in their actual iteration
order. Typed maps decode owned keys directly rather than constructing a
temporary borrowed-or-owned key. This applies to both hash maps and tree
maps. The actor compiler's binary cache schema and representation are
unchanged. Unused Serde actor-declaration derives were removed, and the
bundle parity test now compares every declaration field and each f32
frame-delay bit directly.

## Release comparison

Baseline: `31aaf03e80814476dbbf6dda0aa9b7b116dea305`, Serde 1.0.229
and serde_json 1.0.154 with `float_roundtrip`. Rust 1.100.0, optimized
fat LTO, Windows x86-64 MSVC with static CRT, Intel Xeon E5-2696 v4,
logical CPU 8. The exact prior manifest schema was retained. The
old-vs-old five-pair control ranged from -3.0% to +2.2%.

Inputs include the manifest from the existing installed-pack fixture and
scaled workshop-shaped catalogs containing two skins and 16, 128 or
1024 choices per skin. The command-map workloads use a deterministic
sample of 48 unique maps extracted from 78 actual compiled noteskin
bundles (129 distinct nonempty reference/wrapper command maps), plus the
existing frame-child flash fixture. One, four and sixteen nested
parent maps are exercised. Both encoders are compared using the same
map instance so the actual iteration order is identical.

The nine-pair median elapsed-time changes, including allocation and
destruction, are:

| Choices / manifest format | Decode | Encode |
| --- | ---: | ---: |
| 3, compact | -21.4% | -27.7% |
| 3, pretty | -13.9% | -41.7% |
| 16 per skin, compact | -21.9% | -38.3% |
| 16 per skin, pretty | -15.8% | -50.4% |
| 128 per skin, compact | -23.0% | -35.1% |
| 128 per skin, pretty | -16.9% | -51.7% |
| 1024 per skin, compact | -19.5% | -37.0% |
| 1024 per skin, pretty | -15.5% | -40.8% |

| Parent maps per group | Decode | Encode |
| ---: | ---: | ---: |
| 1 | -10.1% | -13.3% |
| 4 | -6.1% | -20.1% |
| 16 | -3.5% | -22.7% |

All 22 codec workloads improved, including all nine parent-map decode
pairs for each group. The first native candidate constructed an
intermediate Cow for owned map keys; removing that overhead improved
the larger map groups beyond the previous old-vs-old variation.

### Complete noteskin operations

A separate release harness compiles the exact previous noteskin crate
alongside the actual migrated crate, sharing identical underlying
dependencies. It calls the real model-parent parsing and child-wrapper
application functions, comparing model programs and resulting parent
command maps. It also loads actual fixture pack directories using
`InstalledPack::load` and checks the exact fingerprint and manifest.

| Operation | Input | Median paired change | Faster pairs |
| --- | ---: | ---: | ---: |
| Model parent program processing | 1 map | -3.0% | 6/9 |
| Model parent program processing | 4 maps | -2.3% | 8/9 |
| Model parent program processing | 16 maps | -2.9% | 8/9 |
| Child-wrapper application | 1 map | -3.7% | 8/9 |
| Child-wrapper application | 4 maps | -8.3% | 9/9 |
| Child-wrapper application | 16 maps | -7.8% | 8/9 |
| Installed pack load | 3 choices | +0.5% | 4/9 |
| Installed pack load | 32 choices per skin | -2.3% | 6/9 |

Pack loading includes filesystem reads, path canonicalization and asset
validation, preview checks and fingerprint hashing. The corresponding
old-vs-old load control was +0.3% and -0.4%; the tiny pack load varied
around parity. The native JSON work itself is faster, and all measured
complete actor-command operations improved.

The exact baseline sources, benchmark harnesses and raw samples are
retained locally in `target/json-noteskin-ab` (`baseline.csv`,
`candidate.csv`, `owned-key.csv`, `full.csv`). The command corpus
is sampled from `target/debug/cache/noteskins/dance`; the manifest
fixture is also retained in the checked-in reference suite.

## Validation

The native pack and command-map reference suite compares the exact
legacy schemas, full compact and pretty bytes, malformed documents,
every prefix and single-byte mutations of a representative manifest,
unknown/duplicate fields, escaped keys, and arbitrary map values. The
existing noteskin package and actor compilation tests are preserved.

```powershell
cargo test --locked --offline -p deadlib-serialize -p deadsync-noteskin -p deadsync-updater -p deadlib-video -p deadsync-reflex -p deadsync-input-fsr --lib --tests
cargo test --locked --offline --manifest-path tools/json-reference/Cargo.toml --features device-schemas,updater-schemas --target-dir target/json-typed-ab/reference-build --test typed --test device_schemas --test probe --test release_cache_journal --test noteskin_pack --test parity
cargo clippy --locked --offline -p deadlib-serialize --all-targets -- -D warnings
cargo check --workspace --locked --offline
```
