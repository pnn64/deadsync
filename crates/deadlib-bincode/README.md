# deadlib-bincode

`deadlib-bincode` is DeadSync's maintained, project-scoped fork of bincode 2.0.1.
It preserves the standard bincode 2.0.1 wire format while keeping only the API
and type implementations used by DeadSync persistence.

This is not an official continuation of the original bincode project. The exact
source provenance and the small adaptations made for this fork are recorded in
[`PROVENANCE.md`](PROVENANCE.md). Original copyright and license notices are
preserved in this package.

The codec is now dependency-free. Declarative wire-schema macros in this
crate emit the persistence traits directly; the former derive proc-macro
crate and its embedded parser/generator are no longer needed.

## Supported surface

- `encode_to_vec`, allocation-free `encoded_size` and `encode_into_slice`,
  reusable `encode_into_vec`, owned `decode_from_slice`,
  reusable `decode_from_slice_into_vec`, `decode_from_slice_into_string`,
  `decode_from_slice_into_hash_map`, and `decode_from_slice_into_hash_set`,
  allocation-free `borrow_decode_from_slice`, reusable
  `borrow_decode_from_slice_into_vec`,
  `borrow_decode_from_slice_into_hash_map`, and
  `borrow_decode_from_slice_into_hash_set`, and `config::standard()`
- Compile-time decode limits through `Configuration::with_limit`
- `Encode`, `Decode`, and `BorrowDecode` traits; `wire_struct!`,
  `wire_unit_enum!`, and `wire_enum!` declarative schemas
- Booleans, integer and floating-point primitives, strings, vectors, options,
  arrays, tuples up to three elements, boxed slices, hash maps, and hash sets
- Manual implementations through `enc::Encoder`, `de::Decoder`, and
  `de::BorrowDecoder`

Serde integration, `no_std`/feature combinations, stream I/O helpers, atomics,
and unused standard-library container/type implementations are intentionally not
part of this fork.

## Compatibility policy

- `config::standard()` must remain byte-for-byte compatible with bincode 2.0.1.
- DeadSync's supported surface is retained unless a major release documents a
  migration.
- Wire-format changes require a major version and explicit migration support.
- Security, soundness, supported-Rust, and measured performance fixes may ship in
  patch releases when they preserve API and wire compatibility.
- The minimum supported Rust version is 1.86.0. Raising it is a breaking change.

Golden bincode 2.0.1 fixtures and focused persistence tests enforce this policy.

## Use

The package is intentionally aliased as `bincode` for its retained codec API:

```toml
[dependencies]
bincode = { package = "deadlib-bincode", version = "=2.0.1" }
```

```rust
bincode::wire_struct! {
    #[derive(Debug, PartialEq)]
    struct Point {
        x: i32,
        y: i32,
    }
}
```

The schema declaration owns the serialized field order. Explicit enum tags
keep ordinal encoding visible; named tuple bindings exist only in the macro
syntax and the emitted type is an ordinary Rust enum. Use `wire_struct!`
with `encode;`, `borrow;` or `encode_borrow;` for the borrowed cache schemas,
or implement the traits manually for other types.

The old derive syntax is intentionally removed. This is a source-level API
migration, not a wire-format change. The workspace retains the bincode 2.0.1
format and its pinned version; publishing the changed API requires the
major-version procedure below in [PUBLISHING.md](PUBLISHING.md).

## Untrusted input

The standard configuration has no byte limit. Decode files or messages that can
be influenced by another party with a schema-appropriate
`config::standard().with_limit::<N>()` configuration.

See [`SECURITY.md`](SECURITY.md) for the maintenance and reporting policy.
