# Unix folder portal over the system D-Bus library

The baseline is `2e097e8fc` with `dbus` 0.9.12 and `libdbus-sys` 0.2.7.
Both packages are gone from the workspace lockfile. The normal dependency
graph of deadsync has 108 external package versions on Linux and FreeBSD,
down from 110. Windows x64 stays at 52 and macOS ARM64 stays at 75.

The portal and BlueZ include one private set of libdbus bindings from
`crates/deadlib-os/src/dbus.rs`. Only these consumers link the system
library. Linux links `libdbus-1.so.3` directly and FreeBSD uses the library
from the dbus package in `/usr/local/lib`. The Debian builds need the
runtime package without the development headers. The Linux folder example
linked successfully with `DBUS_1_NO_PKG_CONFIG=1` and its dynamic section
contains `libdbus-1.so.3`.

## Behavior

Each folder dialog opens its own session connection with exit-on-disconnect
disabled. The two signal subscriptions use a copy of the same empty message
header. Each request still waits for its own reply with a five-second timeout.
The subscriptions precede OpenFile, which keeps its 30-second timeout, empty
parent window, title, handle token, directory flag and single-selection flag.
The subsequent wait has no user deadline. It drains queued signals, uses
the returned handle even for a legacy path and detects owner loss. Cancellation
returns no path. Errors still trigger the existing Zenity fallback.

The decoder borrows values from the reply. It checks both top-level types
before interpreting the status, retains the last matching URI variant and
requires exactly one string for success. The URI converter is unchanged.
The token and short titles fit in stack buffers. Titles with at least 256
UTF-8 bytes use one temporary CString.

The isolated checker compared selected path bytes, cancellations and exact
error text with the old implementation in 17 private session scenarios and
322 serialized signal cases. These include an unrelated response followed
by the correct response before the method reply, a directed signal, service
exit, invalid handles, duplicate keys, malformed values, long titles, and
all 256 percent-encoded byte values. The mock validates the request fields.
Linux unit and integration tests also cover the fallback, while the existing
private BlueZ test exercises discovery, connection, notification and shutdown.

The game passed cargo check on Linux and Windows. The platform crate also
passed a FreeBSD x64 cross-check. The measurements below are Linux only.
No physical desktop session, Bluetooth hardware or FreeBSD runtime was used.

## Performance

Debian under WSL, Intel Xeon E5-2696 v4, Rust 1.100.1, libdbus 1.16.2.
The release harness uses opt-level 3, LTO and panic abort. The client ran
on logical CPU 6. The private daemon and mock chooser ran on CPUs 2 and 4.
Each pair alternates which implementation runs first. All rows show per-call
medians. Cycles count user-space hardware cycles on the client thread through
perf_event_open. Wall time includes kernel time and waiting for the bus.

The first two rows build the request message and options. Decoder rows use
prebuilt messages from identical wire bytes. Live rows cover opening a private
connection, both subscriptions, the request, reply, signals where applicable,
and cleanup. They have no GUI or human delay. The live comparison uses 48
calls per batch. It combines the initial 64 pairs with 128 additional pairs
for every live case. The first 64 pairs showed 7.3% fewer cycles for method
errors and a 0.9% increase in median wall time, so the additional run checks
the effect of scheduling variation. The other rows use 64 pairs.

| Operation | Old cycles | New cycles | Change | Old ns | New ns | Change | Cycle wins |
|---|---:|---:|---:|---:|---:|---:|---:|
| Build OpenFile | 41,834.4 | 37,746.9 | -9.8% | 15,878.2 | 14,402.4 | -9.3% | 64/64 |
| Build with 1,024-byte title | 45,051.7 | 40,416.2 | -10.3% | 17,309.7 | 15,591.3 | -9.9% | 64/64 |
| Local URI | 2,721.7 | 2,194.6 | -19.4% | 976.0 | 782.7 | -19.8% | 64/64 |
| Non-UTF-8 filename | 2,685.4 | 2,151.5 | -19.9% | 908.3 | 731.2 | -19.5% | 62/64 |
| Remote host | 2,950.3 | 2,403.5 | -18.5% | 1,086.2 | 875.4 | -19.4% | 64/64 |
| Missing URI array | 606.1 | 511.6 | -15.6% | 221.7 | 189.5 | -14.5% | 64/64 |
| Empty URI array | 2,097.3 | 1,670.8 | -20.3% | 748.2 | 595.4 | -20.4% | 64/64 |
| Multiple URIs | 2,884.3 | 1,979.3 | -31.4% | 1,057.9 | 734.8 | -30.5% | 64/64 |
| Cancellation | 568.1 | 340.9 | -40.0% | 197.2 | 120.3 | -39.0% | 64/64 |
| Failure status | 817.8 | 514.6 | -37.1% | 303.2 | 190.3 | -37.3% | 64/64 |
| Malformed status | 571.3 | 326.6 | -42.8% | 213.1 | 121.3 | -43.1% | 64/64 |
| 32 unrelated properties | 54,427.6 | 22,511.4 | -58.6% | 19,961.2 | 8,263.7 | -58.6% | 64/64 |
| Live success | 631,026.1 | 565,234.9 | -10.4% | 1,570,300.6 | 1,556,999.9 | -0.8% | 192/192 |
| Live early response | 635,752.9 | 572,327.5 | -10.0% | 1,578,378.2 | 1,551,970.0 | -1.7% | 192/192 |
| Live cancellation | 604,615.2 | 546,822.6 | -9.6% | 1,582,125.1 | 1,544,740.3 | -2.4% | 192/192 |
| Live method error | 580,694.0 | 530,774.0 | -8.6% | 1,531,398.4 | 1,516,556.2 | -1.0% | 191/192 |

## Allocation counts and growth

A separate run uses the repository's Rust global allocator counters. Values
are old / new per operation after warmup. Peak is the maximum live Rust heap
in the batch. Growth sums positive changes in allocation size. These counters
exclude allocations internal to the shared C library, the daemon and the
mock service. Every measured operation ended with zero retained Rust heap.
The new code had no Rust reallocations or growth in any case.

| Operation | Allocations | Initial bytes | Reallocations | Growth bytes | Peak bytes |
|---|---:|---:|---:|---:|---:|
| Build OpenFile | 19 / 0 | 437.899 / 0 | 10.003 / 0 | 173.953 / 0 | 477 / 0 |
| Build with 1,024-byte title | 19 / 1 | 1440 / 1025 | 11 / 0 | 1194 / 0 | 2319 / 1025 |
| Local URI | 6 / 1 | 344 / 17 | 0 / 0 | 0 / 0 | 344 / 17 |
| Non-UTF-8 filename | 6 / 1 | 334 / 12 | 0 / 0 | 0 / 0 | 334 / 12 |
| Remote host | 6 / 1 | 364 / 43 | 0 / 0 | 0 / 0 | 364 / 43 |
| Missing URI array | 1 / 1 | 35 / 35 | 0 / 0 | 0 / 0 | 35 / 35 |
| Empty URI array | 4 / 1 | 255 / 47 | 0 / 0 | 0 / 0 | 255 / 47 |
| Multiple URIs | 7 / 1 | 369 / 47 | 0 / 0 | 0 / 0 | 369 / 47 |
| Cancellation | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| Failure status | 2 / 1 | 97 / 64 | 0 / 0 | 0 / 0 | 97 / 64 |
| Malformed status | 1 / 1 | 41 / 70 | 1 / 0 | 41 / 0 | 82 / 70 |
| 32 unrelated properties | 74 / 1 | 5582 / 5 | 0 / 0 | 0 / 0 | 4347 / 5 |
| Live success | 55 / 1 | 1939 / 17 | 45 / 0 | 1091 / 0 | 1085 / 17 |
| Live early response | 55 / 1 | 1937 / 17 | 45 / 0 | 1089 / 0 | 1085 / 17 |
| Live cancellation | 49 / 0 | 1594 / 0 | 45 / 0 | 1090 / 0 | 1085 / 0 |
| Live method error | 49 / 1 | 1591 / 14 | 45 / 0 | 1089 / 0 | 1085 / 14 |

## Reproduction

The isolated workspace under `target/dbus-reference` uses the pinned
lockfile and old source from Git. It needs the old crates in Cargo's cache,
libdbus development files for the reference, dbus-run-session and permission
to count hardware cycles on Linux x64. Adjust the logical CPU numbers to the
host. The production workspace has no dependency on this harness.

```sh
taskset -c 2,4 python3 tools/dbus-reference/run.py --cpu 6 --check
taskset -c 2,4 python3 tools/dbus-reference/run.py --cpu 6 --pairs 64
taskset -c 2,4 python3 tools/dbus-reference/run.py --cpu 6 --live-only --pairs 128
taskset -c 2,4 python3 tools/dbus-reference/run.py --cpu 6 --allocations
cargo test --locked --offline -p deadlib-platform -p deadlib-ble -- --test-threads=1
python3 tools/ble-reference/run.py --bluez-test
```
