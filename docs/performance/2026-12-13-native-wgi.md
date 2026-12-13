# Native Windows Gaming Input, 2026-12-13

The baseline is `fedda5982` with `windows` 0.101.0. The WGI backend now calls the system WinRT and COM interfaces directly. The workspace lockfile loses 12 packages. The modern Windows x64 normal dependency graph drops from 51 external packages to 38. Windows 7 x64 stays at 38 because it excludes WGI. Linux x64, FreeBSD x64 and both macOS targets stay at 37. The separate `windows-sys` and `windows-link` dependencies remain.

## Behavior

The release harness compares 32,768 mapped and raw polls against the pinned source. It normalizes the wall-clock `Instant` before comparing events, retaining host nanoseconds, values, IDs and ordering. The fixtures include repeated states, failures, changing timestamps, invalid and simultaneous switch positions, nonfinite axis values and four device layouts. Five UTF-16 inputs cover empty strings, embedded NUL, malformed surrogates, a supplementary character and a long ASCII ID. The harness also compares 500 additions and 500 removals and checks balanced controller references.

The native tests check vtable offsets, axis conversion at quantization boundaries, button edges, timestamp handling, delegate identity and lifetime, and real WinRT activation, registration and revocation. Both implementations enumerated zero controllers on this host. Physical device mapping, driver behavior and end-to-end hotplug latency remain unverified.

## Windows x64 release measurements

Rust 1.100.0 on a Xeon E5-2696 v4, logical CPU 6, opt-level 3, fat LTO, one codegen unit, panic abort. Two independent runs of 192 paired batches alternate execution order after warmup. Each batch contains 16,384 polls, 4,096 setup or enumeration operations, or 8,192 operations for the other rows. Cycles are scheduled thread cycles from `QueryThreadCycleTime`. Nanoseconds are elapsed wall time. The table shows medians per operation. Change compares the pooled medians. Paired change is the median of the individual new/old cycle ratios minus one. Wins count lower-cycle batches out of 384.

| Operation | Old cycles | New cycles | Change | Paired change | Wins | Old ns | New ns |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| mapped idle | 40.4 | 25.6 | -36.7% | -35.7% | 377 | 18.7 | 11.8 |
| mapped changed | 257.7 | 249.6 | -3.1% | -3.9% | 252 | 118.2 | 114.1 |
| mapped failure | 21.4 | 19.2 | -10.7% | -10.5% | 323 | 9.9 | 8.8 |
| raw idle | 91.3 | 77.9 | -14.6% | -14.7% | 338 | 41.6 | 35.6 |
| raw changed | 296.1 | 289.0 | -2.4% | -2.5% | 222 | 135.7 | 132.0 |
| raw failure | 27.9 | 24.7 | -11.4% | -11.4% | 320 | 12.8 | 11.4 |
| metadata | 803.9 | 322.2 | -59.9% | -60.8% | 384 | 367.7 | 147.7 |
| uuid | 1011.8 | 389.6 | -61.5% | -61.6% | 384 | 461.8 | 178.1 |
| setup | 606.2 | 442.4 | -27.0% | -26.1% | 367 | 279.0 | 202.6 |
| hotplug | 136.9 | 135.0 | -1.4% | -1.8% | 239 | 62.7 | 61.6 |
| enumerate | 114.0 | 107.4 | -5.8% | -5.7% | 300 | 52.4 | 49.2 |

Mapped and raw reads use COM fixtures with the actual poll and event code. The timed raw device has 16 buttons, one switch and six axes. Changed polls alternate neutral and active frames. Metadata uses the scalar getters and a 67-byte ASCII display name. UUID uses the same text as a non-roamable ID. Setup creates and drops the queue and both handlers. Hotplug invokes an add delegate, enqueues the controller and immediately receives and releases it on the same thread. Enumeration uses the warm system API.

Treat the small changes as estimates. In particular, hotplug delivery changed by -4.8% and +0.3% in the individual runs. The benchmark excludes cold activation, OS subscription costs, waiting, hardware I/O and gameplay. The polling interval remains 1 ms.

## Rust allocations

A separate instrumented build counts allocator activity on the test thread after warmup. Each row covers 1,000 operations. Fresh bytes exclude reallocations. Growth sums positive changes in allocation size. Peak is the maximum live byte increase over the starting point. The final live byte change was zero in every case. The counts exclude internal system allocations.

| Operation | Allocations old / new | Fresh bytes old / new | Reallocations old / new | Growth bytes old / new | Peak bytes old / new |
| --- | ---: | ---: | ---: | ---: | ---: |
| Each polling case and enumeration | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| Metadata | 1,000 / 1,000 | 34,000 / 67,000 | 1,000 / 0 | 34,000 / 0 | 68 / 67 |
| UUID | 1,000 / 0 | 34,000 / 0 | 1,000 / 0 | 34,000 / 0 | 68 / 0 |
| Setup | 3,000 / 2,000 | 576,000 / 568,000 | 0 / 0 | 0 / 0 | 576 / 568 |
| Hotplug | 32 / 32 | 24,064 / 24,064 | 0 / 0 | 0 / 0 | 752 / 752 |

ASCII display names allocate their exact length up front. ASCII IDs of up to 256 code units use stack storage. Longer or non-ASCII IDs still use the original lossy UTF-16 conversion and can allocate. Both callbacks share one allocation and sender. The queue retains the same block allocation behavior.

## Reproduction

Run in PowerShell from the repository root with the reference commit and the pinned crates cached locally. The script creates an isolated Cargo workspace under `target/wgi-check`. The old crate is used only there. Choose an available processor mask if CPU 6 is unavailable.

```powershell
py tools/wgi-reference/build.py
$bin = "target/wgi-check/target/release/wgi-reference.exe"
& $bin verify
$process = [System.Diagnostics.Process]::GetCurrentProcess()
$original = $process.ProcessorAffinity
try {
    $process.ProcessorAffinity = 64
    & $bin 192 | Out-File -Encoding ascii target/wgi-check/measure.csv
    & $bin 192 | Out-File -Encoding ascii target/wgi-check/repeat.csv
} finally {
    $process.ProcessorAffinity = $original
}
py tools/wgi-reference/build.py --allocations
& $bin 1
cargo test --locked --offline -p deadlib-input-native
```
