# Internal StepManiaX controller

The reference is the vendored [rustmaniax-sdk 2.1.1](https://github.com/fchorney/rustmaniax-sdk/tree/c175102541545fe03c0ae3f8407ed9e803a94226) at deadsync commit `1ba907085`. The
controller now lives inside `deadsync-smx`. Its source retains the upstream
MIT notice in `crates/deadsync-smx/LICENSE-rustmaniax`. Production and test
manifests for SMX use only workspace crates. The standalone comparison builds
the old code and its dependencies under `target/smx-reference`.

## Game dependency counts

Counts include unique non-workspace package versions reachable through normal
edges of `deadsync`. The separate local SDK package is excluded on both sides.
Other workspace members and development targets can still need these packages.

| Target | SDK | Internal | Removed |
| --- | ---: | ---: | ---: |
| x86_64-pc-windows-msvc | 131 | 121 | 10 |
| x86_64-unknown-linux-gnu | 181 | 173 | 8 |
| aarch64-apple-darwin | 153 | 144 | 9 |
| x86_64-unknown-freebsd | 181 | 173 | 8 |

All four lose `image`, `gif`, `weezl`, `byteorder-lite`, `color_quant`,
`moxcms`, `pxfm` and `bytemuck_derive`. Windows and macOS also lose
`bytemuck`. Windows loses `bitflags` 2. The Windows application integration in
`deadsync-smx` still reaches `log`, `windows-sys` and `windows-link` through
`deadlib-platform`. The controller itself uses workspace code for HID,
logging and GIF decoding.

## Behavior checks

The comparison checks all 512 input masks, outgoing bytes for lengths 0
through 512 plus 675, 1024 and 4096, serial formatting, Report 6 acceptance
across all flag and length bytes, and reassembly of a five-report command.
Both config formats run through ascending and descending sizes 0 through
255 with short reads and comparisons of all 250 output bytes. Both LED
layouts run with all four pad masks and all 256 byte offsets.

The 10 tracked pad GIFs and seven generated cases cover dimensions, timing,
transparency, frame-zero and later loop markers, palette and frame limits.
The comparison checks load results, upload bytes, delay commands and errors
for both slots and pad indices 0 through 2, then compares 180 playback ticks.
Empty input, a bad signature and a short header return matching errors.

Two truncated GIFs made the reference decoder keep returning errors. Its
frame filter continued reading and stalled. The harness stops that probe at
64 reads. The internal reader stops at a decoding error and keeps complete
frames. A regression test covers a missing trailer. These two malformed
inputs are excluded from parity claims.

Unit tests exercise configuration conversion, interleaved sensors and firmware
flags, callbacks, command scheduling, pad assignment, animation and capture
replay across separate read and write handles. Tests use synthetic traffic.
No physical pad, USB round trip, worker scheduling latency or firmware upload
on a device was measured.

The five related packages passed 298 tests on Windows and 296 on Linux,
including 191 SMX tests on each. Eleven HID and SMX architecture tests passed.
The Windows game binary passed Cargo check. The SMX crate also passed
compile checks for both macOS architectures, FreeBSD x64 and Windows 7 x64.
The FreeBSD cross-check supplied the existing D-Bus library link metadata
in place of host pkg-config detection. It did not link or run the program.

## Paired release measurements

Each cell gives the median per operation across 32 paired batches. The order
alternates. Wins count batches with fewer controller cycles. Both variants
share one release executable with optimization level 3, LTO and panic abort.
Windows uses QueryThreadCycleTime. Linux uses user-space hardware cycles
via perf_event_open on Debian under WSL pinned to CPU 6. Compare variants
within the same row. The Win7 x64 binary ran on the current Windows host.
Compilers were Rust 1.100.0 on Windows, 1.100.1 on Linux and nightly
1.102.0 (5f4effd57) for the Windows 7 target.

Input uses a changing Report 3 and an empty drain with no callback. Config
tests use a synthetic 250-byte payload with either G or g and a warmed
device. Reassembly uses 252 bytes. Command measurements cover construction
and cloning for writer handoff at 3, 218 and 252 bytes, excluding the channel
and queue. The single-report variant stores 64 bytes inline, increasing
the size of the queue entry. Multiple reports share one allocation. LED
packing covers both pads up to the scheduling step. Animation uses an
eight-frame 23 by 24 GIF. Loading fills two slots, upload prepares one,
and playback builds a 1,350-byte frame.

| Target | Operation | SDK cycles | Internal cycles | Change | SDK ns | Internal ns | Wins |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Windows x64 | Input report | 24.82 | 20.56 | -17.2% | 11.33 | 9.38 | 32/32 |
| Windows x64 | Modern config | 28.45 | 20.86 | -26.7% | 12.98 | 9.53 | 31/32 |
| Windows x64 | Legacy config | 344.89 | 52.12 | -84.9% | 157.33 | 23.79 | 32/32 |
| Windows x64 | Serial | 4,546.81 | 214.50 | -95.3% | 2,074.58 | 98.00 | 32/32 |
| Windows x64 | Reassemble | 1,921.42 | 475.37 | -75.3% | 876.92 | 216.90 | 32/32 |
| Windows x64 | Sensor command | 358.86 | 67.63 | -81.2% | 163.79 | 30.88 | 32/32 |
| Windows x64 | Light command | 472.76 | 251.59 | -46.8% | 215.88 | 114.73 | 32/32 |
| Windows x64 | Config command | 529.83 | 250.68 | -52.7% | 241.85 | 114.47 | 32/32 |
| Windows x64 | 16 LEDs | 3,746.78 | 1,205.71 | -67.8% | 1,710.27 | 551.04 | 32/32 |
| Windows x64 | 25 LEDs | 6,335.36 | 1,850.45 | -70.8% | 2,901.10 | 846.21 | 32/32 |
| Windows x64 | Load two slots | 257,522.89 | 90,451.57 | -64.9% | 117,589.50 | 41,270.50 | 32/32 |
| Windows x64 | Prepare upload | 219,449.51 | 86,413.86 | -60.6% | 100,231.00 | 39,459.50 | 32/32 |
| Windows x64 | Playback frame | 1,002.22 | 604.61 | -39.7% | 457.27 | 276.31 | 32/32 |
| Linux x64 | Input report | 31.22 | 26.13 | -16.3% | 11.50 | 9.71 | 32/32 |
| Linux x64 | Modern config | 29.09 | 22.07 | -24.1% | 10.64 | 8.10 | 32/32 |
| Linux x64 | Legacy config | 202.26 | 57.81 | -71.4% | 75.62 | 21.88 | 32/32 |
| Linux x64 | Serial | 2,972.09 | 120.86 | -95.9% | 1,102.08 | 45.94 | 32/32 |
| Linux x64 | Reassemble | 975.76 | 268.59 | -72.5% | 362.90 | 102.53 | 32/32 |
| Linux x64 | Sensor command | 134.92 | 77.24 | -42.8% | 50.52 | 29.07 | 32/32 |
| Linux x64 | Light command | 277.24 | 169.05 | -39.0% | 102.42 | 63.14 | 32/32 |
| Linux x64 | Config command | 331.02 | 169.49 | -48.8% | 123.04 | 62.52 | 32/32 |
| Linux x64 | 16 LEDs | 4,857.87 | 1,551.28 | -68.1% | 1,775.19 | 569.90 | 32/32 |
| Linux x64 | 25 LEDs | 7,934.91 | 2,351.05 | -70.4% | 2,911.11 | 876.10 | 32/32 |
| Linux x64 | Load two slots | 308,174.63 | 114,032.40 | -63.0% | 113,322.11 | 42,597.73 | 32/32 |
| Linux x64 | Prepare upload | 246,032.05 | 102,940.95 | -58.2% | 90,258.43 | 38,767.04 | 32/32 |
| Linux x64 | Playback frame | 1,183.13 | 704.81 | -40.4% | 434.55 | 259.74 | 32/32 |
| Win7 target | Input report | 24.02 | 20.19 | -16.0% | 10.96 | 9.22 | 31/32 |
| Win7 target | Modern config | 26.49 | 19.88 | -24.9% | 12.10 | 9.18 | 30/32 |
| Win7 target | Legacy config | 343.24 | 50.74 | -85.2% | 156.55 | 23.15 | 32/32 |
| Win7 target | Serial | 4,617.22 | 212.93 | -95.4% | 2,107.80 | 97.10 | 32/32 |
| Win7 target | Reassemble | 1,941.13 | 524.02 | -73.0% | 885.79 | 239.24 | 32/32 |
| Win7 target | Sensor command | 327.70 | 63.92 | -80.5% | 149.52 | 29.80 | 32/32 |
| Win7 target | Light command | 413.64 | 239.41 | -42.1% | 188.78 | 109.25 | 32/32 |
| Win7 target | Config command | 453.92 | 241.39 | -46.8% | 207.10 | 110.20 | 32/32 |
| Win7 target | 16 LEDs | 3,549.21 | 1,137.76 | -67.9% | 1,620.22 | 518.86 | 32/32 |
| Win7 target | 25 LEDs | 6,259.83 | 1,784.27 | -71.5% | 2,856.19 | 814.28 | 32/32 |
| Win7 target | Load two slots | 244,629.48 | 88,940.30 | -63.6% | 111,671.00 | 40,581.00 | 32/32 |
| Win7 target | Prepare upload | 215,646.67 | 89,220.15 | -58.6% | 98,498.50 | 40,728.50 | 32/32 |
| Win7 target | Playback frame | 973.84 | 572.93 | -41.2% | 444.22 | 261.51 | 32/32 |

## Heap measurements

The separate counting build gave identical results on all three targets.
Each value runs from SDK to internal. Calls and bytes are initial allocations
per operation. Reallocations and positive growth are separate. Live change
and peak bytes are relative to the start of the measured batch. Each batch
runs up to 1,000 operations after three warmups. The first legacy read can
allocate storage that later reads reuse. Counts cover the benchmark thread
and exclude native HID, background workers and allocator bookkeeping.

| Operation | Calls | Initial bytes | Reallocations | Growth bytes | Live change | Peak bytes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Input report | 0 to 0 | 0 to 0 | 0 to 0 | 0 to 0 | 0 to 0 | 0 to 0 |
| Modern config | 0 to 0 | 0 to 0 | 0 to 0 | 0 to 0 | 0 to 0 | 0 to 0 |
| Legacy config | 2 to 0 | 500 to 0 | 0 to 0 | 0 to 0 | 0 to 0 | 250 to 0 |
| Serial | 16 to 1 | 128 to 32 | 2 to 0 | 24 to 0 | 0 to 0 | 40 to 32 |
| Reassemble | 7 to 2 | 409 to 353 | 3 to 0 | 427 to 0 | 0 to 0 | 592 to 353 |
| Sensor command | 2 to 0 | 128 to 0 | 0 to 0 | 0 to 0 | 0 to 0 | 128 to 0 |
| Light command | 2 to 1 | 512 to 272 | 0 to 0 | 0 to 0 | 0 to 0 | 512 to 272 |
| Config command | 2 to 1 | 640 to 336 | 0 to 0 | 0 to 0 | 0 to 0 | 640 to 336 |
| 16 LEDs | 0 to 0 | 0 to 0 | 0 to 0 | 0 to 0 | 0 to 0 | 0 to 0 |
| 25 LEDs | 0 to 0 | 0 to 0 | 0 to 0 | 0 to 0 | 0 to 0 | 0 to 0 |
| Load two slots | 242 to 42 | 303,148 to 25,772 | 20 to 2 | 2,688 to 128 | 0 to 0 | 83,950 to 18,238 |
| Prepare upload | 208 to 86 | 166,784 to 24,026 | 60 to 1 | 6,427 to 64 | 0 to 0 | 76,214 to 16,668 |
| Playback frame | 1 to 0 | 1,350 to 0 | 0 to 0 | 0 to 0 | 0 to 0 | 1,350 to 0 |

## Reproduce

Run from the repository root with the reference commit and Cargo packages
available locally. The script runs offline. Add `--baseline` to compare
two copies of the reference. The Windows 7 target needs nightly and rust-src.

```text
cargo test --locked --offline -p deadsync-smx -p deadlib-hid -p deadsync-input-fsr -p deadsync-lights -p deadsync-reflex -- --test-threads=1
cargo tree --locked --offline -p deadsync -e normal --prefix none --target x86_64-pc-windows-msvc
py tools/smx-reference/run.py --pairs 32
py tools/smx-reference/run.py --allocations
py tools/smx-reference/run.py --target x86_64-win7-windows-msvc --pairs 32
py tools/smx-reference/run.py --target x86_64-win7-windows-msvc --allocations
taskset -c 6 python3 tools/smx-reference/run.py --pairs 32
taskset -c 6 python3 tools/smx-reference/run.py --allocations
```
