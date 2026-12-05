# Native JSON reference suite

This is a separate, opt-in Cargo workspace, **not** a dependency or development
dependency of `deadlib-serialize`. It pins `serde_json` 1.0.154 with the
`float_roundtrip` feature used by DeadSync's Lua host. Keep the reference pin
when the application's Serde dependencies change or disappear.

Run from the repository root:

```powershell
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --target-dir target/json-reference --test parity -- --test-threads=1 --nocapture
cargo run --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --target-dir target/json-reference -- 9
```

The regression tests adapt the applicable value, numeric, string, Unicode,
container and malformed-input vectors from the pinned `serde_json` release's
`tests/test.rs`, under its MIT license (see `LICENSE-serde-json-MIT`). They also
compare the retained DeadSync fixtures, independently generated float bit
patterns and decimal tokens, and typed primitive writing. The entire upstream
suite covers additional Serde-specific visitors, derives, streaming, and other
features which the native value codec does not claim to implement. The pinned
upstream crate and its original tests remain the comparison reference; run or
adapt those tests as further interfaces are migrated.

The executable selects a deterministic sample of the retained JSON fixtures
across four size distributions. It times owned parsing, compact writing,
pretty writing and complete parse/write round trips, comparing canonical
output before timing. `--no-default-features` builds an old-versus-old
measurement-noise control. It does not change the application build graph.
