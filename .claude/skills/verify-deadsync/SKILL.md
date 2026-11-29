---
name: verify-deadsync
description: Launch and drive the real DeadSync desktop game window on beast (macOS, Metal) in an isolated portable run dir, send keys, read the current screen, capture screenshots and logs as proof. Reach for it to confirm a DeadSync change works in the running app (menus, song select, gameplay, options), not just in tests. Single entry point: /verify-deadsync.
---

# verify-deadsync

DeadSync is a native winit/Metal game. There is no web or CLI surface: the user touches a window with a keyboard. Everything goes through `bin/ds` (bash; the agent shell is zsh, so always call it as a command, never `source` it).

```
DS=/Users/drew/src/github.com/wellsstar/deadsync/.claude/skills/verify-deadsync/bin/ds
```

Rules: never run the `deadsync` binary outside a portable run dir (`--help` is NOT handled, it starts the game on the real data dir `~/Library/Application Support/deadsync`). Kill only pids `ds` started. Another agent session may be using beast; leave its processes alone. Bound every wait. Send keys only to a window you launched.

## Prereqs / Build

`ds setup` is idempotent (rebuild it after pulling the agent-input hook; `launch` copies `target/local/deadsync`) and does all of this under `.verify/` (git-excluded) when missing:
- cmake + ninja in a uv venv at `.verify/venv` (no Homebrew cmake on beast; no ad-hoc `brew install`).
- Vulkan-Loader v1.4.369 (+Headers) built from source into `.verify/vulkan/lib` (the binary links `libvulkan.1.dylib`; the renderer in use is Metal).
- Rust 1.100 (`rustup toolchain install 1.100`; the default 1.99 is too old).
- fixture song `.verify/fixture-songs/Verify/Goin' Under/` (ogg, ssc, bg, bn) from the itgmania repo.
- `cargo +1.100 build --profile local --bin deadsync` with `PATH=.verify/venv/bin:$PATH LIBRARY_PATH=.verify/vulkan/lib` -> `target/local/deadsync` (~30 s incremental).

Brewfile alternative for Drew (replaces the venv + source-built loader): `brew "cmake"`, `brew "vulkan-loader"`, `brew "molten-vk"`. `ds` does not use them; if adopted, point `VULKAN_LIB` in `bin/ds` at `$(brew --prefix vulkan-loader)/lib`.

## Launch

```
$DS setup                 # once per checkout/build; rebuilds after code changes
$DS launch [RUN_ID]       # prints the run dir; default id run-MMDD-HHMMSS
```
`launch` creates `.verify/runs/<id>/` as a portable install: copied (and ad-hoc codesigned, rpath `@executable_path`) binary, `libvulkan.1.dylib`, `portable.txt` (data dir = run dir), symlinks `assets` `courses` (repo) and `songs` (fixture). It starts the game once to let it write `deadsync.ini`, stops it, sets `VideoRenderer=Metal`, `WriteCurrentScreen=1`, `LogLevel=Debug`, `MasterVolume=10`, then starts it for real with `--no-update-check`. Ready = `save/current_screen.txt` exists and says ScreenTitleMenu (the file first shows ScreenInit) (cap 90 s, `DS_LAUNCH_CAP`). `ds` finds the repo from its own path, so it can be called from any cwd. Logs: `<run>/deadsync.log` (game, Debug level) and `<run>/stdout.log`; after `ds clean` they are in `.verify/evidence/<id>/`. The window appears on beast's screen. After a code change, `ds stop` + `ds clean` + `ds launch` a new id (the binary is copied at launch).

Without `assets/` next to the binary the game crashes (Metal assert) and macOS opens a "Problem Reporter" window; `ds stop` kills the one tied to our pid.

## Doctor

`$DS doctor [RUN]` (read-only, run it first whenever anything looks off). Checks: agent socket answers `screen`; pid alive and its executable is this run's binary, log says `Portable mode: true` with the run dir as data dir, `Video renderer: Metal`, `Found 1 packs / 1 songs`, current screen. Frontmost and `tp ping` are informational. Exit 1 on any FAIL.

## Drive

Observation handle: `save/current_screen.txt` (names in `crates/deadsync-theme/src/screen.rs`: ScreenTitleMenu, ScreenSelectProfile, ScreenSelectColor, ScreenSelectStyle, ScreenSelectPlayMode, ScreenProfileLoad, ScreenSelectMusic, ScreenPlayerOptions, ScreenGameplay, ScreenEvaluationStage, ScreenOptionsService).

```
$DS screen RUN
$DS key RUN enter=ScreenSelectProfile enter=ScreenSelectColor ...   # NAME or NAME=ExpectedScreen, in order
$DS key RUN down up f8                                              # no expectation: short settle only
$DS send RUN 'press Enter'                                          # raw agent-socket line: press|down|up <KeyCode>, screen
$DS wait-screen RUN ScreenSelectMusic [TIMEOUT=30]                  # exit 1 on timeout
$DS wait-log RUN 'TIMING HIT' [TIMEOUT=30]                          # bounded wait for a deadsync.log regex (ERE)
$DS key --hid RUN enter                                             # tp hardware path (see below)
```
Names: enter esc up down left right f8 select (= Slash), or any bare winit KeyCode name (`Enter`, `ArrowDown`, `F8`, `KeyR`). Default path: the game binds `<run>/agent.sock` (env `DEADSYNC_AGENT_INPUT`, exported by `start_game`; code `crates/deadsync-input/src/agent_command.rs`, `crates/deadsync-shell/src/agent_input.rs`). It feeds the same input pipeline as the platform backend but skips the window-focus gate, so no focus and no macOS permission is needed. It does not exercise the IOHID code path. `NAME=Screen` polls (cap `DS_KEY_WAIT`, default 20 s) for that screen and returns non-zero if it never arrives. Every key is appended to `<run>/evidence/actions.log` as `time key via reply before after [expect]`.

`ds key --hid` sends through the ToothPaste HID board (`tp key HEX`) and refuses unless the DeadSync window is frontmost. It only works once Drew/infra grants Input Monitoring to `.verify/app/DeadsyncVerify.app` (FACTS.md "Input: blocked"); until then it does nothing. Launch/stop/key sending live in `start_game`, `stop_game`, `send_key_code`, `sock_send` in `bin/ds`.

Attract timeout: after 30 s with no input the title menu goes to ScreenInit and back to ScreenTitleMenu (`ATTRACT_TIMEOUT` in `crates/deadsync-theme-simply-love/src/screens/menu.rs`; log `Starting global fade out to screen: Init`, then `Instant navigation Init?Menu`). Any key restarts the timer. If a run idles on the title for 30 s, `ds wait-screen RUN ScreenTitleMenu` before the next key.

IMPORTANT, occlusion: when another app covers the window completely the game logs `Window occlusion changed: occluded=true`, drops to background frame pacing and stops presenting; transitions can stall (an Enter on ScreenSelectColor was observed to wait) and window captures are stale frames. `ds doctor`/`ds key` warn about it; `ds shot` refuses a stale capture. ds NEVER raises or activates the window (it would steal keys from other sessions driving the HID keyboard; raising also mostly fails on macOS here), so shots are only valid while the window is uncovered, typically right after launch.

Feature recipes: `features/README.md` (index) then `title-menu.md`, `start-song.md`, `options.md`.

## Evidence

```
$DS shot RUN LABEL     # [--settle] captures ONLY our pid's DeadSync window (screencapture -l <CGWindowID>, id via bin/winid.swift compiled to .verify/tools/winid) -> <run>/evidence/HHMMSS-LABEL.png; look at it
```
`ds shot --settle RUN LABEL` captures repeatedly until two consecutive window captures are nearly identical (mean pixel diff of thumbnails < `DS_SETTLE_EPS`=1.0, cap `DS_SETTLE_CAP`=15 s) and fails loudly (keeping `...-UNSETTLED.png`) otherwise. Use it for static screens (SelectMusic, Evaluation); plain `ds shot` for screens that never settle (live gameplay).
Proof standard: exercise the real key path, not `--perf-case` or setters; capture the action (`actions.log`) and the resulting state (screen name + window screenshot; full-screen captures are invalid evidence because other apps cover the game, and a shot taken while occluded is refused); verify side effects in files (`save/`, `deadsync.log` lines such as `Starting global fade out to screen: X`, scores/profile files under the run dir). If a path cannot be reached, report the attempted command and the unmet precondition; do not claim it verified another way.

## Cleanup

```
$DS stop RUN     # kills only the recorded pid (+ Problem Reporter naming that pid)
$DS clean RUN    # run dir removed; evidence/ + logs + ini moved to .verify/evidence/<id>/ (path printed)
```
`clean` refuses while the game runs. Evidence survives in `.verify/evidence/<id>/`. Run stop+clean after failed attempts too.

## Helpers

`bin/ds` subcommands: `setup`, `launch [ID]`, `doctor [RUN]`, `screen [RUN]`, `wait-screen RUN NAME [TIMEOUT]`, `key RUN NAME...`, `shot RUN LABEL`, `stop RUN`, `clean RUN`. RUN is an id or an absolute path; omitted = newest run. `ps` is blocked in the agent sandbox; `ds` uses `lsof`/`lsappinfo`/`kill -0` instead.
