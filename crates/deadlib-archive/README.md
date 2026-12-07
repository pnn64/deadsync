# deadlib-archive

Native archive metadata and payload readers for DeadSync, with no third-party
runtime, build or development dependencies. The default TAR-only build has no
dependencies at all.

- `tar` consumes old, USTAR, GNU and local PAX headers, validates archive
  framing and sparse metadata, and exposes physical payload ranges for a
  second pass without re-parsing headers. Compression is supplied by the caller.
- The optional `zip` feature provides indexed stored and DEFLATE ZIP/ZIP64
  entry reads, raw names with UTF-8/CP437/Unicode-path decoding, local-header
  offsets, portable enclosed paths, checksums and bounded payload streaming.
  It uses only the first-party `deadlib-compress` crate for DEFLATE and CRC32;
  the codec and checksum implementations are not duplicated.

Neither reader automatically unpacks paths, links, devices or sparse files.
The caller owns the installation policy.

Independent comparisons live in `deadsync-updater/tests/native_tar.rs`,
`deadsync-updater/tests/native_zip.rs` and the online pack archive tests.
The upstream readers are development-only dependencies of their test owners.
