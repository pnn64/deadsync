# Audio rate and pitch controls at EOF, 2026-12-01

Rate and pitch changes now complete their generation handoff when a music decoder has reached EOF or is finishing without another output block. The renderer retires the old active and queued audio, then produces silence without stale source-timing records. Repeated controls after completion work through the reclaimed writer, and a subsequent play request starts normally with its own samples and source position.

The baseline is `58e11ddfea3e025d132f2a232dfaa6dae99405a4` (`fix(audio): handle terminal Vorbis seeks and empty replacements`). This follow-up resolves the live rate/pitch limitation identified in that report. [The results JSON](2026-12-01-audio-eof-controls-results.json) contains the baseline failures, candidate test records, source hashes, complete test logs and the small validation helper.

Two distinct paths could miss the handoff. While the decoder was running, its backpressure generation advanced only when a new output block reached the queue. A control arriving after the final block could update the requested generation without updating backpressure. Finalization then rejected that generation mismatch and never announced readiness. After the worker exited, the runtime retained its finished thread handle; later controls updated its atomics and notified a thread that could no longer publish anything.

The renderer intentionally keeps old audio until the exact requested generation is ready. This normally allows a live transition to prepare enough replacement audio. At EOF, however, no replacement arrives. The game has already cleared its position map for the new generation, while the callback can continue playing old samples and reporting old timing tags. Pausing keeps the old block in place indefinitely, making the defect especially clear.

The defect was reproduced against the committed production implementation before changing it:

| Regression | Baseline result |
|---|---|
| Command after actual worker-thread exit | The next callback returned 32 samples of 12,000 instead of 32 zeros |
| Pending command before a gated empty completion | The next callback also returned 32 old samples instead of silence |
| Public runtime control after terminal readiness, while paused | Old audio and timing remained until the five-second failure watchdog |

Both internal runtime regressions failed on their intended stale-PCM assertions. The public playback regression failed with `rate change after EOF retained old audio and timing`. Full baseline output is retained in the JSON. Baseline executables were not retained; these are correctness reproductions rather than paired performance measurements.

Completion now belongs to the worker's control state rather than its last submitted block. After decoding ends, the worker marks itself completed, then publishes readiness for its owned control generation unless cancelled. Normal completion, decode errors, and caught unwinds use this terminal handoff. The original decode result remains intact. Caught-panic handling is relevant to unwind-enabled development/test profiles; shipped abort profiles do not recover from panics.

The manager stores each control's generation and checks whether the worker has completed. If it has, the manager stops and joins the worker, reclaims its exclusive writer, and then publishes the command's readiness. It retains a completed-track flag so later controls can complete through that writer too. Play and Stop clear the flag, and controls on idle or stopped transports remain no-ops.

The cross-thread handshake uses four sequentially consistent operations: the manager's generation store and completion load, and the worker's completion store and terminal generation load. If the manager sees an unfinished worker, the ordering requires the worker's later terminal read to observe that command or a later one. If the manager sees completion, joining before its readiness store prevents an older terminal store from overwriting the command. The code documents this pairing; replacing those operations with independent release/acquire accesses would lose the both-sides-cannot-miss guarantee.

The cancellation guard remains. Publications use the worker's owned control generation or the manager command's generation, rather than a global generation that might already belong to a later queued command. No render callback change, per-packet synchronization change, DSP arithmetic change, production lock, dependency, or extra PCM buffer is introduced. Ordinary prefill and render-drain pacing remain in place. The obsolete backpressure finalizer and its internal-flag-only test were removed; observable short-stream readiness remains covered by the renderer regressions.

Validation passed:

- **189 tests passed, zero failed, zero ignored**, across `deadlib-audio`, `deadlib-audio-core`, and `deadsync-audio-stream`, with no compiler warnings.
- Three focused runtime tests cover actual thread exit before controls, pending controls before an empty completion with cancellation variants, and a deliberately held older terminal readiness snapshot. The last case holds that snapshot until the manager has stored the new generation and begun reclaiming the worker, then verifies that its late store cannot defeat the new readiness.
- The public playback test covers rate-only, pitch-only, successive distinct generations, and repeated controls. Its short fixture is below the prefill threshold, so observing readiness establishes terminal completion. Only 16 frames are consumed before pausing again; the stale queue cannot disappear by natural playback while the test waits.
- Two subsequent callbacks must contain silence with no timing records. A new play request then produces exact `-7000` samples at source frames 512 and 528, followed by EOF. Existing live looping changes, partial valid output after decode errors, empty replacements and damaged Vorbis playback still pass in the same integration test.
- Formatting, whitespace checks, and independent source review pass. Unit tests that mutate the global music clock share a test-only lock; worker threads never acquire it.

The focused checks are included in the 189-test count, not additional unique tests. The full suite ran on the final production code. Review then tightened only the held-snapshot test gate; all three runtime tests were rerun successfully on that final test version. The scheduled publication fixture checks the identified ordering hazard, while the sequential-consistency argument covers the publication handshake; this is not an exhaustive interleaving model checker. No decoder panic was injected.

Run the relevant checks from the repository root:

```powershell
cargo test --offline -p deadlib-audio --lib stream::runtime::tests
cargo test --offline -p deadlib-audio --test playback
cargo test --offline -p deadlib-audio -p deadlib-audio-core -p deadsync-audio-stream
rustfmt --edition 2024 --config skip_children=true --check crates/deadlib-audio/src/stream.rs crates/deadlib-audio/src/stream/runtime.rs crates/deadlib-audio/src/stream/silence_perf_tests.rs crates/deadlib-audio/tests/playback.rs
git diff --check
```

The behavior at a completed decoder is an empty transition: it retires the previously decoded tail. It does not regenerate those samples at a new rate or pitch. Active decoding still follows the existing live-change path. This change has no new throughput claim or physical device-clock measurement. Fresh validation is confined to the affected software control, playback, transport and timing paths; the preceding decoder corpus/oracle results are recorded in the earlier report and were not rerun here.

The remaining audio work includes source-clock behavior when healthy playback later crosses damage, broader malformed/chained/multiplexed layouts, measured performance gaps, and physical-device buffering and clock validation.
