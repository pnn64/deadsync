# deadlib-archive

Dependency-free archive metadata and payload readers for DeadSync. The TAR
reader consumes old, USTAR, GNU and local PAX headers, validates archive
framing and sparse metadata, and exposes physical payload ranges for a
second pass without re-parsing headers. It deliberately does not unpack
paths or recreate links, devices or sparse files; the caller owns the
installation policy. Compression is provided separately by the caller.

Independent tar-rs comparisons live in `deadsync-updater/tests/native_tar.rs`.
The reference crate is only a development dependency of its test owners.
