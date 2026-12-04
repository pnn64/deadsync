# Native decimal and ASCII text

`deadlib-text` is a dependency-free `no_std` crate. It supplies stack decimal formatting, an ASCII `u32` parser, and case-insensitive ASCII ordering and substring search. Song Lua uses static names for common column and input indices and formats wider indices into caller-owned storage. Asset and font dimension parsers share the same digit conversion. `itoa` remains in the application graph through `http`, `serde_json`, and `time`.

## Release comparison

The baseline was `1157da831` with `itoa` 1.0.19 and SmallVec 1.16.6. Both sides used Rust 1.100.0 on Windows x86-64, optimization level 3, fat LTO, and the workspace's static CRT configuration. The harness pinned one logical CPU on an Intel Xeon E5-2696 v4. It checked output equality before timing, warmed up each implementation, and alternated which side ran first across 11 paired samples. The percentages below use the median paired change in elapsed time.

The inputs include 1,296 repository asset paths, note column indices, song-length clocks, negative and wide clock values, full-width integers, and valid and malformed dimension strings. Clock and ordinal measurements include the returned string allocation. The asset-list sort includes copying and stably sorting the complete path list. Modifier and input measurements cover name construction and consumption. The timing scope is text processing and asset sorting.

| Workload | Median reduction | Faster pairs |
| --- | ---: | ---: |
| Five song-length clock formats | 14.0–21.3% | 11/11 each |
| Clock edge values | 4.4–7.4% | 8–11/11 |
| Ordinary and full-width ordinal formatting | 13.7%, 4.6% | 11/11, 10/11 |
| Compiled input names, ordinary and large indices | 16.8–66.5% | 11/11 each |
| Lua event name formatting | 95.7% | 11/11 |
| ArrowEffects and reverse modifier keys | 84.5–88.0% | 11/11 each |
| Numbered player-option names | 4.7% | 11/11 |
| Standalone dimension digit conversion | 43.7–52.6% | 11/11 each |
| Complete texture resolution hint parsing | 15.3% | 11/11 |
| Complete font sheet dimension parsing | 2.4% | 10/11 |
| Filename, full-path, and mixed-case comparison | 11.2–77.3% | 11/11 each |
| Sort all 1,296 asset paths | 61.3% | 11/11 |
| Font double-resolution hint lookup | 50.8% | 11/11 |
| Noteskin path lookup | 31.2–65.4% across runs | 11/11 each |

The local measurement bundle is under `target/deadlib-text-ab`. It includes the source extraction script, the Rust harness, and the raw logs. Run the following from the repository root to reproduce it on this host.

```powershell
python target/deadlib-text-ab/prepare.py
cargo build --locked --offline --release --manifest-path target/deadlib-text-ab/Cargo.toml
target/deadlib-text-ab/target/release/text-ab.exe 12
```

## Compatibility

The crate tests cover the full `u16` range, decimal width boundaries, signed and unsigned 64-bit limits, leading zeroes, malformed bytes, and exact `u32` overflow rejection. ASCII comparisons and searches preserve the ordering and matching of non-ASCII bytes. The release comparison also checks the returned text and public asset parser results against the original implementations. `deadlib-text` compiled for i686 Windows, i586 Linux, and AArch64 Linux.

Deadsync passed `cargo check --all-targets`. The text crate's 3 tests, 847 asset, presentation, noteskin, and simfile tests, and 115 Song Lua tests passed. The Song Lua coverage included compiled input, input dispatch, actor input contracts, clock formatting exposed to Lua, ArrowEffects, and player options.

The actor snapshot suite had seven passes and two failures on both revisions. With the same reference files, the timed-input and movement cases both reported `y = -30.0` where their stored snapshot expected `0.0`, at the same byte offsets on each revision.
