# Publishing

The codec has no dependencies or procedural macro package. It is published as
one package.

Before a release:

```text
cargo test -p deadlib-bincode --all-targets
cargo test -p deadlib-bincode --doc
cargo check -p deadsync-audio-replaygain -p deadsync-noteskin
cargo check -p deadsync-profile -p deadsync-score -p deadsync-simfile
```

The workspace still pins 2.0.1 to describe its bincode 2 wire-compatible
persistence format. Removing the public procedural derives is a source-level
API break; bump the publishable package's major version before releasing this
API externally, and update the dependent version pins. No persisted schema
version needs changing for this migration.

Run `cargo publish --dry-run` before any publication. Confirm there are no
runtime or build dependencies, and that the old `deadlib-bincode-derive`,
`bincode_derive`, `unty` and `virtue` packages are absent from the game lockfile.
