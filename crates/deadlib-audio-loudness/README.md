# deadlib-audio-loudness

Dependency-free streaming PCM16 integrated loudness and true peak, for
DeadSync's ReplayGain 2.0 analysis. No decoder or resampler dependency.
The pinned `ebur128 0.1.11` reference is a dev dependency only.

## Compatibility

The analyzer implements the production `Mode::I | Mode::TRUE_PEAK` contract
with the default channel layout, 1â€“8 interleaved channels and rates
16â€“2,822,400 Hz. It retains the reference's fourth-order K-weighting,
400 ms gates at 100 ms intervals, absolute and relative gating, channel
weights, sample peak, and 4x/2x true-peak FIR (sample peak only at 192 kHz
and above). Queries do not flush or pad the stream. The original filter
and accumulation order is retained, including the wrapped gate order.
The scalar, SSE2 and AVX peak paths keep the same f32 coefficient rounding
and separate multiply/add order; dispatch does not raise the CPU baseline.
For mono and stereo, the K-weighting loop also adds up the four overlapping
gates as it reads and overwrites the ring, each in the reference's order. A
gate that wraps is completed later in the same pass, and queries complete
pending gates on a copy. Rates whose ring is longer than a gate, and wider
layouts, still sum every gate separately. The peak filter skips the phase that
only reproduces input samples, and groups of 16 output frames whose samples
cannot exceed the current peak.
At 16 and 17 Hz, the reference's rounded ring is shorter than its first
gate and panics; this implementation ensures enough space for the gate.
The ReplayGain wrapper retains its original decode, gain and cache semantics.

The MIT notice for the adapted portions of ebur128 is in
`src/THIRD_PARTY_LICENSES.txt`.

## Verification

```sh
python tools/reference-tests/run.py test --release --locked -p deadlib-audio-loudness -p deadlib-audio-analysis -p deadsync-audio-replaygain
cargo tree --locked -p deadlib-audio-loudness -e normal
cargo tree --locked -p deadsync-audio-replaygain -e normal
```

The differential suite compares exact f64 loudness and per-channel peak
bits (with NaN equivalence), as well as the production f32 conversions.
It covers every accepted channel count, common and irregular sample rates,
oversampling thresholds, randomized PCM, near-gate levels, silence, DC,
tones, impulses, clipping, incomplete blocks, history growth, malformed
frames, packet boundaries, and forced scalar/SSE2/AVX kernels where
supported. The analysis tests also compare decoded MP3 (multiple timeline
options), Opus and bundled Ogg audio with the old decoder/analyzer path
and compare the resulting playback gain bits.

## Paired performance benchmark

```sh
python tools/reference-tests/run.py run --release --locked -p deadlib-audio-loudness --example compare -- 7 12
```

The same generated PCM input and packet sizes feed both analyzers.
Each trial checks exact output, alternates baseline/candidate order,
measures elapsed time and throughput, counts allocation/reallocation
calls and requested bytes, and on Windows measures thread CPU cycles
with `QueryThreadCycleTime`. The streaming measurement includes final
loudness and per-channel true-peak queries, but excludes construction
and decoding; setup measures 200 warm constructions and destructions
per trial. The harness returns failure if a per-case median regresses
in any available metric. Other platforms report cycles as unavailable.

Final paired run, 2026-12-03: Windows x86-64 MSVC, Intel Xeon E5-2696 v4,
Rust 1.100.0, workspace release profile (opt-level 3, fat LTO),
7 paired trials, 12 seconds of audio per trial. Reference is ebur128
0.1.11 with its production default features. All 11 streaming and
11 setup gates passed; zero streaming allocations for both engines at
these lengths, and construction fell from nine allocations to two.
Median construction throughput improved 1.08â€“1.94x. Across individual
paired streaming trials the speedup ranged from 2.35x to 4.25x.
An earlier seven-trial run also passed all 22 median gates (2.52â€“4.26x
median streaming speedup).

| Sample rate | Channels | Input | Throughput speedup | Candidate / baseline cycles |
|---:|---:|---|---:|---:|
| 22,050 | 1 | Music-like | 3.92x | 25.6% |
| 44,100 | 1 | Music-like | 3.84x | 26.0% |
| 48,000 | 1 | Music-like | 4.02x | 24.9% |
| 44,100 | 2 | Music-like | 2.80x | 35.7% |
| 48,000 | 2 | Music-like | 2.82x | 35.5% |
| 48,000 | 2 | Noise | 2.86x | 34.9% |
| 48,000 | 2 | Silence | 2.79x | 35.8% |
| 48,000 | 6 | Music-like | 2.95x | 33.9% |
| 48,000 | 8 | Music-like | 2.97x | 33.6% |
| 96,000 | 2 | Music-like | 2.64x | 37.9% |
| 192,000 | 2 | Music-like | 2.49x | 40.2% |

These are analyzer measurements on one machine; they are not whole-game
speedups or evidence of equivalent performance on unmeasured hardware.
