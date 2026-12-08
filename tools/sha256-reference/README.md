# SHA-256 reference and performance comparison

This standalone workspace retains the original SHA-256 provider
(`sha2` 0.11.3, pinned to the versions resolved at deadsync
`59a761067`). It is not part of the application or its dependency
graph. `deadlib-hash` itself introduces no dependencies, including in
its test suite.

From the repository root:

```sh
cargo build --manifest-path tools/sha256-reference/Cargo.toml --locked --release --features native
# Use .exe on Windows. Keep concurrent builds/benchmarks off the machine.
tools/sha256-reference/target/release/sha256-reference parity
tools/sha256-reference/target/release/sha256-reference reference assets/media/openitg/intro.mpg assets/music/SRPG10-GameOver.ogg
tools/sha256-reference/target/release/sha256-reference native assets/media/openitg/intro.mpg assets/music/SRPG10-GameOver.ogg
```

The `reference` mode can also be built without `--features native` to
baseline the original code independently. The original reference-only
binary was built and timed before the implementation was added. Final
comparisons alternate reference and native using the same optimized
binary and the workspace release settings (LTO, opt-level 3, no debug
checks). Five warmed samples per workload measure at least 100 ms and
three complete hashes each; the tool prints the median and best/worst
sample-average times plus the digest. Compare all output digests before
accepting results.

The benchmark includes padding boundaries, single/multiple message
blocks, larger contiguous inputs, 64 KiB streaming updates as used by
the updater and sync cache, irregular 32,767-byte updates, and heavily
fragmented 17-byte updates. The file cases include open, buffered reads,
SHA-256 updates and finalization on actual repository media; they use a
warmed filesystem cache. They do not include HTTP or archive extraction.

The portable fallback was separately measured from a temporary copy of
the two crates, with only the x86 backend selection changed from
`let selected = x86::backend();` to `let selected = 1;` in
`crates/deadlib-hash/src/sha256.rs`. It still performs exactly the same
SHA-256 calculation. No production override is required.

## Correctness

The standalone parity mode compares all lengths 0 through 4,096 and
eleven streaming chunk sizes (45,067 streaming combinations), every
alignment offset within a 64-byte block, and a 16 MiB input against the
original provider. The dependency-free in-workspace tests additionally
contain standard SHA-256 vectors, the million-'a' vector, fixed
independently generated boundary and aggregate digests, split updates
including empty updates, and independent cloned states. Unit tests
compare all CPU-supported compression kernels against the portable
kernel from both the IV and arbitrary initial states.

Parity passed on Windows x64 and x86, Linux x64 under WSL, and QEMU
10.0.13 x86-64 (`-cpu max` exposes SHA-NI; `-cpu Nehalem` exercises
the portable fallback) and AArch64 (`-cpu max` exposes SHA2). The
emulator runs establish correctness, not hardware timing. The native
crate was also compile-checked for Apple Silicon, Windows ARM64,
FreeBSD x64 and i586 Linux, and without the `std` feature on AArch64.

## Measured results

Intel Xeon E5-2696 v4 (Broadwell, AVX2/BMI2, no SHA-NI), Windows x64
and x86 with Rust 1.100.0, Debian WSL x64 with Rust 1.100.1.
The WSL file tests read the same media on the mounted Windows
filesystem, so filesystem overhead is substantial there. Timings
are microseconds per complete digest, including all update calls;
each is the median of two run medians. The original pre-change
reference-only run also matched the digest outputs.

| Workload | Bytes | Win x64 old | Native | Speedup | Win x86 old | Native | Speedup | WSL x64 old | Native | Speedup | Portable speedup |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| digest | 0 | 0.462 | 0.339 | 1.36x | 0.616 | 0.468 | 1.32x | 0.454 | 0.348 | 1.31x | 1.19x |
| digest | 16 | 0.445 | 0.353 | 1.26x | 0.613 | 0.465 | 1.32x | 0.445 | 0.339 | 1.31x | 1.22x |
| digest | 55 | 0.456 | 0.355 | 1.29x | 0.587 | 0.469 | 1.25x | 0.454 | 0.344 | 1.32x | 1.29x |
| digest | 56 | 0.790 | 0.566 | 1.40x | 1.040 | 0.690 | 1.51x | 0.868 | 0.550 | 1.58x | 1.24x |
| digest | 64 | 0.796 | 0.633 | 1.26x | 1.034 | 0.800 | 1.29x | 0.841 | 0.638 | 1.32x | 1.17x |
| digest | 127 | 1.112 | 0.833 | 1.33x | 1.447 | 1.028 | 1.41x | 1.245 | 0.855 | 1.46x | 1.15x |
| digest | 128 | 1.153 | 0.807 | 1.43x | 1.486 | 1.029 | 1.44x | 1.234 | 0.848 | 1.46x | 1.24x |
| digest | 256 | 1.871 | 1.238 | 1.51x | 2.366 | 1.589 | 1.49x | 2.038 | 1.336 | 1.52x | 1.18x |
| digest | 1,024 | 6.243 | 4.005 | 1.56x | 7.386 | 4.860 | 1.52x | 6.683 | 4.331 | 1.54x | 1.17x |
| digest | 4,096 | 23.498 | 15.259 | 1.54x | 27.727 | 18.020 | 1.54x | 25.017 | 16.325 | 1.53x | 1.12x |
| digest | 65,536 | 362.723 | 238.030 | 1.52x | 453.418 | 284.530 | 1.59x | 403.617 | 256.640 | 1.57x | 1.12x |
| digest | 1,048,576 | 5,718.895 | 3,834.710 | 1.49x | 7,182.761 | 4,497.754 | 1.60x | 6,371.584 | 4,145.852 | 1.54x | 1.11x |
| digest | 16,777,216 | 94,011.267 | 60,496.517 | 1.55x | 112,953.883 | 72,015.267 | 1.57x | 102,273.316 | 67,193.319 | 1.52x | 1.11x |
| stream-65536 | 16,777,216 | 98,324.150 | 60,619.550 | 1.62x | 114,454.317 | 72,255.867 | 1.58x | 103,967.289 | 66,653.831 | 1.56x | 1.20x |
| stream-32767 | 16,777,216 | 97,583.717 | 60,625.550 | 1.61x | 114,326.883 | 73,208.800 | 1.56x | 103,747.422 | 68,033.188 | 1.52x | 1.24x |
| stream-17 | 65,536 | 381.649 | 319.844 | 1.19x | 493.677 | 397.823 | 1.24x | 426.644 | 349.307 | 1.22x | 1.13x |
| file | 11,762,379 | 69,961.950 | 48,172.567 | 1.45x | 83,015.033 | 55,277.450 | 1.50x | 235,150.361 | 209,834.495 | 1.12x | 1.17x |
| file | 7,701,390 | 44,020.983 | 30,932.562 | 1.42x | 54,294.183 | 35,956.933 | 1.51x | 154,081.765 | 135,189.512 | 1.14x | 1.16x |

Unweighted geometric mean of the 18 workloads: **1.43x Windows
x64, 1.45x Windows x86, 1.41x WSL x64**, and **1.18x** for forced
portable on Windows x64. Every measured median improved and every
digest matched. This measures hashing and the file-read/hash path,
not network or decompression performance. Real SHA-NI and ARM SHA2
hardware throughput was not measured on this machine.

The scalar path uses unrolled rounds and rotating logical registers.
AVX2 expands the independent message schedules of two consecutive
blocks in parallel, but the chaining states remain sequential. BMI2
enables non-destructive rotations, confirmed by the generated x86
code's RORX instructions. CPU/OS feature detection caches the
selected backend once, and SHA-NI and ARM SHA2 use their dedicated
round and message-scheduling instructions. No allocations are
required; complete blocks are read directly from the caller's slice.
