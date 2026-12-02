# Native audio backends and host timestamps

The native audio output layer uses local Rust crates and explicit system API
bindings. Its seven backends are WASAPI, CoreAudio, ALSA, PipeWire, PulseAudio,
JACK, and FreeBSD PCM/OSS.

The [2026-12-02 validation record](performance/2026-12-02-native-audio-host-clock.md)
documents the tested devices, offline builds, regressions, and coverage limits.

## Dependency boundary

Each backend depends directly on `deadlib-audio-core` and `deadlib-os`. The core
depends on `deadlib-spsc`; both support crates have no Rust package dependencies.
Together with Rust's standard library, these are the complete transitive Rust
dependencies of the native backend layer.

System libraries, frameworks, drivers, and audio services remain necessary:

| Backend | Platform | Native runtime interface |
| --- | --- | --- |
| WASAPI | Windows | Windows COM/audio interfaces and system DLLs; MMCSS for thread scheduling |
| CoreAudio | macOS | CoreAudio, AudioToolbox, and CoreFoundation frameworks |
| ALSA | Linux | `libasound`, loaded at runtime |
| PipeWire | Linux | `libpipewire-0.3` and a reachable PipeWire server |
| PulseAudio | Linux | PulseAudio client libraries and a reachable PulseAudio-compatible server |
| JACK | Linux | `libjack` and a reachable JACK server |
| FreeBSD PCM/OSS | FreeBSD | The selected `/dev/dsp` device and its kernel ioctls |

`deadlib-os::dylib` resolves the Unix library symbols and keeps each library
loaded while its function table is in use. The backend build no longer needs
ALSA/PipeWire headers or the old PipeWire C bridge. The application still has
build and runtime requirements outside this audio layer; see the main README.

The ALSA FFI supports 64-bit Linux, including the repository's shipped GNU/Linux
targets. It rejects 32-bit Linux at compile time because the dynamically loaded
`libasound` library's time32/time64 timestamp layout has not been verified. A
32-bit binding must establish that ABI before accepting `snd_htimestamp_t`
output; assuming two C `long` fields can give the library an undersized buffer.

The core remains `#![forbid(unsafe_code)]`. Unsafe system bindings and queue
storage are isolated in the backend/support crates. `deadlib-spsc` allocates its
bounded queues before playback; successful pushes and pops do not allocate.

`deadlib-audio-core::diag` publishes diagnostics through an installed sink.
`deadlib-audio::install_log_sink` connects that sink to the application's `log`
logger while preserving levels and module targets. The native backend crates
therefore do not require a logging package.

## One host timestamp domain

`deadlib-os::host_time::now_nanos()` returns native monotonic host time as a
`u64`. `deadlib-platform::host_time` reexports the same implementation.

| Platform | Host clock | Conversion |
| --- | --- | --- |
| Windows | QPC | Integer tick/frequency conversion to nanoseconds |
| Linux and FreeBSD | `CLOCK_MONOTONIC` | Integer `timespec`/`timeval` conversion |
| macOS | `mach_absolute_time` | Integer scaling by the kernel's Mach timebase |

These timestamps have the native clock's origin. They are not elapsed seconds
since DeadSync started. `deadlib-platform::uptime::{init, since_start}` supplies
the process-relative time used by arrow effects and other animation.

Native timestamps that already use the host domain need only unit conversion.
Backends with a distinct clock still perform an explicit conversion at their
boundary. For example, JACK pairs its microsecond clock with host time, and WGI
input retains its reading-clock conversion. A common representation does not
make those physical clocks identical.

WGI's mapped gamepads and raw controllers share one reading-clock mapper. It
learns the minimum host-time-minus-reading-time difference from fresh readings,
so occasional delayed polls do not pull subsequent input timestamps toward the
poll time. Repeated readings do not update calibration, and zero is a valid
offset. Changing timestamp units requires three consecutive supporting readings;
eight consecutive fresh readings more than 4 ms beyond the current offset trigger
upward recalibration. Missing timestamps break those evidence sequences while retaining
the established calibration. The estimate still includes the smallest observed
delivery delay; it cannot establish that fixed driver latency is zero. Existing
future/stale checks retain their poll-time fallback.

Vulkan calibration selects QPC on Windows and `CLOCK_MONOTONIC` on
Linux/FreeBSD. macOS has no selected calibration domain: MoltenVK's advertised
`CLOCK_MONOTONIC_RAW` uses continuous time, whereas the application's host
clock uses absolute time. Optional display-timing telemetry remains disabled;
if enabled, unavailable host mapping is represented by zero rather than an
identity conversion. This preserves the existing gameplay display-clock policy.
See [MoltenVK's calibrated timestamp implementation](https://github.com/KhronosGroup/MoltenVK/blob/main/MoltenVK/MoltenVK/GPUObjects/MVKDevice.mm)
and [Apple's native clock selection](https://github.com/apple-oss-distributions/Libc/blob/main/gen/clock_gettime.c).

`Instant` remains in input event records, debounce, UI, and elapsed-time
measurements. Authoritative audio/song snapshots and captured gameplay host
timestamps use the native nanosecond domain; they no longer select between an
`Instant` epoch and a QPC epoch when mapping an input to song time.

## Playback anchors and song time

`CallbackInfo::anchor_nanos` is the native host time at which the callback
buffer's **first frame is played**. A backend may derive it from a device
timestamp or estimate it from callback time plus output latency. Zero means no
playback timestamp is available yet. Missing timestamps remain explicitly
unavailable, and timing quality/fallback telemetry describes estimated paths.

`CallbackClockWindow::device_correlated` is separate from the timestamp domain.
It identifies a first-frame anchor derived from a current device-position
observation. `RenderState::render_with_device_clock` publishes that kind of
anchor; position queries use its latest observation and nominal sample rate,
including when the new packet is queued for future playback. Ordinary buffer
estimates continue through `RenderState::render` and the existing callback-window
logic. Both paths use the same host timestamp units.

WASAPI's existing shared-mode correlation between submitted frames,
`IAudioClock::GetPosition`, and QPC is retained. The common timestamp refactor
does not replace it with a fitted device clock. It also retains the existing
mapping from output frames to decoded music positions, including rate changes,
seeks, and cuts. `deadsync-audio-stream` publishes music position and its host
anchor; gameplay maps captured input host times through that snapshot.

Timestamp and frame-origin differences are taken in integer arithmetic before
floating-point conversion. This preserves small deltas after long host uptime
or a large accumulated frame count.

The experimental 16-second device-clock fit, presentation predictor, display
clock policy changes, and SOLA position-map changes from `sync/device-clock`
are outside this refactor.

## Standalone checks on another platform

Package the current working-tree backend sources from the repository root:

```text
python scripts/package_audio_backend_checks.py target/audio-backend-checks.tar.gz
```

The archive contains the ten backend/support crates, `audio-backend-probe`, the
ALSA test fixture source, shared test support, and a minimal Cargo workspace.
It excludes game assets, decoders, and unrelated application crates.
`SOURCE_SHA256.json` records
each packaged file's SHA-256 and the repository HEAD used as its base. The
sources include uncommitted changes, so the base commit alone does not identify
the archive. The packaging command also prints the archive's SHA-256.

Copy the archive to a fresh directory on the target machine and extract it.
With a suitable Rust toolchain and the platform's linker installed, run from
that directory:

```text
cargo test --workspace --offline
cargo run --offline -p audio-backend-probe -- --backend coreaudio --seconds 3 --cycles 2
```

The isolated workspace has no registry dependencies. System library/framework
availability and access to the selected audio service are still required for
native output checks. The main game's full workspace is not an offline build
promise.

Choose the backend appropriate to the target:

```text
audio-backend-probe --backend wasapi --seconds 3 --cycles 2
audio-backend-probe --backend coreaudio --seconds 3 --cycles 2
audio-backend-probe --backend alsa --device default --seconds 3 --cycles 2
audio-backend-probe --backend pipewire --seconds 3 --cycles 2
audio-backend-probe --backend pulse --seconds 3 --cycles 2
audio-backend-probe --backend jack --seconds 3 --cycles 2
audio-backend-probe --backend freebsd --device /dev/dsp --seconds 3 --cycles 2
```

Use the built binary under `target/debug` (with `.exe` on Windows), or run any of
these arguments after `cargo run --offline -p audio-backend-probe --`.
On Linux, run server-backed checks as the user whose audio session is active,
with that session's normal environment. A root SSH session may not have access
to the desktop user's PipeWire, PulseAudio, or JACK server.

## Probe arguments and interpretation

The probe renders **silence**, uses the prepared stream's actual sample rate
and channel count, and opens only the requested backend. It does not silently
switch to another backend when opening fails.

| Argument | Meaning |
| --- | --- |
| `--backend NAME` | Required: `wasapi`, `alsa`, `pipewire`, `pulse`, `jack`, `coreaudio`, or `freebsd` |
| `--seconds N` | Duration per cycle; default `3`, allowed `0.1` through `3600` |
| `--cycles N` | Total open/play/close cycles; default `2`, allowed `1` through `100` |
| `--reopen N` | Alias for `--cycles`; still the total cycle count |
| `--device ID` | Explicit device selection where the backend supports it |

WASAPI accepts an exact endpoint ID or an unambiguous exact device name.
CoreAudio accepts an exact UID or unambiguous exact name. ALSA accepts a PCM
name and FreeBSD accepts a device path. PipeWire, PulseAudio, and JACK currently
use default server routing; the probe rejects `--device` for these backends
because their APIs would otherwise ignore it. Shared mode is used where the
backend exposes an output-mode choice.

The JSONL output reports native host/anchor advancement, emitted-frame
advancement, callback-window consistency, observed callback updates and gaps,
reported output delay, timing quality, fallback/sanity/underrun counters, and
open/close duration. Callback update counts are observations made by polling;
they may be lower than the number of callbacks actually executed. Unknown,
degraded, or fallback timing quality is reported explicitly.

An independent watchdog bounds opening to 15 seconds, observation to the
requested duration plus 5 seconds, and closing to 5 seconds. A timeout produces
a `timeout` record and exit code `124`. Failed opening or consistency checks
produce exit code `1`; successful cycles finish with a `complete` record and
exit code `0`. The probe also checks that frame publication stays unchanged
during a 20 ms observation after closing each stream.

Passing these checks establishes native API/lifecycle operation and timestamp
domain consistency for that run. It does not measure sound at the speakers,
input-to-sound latency, visual alignment, or player timing feel. An ALSA `null`
PCM or a server's virtual sink can exercise software paths but must be recorded
as such rather than counted as physical-device validation.
