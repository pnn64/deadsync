# Windows resource build, 2026-12-13

Baseline `fcfa27ca81` used `winres` 0.1.12 with `toml` 0.5.11. The application has no custom `package.metadata.winres` table. The build host now reads the package name and version directly from Cargo, generates the same VERSIONINFO and group icon 1 in one file write, and queries the Windows Kits registry key in the 32-bit view without launching `reg.exe`. This implements the resources DeadSync uses. Extra manifest fields for the former crate would need explicit support if introduced later.

On the Windows x64 build host the normal plus build graph for `deadsync` falls from **25 to 21 external package names**. The build loses `winres`, `toml`, `serde` and `serde_core`. The latter two remain in the development graph. The Windows normal graph stays at 13. Only the build script changes, with no change to rendering or runtime code. The SDK resource compiler and the GNU resource and archive tools remain system prerequisites for their respective toolchains.

## Release measurements

Windows x64, Rust 1.100.0, Xeon E5-2696 v4, logical CPU 6, static CRT, opt-level 3, fat LTO, one codegen unit, panic abort. Two runs of 32 alternating pairs per case after warmup. Each pair made one call per implementation. The harness uses the original Cargo manifest, the current game icon, and the same output directory for both.

Preparation covers SDK discovery, generating metadata and writing `resource.rc`. Embedding separately times the entire icon step including preparation, the icon check, `rc.exe` and Cargo link directives. Cycles are per calling thread via `QueryThreadCycleTime`. Wall time includes child processes. All figures below are per-operation medians. Paired change is the median of the individual cycle ratios minus one.

| Operation | Old cycles | New cycles | Median change | Paired change | Old ms | New ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Prepare | 59,314,944 | 2,141,772 | -96.39% | -96.46% | 223.36 | 0.99 |
| Embed | 66,883,324 | 9,761,715 | -85.40% | -85.61% | 247.92 | 26.10 |

The new path took fewer cycles in 64 of 64 preparation pairs and 63 of 64 full embedding pairs. These are build-step measurements on this host. They exclude compiling the build script itself, copying assets and linking the application.

A separate allocator-instrumented release build counted Rust heap usage in the build process for one warmed invocation. Allocated bytes cover initial allocations. Growth is the sum of positive realloc size changes. Net live bytes returned to zero in all four cases. Counters exclude stack buffers, OS allocations and child processes.

| Operation | Allocations | Allocated bytes | Reallocations | Growth bytes | Peak live bytes |
| --- | ---: | ---: | ---: | ---: | ---: |
| Prepare, old | 1,391 | 158,805 | 94 | 95,561 | 106,666 |
| Prepare, new | 41 | 3,124 | 19 | 893 | 1,116 |
| Embed, old | 1,420 | 160,355 | 109 | 96,872 | 106,666 |
| Embed, new | 65 | 4,443 | 31 | 2,032 | 1,574 |

## Behavior checks

- Both chose the x64 compiler from Windows SDK 10.0.26100.0. The new `resource.lib` matched the saved 104,696-byte build artifact byte for byte. Its SHA-256 was `D10F830E2AA3715DE43140630FCC8AAB9EB07DD6F93B84197615942F20EE170F`.
- Fresh baseline builds randomize the order of the fixed fields and string entries. The reference check compares the script, compiled resource headers, fixed version fields, translation, all string values, six icon payloads and the icon group while allowing dictionary order to vary. It also checks the missing-icon error, SDK selection and Cargo directives. The former crate's verbose messages about optional TOML metadata and unused SDK candidates are gone.
- Linked MSVC probes reported `deadsync` for both name and description, `0.6.1641` for both version strings, numeric version `0.6.1641.0` and neutral language.
- Windows command recorders matched the GNU tool arguments, working directories, link directives, failure exits and unsupported-environment errors. MinGW x64 `windres` under WSL with `--preprocessor=cpp` and `ar` compiled and archived both scripts. The extracted resource payloads matched after ignoring version entry order. A full GNU game link was not run.
- Windows `cargo check --locked --workspace --all-targets` passed. The build script also passed metadata compilation for x64 and x86 Windows MSVC, arm64 Windows MSVC, x86 Windows GNU, x64 Linux, x64 FreeBSD and both macOS architectures.

## Reproduction

The Python driver creates an isolated reference package under `target/winres-check`. It needs the baseline Git commit, the cached reference crate and a Windows SDK. The first command checks parity. The timing runs repeat the checks. The final command reports operation, implementation, invocation count, allocation count, allocated bytes, reallocations, growth, live delta and peak.

```powershell
py tools/winres-reference/check.py
$process = [System.Diagnostics.Process]::GetCurrentProcess()
$original = $process.ProcessorAffinity
try {
    $process.ProcessorAffinity = 64
    foreach ($run in 1,2) {
        py tools/winres-reference/check.py --pairs 32 | Out-File -Encoding ascii "target/winres-check/run$run.csv"
    }
} finally {
    $process.ProcessorAffinity = $original
}
py tools/winres-reference/check.py --allocations
```
