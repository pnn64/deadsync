# Native WebSocket client

The reference is tungstenite 0.30.0 as used by deadsync at `9b0680a7aa`.
`deadlib-websocket` implements the client protocol over a Rust byte stream
and has no Cargo dependencies. `deadlib-net` supplies TCP, URI parsing,
redirects and the existing ureq rustls connector with WebPKI roots. Its
minimum ureq version is now 3.6.0, the version already in the lockfile.
This keeps TLS verification in the existing HTTPS implementation. The
adapter uses ureq's unversioned transport API, so recheck it on upgrades.

## Normal game dependencies

These counts cover unique external package versions reachable from
`deadsync` through normal Cargo edges. They exclude workspace crates and
the isolated reference harness.

| Target | Before | After | Removed |
| --- | ---: | ---: | ---: |
| x86_64-pc-windows-msvc | 121 | 109 | 12 |
| x86_64-unknown-linux-gnu | 173 | 163 | 10 |
| aarch64-apple-darwin | 144 | 131 | 13 |
| x86_64-unknown-freebsd | 173 | 163 | 10 |

All four lose tungstenite, block-buffer, const-oid, crypto-common,
data-encoding, digest, hybrid-array, sha1, typenum and webpki-roots 0.26.
Windows and macOS also lose thiserror and thiserror-impl, and Apple Silicon
loses cpufeatures 0.3. The HTTPS stack still uses webpki-roots 1.

## Compatibility

The reference runner compares handshake keys, rejection of bad upgrade
responses, all 256 first frame bytes and payload boundaries from zero
through 65,536 bytes. It compares binary and text data, continuation
frames, split UTF-8, invalid UTF-8, control traffic, invalid close codes,
oversized frames and errors. Outgoing frames must be masked. Comparisons
decode each mask before comparing the opcode and payload because keys
are independently random.

The in-tree tests cover redirects, bytes delivered with the HTTP response,
short writes, repeated WouldBlock, interleaved controls, size limits,
retries, close acknowledgements and Twitch moderation order. Lobbies retain
nonblocking I/O, QR login keeps its cancellation timeout, and Twitch retains
its caller-selected TCP stream and 64 KiB limits. The default receive limits
are 16 MiB per frame and 64 MiB per message.

The offline suites passed 594 tests each on Windows and Linux plus 17
architecture checks. A separate local TLS probe used a temporary CA to
check rejection of an unknown issuer and a mismatched hostname, followed
by a trusted exchange with a timeout, a 32 KiB frame, pong and close.
The live anonymous Twitch join passed on Windows without sending chat.
Both GrooveStats endpoints accepted the WebSocket upgrade and close. No
QR credentials, lobby operations or other application data were submitted.
The Windows game and Windows 7 online crate passed Cargo check. The
protocol crate also passed compile checks on Windows x86, both macOS
architectures and FreeBSD x64.

## Release measurements

Each row shows the median per operation across 32 paired batches with
alternating run order. Wins count pairs in which native used fewer cycles.
The comparison builds both variants into the same release executable with
optimization level 3, LTO and panic abort. Windows uses QueryThreadCycleTime.
Linux uses user-space hardware CPU cycles via perf_event_open on Debian
under WSL pinned to CPU 6. The Windows 7 target ran on the current Windows
host. The compilers were Rust 1.100.0 on Windows, 1.100.1 on Linux and
nightly 1.102.0 (5f4effd57) for the Windows 7 target.

The byte-stream fixture excludes DNS, TCP, TLS, server latency and application
parsing. The upgrade includes a simulated peer computing the response key
identically for both variants. Each ordinary read supplies one frame per
stream read. Burst supplies 32 IRC frames at a time and reports the cost
per frame. Split delivers seven bytes at a time. Fragments divides one
message into three WebSocket frames. The 64 KiB read arrives in 16 KiB
chunks. The lobby fixture uses 1,040 bytes of repeated JSON text and
includes the owned string required by its caller. Sends include creating
the outgoing string for both clients.

The reference initializes up to 128 KiB of input space for each stream
read, including empty polls. The new reader reuses initialized storage
starting at 8 KiB. This accounts for much of the difference between the
individual and burst read results. A single pass copies and masks outgoing
data. Each socket batches 256 independent four-byte masks from the OS in
1 KiB of inline storage.

| Target | Operation | Previous cycles | Native cycles | Change | Previous ns | Native ns | Wins |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Windows x64 | HTTP upgrade | 15,778.65 | 6,122.73 | -61.2% | 7,212.85 | 2,794.90 | 32/32 |
| Windows x64 | Idle poll | 11,314.73 | 41.38 | -99.6% | 5,165.33 | 19.11 | 32/32 |
| Windows x64 | IRC | 5,020.20 | 108.80 | -97.8% | 2,291.18 | 49.70 | 32/32 |
| Windows x64 | IRC burst | 328.19 | 89.30 | -72.8% | 149.78 | 40.81 | 32/32 |
| Windows x64 | QR login | 5,197.87 | 115.33 | -97.8% | 2,373.70 | 52.67 | 32/32 |
| Windows x64 | Lobby read | 5,350.94 | 418.28 | -92.2% | 2,441.40 | 191.00 | 32/32 |
| Windows x64 | Split read | 61,318.64 | 258.68 | -99.6% | 27,976.25 | 118.70 | 32/32 |
| Windows x64 | Fragments | 6,321.08 | 250.70 | -96.0% | 2,884.73 | 115.44 | 32/32 |
| Windows x64 | Ping and reply | 6,498.22 | 124.90 | -98.1% | 2,971.04 | 57.12 | 32/32 |
| Windows x64 | 64 KiB read | 51,331.83 | 11,854.10 | -76.9% | 23,423.30 | 5,408.80 | 32/32 |
| Windows x64 | Send ping | 128.85 | 45.77 | -64.5% | 58.78 | 21.05 | 32/32 |
| Windows x64 | IRC send | 300.42 | 189.97 | -36.8% | 137.16 | 86.66 | 32/32 |
| Windows x64 | Lobby send | 442.76 | 316.93 | -28.4% | 202.41 | 144.59 | 31/32 |
| Windows x64 | 64 KiB send | 21,135.88 | 14,836.01 | -29.8% | 9,643.00 | 6,770.90 | 32/32 |
| Linux x64 | HTTP upgrade | 13,065.69 | 6,911.71 | -47.1% | 4,893.70 | 3,524.08 | 32/32 |
| Linux x64 | Idle poll | 17,784.48 | 56.57 | -99.7% | 6,227.68 | 21.29 | 32/32 |
| Linux x64 | IRC | 8,639.23 | 156.48 | -98.2% | 3,015.16 | 62.14 | 32/32 |
| Linux x64 | IRC burst | 458.26 | 120.10 | -73.8% | 163.41 | 42.46 | 32/32 |
| Linux x64 | QR login | 8,711.35 | 162.42 | -98.1% | 2,983.75 | 63.23 | 32/32 |
| Linux x64 | Lobby read | 7,895.07 | 576.18 | -92.7% | 2,751.75 | 220.91 | 32/32 |
| Linux x64 | Split read | 94,077.69 | 314.58 | -99.7% | 34,398.77 | 116.08 | 32/32 |
| Linux x64 | Fragments | 9,415.22 | 335.10 | -96.4% | 3,355.59 | 133.50 | 32/32 |
| Linux x64 | Ping and reply | 9,284.46 | 146.40 | -98.4% | 3,370.12 | 79.63 | 32/32 |
| Linux x64 | 64 KiB read | 69,241.47 | 16,507.67 | -76.2% | 24,118.90 | 5,856.86 | 32/32 |
| Linux x64 | Send ping | 161.59 | 54.17 | -66.5% | 57.46 | 35.17 | 32/32 |
| Linux x64 | IRC send | 228.28 | 90.01 | -60.6% | 79.19 | 47.68 | 32/32 |
| Linux x64 | Lobby send | 548.14 | 287.74 | -47.5% | 192.32 | 117.38 | 32/32 |
| Linux x64 | 64 KiB send | 32,143.44 | 25,966.95 | -19.2% | 11,586.99 | 9,551.08 | 32/32 |
| Win7 target | HTTP upgrade | 14,899.11 | 6,030.98 | -59.5% | 6,804.20 | 2,755.40 | 32/32 |
| Win7 target | Idle poll | 12,451.14 | 47.14 | -99.6% | 5,681.15 | 21.71 | 32/32 |
| Win7 target | IRC | 5,353.11 | 118.26 | -97.8% | 2,442.26 | 54.38 | 32/32 |
| Win7 target | IRC burst | 336.94 | 92.96 | -72.4% | 153.91 | 42.40 | 32/32 |
| Win7 target | QR login | 5,371.17 | 117.63 | -97.8% | 2,453.05 | 53.86 | 32/32 |
| Win7 target | Lobby read | 5,761.49 | 458.01 | -92.1% | 2,629.69 | 209.40 | 32/32 |
| Win7 target | Split read | 66,155.54 | 280.30 | -99.6% | 30,201.10 | 128.60 | 32/32 |
| Win7 target | Fragments | 6,757.94 | 252.81 | -96.3% | 3,087.32 | 115.66 | 32/32 |
| Win7 target | Ping and reply | 6,786.17 | 121.38 | -98.2% | 3,102.00 | 55.56 | 32/32 |
| Win7 target | 64 KiB read | 53,414.67 | 12,532.79 | -76.5% | 24,382.10 | 5,722.10 | 32/32 |
| Win7 target | Send ping | 138.46 | 47.71 | -65.5% | 63.22 | 21.80 | 32/32 |
| Win7 target | IRC send | 324.39 | 200.27 | -38.3% | 148.10 | 91.55 | 32/32 |
| Win7 target | Lobby send | 511.54 | 328.21 | -35.8% | 233.53 | 149.93 | 32/32 |
| Win7 target | 64 KiB send | 21,316.74 | 15,417.46 | -27.7% | 9,754.30 | 7,046.90 | 32/32 |

## Allocations and growth

A separate instrumented build counted Rust heap operations on the test
thread after three warmups. All three targets gave the same results. Each
cell goes from previous to native. Calls and bytes are initial allocations
per operation. Reallocations and positive allocation growth are separate.
Live change and peak are relative to the start of each measured batch of
up to 1,000 operations. They exclude inline storage and allocator overhead.
Buffers retained across reads and writes can grow when a new high-water
mark is reached. The upgrade row includes the simulated peer's allocations.

| Operation | Calls | Initial bytes | Reallocations | Growth bytes | Live change | Peak bytes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| HTTP upgrade | 22 to 3 | 9,865 to 8,317 | 7 to 1 | 127,321 to 97 | 0 to 0 | 131,994 to 8,414 |
| Idle poll | 0 to 0 | 0 to 0 | 0 to 0 | 0 to 0 | 0 to 0 | 0 to 0 |
| IRC | 0 to 0 | 0 to 0 | 0 to 0 | 0 to 0 | 0 to 0 | 0 to 0 |
| IRC burst | 0 to 0 | 0 to 0 | 0 to 0 | 0 to 0 | 0 to 0 | 0 to 0 |
| QR login | 0 to 0 | 0 to 0 | 0 to 0 | 0 to 0 | 0 to 0 | 0 to 0 |
| Lobby read | 1 to 1 | 1,040 to 1,040 | 0 to 0 | 0 to 0 | 0 to 0 | 1,040 to 1,040 |
| Split read | 0 to 0 | 0 to 0 | 0 to 0 | 0 to 0 | 0 to 0 | 0 to 0 |
| Fragments | 2 to 0 | 55 to 0 | 2 to 0 | 93 to 0 | 0 to 0 | 148 to 0 |
| Ping and reply | 0 to 0 | 0 to 0 | 0 to 0 | 0 to 0 | 0 to 0 | 0 to 0 |
| 64 KiB read | 0 to 0 | 0 to 0 | 0 to 0 | 0 to 0 | 0 to 0 | 0 to 0 |
| Send ping | 0 to 0 | 0 to 0 | 0 to 0 | 0 to 0 | 0 to 0 | 0 to 0 |
| IRC send | 1 to 1 | 12 to 12 | 0 to 0 | 0 to 0 | 0 to 0 | 12 to 12 |
| Lobby send | 1 to 1 | 1,040 to 1,040 | 0 to 0 | 0 to 0 | 0 to 0 | 1,040 to 1,040 |
| 64 KiB send | 1 to 1 | 65,536 to 65,536 | 0 to 0 | 0 to 0 | 0 to 0 | 65,536 to 65,536 |

## Reproduce

Run from the repository root with the reference commit and Cargo packages
available locally. The script creates an isolated project under
`target/websocket-reference` and runs Cargo offline. Use `--baseline` for two
copies of the old implementation. The Windows 7 run needs nightly and rust-src.

```text
cargo test --locked --offline -p deadlib-websocket -p deadlib-net -p deadsync-online -- --test-threads=1
cargo tree --locked --offline -p deadsync -e normal --prefix none --target x86_64-pc-windows-msvc
py tools/websocket-reference/run.py --pairs 32
py tools/websocket-reference/run.py --allocations
py tools/websocket-reference/run.py --target x86_64-win7-windows-msvc --pairs 32
py tools/websocket-reference/run.py --target x86_64-win7-windows-msvc --allocations
taskset -c 6 python3 tools/websocket-reference/run.py --pairs 32
taskset -c 6 python3 tools/websocket-reference/run.py --allocations
```
