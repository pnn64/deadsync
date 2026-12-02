# Native audio backends and host clock validation

Date: 2026-12-02.

The refactor was implemented as working-tree changes on `main`, based on
`436ae089eeb8300d1aefce416eceff2a786886ae`. The experimental
`sync/device-clock` branch remained at
`6650d037a3901001647029d701d28df7a0baef76`; it was not merged.

## Scope and invariants

All seven native audio backend manifests now depend only on local
`deadlib-audio-core` and `deadlib-os`; the core depends only on local
`deadlib-spsc`. `cargo tree --locked --offline --target all` confirmed that
complete Rust dependency graph for every backend. Native system libraries,
frameworks, and audio services remain runtime requirements.

Audio first-frame anchors, input event timestamps, audio snapshots, and
gameplay mapping share native monotonic host nanoseconds. The old callback
clock-source selector and duplicate `Instant` snapshot anchor are removed.
Process-relative animation time has a separate uptime helper. Existing
debounce behavior, song/output-frame mapping, and the callback-window
estimator remain in place. The recent shared WASAPI submitted-frame/device
position correction and its `device_correlated` policy are preserved.

The experimental fitted device clock, presentation prediction, gameplay display-clock
policy changes, and SOLA mapping changes were not included. See
[the native backend contract](../native-audio-backends.md) for the API and
repeatable standalone checks.

The refactor also covers missing timestamp handling, integer subtraction before
floating-point conversion at large host/frame origins, coherent callback-window
publication, PipeWire graph-versus-stream units and queued frame counts, JACK
clock pairing and latency quality, and CoreAudio host-timestamp validity.
CoreAudio callback state is retained if native disposal fails, preventing a
native callback from retaining a pointer to freed state.

## Native output checks

Each probe below rendered silence for two three-second open/play/close cycles.
Checks required advancing host time, playback anchors and output frames,
consistent callback windows, and stopped frame publication after close.

| Host | Backend | Output / server | Result |
| --- | --- | --- | --- |
| Windows x86_64, Rust 1.100.0 | WASAPI shared | Speakers (High Definition Audio Device), 48 kHz stereo | Both cycles passed |
| Linux x86_64, Rust 1.97.1 | ALSA | SOF SoundWire speaker, `plughw:0,2`, 48 kHz stereo | Both cycles passed |
| Linux | PipeWire | Existing user's default PipeWire sink, 48 kHz stereo | Both cycles passed |
| Linux | PulseAudio API | Existing PipeWire Pulse server, 48 kHz stereo | Both cycles passed |
| Linux | JACK API | PipeWire JACK compatibility library, 48 kHz stereo | Both cycles passed |
| macOS x86_64, Rust 1.100.0 | CoreAudio | Built-in Output, 44.1 kHz stereo | Both final cycles passed |

The Mac cycles were repeated after the callback-disposal fix. All final cycles
had zero host/frame regressions, invalid windows, distant anchors, underruns,
or timing-sanity failures, and ended with trusted timing quality. Startup
missing-anchor samples were visible rather than converted to invented
timestamps: the first PipeWire run had 93, Pulse had one, and CoreAudio had
seven. PipeWire also reported temporary fallback quality around startup and
reopen. Polling observes a lower bound on callback counts.

The Linux ALSA `default` alias was absent; explicitly selecting its speaker
passed. The existing audio services were left running. JACK coverage used
PipeWire's compatibility library, not a standalone JACK daemon.

These are native transport, clock-domain, and lifecycle checks. They do not
measure acoustic output, input-to-sound latency, visual alignment, or player
timing feel.

## WASAPI regression checks

The existing opt-in native tests passed for legacy shared rendering, selection
of the modern driver's minimum period, and shared → exclusive → shared
reopening. The tested endpoint used a 128-frame modern period; the modern
shared buffer contained 280 frames, and exclusive packets contained 128 frames.

The production shared-clock diagnostic ran for two seconds per path, both
normally and with a 50 ms render-thread stall. Its reference was a fresh
`IAudioClock` position/QPC pair, not acoustic loopback. Counters advanced and
all four runs passed their assertions.

| Path | Injected stall | Signed median error, frames | Maximum absolute error, frames |
| --- | ---: | ---: | ---: |
| IAudioClient3 shared | 0 ms | -0.587168 | 0.761584 |
| Legacy shared | 0 ms | -0.601584 | 0.814416 |
| IAudioClient3 shared | 50 ms | 0.340800 | 0.969600 |
| Legacy shared | 50 ms | -0.601600 | 1.219200 |

At this endpoint's 48 kHz rate, the largest reported error was 0.0254 ms.
These short runs validate retention of the existing device-position correction;
they do not establish an accuracy improvement over main or other endpoints.

## Automated checks

- The Windows application passed `cargo check --locked --offline --bin deadsync`.
- The final Windows audio/support gate passed 244 tests, with six opt-in tests
  initially ignored. The relevant native tests were then run explicitly as
  described above. Final core publication/position checks were rerun after the
  last support-source changes and passed.
- The Windows input/platform/gameplay library run passed, including all 976
  gameplay tests and 98 input tests.
- Isolated backend workspaces built and tested offline with no registry
  dependencies on both supplied nodes. The full Linux run passed 167 tests
  with seven ignored; the full Mac run passed 154 with one ignored doctest.
  Subsequent affected checks passed after the final ABI and disposal fixes:
  Linux OS 7/7, Mac OS 6/6, and CoreAudio 7/7. The supported GNU64 backend
  runtime behavior did not change after its native probes.
- All 42 separate ALSA fixture cases passed, covering enumeration, failed-probe
  cleanup/messages, delay and fallback behavior, extreme clock-health state,
  rate boundaries, and all 2,048 capability masks. The fixture retained its
  required `DT_NEEDED` entry for `libasound.so.2`.
- Native input/platform checks passed 109 tests on Linux and 93 on macOS.
  These included the native input kernels, deadline advancement and frame
  pacing. No input listeners were launched or user input captured.
- The complete `deadlib-os` test harness cross-linked for i686 musl using Rust's
  bundled linker and libc. All four host-clock tests passed when that ELF32
  executable ran on Linux, exercising the actual time64 symbol and structure
  layout. Three dynamic-loader tests were filtered because static musl uses
  loader stubs. The check exposed and fixed an unnecessary musl `-ldl` link.
- The FreeBSD PCM backend and its local dependencies passed
  `cargo check --offline -p deadlib-audio-backend-freebsd-pcm --target x86_64-unknown-freebsd`
  against the final clock declarations. This was compilation only.
- Formatting checks for new support/probe code and `git diff --check` passed.

The native Unix bindings were exercised on 64-bit Linux/macOS, with the
additional host-clock-only i686 musl check. The ALSA FFI now explicitly rejects
32-bit Linux because a dynamically loaded library's time32/time64 timestamp
layout cannot be safely inferred from its symbol name. Windows 32-bit behavior
is not changed by that guard.

The Vulkan clock-domain boundary was also reviewed against the native source.
macOS explicitly has no matching host calibration domain; optional display
telemetry remains disabled and unavailable host mappings remain zero. No Mac
GPU calibration or presentation-accuracy result is claimed here.

## Broader shell and architecture checks

The shell's StepMania 3.95 atlas assertion is unchanged from HEAD: its PNG is
168 × 168, while the existing test expects 336 × 336. The test, atlas definition,
and PNG were verified identical to HEAD. No asset or decoder change was made.

With `RUST_MIN_STACK=33554432`, 467 executed shell tests passed: 465 in the
suite and two Paperclip fixture tests on sequential retries after temporary
disk exhaustion. Twelve tests were ignored and the unchanged atlas test was
excluded. The default-stack route test overflows its `song-lua-prepare` worker.
This was reproduced on pristine HEAD `436ae089` with `RUST_MIN_STACK` absent:
the isolated route test failed with the same worker stack overflow (Cargo exit
101). All 2,655 tracked Rust/Cargo files were verified against HEAD; 14 local
fixture files required to compile the existing tests were copied separately
with recorded hashes. The overflow therefore predates this refactor. The
larger-stack shell run remains a qualified validation result, not a production
stack-size fix.

The architecture run passed 205/207 checks initially. One failure was caused by
new doc comments naming a platform crate inside deterministic gameplay; the
comments were corrected and that check then passed. The remaining Simply Love
compositor assertion fails before reaching the changed uptime assertion. Its
relevant test body and compositor source are unchanged from HEAD (compositor
blob `5be05e4c6f47938dd393e7f91453a04e5592097b`).

## Evidence and reproduction

Local raw logs, JSONL probe records, source manifests, isolated validation
drivers, and build inventories are retained under `target/host-clock-refactor/`.
They are generated artifacts and are not required by the application.

The initial full offline backend workspace used 57 source files with archive
SHA-256 `15d7f6e27db2b6ba1c78ad678865738eb86ebb4ba99b29e7ed16b344926bb7b7`.
Later lifetime/ABI fixes were validated with the affected tests above. The
final reproducible source snapshot is `native-checks-final.tar.gz`, containing
57 source files, with archive SHA-256
`feb67dd0f510b0d5c8b186222b0a7c3627c0f9c3213e62351e6d38891fea5967`.
Its `SOURCE_SHA256.json` identifies the individual working-tree source bytes;
the base commit alone does not identify uncommitted changes.

To create a fresh snapshot and repeat the backend checks, use
`scripts/package_audio_backend_checks.py` and the commands in
[Native audio backends](../native-audio-backends.md). The package records fresh
file mtimes so re-extracting updated source does not leave Cargo using an older
build because of epoch timestamps.
