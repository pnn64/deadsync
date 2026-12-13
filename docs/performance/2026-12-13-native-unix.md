# Unix input, Litboard and updater system calls, 2026-12-13

The reference is `0c7c1be62` with the Rust `libc` crate at 0.2.191. Three crates now declare their Unix calls directly. No new dependencies were added. Linux x64, FreeBSD x64 and both macOS normal dependency graphs go from 37 external packages to 36. Windows x64 and Windows 7 x64 remain at 36. The system C library still supplies the calls. On a Linux build host `aws-lc-sys` pulls the Rust `libc` crate into its build tools via `cc` and `jobserver`. Development dependencies also retain it in `Cargo.lock`.

The input backend uses the existing platform clock ID, the target-specific variadic ioctl signature and the same hotplug masks, descriptor flags and cleanup order. Litboard retains the five termios calls, glibc baud setter versions and 115200 baud 8N1 settings. The updater still uses signal zero to check existence, treats only ESRCH as absent and calls `_exit` after handing off to its helper.

## Linux release comparison

All eight old/new probe pairs had **identical executable addresses** in the x86-64 release binary. The measurements show no change in compiled probe cost. The small differences in individual medians reflect measurement variation.

Rust 1.100.1, opt-level 3, fat LTO, one codegen unit, panic abort. Two runs each used 192 paired batches after warmup, alternating order on CPU 6 of a Xeon E5-2696 v4 under Debian WSL2. Cycles are per-thread hardware cycles in user space from `perf_event_open`, excluding the kernel and hypervisor. Wall time includes system calls and scheduling. Values are per-operation medians over all 384 pairs. Change compares the pooled cycle medians. Paired change takes the median of the individual new/old cycle ratios minus one.

| Probe | Calls per batch | Old cycles | New cycles | Change | Paired change | Old ns | New ns |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| exists | 2,048 | 55.28 | 55.39 | +0.21% | +0.14% | 656.59 | 656.67 |
| absent | 2,048 | 58.69 | 58.49 | -0.35% | -0.17% | 557.47 | 552.54 |
| serial | 512 | 304.36 | 303.47 | -0.29% | -0.36% | 3079.43 | 3077.29 |
| not tty | 2,048 | 69.05 | 69.04 | -0.02% | -0.06% | 578.79 | 579.05 |
| axis | 2,048 | 63.18 | 62.40 | -1.23% | -0.84% | 582.80 | 580.71 |
| clock | 2,048 | 61.39 | 61.44 | +0.08% | +0.02% | 574.06 | 581.27 |
| drain | 2,048 | 104.39 | 104.54 | +0.14% | +0.17% | 702.38 | 708.01 |
| watch | 4 | 2428.75 | 2409.75 | -0.78% | -2.80% | 239789.00 | 240760.00 |

A separate release build counted Rust heap activity on the test thread after warmup. Both versions recorded **zero allocations, allocated bytes, reallocations, growth bytes, net live bytes and additional peak bytes** in every probe. Each side ran 1,000 calls per probe, except serial setup (512) and watch setup (4). These counts exclude OS-internal resources, harness setup, diagnostics and the child process launch.

- `exists` and `absent` check the current PID and an absent PID. The verifier also ran the original and new immediate-exit calls in child processes.
- `serial` configures a pseudo-terminal. The verifier restores the original settings between implementations and compares the returned termios flags, line discipline, control characters and input/output speeds. `not tty` uses `/dev/null` to exercise ENOTTY.
- `axis` and `clock` exercise the two evdev ioctl error paths on `/dev/null`. Both versions use the same request bits. This host had no physical input device available under `/dev/input`.
- `drain` reads an empty nonblocking inotify queue. `watch` creates a descriptor, registers and removes the watch, then closes the descriptor. The verifier triggers file creation, attribute change, rename and deletion in a scratch directory and checks both queues before and after each drain.

## Cross-target checks

The reference harness checks native termios layout, control and speed constants, process signatures, ioctl request types and the platform-specific hotplug ABI. Cargo checked these and the input and lights crates for Linux x64 GNU and musl, i586 GNU, AArch64 GNU, FreeBSD x64, Intel macOS and Apple Silicon.

For targets unavailable at runtime, the harness compares optimized assembly for each function pair after normalizing local label numbers. All eight FreeBSD x64 pairs matched, covering the evdev clock and buffer calls, hidraw device info, devd socket configuration and opening, Litboard configuration, process checks and immediate exit. All three macOS pairs matched on both architectures for serial setup, process checks and immediate exit. These checks do not measure native FreeBSD or macOS latency or verify real controller and Litboard hardware.

The affected crates passed 254 Linux tests before and after the change, plus 328 Windows tests after the change. The Linux application check and 11 targeted architecture tests passed.

## Reproduction

Use an x86-64 Linux host with Python 3, the reference commit and cached `libc` 0.2.191. The isolated workspace is under `target/unix-check`. Select an available logical CPU with access to user-space hardware counters.

```sh
export CARGO_TARGET_DIR="$HOME/deadsync-unix-reference"
python3 tools/unix-reference/build.py
bin="$CARGO_TARGET_DIR/release/unix-reference"
out="$PWD/target/unix-check"
mkdir -p "$CARGO_TARGET_DIR/work"
(
    cd "$CARGO_TARGET_DIR/work" || exit 1
    "$bin" verify
    taskset -c 6 "$bin" 192 > "$out/run1.csv"
    taskset -c 6 "$bin" 192 > "$out/run2.csv"
)
python3 tools/unix-reference/build.py --allocations
(cd "$CARGO_TARGET_DIR/work" && "$bin" 1)
cargo test --locked --offline -p deadsync-updater -p deadsync-lights -p deadlib-input-native
```

With the corresponding Rust target installed, run `python3 tools/unix-reference/build.py --target x86_64-unknown-freebsd` for the ABI checks. Add `--assembly` to compare optimized code for that target or either macOS target.
