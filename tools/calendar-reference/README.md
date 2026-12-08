# Calendar reference and performance validation

This standalone tool retains Chrono 0.4.45 as a reference only. It is excluded
from DeadSync's workspace and production dependency graph. The replacement
in `deadlib-os::calendar` itself has no dependencies.

```sh
cargo run --release --locked --manifest-path tools/calendar-reference/Cargo.toml --features native
cargo run --release --locked --manifest-path tools/calendar-reference/Cargo.toml --features native -- --verify-only
# Unix: build once, then check every installed IANA zone in a fresh process.
python3 tools/calendar-reference/verify-zones.py tools/calendar-reference/target/release/calendar-reference
```

The benchmark uses the pre-migration canonical RFC3339 and ITG score parsers,
the pre-parsed leaderboard formatter, timestamp formatting, and UTC clock
reads. Outputs are observable, and A/B order alternates within each workload for nine release
samples. The reference checks calendar bounds, leap dates and seconds,
fractional seconds and UTC offsets, invalid and relaxed input, randomized epoch dates,
local formatting, historical and future DST, and the exact gap/fold endpoints.
The Unix and Windows import conventions are deliberately preserved, including
Chrono's platform-dependent DST fold ordering.

## Final comparison

Baseline: `658b3afb4`, Chrono 0.4.45. Intel Xeon E5-2696 v4, Windows x64
(Rust 1.100.0) and Debian WSL x64 (Rust 1.100.1, Europe/Paris), optimized release
with LTO. Median of nine interleaved measurements; nanoseconds/operation.

| Operation | Windows old | Windows native | Linux old | Linux native |
|---|---:|---:|---:|---:|
| RFC3339 score timestamp | 43.9 | 28.7 | 41.8 | 27.5 |
| ITG local import | 807.6 | 679.7 | 467.2 | 120.2 |
| Leaderboard local datetime | 9285.8 | 9158.2 | 218.5 | 159.8 |
| Local now + timestamp format | 1632.5 | 142.7 | 628.5 | 154.8 |
| UTC now + epoch seconds | 48.5 | 29.4 | 57.6 | 30.7 |
| Local now + calendar fields | 921.6 | 73.9 | 143.3 | 110.6 |
| Local now + date format | 1140.6 | 153.0 | 179.8 | 150.5 |
| UTC now + date fields | 47.4 | 43.1 | 55.5 | 45.5 |
| Local now + epoch minute + footer | 1572.3 | 973.0 | 533.4 | 159.9 |

All measured medians improved. Windows historical local formatting is
OS-bound and its 1.01x result is within measurement noise; no meaningful gain
or regression is established for that particular case. It still calls the
same year-specific timezone lookup on each query, without artificially
caching mutable timezone settings. For current civil fields, Windows
`GetLocalTime` avoids re-querying the timezone; the UTC-based rule lookup is
retained for the year boundary and all historical timestamp queries. Unix
zone data uses the same one-second refresh policy as the reference. The
custom POSIX US-Eastern zone also showed improvement in all nine medians.
These are operation-level measurements, not game FPS claims.

All 312 zones in the installed Debian `zone1970.tab` passed the reference
suite, including exact gap/fold endpoints. Custom POSIX rules and a leap-aware
`right/Europe/Paris` zone were also checked. The calendar implementation was
run on Windows x86 and x64 and Debian WSL x64; macOS and FreeBSD received
compile-only checks. Gameplay's monotonic host clock is unchanged.
