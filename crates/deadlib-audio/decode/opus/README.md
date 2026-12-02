# deadlib-audio-decode-opus

An in-tree Rust Opus packet decoder for SILK, CELT, hybrid and multistream
audio. The crate has no Cargo dependencies, native build step, or C bindings.
Decode successive packets with the same `OpusDecoder` to preserve overlap,
loss concealment and resampler state across packet boundaries.

Playback uses this decoder through the in-tree Ogg reader. The engine's Ogg Opus
adapter currently accepts mono/stereo mapping-family-zero streams; the packet
crate's multistream API does not expand that container-level support.

## Source

The starting implementation is the decoder portion of [opus-pure][] 0.2.5 at
commit `6527c6fc1167f56bef60a02d80918407c49ce7a8`. It descends from rusty-opus and
opus-rs, Rust ports of Xiph.Org's libopus. The [license](LICENSE) preserves the
upstream notices. The in-tree package omits the encoder APIs, encoder-only
modules, Ogg and Core Audio Format code. The standard CELT transform tables
and SILK downsampling coefficients come from libopus 1.6.1.

[opus-pure]: https://github.com/stephenberry/opus-pure/tree/6527c6fc1167f56bef60a02d80918407c49ce7a8

## Validation

`cargo test -p deadlib-audio-decode-opus` runs packet framing, transform,
SIMD dispatch and SILK reference tests. The external oracle checks every packet
against a separately built, floating-point libopus 1.6.1. The comparison checks
decoded lengths, per-packet final ranges and exact signed 16-bit samples. It
also checks the final ranges recorded by the encoder in the vector files.

Build the example and run the driver against the shared libopus library and
the extracted [RFC 6716 and RFC 8251 vector directories](https://opus-codec.org/testvectors/).

```sh
cargo build --release -p deadlib-audio-decode-opus --example vector_decode
python crates/deadlib-audio/decode/opus/tests/oracle/compare_vectors.py \
  /path/to/libopus.so target/release/examples/vector_decode \
  /path/to/opus_testvectors /path/to/opus_newvectors
```

Use `opus.dll` and `vector_decode.exe` on Windows. The driver defaults to
all five API sample rates and both output channel counts. Pass `--rate` or
`--channels` to reproduce one case. Pass `--gain` with a signed Q8 dB value
to test a configured output gain. It exits with a failure for any mismatch.
The [reference release](https://opus-codec.org/downloads/) provides the source
archive and its SHA-256. For an FFmpeg `libopus` comparison at 48 kHz, disable
intensity stereo phase inversion for mono output (`-apply_phase_inv 0`) to
match the libopus API default. Keep it enabled for stereo output. Drain the
decoder after the last packet when comparing total output lengths. FFmpeg's
native `opus` decoder can produce different PCM from its `libopus` backend
for the same file.

The two archives contain the same 12 packet streams with different historical
PCM references. Counting each stream once, the Windows x64 run checked 200,750
packet decodes across five rates and two output channel counts. Every decoded
length and final range matched libopus 1.6.1. All 103,885,740 signed 16-bit
samples matched in all 120 cases. FFmpeg 9.1's `libopus` backend also matched
every signed 16-bit sample in the 24 cases at 48 kHz with these settings.
At 48 kHz, the libopus comparison also matched all 48 cases at -6 dB and
+3 dB output gain.

## Packet decode benchmark

On Windows x64 with a Xeon E5-2696 v4, each decoder consumed the same
12 preloaded vector streams and produced interleaved signed 16-bit PCM
at 48 kHz. Each stream ran in forward and reverse decoder order with nine
timed runs per decoder after warmup. The totals sum the average of the
two medians for each stream. Timings exclude file I/O and demuxing.
FFmpeg's native decoder includes format conversion from planar float
to signed 16-bit PCM.

| Decoder | Mono | Stereo |
| --- | ---: | ---: |
| In-tree Rust | 672.890 ms | 763.425 ms |
| FFmpeg 9.1 native Opus | 757.702 ms | 877.240 ms |
| FFmpeg 9.1 libopus backend | 790.713 ms | 994.501 ms |
| Direct libopus 1.6.1 | 829.190 ms | 1,003.990 ms |

The in-tree decoder took 11.2% less time in mono and 13.0% less time in
stereo than the fastest reference across the full corpus. It took at
least 2.5% less time in each of the 24 stream and channel combinations.

See [RFC 6716](https://www.rfc-editor.org/rfc/rfc6716.html) and
[RFC 8251](https://www.rfc-editor.org/rfc/rfc8251.html) for the bitstream and
reference decoder updates.
