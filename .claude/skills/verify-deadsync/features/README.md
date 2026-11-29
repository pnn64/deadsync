# DeadSync verification map

Maintained source for verifying user-facing DeadSync behavior in the real window. Read this index, then the matching feature file.

## Baseline preconditions

- `ds setup` done; fresh run: `RUN=$($DS launch)` (a new portable run dir; never drive an instance this run did not start).
- `ds doctor $RUN` is OK: renderer ok, 1 song (`Goin' Under`, pack `Verify`), agent socket answers. (The window need not be frontmost: keys use the socket.)
- Start state: `ds screen $RUN` = `ScreenTitleMenu` (`ds launch` waits for it). Idle 30 s on the title and it bounces through ScreenInit and back (attract timeout): `ds wait-screen $RUN ScreenTitleMenu` first.
- Logs: `<run>/deadsync.log`; after `ds clean`, `.verify/evidence/<id>/deadsync.log`.
- Never drive an instance not started by this run.

## Driving conventions

- Keys only via `ds key`; one screen change per call, then `ds wait-screen` with a timeout.
- Screen names are the values of `save/current_screen.txt` (`Screen::current_screen_file_name`).
- P1 keys: enter=Start, esc=Back, arrows=menu navigation, select=`/`.
- Transitions have fade-outs; wait for the target screen instead of sleeping.
- Cleanup: `ds stop RUN`, `ds clean RUN`; evidence lands in `.verify/evidence/<id>/`.

## Proof standards

- Evidence per step: `actions.log` line (before/after screen) plus a `ds shot` at the key states.
- Screenshots must show the DeadSync window; read them, do not just save them.
- Side-effect proof from `deadsync.log` (fade-out lines exist for most hops but NOT for Gameplay; use `ds wait-log`) and files in the run dir.
- Report UNVERIFIED steps and unreachable paths with the attempted command; never substitute `--perf-case`.

## Feature entry contract

Each feature file: H1, one paragraph, then exactly four H2s: `Sub-features`, `How to get to it (user POV)`, `Driving it with ds`, `Gotchas`.

## Features

- [Title menu](./title-menu.md): items GAMEPLAY / OPTIONS / FIND CONTENT / EXIT, navigation, back to Init.
- [Start a song](./start-song.md): title -> profile/style/play mode -> SelectMusic -> Goin' Under -> Gameplay (autoplay) -> Evaluation.
- [Options](./options.md): OPTIONS menu (ScreenOptionsService) navigation and exit.
