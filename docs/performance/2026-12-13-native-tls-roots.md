# Embedded TLS trust anchors, 2026-12-13

Baseline `bc35e3f50` used `webpki-roots` 1.0.12. The application now compiles the corresponding Mozilla data from `crates/deadlib-net/src/http/anchors.in`. Rustls 0.23.49, its verifier, AWS-LC, protocol features, custom configuration support and the shared HTTP/WebSocket `LazyLock` are unchanged. DeadSync builds the final root vector directly from borrowed slices. No package download, file access or root parsing is needed at runtime.

The application lockfile loses only `webpki-roots`. Windows x64, Windows 7 x64, Linux x64, FreeBSD x64 and both macOS architectures now have 12 external runtime package names, down from 13. The Windows runtime plus build graph goes from 21 to 20. The independent reference workspace retains the exact crate for testing. The license text accompanies the data in `assets/licenses/webpki-roots-CDLA-Permissive-2.0.txt`.

## Parity

The source archive SHA-256 is `7265c9301c16a8711c992c2d8da90ee77ef54b1ed51482d6dfeb00dc756b1297`. The reference checks the subject, public key info and optional name constraints for all 112 entries in order. This includes the TUBITAK `.tr` constraint. The regular network test suite checks the SHA-256 of those length-prefixed fields, distinguishing absent constraints from empty ones.

The reference also passes the archived TUBITAK chain to both Rustls verifiers at a fixed time. Both accept the matching hostname. The four negative fixtures return identical errors for a different hostname, a later time beyond expiry, missing intermediates and a corrupted signature. These are offline checks with no reliance on a live server or the host trust store.

Both Windows and Linux x64 passed the independent comparison and 28 network tests each. The Windows workspace check, Linux application check and six focused architecture tests passed. The other targets received dependency graph checks only.

## Windows x64 release comparison

Intel Xeon E5-2696 v4, logical CPU 6, Rust 1.100.0, static CRT, opt-level 3, fat LTO, one codegen unit, panic abort. Four runs of 192 alternating pairs after warmup. Each row gives the pooled median per operation across 768 pairs. Change compares the cycle medians. Paired change takes the median of the individual new/old cycle ratios minus one. Cycles use `QueryThreadCycleTime`.

| Operation | Calls per batch | Old cycles | New cycles | Change | Paired change | Old ns | New ns |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| store | 16,384 | 1,303.68 | 1,174.59 | -9.90% | -10.11% | 595.46 | 536.33 |
| config | 4,096 | 3,180.31 | 3,046.39 | -4.21% | -4.77% | 1,455.24 | 1,391.39 |
| verify control | 16 | 140,843.50 | 137,283.56 | -2.53% | -0.07% | 64,506.25 | 62,934.38 |
| verify | 16 | 143,697.00 | 144,211.47 | +0.36% | +0.02% | 65,803.12 | 66,075.00 |

Store constructs and drops the complete root store. Config includes that work plus the existing client builder and `Arc`. The application initializes its shared configuration once. These probes exclude first-time process provider initialization. Verification measures the successful chain using prebuilt verifiers. The control compares two independent instances built from the old crate. The verification difference of +0.02% paired is within control variation, with individual runs ranging from -0.32% to +0.42%. No measurable verification regression or gameplay speedup is inferred.

A separate allocator-instrumented release build produced identical results for both implementations. Counts below are per operation. Store and config ran 1,000 times each. Verification ran 16 times. Measurements cover Rust allocator calls and exclude native allocations inside the cryptographic provider.

| Operation | Allocations | Bytes allocated | Reallocations | Growth bytes | Peak live bytes |
| --- | ---: | ---: | ---: | ---: | ---: |
| Store | 1 | 8,064 | 0 | 0 | 8,064 |
| Config | 13 | 23,762 | 0 | 0 | 23,760 |
| Verify | 0 | 0 | 0 | 0 | 0 |

All probes returned to their starting live byte count.

## Reproduction and updates

Normal builds and workspace tests use only the checked-in snapshot. The reference probe uses Python 3.11+ and its own Cargo lockfile. With cached dependencies, run the following from the repository root.

```powershell
$manifest = "tools/roots-reference/Cargo.toml"
$target = "target/roots-check/target"
py tools/roots-reference/snapshot.py
cargo test --locked --offline -p deadlib-net
cargo run --manifest-path $manifest --target-dir $target --locked --offline --release
$process = [System.Diagnostics.Process]::GetCurrentProcess()
$original = $process.ProcessorAffinity
try {
    $process.ProcessorAffinity = 64
    foreach ($run in 1..4) {
        & "$target/release/roots-reference.exe" 192 | Out-File -Encoding ascii "target/roots-check/run$run.csv"
    }
} finally {
    $process.ProcessorAffinity = $original
}
cargo run --manifest-path $manifest --target-dir $target --locked --offline --release --features allocations -- 1
```

Trust updates are now explicit. To refresh, review the intended upstream release, change the exact `webpki-roots` version in the reference manifest, update its lockfile and fetch that archive. Run `py tools/roots-reference/snapshot.py --write`. The script checks the archive against the locked checksum before regenerating the table and license. Review anchor additions, removals and changed constraints, run the independent comparison, then update the workspace test count and fingerprint to the reviewed values. If an upstream fixture or trust decision changes, review the reason and adjust the fixed-time tests accordingly. Rebuild and ship the application to deploy the updated set.
