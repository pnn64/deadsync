# Native container seeking, 2026-12-01

Vorbis opening and duration detection now defer to the full Ogg index when the bounded tail probe finds competing physical page interpretations. Opus seeking now preserves unread packets from its starting page, establishes the clock from a usable non-EOS boundary, applies final-page trimming to every affected packet, and recovers normally after a seek beyond EOF.

The baseline is `6eb40c3e6a29743ebbd5e6eeea76fd52d5256fe7`. The [results JSON](2026-12-01-native-container-seeking-results.json) preserves the focused before/after failures, final test gates, reference comparisons, source and executable identities, input hashes, commands, and private reproduction sources. This report covers container correctness. The concurrent device-clock work is documented in [its separate report](2026-12-01-wasapi-device-clock.md).

## Reproduced failures

The original two Vorbis regressions and three Opus regressions were run against the baseline affected production implementations before their fixes. The continuation-only and multi-packet-trim cases were subsequently reproduced against the first Opus candidate. They are separate intermediate findings, not additional recorded baseline runs.

| Implementation under test | Reproduction | Observed failure |
|---|---|---|
| Baseline Vorbis | CRC-valid nested EOS bytes inside an ignored chained stream | The bounded duration probe returned `Some((4199971, 48000))` instead of deferring with `None` |
| Baseline Vorbis adapter | The same terminal framing shape appended to bundled Credits | Duration used the nested granule: `f32` bits `1115895183` instead of `1115892139` |
| Baseline Opus | Seek to frame 18,925 in an untrimmed multi-packet final page | Only 923 of the expected 5,723 suffix frames remained |
| Baseline Opus | The same seek with a 317-frame final trim | The first returned sample already differed from the sequential reference |
| Baseline Opus | Seek well beyond EOF, then return to zero | Restart returned no PCM instead of the 24,331-frame stream |
| Intermediate Opus candidate | A non-EOS page containing only the completion of a continued packet precedes EOS | With a 317-frame trim, the first sample after seeking to 18,925 was wrong |
| Intermediate Opus candidate | Final trim of 1,277 frames across more than one packet | Sequential output contained 23,688 frames instead of 23,371, exposing 317 frames beyond the declared endpoint |

The first attempt at an Opus fixture was invalid for this investigation: its proposed signal decoded to silence. All three tests stopped at the nonzero-signal assertion before exercising their seek assertions. That run remains in `opus-before.log` and is explicitly excluded from the defect evidence. The corrected audible fixture produced the three intended baseline failures in `opus-before-valid.log`.

Historical baseline and intermediate test executable hashes were not separately retained. Their recorded logs and baseline Git identity establish the reproduced paths; final executable hashes must not be interpreted as identities of those earlier runs. The complete nine-container external Opus matrix was run on the final candidate, not on a retained baseline executable.

## Vorbis terminal framing

An Ogg packet body can contain bytes that independently parse as another CRC-valid Ogg page. The failing fixture appends an ignored codec chain after the original Vorbis EOS and puts a plausible selected-stream EOS inside the ignored packet body. Both the outer physical page and the inner byte sequence end at physical EOF. The inner page uses the original Vorbis serial and a granule 1,024 frames beyond the real endpoint.

The [bounded probe](../../crates/deadlib-audio/decode/vorbis/src/seek_playback.rs) previously applied selected-stream and terminal-shape eligibility before accounting for all competing CRC-valid terminal frames. That could hide the outer page because it belonged to another serial or also carried BOS, leaving the inner byte sequence looking authoritative.

The probe now accounts for every CRC-valid page candidate ending at physical EOF before applying selected-stream eligibility. More than one terminal interpretation causes the bounded path to defer. The existing full index follows the actual physical framing, identifies one unchanged Vorbis stream plus an ignored physical stream, and preserves the original duration and PCM. This keeps the existing bounded read window and the ordinary unambiguous fast path; it does not add a new whole-file scan to successful bounded opens.

The [native regression](../../crates/deadlib-audio/decode/vorbis/tests/seeking.rs) checks bounded open and both duration probes against a valid full index. It covers an ignored one-page BOS/EOS chain and a separate ignored BOS followed by its EOS. The [adapter regression](../../crates/deadlib-audio-decode/tests/vorbis_recovery.rs) applies both transformations to Credits and requires the intact control's duration, frame hint, format, complete PCM, final cursor and EOF behavior. The native fixture is constructed from the bundled small stereo fixture; the adapter fixture uses the real Credits asset. Their source hashes and fixture input hashes are retained in the JSON.

## Opus packet retention and timing

The [Opus adapter](../../crates/deadlib-audio-decode/src/opus.rs) collects a page's packets to establish their source clock. Previously, when seeking reached the requested position partway through that collection, packets later in the collection were dropped even though the underlying container cursor had already advanced past them. The adapter now retains those packets in an iterator, and subsequent decoding consumes them before reading more container data. Pending decoded PCM still advances the public cursor only when returned to the caller.

An EOS granule can trim decoded output, so subtracting that page's packet durations from its final granule does not establish an untrimmed starting clock. [Page selection](../../crates/deadlib-audio-decode/src/opus/ogg.rs) now starts from a usable preceding non-EOS boundary or restarts from the stream beginning. The fallback walk uses the same packet-boundary helper as the main search. A page that only finishes a packet begun earlier can no longer replace the beginning required to decode that packet.

The continued-packet regression makes this distinction explicit. A 300-byte padded silence packet is split into 255 bytes on one page and 45 bytes on the next. The next page contains only that continued completion. Starting capture there discards the unavailable packet; using the following EOS granule would then shift the reconstructed clock by the final trim. Preserving the earlier usable boundary avoids that calculation. The external reference also verifies that the padded packet decodes identically to the original unpadded silence packet.

Final-page trimming is now applied to every packet on an EOS page. Each packet is limited by the final granule minus the raw decoded position before that packet. The adapter still consumes the page until its last packet; a fully trimmed packet does not itself terminate container consumption. This covers a shortened earlier packet followed by fully discarded packets. [RFC 7845 section 4.4](https://www.rfc-editor.org/rfc/rfc7845.html#section-4.4) defines the retained samples from the final page's granule difference and recommends, rather than requires, keeping the discarded amount within the last packet.

Restarting from the beginning reparses the headers and restores preskip, decoder state and the zero-based emitted cursor. A seek past the available output finishes at the actual endpoint, and a later seek to zero starts normally. The tests include both an ordinary distant target and `u64::MAX`. Remaining seek distance stays in `u64` until it is compared with the bounded decoded packet size, avoiding premature narrowing to `usize`.

The existing 80 ms seek-preroll policy remains. These changes do not modify the Opus codec kernels. The retained encoded collection is the page collection already required by seeking; normal sequential playback does not acquire a new page buffer or an extra per-packet allocation path.

## Validation and reference qualifications

| Check | Final result | Scope |
|---|---|---|
| Four-package normal suite | 300 passed, 0 failed, 90 ignored; no compiler warnings | `deadlib-audio-decode-vorbis`, `deadlib-audio-decode`, `deadlib-audio`, `deadsync-audio-stream` |
| Focused container regressions | Both Vorbis tests and all six Opus tests pass | Included in the 300-test total |
| Vorbis duration/snap/seek records | All 61 records match both retained references | Sixty bundled assets plus the legacy missing-granule fixture |
| Vorbis whole-file PCM and metadata | All 589 files pass | 60 bundled files, 528 upstream files and one floor-0 fixture; pinned libvorbis PCM after the established channel-order mapping |
| Opus whole-file native PCM | All nine synthetic containers are byte-exact | Pinned floating-point libopus 1.6.1 packet decode with independently applied construction preskip and trim |
| Opus seek suffixes and cursors | All 108 requests are exact | Twelve ordered requests per container, including repeated positions, EOF, two fresh-reader beyond-EOF targets and return to zero |
| FFmpeg 7.1 secondary comparison | Three of nine whole files exact; combined command exits 1 | Six files differ by one LSB in both channels of one stereo frame; all dimensions match |
| Explicit FFmpeg 9.1 secondary comparison | All nine whole files exact; combined command exits 0 | Same native executable and decoding flags; all 108 native suffixes and cursors remain exact |

The Opus matrix uses three layouts: ordinary audio pages, the continued-packet layout, and a stream whose first audio page is also EOS. Each is tested with trims of 0, 317 and 1,277 frames. Every fixture contains 26 packets of 960 frames at 48 kHz, with 312 preskip frames. Emitted lengths are therefore 24,648, 24,331 and 23,371 frames. The first twenty packets are silence and the last six contain a changing signal encoded by pinned libopus 1.6.1 using mono restricted-lowdelay CELT, full bandwidth, 24 kbit/s VBR and complexity 10. Decoding uses stereo output. The signal has verified nonzero, varying samples; the silence before it isolates container positioning from decoder warm-up.

The raw reference is produced by directly decoding those fixed packets with the pinned C library. The harness applies the known preskip and trim from the fixture construction and compares native seek output with slices of that PCM. FFmpeg's `libopus` decoder separately parses each complete container. This is not a comparison with FFmpeg's seek implementation, and the synthetic silence-prerolled cases do not establish arbitrary Opus seeking or general codec coverage.

The initial external command selected `ffmpeg` from PATH, which reported version 7.1. At emitted stereo frame 23,402, interleaved sample indices 46,804 and 46,805, that executable returned `-1120`; pinned libopus and native decoding returned `-1119`. All other samples matched. The corresponding raw frame is 23,714 after adding preskip. All three layouts with trims 0 and 317 retain that frame, giving six differing containers. A 1,277-frame trim removes it, so those three containers match.

The original combined gate's exit code **1** is preserved. Its native comparisons passed; its exact FFmpeg comparisons did not. The follow-up selected the retained FFmpeg 9.1 executable explicitly and passed all comparisons. No `request_sample_fmt` option or other decoding flag was added between the runs. The exact numerical source of the 7.1 difference was not isolated. The JSON records both versions, both result sets, the unchanged native executable hash, the pinned libopus DLL hash, and the explicit 9.1 executable plus relevant DLL hashes. The PATH 7.1 executable and DLL hashes were not captured at execution time and are marked unavailable.

The Vorbis guard runner built fresh release audit binaries in a new target directory. It checked the duration, frame hint, final cursor, channel count, sample rate, normal EOF and whole-file PCM against the retained metadata and pinned oracle. Its production/source snapshot was unchanged throughout. The 61 timing rows are exact record comparisons with the immediately preceding saved output and the older historical output; they are not elapsed-time measurements. No fresh corpus seek replay was performed. In particular, the prior report's 18,024 seek windows are not counted as new checks here.

The final 300-test suite preceded one formatting-only wrap in the new Vorbis adapter assertion. The final hashes include that wrap; production and test behavior were unchanged. Root subsequently passed `rustfmt --check` across all fourteen changed or new Rust files. Independent source review identified the two Opus follow-up cases before their regression runs and found no remaining blocker in the final container changes. Source review and metadata packaging are separate from executable validation.

## Reproduction and retained identities

The exact command argument arrays and captured logs are embedded in the results JSON. The relevant recorded commands, run from `C:\GitHub\deadsync`, are:

```powershell
cargo test --offline -p deadlib-audio-decode-vorbis --test seeking bounded_probes_defer_nested_eos_bytes_in_an_ignored_chain -- --nocapture
cargo test --offline -p deadlib-audio-decode --test vorbis_recovery nested_eos_in_ignored_chain_keeps_original_duration_and_pcm -- --nocapture
cargo test --offline -p deadlib-audio-decode --test opus_seeking -- --nocapture
cargo test --offline -p deadlib-audio-decode-vorbis -p deadlib-audio-decode -p deadlib-audio -p deadsync-audio-stream
python target/audio-decoder-ab/integration-20261201/check-vorbis-guards.py --out target/audio-decoder-ab/integration-20261201/vorbis-guards-final
cargo build --offline --release --manifest-path target/audio-decoder-ab/opus-seek-20261201/Cargo.toml --target-dir target/audio-decoder-ab/opus-seek-20261201/build
python target/audio-decoder-ab/opus-seek-20261201/corroborate.py --native target/audio-decoder-ab/opus-seek-20261201/build/release/opus-seek-audit.exe --output target/audio-decoder-ab/opus-seek-20261201/final
python target/audio-decoder-ab/opus-seek-20261201/corroborate.py --native target/audio-decoder-ab/opus-seek-20261201/build/release/opus-seek-audit.exe --ffmpeg target/opus-lab/ffmpeg-shared-9.1/ffmpeg-9.1-full_build-shared/bin/ffmpeg.exe --output target/audio-decoder-ab/opus-seek-20261201/final-ffmpeg-9-1
```

For a repeat, use new result directories and rebuild the audit executable after any production change. The Vorbis guard runner refuses an existing output directory and performs its own fresh release build. The tracked regression tests use embedded packets and existing repository fixtures; they do not require an external encoder. Reconstructing the private Opus provenance uses `python target/audio-decoder-ab/opus-seek-20261201/generate_fixture.py` and the retained pinned DLL. That generation source, packet bytes and encoder-input/raw-output hashes are included in the JSON.

The package also embeds the private Ogg fixture generator, both release harness sources and manifests, guard runner, corroboration runner, log wrapper and packaging helper. The external corpus, historical TSV inputs and compiled reference libraries are identified by their retained paths and hashes; their media/binary contents are not embedded. Corpus rows preserve every input hash and PCM hash in compact arrays. The metadata-only packaging check is:

```powershell
python target/audio-decoder-ab/integration-20261201/package-native-container.py --check
```

This check parses saved evidence, verifies final source and binary identities, verifies the retained Opus PCM hashes and secondary-comparator differences, and recalculates the reported counts. It does not invoke a codec, build, test or benchmark. The container work makes no new throughput, broad damage-recovery, arbitrary Opus-preroll, or physical-device validation claim.
