# Native audio codecs

This directory contains the native container and codec packages:

- [Ogg](ogg/README.md): pages, CRCs, packet assembly, streams and seeking.
- [Vorbis](vorbis/README.md): raw packets, Ogg mapping, encoding and indexed decoding.
- [FLAC](flac/README.md): native and Ogg FLAC decoding, encoding and seeking.
- [MP3](mp3/README.md): Layer III decoding, streaming, gapless playback and seeking.
- [Opus](opus/README.md): SILK, CELT, hybrid and multistream packet decoding.
- [WAVE](wav/README.md): PCM, IEEE float, ADPCM, metadata and segmented audio.

Each package documents its APIs, supported formats and limits in its README.
Integration tests use native fixtures and independent reference implementations.
External reference tests require the tools and corpora described in their test
and oracle directories. The [fuzz workspace](fuzz/README.md) exercises malformed
inputs and bounded resource use.

## Deadsync PCM references

- The **MP3** byte target uses the fixed-point synthesis output of the libmad
  bundled with ITGmania at `a79aa5bc2956c6afcf741965bf8798740714a700`, with the x64 Release
  `FPM_64BIT` build. The byte target uses native-rate samples converted to
  signed 16-bit PCM by multiplying the normalized float by 32768, truncating
  toward zero and saturating. Playback tests also check the ITGmania `Info`
  and `Xing` timing rules. MPEG conformance has its own accuracy criteria under
  [ISO/IEC 11172-4](https://www.iso.org/standard/22691.html) and
  [ISO/IEC 13818-4](https://www.iso.org/standard/40092.html). Deadsync selects
  this fixed-point profile for streaming, seeks and whole-file playback.
  See [ITGmania's reader and libmad source](https://github.com/pnn64/itgmania/tree/a79aa5bc2956c6afcf741965bf8798740714a700).
- **FLAC** uses Xiph's [libFLAC 1.5.0](https://github.com/xiph/flac/releases/tag/1.5.0)
  at the encoded integer bit depth for native and Ogg FLAC. Compare the source
  sample integers before Deadsync's 16-bit playback conversion. The
  [FLAC testbench](https://github.com/ietf-wg-cellar/flac-test-files) covers
  format variants defined by [RFC 9639](https://www.rfc-editor.org/rfc/rfc9639.html).
- **Opus** uses the floating-point build of
  [libopus 1.6.1](https://www.opus-codec.org/news/) and its signed 16-bit
  decoder API with gain, rate and channel configuration fixed. The
  [official vectors](https://opus-codec.org/testvectors/) and the container's
  pre-skip, gain and end-trim cases cover the codec and Ogg playback paths.
- **Vorbis** uses libvorbisfile 1.3.7's signed 16-bit `ov_read` output at source
  rate, reordered to Deadsync's existing playback channel order. Deadsync's
  packet-aligned preview and missing-granule tests record its gameplay timing.
  See the [Vorbis oracle](vorbis/tests/oracle/README.md).

Run a package's Rust tests from the workspace root, for example:

```sh
cargo test -p deadlib-audio-decode-ogg
cargo test -p deadlib-audio-decode-vorbis
```

## Format specifications

- [RFC 3533](https://www.rfc-editor.org/rfc/rfc3533.txt).
- [Xiph Ogg framing](https://www.xiph.org/ogg/doc/framing.html) and
  [stream mapping](https://www.xiph.org/ogg/doc/oggstream.html).
- [Vorbis I](https://www.xiph.org/vorbis/doc/Vorbis_I_spec.html), including
  Appendix A for the Ogg mapping.
- MP3 reference editions and provenance are listed in [SOURCES.md](mp3/SOURCES.md).
