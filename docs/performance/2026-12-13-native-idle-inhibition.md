# Native X11 idle inhibition, 2026-12-13

The reference is `deadlib-platform` at `4479064cb` with `xcb` 1.7.1. DeadSync acquires the guard at application startup and drops it on shutdown. There is no per-frame work here.

The new implementation uses the same system libxcb directly. It queries both extension opcodes before waiting, keeps only those needed for restoration and sends four fixed-size request types. It uses no extra shared libraries for DPMS or MIT-SCREEN-SAVER. Removing the Cargo dependency also removes the quick-xml build dependency from the lockfile. The application's normal external package count went from 40 to 38 on Linux x86-64 and 41 to 39 on FreeBSD x86-64. Both lost xcb and bitflags from the normal graph.

## Behavior

The isolated comparison runs both implementations through libxcb against a private X11 socket. All 45 cases produced identical request traces, success flags and diagnostics. The cases cover missing extensions, initially enabled and disabled DPMS, failed reads, individual and combined request failures, restore order, the 17 core X11 errors and an unknown error. The old and new guards also matched on unset, empty and malformed DISPLAY values. The test compiles both guards with Send and Sync bounds.

Xvfb exercised the actual screensaver path and the no-extension path. It lacks DPMS, so the protocol fixture supplied that extension. No physical monitor state was changed. FreeBSD x86-64 and Linux arm64 received Rust cross-checks only.

## Acquisition and release

Debian under WSL2 on a Xeon E5-2696 v4, Rust 1.100.1, release with opt-level 3, LTO and panic abort. The client ran on CPU 6 and the display server or fixture on CPU 2. Timing used 256 paired batches after warmup and alternated which side ran first. Batch sizes were 10,000 for unset DISPLAY, 512 for malformed DISPLAY and 32 otherwise. Each operation opens its own connection when applicable, queries extensions, inhibits, restores and disconnects. Logging was disabled for timing and enabled for the separate diagnostic comparison.

The table reports median user-mode hardware cycles on the calling thread and elapsed nanoseconds per operation. Elapsed time includes server waits and scheduling. The last column counts paired batches in which the new client used fewer cycles.

| Case | Old cycles | New cycles | Change | Old ns | New ns | Change | Cycle wins |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| DISPLAY unset | 156.7 | 95.7 | -38.9% | 56.1 | 34.5 | -38.4% | 256/256 |
| Malformed DISPLAY | 255.8 | 181.9 | -28.9% | 85.0 | 62.5 | -26.4% | 256/256 |
| Xvfb, neither extension | 56,409.6 | 53,931.2 | -4.4% | 339,811.9 | 338,584.4 | -0.4% | 245/256 |
| Xvfb, screensaver | 78,397.2 | 74,718.9 | -4.7% | 628,533.6 | 625,442.4 | -0.5% | 238/256 |
| Fixture, DPMS | 91,377.5 | 87,363.6 | -4.4% | 901,954.7 | 896,371.6 | -0.6% | 207/256 |
| Fixture, both | 121,057.9 | 115,292.5 | -4.8% | 1,240,009.0 | 1,238,407.4 | -0.1% | 240/256 |

Client cycles fell in all six cases. Connected wall times were within 0.6% of the reference in this run. An earlier 128-pair run had both signs of elapsed change, including a 0.6% increase on the screensaver path. The display waits dominate elapsed time, so the repeatable improvement is in client CPU work. This comparison does not measure gameplay FPS.

## Allocations and growth

Values are mean allocation calls / requested bytes per lifecycle. Total counts include Rust and native requests intercepted by the glibc probe on the calling thread. They exclude server and kernel memory. Each counter build ran separately from timing. The last column gives total reallocations / positive usable-byte growth per lifecycle, identical on both sides.

| Case | Rust old | Rust new | Total old | Total new | Reallocations / growth |
| --- | ---: | ---: | ---: | ---: | ---: |
| DISPLAY unset | 0.00 / 0.00 | 0.00 / 0.00 | 0.00 / 0.00 | 0.00 / 0.00 | 0 / 0 |
| Malformed DISPLAY | 1.00 / 11.00 | 0.00 / 0.00 | 1.00 / 11.00 | 0.00 / 0.00 | 0 / 0 |
| Xvfb, neither extension | 1.00 / 3.00 | 0.00 / 0.00 | 25.00 / 26,408.00 | 23.00 / 26,373.00 | 1 / 2,576 |
| Xvfb, screensaver | 2.00 / 19.00 | 0.00 / 0.00 | 32.00 / 26,616.00 | 29.00 / 26,565.00 | 1 / 2,576 |
| Fixture, DPMS | 2.00 / 22.00 | 0.00 / 0.00 | 26.97 / 26,432.25 | 24.00 / 26,379.00 | 1 / 64 |
| Fixture, both | 2.00 / 22.00 | 0.00 / 0.00 | 32.84 / 26,621.25 | 29.78 / 26,565.75 | 1 / 64 |

There were no Rust reallocations or net live Rust bytes in any batch. The new implementation had zero Rust allocations and zero peak Rust heap use throughout. System libxcb still grows its connection buffer once on connected paths. Extension and display name lengths affect the number of bytes. Counts used 1,000 unset operations, 512 malformed and 32 of each connected case.

## Reproduction

Run from the root with the reference commit and Cargo sources cached. The build script creates an isolated project under `target/idle-reference`. Use private displays since this test changes screensaver and power settings. The Linux timing build needs hardware cycle counter access.

```sh
cargo test --locked --offline -p deadlib-platform
python3 tools/idle-reference/build.py
python3 tools/idle-reference/verify.py
bin=${CARGO_TARGET_DIR:-target/idle-reference/target}/release/idle-reference
pairs=256
env -u DISPLAY taskset -c 6 "$bin" "$pairs" unset
DISPLAY=bad-display taskset -c 6 "$bin" "$pairs" invalid
taskset -c 2 xvfb-run -a -s '-screen 0 640x480x24 -noreset -extension MIT-SCREEN-SAVER' taskset -c 6 "$bin" "$pairs" none
taskset -c 2 xvfb-run -a -s '-screen 0 640x480x24 -noreset' taskset -c 6 "$bin" "$pairs" saver
taskset -c 2 python3 tools/idle-reference/verify.py dpms "$pairs"
taskset -c 2 python3 tools/idle-reference/verify.py both "$pairs"
```

Use `build.py --baseline` for the old implementation on both sides. For Rust and combined allocation counts, rebuild with `--allocations` or `--system-allocations` and repeat the six commands with `pairs=0`.
