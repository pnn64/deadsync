# deadlib-audio-resample

Dependency-free, fixed-output planar `f32` sinc resampling for DeadSync's
music and sound effects. This is the subset of Rubato 5.1.0 used by the game:
256 output frames, 256 sinc taps, 128 phases, linear interpolation, a squared
Blackman-Harris window and a cutoff of 0.95 (scaled by the initial ratio
when downsampling). Ratio changes preserve the original filter and the
reference block scheduling and history semantics.

The scalar, SSE3, AVX/FMA and AArch64 NEON kernels preserve the corresponding
Rubato accumulation and rounding order. AVX/FMA shares waveform loads between
the two adjacent-phase dot products when they address the same input window, and
shares the coefficient loads between the two channels of a stereo stream.
The coefficient table uses a single aligned allocation. All ratios of at least
one have the same table, which is built on first use (128 KiB) and then shared
for the life of the process; each downsampling resampler owns its table.
Channel history is allocated once at construction. Processing and ratio
adjustment do not allocate.
The implementation retains MIT notices for the adapted portions.

Rubato is pinned as a **dev dependency only**, for differential tests and
the comparison benchmark. It is not part of either production audio crate's
dependency graph.

## Validation

Run from the repository root:

```sh
python tools/reference-tests/run.py test --release -p deadlib-audio-resample --tests
cargo test --release -p deadlib-audio --lib
cargo tree -p deadlib-audio-resample -e normal
python tools/reference-tests/run.py run --release -p deadlib-audio-resample --example compare -- 11 1024
```

The tests compare exact floating-point bits, PCM conversion, consumed and
produced frame counts, long streams, offset inputs, zero-input blocks,
initial and final padding, signed silence, impulses, near-rounding samples,
ratio changes (including ramps), reset and invalid buffer/ratio handling.
The unit tests also force each available SIMD backend and compare it with
Rubato's corresponding interpolator.

On Windows x86-64, all 11 resampler tests passed (including forced scalar,
SSE3 and AVX/FMA), all 60 ordinary audio unit tests, 39 decoder unit tests, and ten
audio-related architecture checks passed. The AArch64 Windows/Linux and
i686 Windows libraries were cross-checked with Cargo; native ARM64 testing
has not been performed.

### Real audio capture

The migration was also compared with the Rubato implementation at repository
revision `5578827ca`. Both versions used the same capture harnesses:
`deadlib-audio/examples/resample_fixture_audit.rs` and
`deadlib-audio/src/stream/processing_audit_tests.rs` (with the latter included
as a test module from `processing.rs`).

Run these commands in each checkout, using a distinct absolute capture
directory for the baseline and candidate. On Windows PowerShell:

```powershell
$env:DEADSYNC_RESAMPLE_AUDIT_DIR = 'C:/path/to/capture'
cargo run --release -p deadlib-audio --example resample_fixture_audit -- $env:DEADSYNC_RESAMPLE_AUDIT_DIR
cargo test --release -p deadlib-audio --lib music_stage_fixture_audit -- --ignored --nocapture
```

For the original revision, add only the two capture harnesses and the test
module declaration; retain the original Rubato processing code. Compare the
file-name sets, lengths and SHA-256 digests of the two capture directories.
All 38 files (28 SFX PCM captures and ten music-stage captures, totaling
120,128,422 bytes) matched, including source-time records, speed changes,
pitch-preserving mode changes and tail flushing. Raw captures are not
committed; the harnesses reproduce them from existing repository assets.

## Performance evidence

December 3, 2026: Intel Xeon E5-2696 v4, Windows x86-64, Rust 1.100.0,
LLVM 23.1.5, workspace release profile. AVX, FMA and SSE3 available.
Eleven paired trials of 1,024 blocks per streaming trial; eight constructions
per construction trial. The order alternates, each streaming trial is warmed,
and measurements report medians. CPU cycles use Windows
`QueryThreadCycleTime`; wall throughput uses elapsed monotonic time.
Allocation counts and requested bytes use a counting system allocator.

| Case | Rubato cycles/sample | Native cycles/sample | Rubato Msample/s | Native Msample/s |
|---|---:|---:|---:|---:|
| 44.1 -> 48 kHz SFX stereo | 142.53 | 105.83 | 15.375 | 20.683 |
| 48 -> 44.1 kHz SFX stereo | 138.89 | 101.33 | 15.749 | 21.590 |
| 22.05 -> 48 kHz SFX mono | 165.82 | 129.40 | 13.194 | 16.937 |
| 96 -> 48 kHz music stereo | 127.42 | 87.54 | 17.195 | 25.037 |
| 44.1 -> 48 kHz music stereo | 157.62 | 110.70 | 13.897 | 19.784 |
| 48 kHz, 0.75x stereo | 141.13 | 87.37 | 15.504 | 25.074 |
| 48 kHz, 1.5x stereo | 117.45 | 81.91 | 18.623 | 26.678 |
| 48 kHz, changing speed stereo | 140.99 | 88.63 | 15.544 | 24.724 |
| 44.1 -> 48 kHz, 5.1 | 93.93 | 69.22 | 23.319 | 31.601 |
| 48 -> 44.1 kHz, 7.1 | 87.38 | 65.18 | 25.077 | 33.598 |
| 192 -> 48 kHz stereo | 140.11 | 88.89 | 15.641 | 24.634 |
| 8 -> 48 kHz mono | 145.61 | 103.43 | 15.056 | 21.193 |
| 48 kHz, 8x stereo | 133.22 | 85.51 | 16.444 | 25.615 |
| 48 kHz, 0.05x stereo | 144.58 | 102.16 | 15.158 | 21.453 |

Both the 9 x 512 and 11 x 1,024 paired benchmark runs passed all 14 streaming
and construction cases. Streaming allocation count and requested bytes were
zero for both implementations. Construction allocations fell from 264–271
to 3–10 per instance, depending on channel count; requested allocation bytes
also fell in every case. Median construction wall time fell by 31–40%.
Streaming used 22–38% fewer cycles per output sample and delivered 28–62%
higher median wall throughput.

The benchmark fails if the candidate is slower by either paired or absolute
median wall time, uses more measured CPU cycles, or performs more allocations
or requests more allocation bytes. It also checks frame counts and requires
zero streaming allocations. A platform without a supported cycle counter
cannot pass the full gate. The reported performance evidence is specific to
the measured AVX/FMA host; forced scalar/SSE3 correctness and AArch64
compilation do not establish native performance on other CPUs.
