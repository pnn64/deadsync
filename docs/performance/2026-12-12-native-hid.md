# Native HID discovery and report handling

Compared against `c137715b91061edd69df8b5be17e1af6b4f370d8` on 2026-12-12.
The baseline uses the project's existing Windows code and the pinned
`hidapi` 2.6.7 git revision on Linux. Production has no Cargo or system
HIDAPI dependency. The upstream StepManiaX SDK requires that package even
when a custom enumerator is injected, so its MIT-licensed library and unit
tests now live in `crates/deadsync-smx/sdk`. The built-in enumerator calls
`deadlib-hid` directly. Its existing non-HID dependencies remain.

## Measured CPU cost

Median of per-operation batch means in paired release runs with alternating
order, warmup, level 3 optimization and LTO. Windows uses thread cycles.
Linux uses user-space hardware cycles under Debian WSL2, excluding kernel and
hypervisor work. Compare columns within a row. Wins count pairs with fewer
cycles. The Windows 7 target ran on the current Windows host.

| Target | Work | Old cycles | New cycles | Change | Old ns | New ns | Wins |
|---|---|---:|---:|---:|---:|---:|---:|
| Windows x64 | Refresh | 10,401,814.17 | 9,258,254.00 | -11.0% | 12,363,683.33 | 11,979,600.00 | 31/32 |
| Windows x64 | Pad 49 to 65 B | 17.24 | 13.65 | -20.9% | 7.88 | 6.23 | 32/32 |
| Windows x64 | Copy 65 B | 14.41 | 9.02 | -37.4% | 6.57 | 4.12 | 32/32 |
| Windows x86 | Refresh | 10,754,513.33 | 9,590,357.67 | -10.8% | 12,677,283.33 | 12,159,800.00 | 126/128 |
| Windows x86 | Pad 49 to 65 B | 31.16 | 23.59 | -24.3% | 14.24 | 10.77 | 128/128 |
| Windows x86 | Copy 65 B | 21.74 | 11.47 | -47.3% | 9.94 | 5.24 | 128/128 |
| Win7 x64 target | Refresh | 10,292,830.33 | 8,901,785.83 | -13.5% | 12,406,966.67 | 11,770,800.00 | 32/32 |
| Win7 x64 target | Pad 49 to 65 B | 17.84 | 14.30 | -19.9% | 8.14 | 6.52 | 32/32 |
| Win7 x64 target | Copy 65 B | 15.35 | 10.19 | -33.6% | 7.02 | 4.70 | 32/32 |
| Linux x64 | Refresh | 27,461.03 | 182.70 | -99.3% | 33,307.99 | 2,414.86 | 32/32 |
| Linux x64 | Mock feature send + get 65 B | 92.21 | 70.24 | -23.8% | 34.00 | 25.80 | 32/32 |
| Linux x64 | Empty poll | 90.51 | 72.77 | -19.6% | 635.43 | 625.36 | 31/32 |
| Linux x64 | Pipe write + read 65 B | 306.82 | 224.41 | -26.9% | 2,159.22 | 2,131.17 | 32/32 |
| Linux x64 fixture | Refresh | 3,314,832.75 | 48,474.65 | -98.5% | 40,316,088.42 | 148,703.20 | 32/32 |

Windows discovery read 14 real interfaces. The copy and padding rows exercise
the production buffer operations outside the driver. Output buffers are
zero-initialized once. Shrinking writes clear only the stale tail. Discovery
usually reads a property in one call and reuses the device vector. The x86
copy needed a second look after a 128-pair test found a 2.6% regression with
ordinary 16-byte chunks. Unaligned SSE2 moves on that target eliminated it.
Other Windows targets use fixed-size slice copies for 64 and 65 bytes.

Linux had no physical hidraw nodes. The fixture uses umockdev to supply a
composite USB device with two top-level usages and a Bluetooth device. The
mock's interception overhead affects the two discovery implementations
differently. Its numbers describe that fixture only. Linux polling and
round trips use real system calls on an anonymous pipe. A linker wrapper
supplies only the descriptor and feature ioctls. The feature row isolates
wrapper and data handling. Explicitly inlining the success path and moving
invalid-length handling out of line removed an early slowdown. USB bus
latency, controller firmware and gameplay frame times are outside this test.

## Rust allocator traffic

The separate counting build measures successful initial allocations and
reallocations per warmed refresh. Growth sums positive size changes on
reallocation. Peak is the largest live byte increase over the start of the
batch. All batches ended with zero net live byte change. OS, C library and
driver allocations are outside the Rust counter, including allocations
inside the old Linux C backend.

| Target | Calls | Initial bytes | Reallocations | Growth bytes | Net bytes | Peak bytes |
|---|---:|---:|---:|---:|---:|---:|
| Windows x64 | 194 to 145 | 15,208 to 14,564 | 114 to 0 | 4,526 to 0 | 0 to 0 | 4,789 to 3,059 |
| Windows x86 | 194 to 145 | 15,032 to 14,564 | 114 to 0 | 3,998 to 0 | 0 to 0 | 4,085 to 3,059 |
| Win7 x64 target | 194 to 145 | 15,116 to 14,564 | 128 to 0 | 4,554 to 0 | 0 to 0 | 4,797 to 3,059 |
| Linux x64 | 1 to 0 | 1,088 to 0 | 0 to 0 | 0 to 0 | 0 to 0 | 1,088 to 0 |
| Linux x64 fixture | 29 to 19 | 1,768 to 420 | 4 to 0 | 192 to 0 | 0 to 0 | 1,344 to 205 |

All measured input, output and feature operations used zero Rust allocations,
reallocations and growth in both builds. A first version of populated Linux
discovery grew by 407 bytes per refresh. Reading sysfs into bounded scratch
space eliminated that growth and avoided retaining page-sized strings.

## Coverage and limits

- The runner compares ordered snapshots of paths, IDs, strings, release,
  interface, usage page, usage and bus before and after refresh. Windows
  checks varying lengths, zero and nonzero report IDs, truncation and padding.
  The named-pipe test covers a pending read, timeout, completion and cancellation.
- Linux checks nonblocking and timed reads, cross-reading writes at six
  sizes, feature IDs, short sends and descriptor truncation. Unit tests cover
  hangup, malformed and nested descriptors, virtual USB, I2C and SPI.
- The six affected packages passed 294 tests on Windows and 292 on Linux,
  including the SDK doctest. The Windows x86 and Windows 7 x64 builds also
  ran the eight HID tests. The full Windows game passed Cargo check.
- The HID crate passed strict Clippy on Windows x86, x64 and ARM64, Linux
  x64 GNU and musl, Linux ARM64 GNU, both macOS architectures and FreeBSD x64.
  macOS and FreeBSD passed Rust type checks only. The wider FreeBSD client
  check supplied the existing dbus-1 link name through a temporary Cargo
  configuration because the Windows host lacks FreeBSD pkg-config metadata.
- macOS uses the [IOHID device keys](https://github.com/apple-oss-distributions/IOHIDFamily/blob/main/IOHIDFamily/IOHIDDeviceKeys.h).
  FreeBSD uses the [base USB ABI](https://github.com/freebsd/freebsd-src/blob/main/lib/libusb/libusb.h).
  Shared queue tests cover overflow, truncation, draining after disconnect
  and waking blocked readers. Native callback scheduling, device permissions,
  real controller traffic, hotplug and platform performance still need
  hardware validation. No output was sent to attached controllers.
- All ten HID and SMX architecture tests passed. The full set had 258 passes
  and the three existing failures for fs_extra, notefield model ownership and
  the Simply Love composition boundary.

## Reproduction

The runner builds isolated packages under `target/hid-reference`. It reads
the original code with Git and needs the pinned dependencies cached for
offline Cargo. The Linux reference requires libudev development files.
The fixture also needs umockdev-run. Repeat each command with
`--allocations` to collect the allocation CSV. Use `--baseline` to measure
two copies of the old source.

```powershell
py tools/hid-reference/run.py
py tools/hid-reference/run.py --target i686-pc-windows-msvc --pairs 128
py tools/hid-reference/run.py --target x86_64-win7-windows-msvc
```

```sh
taskset -c 6 python3 tools/hid-reference/run.py
taskset -c 6 python3 tools/hid-reference/run.py --fixture
cargo test --locked --offline -p deadlib-hid -p rustmaniax-sdk -p deadsync-smx -p deadsync-input-fsr -p deadsync-lights -p deadsync-reflex -- --test-threads=1
```
