---
name: verify-deadsync
description: Launch and drive the real DeadSync desktop game window in an isolated portable run dir, send keys through the agent input socket, read the current screen, and capture window screenshots and logs as proof. Reach for it to confirm a DeadSync change works in the running game (menus, song select, gameplay, options), not just in tests. Single entry point is /verify-deadsync.
---

# verify-deadsync

DeadSync is a native winit game. There is no web or CLI surface: a user touches a window with a keyboard. Everything goes through `bin/ds` (bash; call it as a command, do not `source` it). It finds the repo from its own path, so any cwd works.

```
DS=<repo>/.claude/skills/verify-deadsync/bin/ds
```

Rules: never run the `deadsync` binary outside a portable run dir (`--help` is not handled: it starts the game on the real user data dir). Kill only pids `ds` started. Bound every wait. `ds` never raises or activates windows, so it does not take focus from the user or other tools. Per-OS details and status (macOS proven, Linux unverified, Windows unsupported): [platforms.md](platforms.md).

## Prereqs / Build

Install the build prerequisites in README.md for your OS first. `ds setup` is idempotent: it checks what it needs (the `rust-version` from `Cargo.toml`, cmake, a Vulkan loader the linker can find), reports exactly what is missing and stops, then makes sure the fixture song exists and runs `cargo build --profile local --bin deadsync` (output `target/local/deadsync`). It also adds `.verify/` (scratch, runs, evidence) to `.git/info/exclude` if it is not already ignored. Re-run it after code changes; `launch` copies the built binary.

- Rust: uses the default toolchain if new enough, else `cargo +<rust-version>` if that toolchain is installed, else tells you to `rustup toolchain install <version>`.
- `ds setup --vendor-deps`: opt-in local fallback that puts cmake in a venv and builds Vulkan-Loader v1.4.369 from source, all under `.verify/`, for machines without those prerequisites.
- Fixture song: `.verify/fixture-songs/Verify/Goin' Under/` (ogg, ssc, bg, bn), a StepMania 5 song shipped in the itgmania repo (GPL-compatible), downloaded on first setup.

## Launch

```
$DS setup
$DS launch [RUN_ID]       # prints the run dir; default id run-MMDD-HHMMSS
```
`launch` creates `.verify/runs/<id>/` as a portable install: copy of the binary, `portable.txt` (the data dir becomes the run dir, so the user's real data is untouched), symlinks `assets`, `courses` (repo) and `songs` (fixture), plus whatever the OS needs to make the copy self-contained ([platforms.md](platforms.md)). It starts the game once so it writes `deadsync.ini`, closes it, sets `WriteCurrentScreen=1`, `LogLevel=Debug`, `MasterVolume=10` (plus any per-OS setting), then starts it for real with `--no-update-check` and `DEADSYNC_AGENT_INPUT=<run>/agent.sock`. Ready = `save/current_screen.txt` exists and says ScreenTitleMenu (it first shows ScreenInit); cap 90 s (`DS_LAUNCH_CAP`). Logs: `<run>/deadsync.log` (game, Debug level) and `<run>/stdout.log`; after `ds clean` they are in `.verify/evidence/<id>/`.

## Doctor

`$DS doctor [RUN]` (read-only; run it first whenever anything looks off). Checks: pid alive and is this run's binary; log says `Portable mode: true` with the run dir as data dir; the renderer the platform expects; `Found 1 packs / 1 songs`; current screen; the agent socket answers `screen`; warns if the window is occluded. Exit 1 on any FAIL.

## Drive

Observation handle: `save/current_screen.txt`; names are in `crates/deadsync-theme/src/screen.rs` (ScreenTitleMenu, ScreenSelectProfile, ScreenSelectColor, ScreenSelectStyle, ScreenSelectPlayMode, ScreenProfileLoad, ScreenSelectMusic, ScreenPlayerOptions, ScreenGameplay, ScreenEvaluationStage, ScreenOptionsService).

```
$DS screen RUN
$DS key RUN enter=ScreenSelectProfile enter=ScreenSelectColor ...   # NAME or NAME=ExpectedScreen, in order
$DS key RUN down up f8                                              # no expectation: short settle only
$DS send RUN 'press Enter'                                          # raw socket line: press|down|up <KeyCode>, screen
$DS wait-screen RUN ScreenSelectMusic [TIMEOUT=30]                  # exit 1 on timeout
$DS wait-log RUN 'TIMING HIT' [TIMEOUT=30]                          # bounded wait for a deadsync.log regex (ERE)
```
Names: enter esc up down left right f8 select (= Slash), or any bare winit KeyCode name (`Enter`, `ArrowDown`, `F8`, `KeyR`). Keys go through the game's agent input socket (`crates/deadsync-shell/src/agent_input.rs`, `crates/deadsync-input/src/agent_command.rs`; replies `ok` / `err <reason>`). It feeds the same input pipeline as the platform backends but skips the window-focus gate, so no focus is needed. It does not exercise the platform's native key backend (see platforms.md). `NAME=Screen` polls (cap `DS_KEY_WAIT`, default 20 s) for that screen and exits non-zero if it never arrives. Every key is appended to `<run>/evidence/actions.log` as `time key reply before after [retry] [expect]`. A key is sometimes silently dropped; with `=Screen`, `ds key` re-presses once after 5 s and logs `retry=1`.

Attract timeout: after 30 s with no input the title menu goes to ScreenInit and back to ScreenTitleMenu (`ATTRACT_TIMEOUT` in `crates/deadsync-theme-simply-love/src/screens/menu.rs`; log `Starting global fade out to screen: Init`). Any key restarts the timer. If a run idles on the title, `ds wait-screen RUN ScreenTitleMenu` before the next key.

Occlusion: when the game logs `Window occlusion changed: occluded=true` it has stopped presenting, so transitions can stall and window captures are stale. `ds doctor`/`ds key` warn and `ds shot` refuses. Keep the game window uncovered while capturing (it is uncovered right after launch); cause and platform details in platforms.md.

Feature recipes: `features/README.md` (index), then `title-menu.md`, `start-song.md`, `options.md`.

## Evidence

```
$DS shot RUN LABEL            # window-only capture -> <run>/evidence/HHMMSS-LABEL.png; look at it
$DS shot --settle RUN LABEL   # repeat captures until two consecutive ones are nearly identical
```
Window capture is per-OS (platforms.md). `--settle` compares 48 px thumbnails (mean pixel diff < `DS_SETTLE_EPS`=1.0, cap `DS_SETTLE_CAP`=15 s) and fails loudly, keeping `...-UNSETTLED.png`. Use it for static screens (SelectMusic, Evaluation) and plain `ds shot` for live gameplay.

Proof standard: exercise the real key path, not `--perf-case` or setters; capture the action (`actions.log`) and the resulting state (screen name plus window screenshot, which you must open and read); verify side effects in `deadsync.log` and files under the run dir. Full-screen captures are not valid evidence. If a path cannot be reached, report the attempted command and the unmet precondition.

## Cleanup

```
$DS stop RUN     # kills only the recorded pid
$DS clean RUN    # run dir removed; evidence/, logs and ini moved to .verify/evidence/<id>/ (path printed)
```
`clean` refuses while the game runs. Run stop and clean after failed attempts too.

## Helpers

`bin/ds` subcommands: `setup [--vendor-deps]`, `launch [ID]`, `doctor [RUN]`, `screen [RUN]`, `wait-screen RUN NAME [TIMEOUT]`, `wait-log RUN REGEX [TIMEOUT]`, `key RUN NAME[=Screen]...`, `send RUN 'line'`, `shot [--settle] RUN LABEL`, `stop RUN`, `clean RUN`. RUN is an id or an absolute path; omitted = newest run. Launch, stop and key sending live in `start_game`, `stop_game` and `sock_send` in `bin/ds`; every OS-specific step is a `plat_*` function there. Environment knobs: `DS_LAUNCH_CAP`, `DS_KEY_WAIT`, `DS_KEY_RETRY`, `DS_TRANSITION_PAUSE`, `DS_SETTLE_EPS`, `DS_SETTLE_CAP`.
