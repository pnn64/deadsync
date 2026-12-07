# deadlib-image

Independent pure-Rust image libraries. `deadlib-image` contains precision-preserving
sample storage and a dependency-free QR Model 2 encoder. Image file formats are
separate Cargo packages under their own directories.

| Directory | Package | Runtime dependencies |
| --- | --- | --- |
| `png/` | `deadlib-image-png` | Local shared primitives |
| `gif/` | `deadlib-image-gif` | Local shared primitives |
| `jpeg/` | `deadlib-image-jpeg` | Local shared primitives |
| `bmp/` | `deadlib-image-bmp` | None; owns its indexed/RGB/RGBA model |

These four formats cover the normal ITGmania image-loading scope. DeadSync uses
them through [`deadlib-image-io`](../deadlib-image-io) for textures, artwork,
screenshots and StepManiaX lighting. The adapter and shared RGBA8 storage use
only the standard library and local crates.

The PNG implementation targets the [W3C PNG Third Edition](https://www.w3.org/TR/png-3/),
[RFC 1950](https://www.rfc-editor.org/rfc/rfc1950), and
[RFC 1951](https://www.rfc-editor.org/rfc/rfc1951). See each format's README for its
coverage and compatibility policies. Reference codecs used by PNG/GIF tests are
development dependencies; the BMP crate has no runtime or development dependencies.

The `qr` module generates Model 2 symbols from text or binary data, with
numeric/alphanumeric/byte mode selection, versions 1?40, all four error
correction levels, and automatic mask selection. Packed rows also expose
dark runs for efficient mesh construction. Independent reference tests
live in `deadsync-theme-simply-love/tests/native_qr.rs`; the shared image
crate remains dependency-free.
