# Rustls logging through deadlib-log, 2026-12-13

Baseline `338465e0d` used registry `log` 0.4.35 for Rustls 0.23.48 and a record adapter in `deadlib-platform`. The workspace patch resolves the Rustls `log` dependency to `crates/deadlib-log/compat`, a private package with only native re-exports. Rustls retains its logging feature, original targets and messages. All callers now read one atomic level, with no second registration, level hook, update mutex or record conversion. The platform keeps the same target filter, file context, startup bypass, rotation, output and flush behavior.

Cargo still prints `log v0.4.35` with a **local path**. The private package supplies only the API used by this workspace. The architecture test checks for a single local resolution. A future Rustls or reference codec upgrade using additional log APIs will need review. The normal DeadSync graph went from 36 to 35 external package names on x64 Windows, Windows 7, Linux, FreeBSD and macOS, and arm64 macOS. No new external dependency was added. The original `log` and `env_logger` comparisons run in the independent `tools/log-reference` workspace so the application patch cannot replace the reference implementation.

## Windows x64 release results

Rust 1.100.0 on Xeon E5-2696 v4, logical CPU 6, static CRT, opt-level 3, fat LTO, one codegen unit, panic abort. The harness registers the baseline adapter and the native facade against a single logger. It times the actual macros, target filter, UTC timestamp, formatter, lock and synchronous write/flush to a black-box memory sink. Network, terminal and disk I/O are excluded. The context case sets up its scoped path before timing.

Each of six runs measured 192 alternating pairs per case after warmup. Six old/old controls ran with the same batch sizes and alternating process order. Cycles are per-thread `QueryThreadCycleTime` deltas per call. Times are wall-clock ns per call. Change compares pooled cycle medians. Paired and control columns use the median within-pair percentage change over 1,152 pairs each.

| Workload | Calls per batch | Old cycles | New cycles | Change | Paired | Old/old paired | Old ns | New ns |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| disabled | 1,000,000 | 0.77 | 0.76 | -1.80% | +0.00% | +0.04% | 0.35 | 0.35 |
| filtered | 100,000 | 23.76 | 10.67 | -55.11% | -53.32% | -0.01% | 10.91 | 4.89 |
| enabled query | 100,000 | 7.35 | 2.63 | -64.20% | -63.52% | -0.00% | 3.36 | 1.23 |
| literal | 16,384 | 184.66 | 185.13 | +0.25% | -0.24% | +0.74% | 84.39 | 84.55 |
| tls debug | 16,384 | 338.20 | 320.19 | -5.32% | -4.95% | +0.51% | 154.73 | 146.24 |
| context | 16,384 | 361.79 | 345.73 | -4.44% | -4.58% | +0.74% | 165.20 | 157.90 |

The disabled gate and short literal showed no consistent difference. The pooled literal median increased by 0.47 cycles, while the paired median fell by 0.24%. The old/old paired difference was 0.74%. Formatted TLS diagnostics, scoped multiline records, filtered records and enabled queries took fewer cycles. These results measure the logging paths, with no claim about overall frame time.

## Rust heap

A separate release build counted Rust allocator calls, requested bytes, reallocations, positive growth, live delta and peak above entry. Each of the six warmed workloads returned **zero for all six counters** on both paths over 1,000 calls. The paths used independent fresh threads for a cold sequence of 16, 128, 1,024 and 4,096 message bytes. Each made one 8-byte allocation and eight reallocations with 4,280 bytes of growth. Each retained 4,288 bytes of reusable buffer at the end of the sequence, also its peak. Thread setup, fixture creation and thread teardown were outside the counters.

## Verification and reproduction

The isolated tests compare all levels, target rules, argument evaluation, named captures, output bytes after timestamps, file context, control sequences and flush counts. Platform tests check timestamps, stderr, file output, rotation, nested logs and scoped context. An in-memory Rustls client checks the actual diagnostic target, text, count and live ceiling without connecting to a server.

Windows and Linux passed the native and independent logging tests, including the Rustls client. Windows also passed the workspace check and six score persistence checks after the JSON reference tool switched to the native logger. The full architecture suite passed 264 of 267 tests. The three failures concerning `fs_extra`, `twox-hash` and the Simply Love notefield request also failed at `338465e0d`. The remaining platforms received dependency graph checks only.

```powershell
cargo test --locked --offline -p deadlib-log -p deadlib-platform -p deadlib-net
cargo check --workspace --all-targets --locked --offline
$manifest = "tools/log-reference/Cargo.toml"
cargo test --manifest-path $manifest --locked --offline
cargo run --manifest-path $manifest --locked --offline --release --features allocations

# Run each build six times on CPU 6, alternating which build runs first.
cargo build --manifest-path $manifest --locked --offline --release --features control
Copy-Item tools/log-reference/target/release/log-reference.exe tools/log-reference/target/control.exe -Force
cargo build --manifest-path $manifest --locked --offline --release
$process = [System.Diagnostics.Process]::GetCurrentProcess()
$original = $process.ProcessorAffinity
try {
    $process.ProcessorAffinity = 64
    foreach ($run in 1..6) {
        $order = if ($run % 2) { "control", "release/log-reference" } else { "release/log-reference", "control" }
        foreach ($kind in $order) {
            & "tools/log-reference/target/$kind.exe" 192 | Out-File -Encoding ascii "tools/log-reference/target/$kind-$run.csv"
        }
    }
} finally {
    $process.ProcessorAffinity = $original
}
```
