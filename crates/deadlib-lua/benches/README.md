# Official Lua 5.1 benchmarks

`lua5.1-tests/` contains every file from
<https://www.lua.org/tests/lua5.1-tests.tar.gz>, unchanged. The archive SHA-256 is
`49e4ca6561f82ea605908c5041ab5fad66ed9930fa0686675bd51b02767f18ad`.
`lua51-source.json` records the checksum of each extracted file. Git attributes
preserve the original bytes, including the scripts' non-UTF-8 text.

Run from the repository root:

```sh
python crates/deadlib-lua/benches/run_lua51.py --samples 9
python crates/deadlib-lua/benches/run_lua51.py --files literals.lua strings.lua --samples 9
```

By default the runner builds the normal release `official_suite` example,
freezes its executable, and checks source identities. Each sample uses a fresh
process/VM and a private copy of the suite under ignored
`target/lua51-benchmark/` output. The driver opens the fixture by its relative
name, so the location of that copy does not contribute to chunk names or their
allocation cost.
The clock covers fixture loading, compilation, and execution. Standard-library
initialization, the common bootstrap, and preparation of the small benchmark
driver happen before the clock. Results include elapsed nanoseconds, Windows
process CPU cycles, original output, return values, source checksums, and binary
identity. `--cpu N` pins child processes where supported; `--output PATH` selects
the JSON result path. Workload order is shuffled with a fixed seed.
On Linux x86 and x86-64, the driver also records user-mode hardware cycles for the
benchmark thread when the host permits access to the hardware counter.

Measure allocator requests using a separate release build:

```sh
python crates/deadlib-lua/benches/run_lua51.py --allocations --samples 3
```

This mode counts successful Rust global allocator requests during the same
fixture call. It records fresh allocations, resizes, and growth bytes. Growth
bytes sum new block sizes and the positive size difference of each resize.
The instrumented example retains the VM's default allocation behavior and
omits time and cycle measurements.

On Linux x86-64, build a pinned [LuaJIT source checkout](https://luajit.org/download.html)
with `make`, then pass its directory to the runner:

```sh
python crates/deadlib-lua/benches/run_lua51.py --luajit-source /path/to/luajit --cpu 4 --samples 9
python crates/deadlib-lua/benches/run_lua51.py --luajit-source /path/to/luajit --cpu 4 --samples 3 --allocations
```

The runner links a benchmark executable to `src/libluajit.a` and records both
binary hashes and the archive hash. It enables JIT and restores Lua 5.1's
`math.mod` and `string.gfind` aliases if the build omits them. The original
fixture and its assertions run in both engines with the same timing boundaries. Pair order is
shuffled, and the runner retains failures, timeouts, outputs, and numeric return
values. A pair with a fixture failure has no performance ratio.

The cycles run uses the per-thread user-mode hardware counter in both engines.
The allocation run counts requests to each runtime's underlying allocator
interface, using Rust's global allocator and LuaJIT's default `lua_Alloc`
callback. It records allocation plus resize counts and growth bytes. These
requests measure runtime work even when a runtime's allocator satisfies them
from an existing heap. Use `--require-parity` to fail when any requested
fixture lacks comparable results, or when its median paired cycles (timing
mode) or either request count or growth bytes (allocation mode) exceeds 101%
of LuaJIT's. Each metric also has its own parity status in the JSON.

The pinned LuaJIT does not complete six unmodified fixtures:
`closure.lua`, `vararg.lua`, `strings.lua`, `gc.lua`, `db.lua`, and
`errors.lua`. To compare those six against PUC Lua instead, opt in explicitly:

```sh
curl -LO https://www.lua.org/ftp/lua-5.1.5.tar.gz
echo "2640fc56a795f29d28ef15e13c34a47e223960b0240e8cb0a82d9b0738695333  lua-5.1.5.tar.gz" | sha256sum -c -
tar -xzf lua-5.1.5.tar.gz
python crates/deadlib-lua/benches/run_lua51.py \
  --luajit-source /path/to/luajit --puc-lua-source ./lua-5.1.5 --cpu 4 --samples 31
python crates/deadlib-lua/benches/run_lua51.py \
  --luajit-source /path/to/luajit --puc-lua-source ./lua-5.1.5 --cpu 4 --samples 3 --allocations
```

The runner validates every pinned PUC Lua source file, compiles its static
library in a private directory with `-O3 -march=native`, and links the same
benchmark driver without LuaJIT-specific JIT initialization. Its source
checksums, build commands, library and executable hashes are recorded.
The fixture-to-reference mapping is fixed: PUC Lua is used only for the six
listed files, and all other files (including `big.lua`) still use LuaJIT.
A failure is never silently retried on a different engine. With only those
six files selected, `--puc-lua-source` can be used without `--luajit-source`.
Both cycle and allocation results identify each fixture's reference engine.

For a 32-bit comparison, install Rust's `i686-unknown-linux-gnu` target and
build a separate LuaJIT checkout with `make CC="cc -m32" HOST_CC="cc -m32" BUILDMODE=static`.
Pass `--target i686-unknown-linux-gnu` and that checkout's `--luajit-source`
to the runner. This can exercise the overflow expected by `big.lua` under the
Lua 5.1 suite's 32-bit size assumptions.

Install the Rust toolchain's `llvm-tools-preview` component before running
the profile-guided benchmark.

```sh
python crates/deadlib-lua/benches/run_lua51.py --pgo --files constructs.lua --samples 31
```

The runner trains an instrumented release on three passes over the 16 portable
fixtures other than `constructs.lua` and `files.lua`. It merges the profiles and
builds the timed release in a separate target directory. The JSON records the
training set, compiler version and profile checksum. The two builds and profile
artifacts are stored with the other ignored benchmark output.
[Rust profile-guided optimization](https://doc.rust-lang.org/rustc/profile-guided-optimization.html)

For a profile trained without any official-suite fixtures, use
`--pgo-independent`. The independent corpus includes short generated chunks,
large record and list constructors, a generated statement-heavy source file,
large binary strings, coroutine traversal, object protocols, module pipelines,
and the repository's table, string, math and comparison workloads. Compiler
and runtime profiles have explicit merge weights; all input checksums, pass
counts and weights are recorded in the JSON.

```sh
python crates/deadlib-lua/benches/run_lua51.py --pgo-independent --luajit-source /path/to/luajit --samples 31
```

Add `--pgo-project-assets` to the independent training mode to include a fixed
application compilation workload: 113 repository Lua asset files, compiled
16 times each using `loadfile` without invoking their host APIs. The pinned
manifest is `pgo/project-assets.json`. The standard-language subset was
validated against both benchmark engines; files using StepMania-specific
syntax are not included. The additional trace has a merge weight of one and
all source and generated-driver checksums are recorded. No official-suite
fixture participates in this training mode.

```sh
RUSTFLAGS="-C target-cpu=native" python crates/deadlib-lua/benches/run_lua51.py --pgo-independent --pgo-project-assets --luajit-source /path/to/luajit --samples 31
```

The ordinary release benchmark is unchanged. To evaluate a profile trained on
other application workloads, use the merged profile and the Rust toolchain that
generated it.

```sh
python crates/deadlib-lua/benches/run_lua51.py --pgo-profile path/to/merged.profdata --samples 9
```

The runner copies the profile into the benchmark directory and records its
checksum. Every selected fixture runs only during measurement. Add
`--allocations` to measure allocator requests with the same profile.
If the profile came from a build with an explicit Cargo host target, including
this runner's `--pgo` training mode, also pass `--pgo-profile-explicit-target`.
Rust uses different function identifiers for native and explicit-target builds.

To measure a build for the current machine (not the portable release), provide
the same CPU flags during profile generation, profile use, and allocation
measurement. The runner records explicit Rust flag overrides in each report.
For example, on Linux x86-64:

```sh
RUSTFLAGS="-C target-cpu=native" python crates/deadlib-lua/benches/run_lua51.py --pgo-independent --luajit-source /path/to/luajit --samples 31
```

This does not change the repository's portable build configuration.

The bootstrap uses the upstream `_U` flag for portable tests, disables the
optional internal C test module `T`, seeds the RNG, and selects the C locale.
It does not set `_soft`; the large generated-program and sorting branches run
in full. Assertions and sources are not rewritten. Known numeric return values
are checked in addition to the upstream assertions.

The default 18 independently runnable files cover the compiler, VM, GC, debug
API, standard libraries, and large programs. Select `--files big.lua` to also
exercise the archived overflow fixture, which can request more than 4 GiB
per string on a 64-bit engine. Both engines load and resume its coroutine twice
as in `all.lua` and assert both yielded values. The entire archive is retained.
The standalone CLI and aggregate tests have their own runner in
`scripts/check_rust_lua_full_suite.py`. The archive's optional internal tests
require native Lua's `T` module, which the benchmark bootstrap disables.

The separate `primitive-equality.lua`, `distinct-table-equality.lua`,
`scalar-global-overwrites.lua`, `scalar-table-overwrites.lua`,
`metatable-overwrite.lua`, `table-reads.lua`, `string-length.lua`, and
`math-extrema.lua` workloads
exercise unobserved interpreter comparisons, repeated global and table writes
with and without metatables, eight million string-keyed table reads, and
repeated string length and numeric min/max operations. Build
the release `official_suite` example as above, then run from this directory:

```sh
../../../target/release/examples/official_suite rust-bench primitive-equality.lua
../../../target/release/examples/official_suite rust-bench distinct-table-equality.lua
../../../target/release/examples/official_suite rust-bench scalar-global-overwrites.lua
../../../target/release/examples/official_suite rust-bench scalar-table-overwrites.lua
../../../target/release/examples/official_suite rust-bench metatable-overwrite.lua
../../../target/release/examples/official_suite rust-bench table-reads.lua
../../../target/release/examples/official_suite rust-bench string-length.lua
../../../target/release/examples/official_suite rust-bench math-extrema.lua
```

On Windows, append `.exe`. Repeat each command in fresh processes and compare
the `BENCH` CPU-cycle field; each script asserts its output before returning.

On Windows, `files.lua:59` rejects renaming its open input stream in both
DeadLua and native Lua 5.1. This precise failure is reported separately and
has no successful timing. All other failures fail the benchmark command;
failed files are not repeatedly timed. Comparator runtimes may skip different
locale/internal tests or reject strict Lua 5.1 assertions. Inspect their output
and coverage before comparing speed. Keep comparator code, executables, and
measurement reports in ignored output rather than committing them here.
