# Native audio integration completion — 2026-12-02

The engine's existing native audio format contract is wired through music,
previews, sound effects, embedded WAVE, duration/seek probes and loudness analysis.
This final caller audit found and fixed missing `.oga`/`.wave` aliases in Song-Lua,
missing `.wave` support in online pack previews, and omitted development-profile
optimization for native Ogg and Opus. The current Windows engine checks and build
passed, along with **871 software tests** and the native endpoint invocations
below. The baseline is `defe6451fe003b2133c6506f530e84ccf23994fa`.

The [results bundle](2026-12-02-native-audio-completion-results.json) preserves
commands, source identities, exact logs, failed and successful test attempts,
analysis helpers and results. Log payloads use gzip/base64 with byte counts and
SHA-256 identities. The codec corpus/oracle and throughput measurements in the
earlier reports were not rerun or added to the fresh test count.

## Completed caller and build changes

Song-Lua's shared audio-path predicate now accepts `.oga` and `.wave`, preserving
its case-insensitive behavior. Before the fix, an alias could be omitted from song
music discovery, sent through Lua source loading by `LoadActor`, or ignored by a
global SOUND call before it reached the decoder. The regression exercises lower
and mixed case aliases through discovery, `LoadActor`, `Def.Sound`, native duration
probes, actor Play events, and independent `SOUND:PlayOnce`/`PlayMusicPart` checks.

Online pack indexing and preview selection/download now share the same extension
list, including `.wave`. Explicit mixed-case `#PREVIEW` and `#MUSIC` aliases beat
an available `.ogg` fallback. Stored and deflated entries are extracted exactly
through the existing fake transport; cached indexes rebuild their classification,
and AppleDouble companions remain excluded. No live network is used by these tests.

The root Cargo development profile now sets `opt-level = 3` for
`deadlib-audio-decode-ogg` and `deadlib-audio-decode-opus`, matching the other native
audio packages. The retained verbose compiler commands confirm both optimization
and `debug-assertions=on`. This does not change the release profile, and this pass
makes no new throughput claim. The production dependency graph contains all six
native audio packages and no Symphonia, Lewton, audiopus/opus-sys or FFmpeg Cargo
decoder dependency. Symphonia remains available to comparison tests; Rubato remains
the resampler.

The stale Lewton explanation of near-start Vorbis preview decoding now describes
the retained sequential policy. The Opus packet README explicitly distinguishes
multistream packet support from the engine adapter's mono/stereo mapping-family-0
support. These documentation edits do not change playback policy.

## Engine coverage and existing contracts

| Area | Verified route or status |
| --- | --- |
| FLAC, MP3, Vorbis, Opus and WAVE | `deadlib-audio-decode` dispatches to the native packages. |
| Ogg containers | Native probing selects Vorbis, Opus or FLAC consistently for playback and metadata. |
| Music, looping and previews | The shared audio runtime opens the adapter, retains its actual source cursor, and uses the game decode policy. |
| SFX and embedded audio | File SFX use the adapter; embedded WAVE uses the native WAVE adapter. |
| Duration, preview snapping and loudness | Engine callbacks and analysis use the same decoder facade and applicable timing policy. |
| Song-Lua and online previews | Supported aliases now reach the existing decoder path. |
| Development builds | All six native packages have the intended audio optimization overrides. |

Explicit simfile audio paths retain their existing resolution behavior. The
ITG-compatible fallback for an absent or invalid `#MUSIC` still searches `.ogg`
through the pinned rssp resolver, and Simply Love/Zmod menu-folder discovery keeps
its `.ogg` convention. This pass does not broaden those authored compatibility
policies. Their explicit single-file paths remain separate from discovery.

General Opus cold seeks retain the documented 80 ms preroll policy and can differ
from uninterrupted PCM. The buffered-forward fix remains in place. The earlier
[history investigation](2026-12-01-opus-history.md) and
[buffered-seek report](2026-12-01-opus-buffered.md) explain the measured tradeoffs;
the 640 ms experiment was not adopted as a universal correction. Native decoder
kernel and container behavior otherwise retain the earlier validated contract.

The original missing-EOS and combined legacy-granule/page-damage work is recorded
in the [terminal recovery](2026-12-01-vorbis-terminal-recovery.md),
[preview recovery](2026-12-01-vorbis-preview-recovery.md) and
[playthrough recovery](2026-12-01-vorbis-playthrough-recovery.md) reports. Existing
Vorbis/FFmpeg performance differences and WAVE integration costs remain recorded
measurements, not unresolved decoder dispatch paths.

## Fresh software validation

| Check | Result |
| --- | --- |
| Eleven audio/codec/core/transport/WASAPI packages | 848 passed, zero failed, 115 existing ignored |
| Complete Song-Lua sound suite | 11 passed, zero failed |
| Song-Lua file helpers | 10 passed, zero failed |
| Online archive and preview alias regressions | 2 passed, zero failed |
| `cargo check --offline -p deadsync --bins` | Passed |
| `cargo build --offline -p deadsync --bin deadsync` | Passed |
| Normal production dependency audit | Passed |
| Formatting and diff checks | Passed |

The **871** total counts the four successful software gates once; it excludes
the failed intermediate Lua attempt, filtered tests, and native endpoint runs.
There were **115 existing ignored tests** in the normal gate. Cargo emitted
four output-name collision warnings for `decode`/`inspect` example executables
and PDB files while testing several codec packages together; all test executables
completed. The other accepted gates emitted no compiler warnings.

The first new Lua alias test expected frame precision from `get_length`, while
the existing API truncates its native duration to whole milliseconds. That
attempt passed ten tests and failed the new duration assertion. The corrected
expectations are the existing API values, 5.992 seconds for the existing Opus fixture
and 0.123 seconds for the generated WAVE fixture, represented as `f32` before
widening to Lua. No tolerance or production duration change was introduced. Its
failed log, source patch and executable identity remain in the evidence.

The audio gate preceded that test-only expectation correction and the separate
online caller additions. Each affected gate then ran on its final source; the
engine check/build ran after all code changes. Every captured run checked that its
pinned files remained unchanged during execution. Independent review covered all
final implementation and regression-test changes.

## Longer silent endpoint validation

The ignored WASAPI diagnostic now accepts `DEADLIB_WASAPI_CLOCK_DURATION_SECS`
from 1 through 600, defaulting to 2 seconds per shared path. It allocates a bounded
sample buffer before playback, records actual elapsed time, rejects an early
sample-limit exit, and checks monotonic submitted/device/QPC counters. Existing
summary/sample schemas and the one-millisecond absolute median assertion remain.

The long invocation requests **300 seconds per shared path**, without an injected
stall. A separate **10-second-per-path** invocation forces one **1,000 ms** pause
in submissions. These use the production submission/core clock path and write
only silence. Builds and decoder tests were stopped during the device runs.

The long-run endpoint settings were:

- IAudioClient3 shared: `Speakers (High Definition Audio Device)`, 48,000 Hz, 280 buffer frames, 384,000 device units/second; reported stream latency 0.000000 ms.
- legacy shared: `Speakers (High Definition Audio Device)`, 48,000 Hz, 1056 buffer frames, 384,000 device units/second; reported stream latency 0.000000 ms.

| Scenario | Initialization path | Actual seconds | Observations | Steady signed median error (ms) | Steady maximum absolute error (ms) |
| --- | --- | ---: | ---: | ---: | ---: |
| 300-second run | IAudioClient3 shared | 300.001698 | 112,502 | 0.007099 | 0.020201 |
| 300-second run | legacy shared | 300.009770 | 30,002 | -0.005834 | 0.020500 |
| One-second starvation | IAudioClient3 shared | 10.001391 | 3,378 | 0.007000 | 0.035100 |
| One-second starvation | legacy shared | 10.009031 | 903 | 0.010166 | 0.032500 |

Error is inferred session frames minus endpoint position converted with its
reported frequency, evaluated at that endpoint observation's correlated QPC.
Steady summaries require at least 100 ms of **reported device progress** and a
finite inferred value. This is the existing diagnostic criterion, not a rule
discarding the first 100 ms of wall time. Startup and nonfinite rows are retained:

- 300-second run, IAudioClient3 shared: 39 startup observations; 0 nonfinite inferred observations overall, including 0 after startup. Maximum finite absolute error including startup: 2.332204 ms.
- 300-second run, legacy shared: 12 startup observations; 1 nonfinite inferred observations overall, including 0 after startup. Maximum finite absolute error including startup: 18.508474 ms.
- One-second starvation, IAudioClient3 shared: 39 startup observations; 0 nonfinite inferred observations overall, including 0 after startup. Maximum finite absolute error including startup: 2.509737 ms.
- One-second starvation, legacy shared: 12 startup observations; 1 nonfinite inferred observations overall, including 0 after startup. Maximum finite absolute error including startup: 18.658940 ms.

For the 300-second runs, the first and last 30-second QPC windows give:

| Initialization path | First-window steady median (ms) | Last-window steady median (ms) | Last minus first (ms) |
| --- | ---: | ---: | ---: |
| IAudioClient3 shared | 0.006367 | 0.007500 | +0.001133 |
| legacy shared | -0.005134 | -0.006434 | -0.001300 |

These are descriptive within-run observations, not independent trials or a
physical drift bound. The complete analysis also includes 30-second bins, worst
observations and endpoint progress relative to QPC. The forced pauses were verified:

- IAudioClient3 shared: configured stall 1000 ms, performed=true, largest observed correlated-QPC gap 1000.374 ms.
- legacy shared: configured stall 1000 ms, performed=true, largest observed correlated-QPC gap 1000.318 ms.

No observation is collected during the deliberate sleep. The records establish
behavior before the pause and during subsequent refill, not a continuous error
bound through the interruption. Endpoint-progress/QPC rates in the starvation
analysis include the stalled stream and do not measure physical clock drift.
Its first/last ten-second windows overlap almost completely and are not used as
evidence of long-term stability.

The existing shared/exclusive/shared smoke test also passed, verifying continued
render/clock progress, complete exclusive packets, shutdown and subsequent shared
reopening. It is a lifecycle smoke test, not an exclusive-mode clock-accuracy test.

These results extend the earlier [shared API-clock validation](2026-12-01-wasapi-device-clock.md)
on the available Windows endpoint. They do not measure acoustic output, physical
loopback, end-to-end audiovisual synchronization, other drivers, or Linux/macOS
runtime playback. No maximum-error or drift pass threshold was added. Those
measurement limits remain distinct from the completed native decoder integration.

## Evidence and reproduction

Private run folders are under `target/audio-decoder-ab/completion-20261202`.
The wrapper exclusively creates each named result directory and retains the command,
environment overrides, source hashes, exact log, source diff and test-executable
identities/copies. Repeats must use new labels. Only the selected audio variables
and Cargo target directory are recorded, not the complete process environment.

`analyze_clock.py RUN_DIRECTORY OUTPUT_JSON` independently verifies the native
summaries against all rows, with exact floating-point arithmetic and no tolerance,
and exclusively creates its analysis output. `package.py --check` verifies embedded
payload identities, binds the run metadata and final build's source hashes to those
payloads, and independently recomputes clock medians, maxima, counts, monotonicity
and the reported first/last-window medians without opening an endpoint.
The packaging and report helpers use this run's fixed labels; reproduction should
restore the recorded layout in an isolated checkout or update those paths in a
versioned helper. The bundle records the exact wrapper versions by their
execution-time hashes, including the version before online source pins were added.

Acquired media and earlier codec benchmarks remain in their original reports.
This pass adds no media fixture. The alias regressions reuse existing repository
fixtures, whose hashes are checked against the baseline at packaging time.
