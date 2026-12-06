# Native JSON reference suite

This is a separate, opt-in Cargo workspace, **not** a dependency or development
dependency of `deadlib-serialize`. It pins `serde_json` 1.0.154 with the
`float_roundtrip` feature used by DeadSync's Lua host. Keep the reference pin
when the application's Serde dependencies change or disappear.

Run from the repository root:

```powershell
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --target-dir target/json-reference --test parity -- --test-threads=1 --nocapture
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --target-dir target/json-reference --test typed
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --target-dir target/json-reference --test probe
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --target-dir target/json-reference --test noteskin_pack
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --target-dir target/json-reference --features device-schemas --test device_schemas
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --target-dir target/json-reference --features updater-schemas --test release_cache_journal
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --target-dir target/json-reference --features score-schemas --test score_persistence
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --target-dir target/json-reference --test shell_persistence
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --target-dir target/json-reference --test perf_case
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --target-dir target/json-reference --test pack_browser
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --target-dir target/json-reference --test rip_chart_authors
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --target-dir target/json-reference --test rip_lists
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --target-dir target/json-reference --test rip_share
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --target-dir target/json-reference --test local_caches
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --target-dir target/json-reference --test srpg_shop
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --target-dir target/json-reference --test arrowcloud_read
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --target-dir target/json-reference --test arrowcloud_submit
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --target-dir target/json-reference --test arrowcloud_device
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --target-dir target/json-reference --test groovestats_read
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --target-dir target/json-reference --test groovestats_submit_response
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --target-dir target/json-reference --test groovestats_submit_request
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --target-dir target/json-reference --features groovestats-qr --test groovestats_qr
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --target-dir target/json-reference --features lobby-outbound --test lobby_outbound
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --target-dir target/json-reference --features lobby-outbound --test lobby_machine
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --target-dir target/json-reference --features lobby-outbound --test lobby_inbound
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --target-dir target/json-reference --features lua-broadcast --test lua_broadcast
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --target-dir target/json-reference --features lua-trace --test lua_trace
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --target-dir target/json-reference --features lua-observation --test lua_observation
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

The typed suite compares native decoding against Serde-derived schemas and
primitive/container deserialization, including exact error text and position,
defaulted struct sequence forms, duplicate and unknown fields, escaped keys,
fixed arrays, and independently generated f32 bit patterns. The optional
`device-schemas` suite compiles the actual migrated RE:Flex and TeeJUSB
configuration implementations alongside reference-only snapshots of their
previous schemas. It compares compact and pretty output bytes and every prefix
of representative persisted configuration files. Its platform and test
dependencies remain confined to this isolated workspace.

The FFprobe suite compiles the actual borrowed video metadata schema alongside
its original Serde schema and compares captured probe output, every prefix and
single-byte mutations, borrowed string addresses, mixed required/optional
fields and skipped unknown values. It also verifies the reference's treatment
of deeply nested ignored data and malformed ignored tokens.

The optional updater suite compiles the application's actual wire schemas
alongside the original Serde release, cache and journal definitions. It
compares checked-in release fixtures, filtering, legacy defaults, exact
parse diagnostics, path handling and persisted bytes. It also checks
that unrepresentable native paths cause the same serialization error.

The noteskin suite compiles the native strict pack schema alongside the
original Serde schema. It compares manifest bytes, required/defaulted
fields, unknown and repeated fields, malformed input, and native hash-map
command JSON (including iteration order, escaped keys and duplicate keys).

The optional score-persistence suite compares the native ghost-history
and ITL profile schemas with their original Serde definitions, including
legacy score conversion, malformed data, actual hashbrown map semantics,
exact f64 bits, signed zero, nonfinite/null output and dense float-array
formatting. The reference-only hashbrown Serde feature is isolated here.

The shell-persistence suite compiles the actual native sync-analysis cache and
coin bookkeeping schemas. It compares the old compact/pretty bytes, aliases
and defaults (including legacy plot merging), malformed inputs, non-Unicode
native path errors, fallible buffer reuse, and exact long-decimal f64 bits.

The performance-case suite compiles the actual shell manifest, pacing report and
artifact schemas alongside the original Serde types. It compares strict parse
diagnostics, missing optional fields and positional forms, every prefix of a
representative manifest, and exact compact/pretty result bytes for a sanitized
real performance capture, including flattened phase-tail counters.

The pack-browser suite compares the production popularity, normal/exact-credit
search and datatables detail readers with the preceding Serde schemas and
Value-based extraction. It checks the captured response shapes, every prefix,
byte mutations, duplicate data keys, type coercion, ignored value validity,
long and escaped strings, and exact parse results and diagnostics.

The Rip Packs chart/author suite compares the actual native readers with the
preceding three-pass chart and author definitions. It checks exact diagnostics,
captured prefixes and single-byte mutations, independent optional length/notes
failure rules, duplicated keys, ignored values, positional schemas, generated
measure/row shapes, Unicode trimming and case-insensitive author deduplication.

The Rip Packs list/cache suite compares the production pack-date, chart-first
and sidecar readers and writer with the preceding Serde visitors. It checks
captured prefixes and byte mutations, row additions, duplicate semantics,
large integer boundaries, exact diagnostics and sidecar bytes. The native
month lookup is checked against the original civil-date arithmetic.

The Rip Packs sharing suite compares the production report writer and reply
reader to the preceding Serde schemas. It checks exact compact bytes, era
order, optional re-rip keys, card filtering, UTF-16 truncation, Unicode folder
and credit limits, numeric bounds, the exact 64 KiB body boundary, and reply
acceptance across prefixes, byte mutations, positional forms and duplicates.

The local-cache suite compares the native beginner verdict and download
unlock cache codecs with the original Serde maps. It checks exact numeric
key spellings and nested map bytes, numeric aliases, duplicate raw keys,
Unicode and escaped names, malformed documents and exact unlock diagnostics.
It also exercises every four/five-digit ID and full-width random IDs.

The SRPG shop suite compares the actual native catalogue, download-list
and purchase-result readers with the preceding Serde schemas. It checks
stable sorting and censorship, case-insensitive alias priority and duplicate
keys, dynamic scalar coercion, HTML/text cleanup, strict and permissive
validation boundaries, typed defaults and positional forms, malformed
prefixes and character mutations, and exact response errors.

The ArrowCloud read-side suite compares the public leaderboard, account and
bulk-score schemas and request writer with the preceding Serde definitions.
It checks permissive number/string/null unions, exact f64 bits, integer
widths and saturation, defaults, nested map duplicates, positional forms,
malformed inputs and exact compact and pretty request bytes.

The ArrowCloud submission suite compares the actual typed payload writer
with the original Serde schema, including exact pretty HTTP bytes, compact
JSON, dense timing tuples, Miss strings, nested modifiers, graphs, arbitrary
f64 bits and nonfinite values. The result-image suite compares validation,
URL trimming/limits, duplicates, positional replies and malformed suffixes.

The ArrowCloud device suite compares synthetic device-login start and poll
schemas to Serde, including exact compact/pretty request bytes, allocation-free
inline requests and escaped/large fallbacks, optional fields, strict numeric
intervals, all enum states, tagged and positional forms, malformed prefixes
and exact diagnostics. It makes no real service requests.

The GrooveStats read suite compares the shared GrooveStats/BoogieStats
new-session and leaderboard readers with the preceding Serde schemas. It
checks required and defaulted fields, optional and positional forms, nested
boards and events, duplicate keys, exact numeric boundaries and f64 bits,
malformed prefixes and byte mutations, exact diagnostics and depth limits.
It also checks the shared leaderboard entry and the native read boundary
in both GrooveStats and ArrowCloud.

The GrooveStats submit response suite compares actual native response,
player/event, progress, quest and achievement reward schemas with the
preceding Serde implementations. It checks string/number/null coercions,
rounding and saturation, signed/unsigned boundaries, tier text, positional
forms, nested defaults and duplicates, generated floats, every fixture
prefix and byte mutations, and exact decode error categories and positions.
It checks that the existing HTTP error and body-snippet boundary is kept.

The GrooveStats submit request suite compares the actual native payload
and player-options serializers and complete request-parts builder with the
preceding Serde definitions. It checks exact compact/pretty bytes,
omitted judgment counts, all option flags, generated f32/f64 values,
nonfinite values, integer boundaries, Unicode and ASCII escapes, numeric
slot ordering (including all 256 slot IDs), duplicate payload replacement,
and unchanged header/query ordering and duplicates.

The GrooveStats QR-login suite compares exact announcement bytes and
message classification against the previous Serde implementation, using
synthetic data only. It checks insertion order, Unicode/escaping, missing
and duplicate fields, nulls, positional forms, slot and numeric bounds,
malformed prefixes and byte mutations, and randomized fields. Its isolated
`groovestats-qr` feature enables `serde_json/preserve_order`, matching the
application's existing transitive feature through rssp; it does not change
the default sorted-value reference suite or the production build graph.

The lobby outbound suite compares the production native writers and
signature cache with the preceding insertion-ordered Serde implementation.
It checks exact compact/pretty envelope bytes, arbitrary custom machine
payloads, nested insertion order, nulls, Unicode and control escapes,
integer and f64 bit boundaries, widened f32 song fields, all player shapes,
programmatically built ordered objects, duplicate replacement, detached
borrowed trees and cache prepare/commit/invalidate sequences. Its separate
feature matches
the production Serde feature set without changing the default suite.

The lobby machine-state suite compares the actual native typed state,
local side selection and wire writer with the preceding ordered Value
constructor. It checks all join/active-side/ready combinations, profile
prefix and whitespace normalization, optional and nonfinite scores,
exact f32-to-f64 spelling, generated judgments and f32 bits, long escapes,
compact/pretty/envelope bytes, and signature cache interoperability with
arbitrary legacy custom hook payloads.

The lobby inbound suite compares the actual native envelope and ordered
value-to-schema conversion with the preceding two-stage Serde parser. It
checks the complete routed effect or error, strict data versus ignored
envelope fields, key order and last-wins duplicates, shape/default/positional
semantics, numeric conversion through the original stored number, generated
float bits, malformed prefixes, byte mutations, and nesting limits. It
shares the opt-in ordered reference feature with the outbound suite.

The Lua broadcast suite compares the actual Lua native-stack JSON snapshot
encoder with the preceding Serde tree conversion. It runs both encoders on
the same Lua values and verifies exact bytes, array/object order, numeric
ranges, path normalization, function metadata, string-key collision and
unsupported-value diagnostics, depth and entry limits, and generated tables.
The Lua VM is an optional dependency of this isolated reference workspace.

The Lua trace suite compares the actual native event builders with the
preceding ordered Serde expressions. It checks command and method bytes,
actor/function labels, numeric and nil markers, nested argument/result
arrays, completion/error replacement order, path updates, escaped values
and 10,000 generated f64 patterns.

The Lua observation suite compares the native state-call argument
descriptors with the preceding Serde constructors, including exact compact
JSON, compact/pretty audit Debug snapshots, generated UTF-8 lossiness,
integer/float boundaries, nested values and cloning. Only the reference
test graph depends on Serde.

The executable selects a deterministic sample of the retained JSON fixtures
across four size distributions. It times owned parsing, compact writing,
pretty writing and complete parse/write round trips, comparing canonical
output before timing. `--no-default-features` builds an old-versus-old
measurement-noise control. It does not change the application build graph.
