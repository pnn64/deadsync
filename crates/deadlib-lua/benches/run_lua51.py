"""Benchmark unchanged official Lua 5.1 files in fresh isolated processes."""
from __future__ import annotations

import argparse
import ctypes
import hashlib
import json
import os
from pathlib import Path
import random
import shutil
import statistics
import struct
import subprocess
import sys
import time

FILES = [
    "constructs.lua", "locals.lua", "calls.lua", "events.lua", "nextvar.lua",
    "literals.lua", "closure.lua", "vararg.lua", "strings.lua", "pm.lua",
    "sort.lua", "math.lua", "gc.lua", "db.lua", "errors.lua", "files.lua",
    "attrib.lua", "verybig.lua",
]
OVERFLOW_FIXTURE = "big.lua"
# Pinned LuaJIT does not complete these unchanged Lua 5.1 fixtures. PUC Lua
# is opt-in and only substitutes for these six, never for comparable tests.
PUC_FALLBACK_FILES = frozenset({
    "closure.lua", "vararg.lua", "strings.lua", "gc.lua", "db.lua", "errors.lua",
})
RETURNS = {"locals.lua": 5, "events.lua": 12, "attrib.lua": 27, "verybig.lua": 10}
PGO_TRAINING = [name for name in FILES if name not in ("constructs.lua", "files.lua")]
PGO_DYNAMIC = "independent_chunks.lua"
PGO_ITERATIONS = 3
# Independent application-style workloads. Short and wide source generation
# receive more weight so both compiler paths have representative hot code.
PGO_INDEPENDENT = {
    "independent_chunks.lua": (3, 8, None),
    "large_constructors.lua": (2, 8, None),
    "many_statements.lua": (1, 1, None),
    "repeat_binary.lua": (1, 1, None),
    "repeat_nul.lua": (1, 1, None),
    "coroutine_pipeline.lua": (1, 4, None),
    "object_protocols.lua": (1, 4, None),
    "module_pipeline.lua": (1, 4, None),
}
PGO_GENERAL = {
    "distinct-table-equality.lua": 3_000_000,
    "math-extrema.lua": 1_300_000_500_000,
    "metatable-overwrite.lua": 1_200_000,
    "primitive-equality.lua": 5_000_000,
    "scalar-global-overwrites.lua": 3_200_006,
    "scalar-table-overwrites.lua": 3_200_006,
    "string-length.lua": 256_000_000,
    "table-reads.lua": 20_000_000,
}
PGO_MARKERS = {
    PGO_DYNAMIC: "compiled 8192 independent chunks",
    "large_constructors.lua": "large independent constructors OK",
    "many_statements.lua": "OK",
    "coroutine_pipeline.lua": "independent coroutine traversal OK",
    "object_protocols.lua": "independent object protocols OK",
    "module_pipeline.lua": "independent package pipeline OK",
}


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def run_sample(
    binary: Path, source: Path, directory: Path, name: str, sample: int,
    environment: dict[str, str], timeout: float, cpu: int | None = None,
    allocations: bool = False,
    engine: str = "deadlua",
    expected_number: float | None = None,
) -> dict:
    cwd = directory / name / str(sample)
    shutil.copytree(source, cwd)
    # Cargo/Git do not retain the archive's empty module-search directory.
    (cwd / "libs/P1").mkdir(parents=True, exist_ok=True)
    mode = "rust-bench" if engine == "deadlua" else "allocations" if allocations else "cycles"
    child_command = [str(binary), mode, name]
    if cpu is not None and sys.platform == "linux":
        # Set affinity before the child starts, including for very short fixtures.
        child_command = ["taskset", "-c", str(cpu), *child_command]
    child = subprocess.Popen(child_command, cwd=cwd, env=environment,
                             stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                             stderr=subprocess.PIPE,
                             creationflags=subprocess.CREATE_NO_WINDOW if sys.platform == "win32" else 0)
    if cpu is not None:
        if sys.platform == "win32":
            affinity = ctypes.windll.kernel32.SetProcessAffinityMask
            affinity.argtypes = [ctypes.c_void_p, ctypes.c_size_t]
            if not affinity(int(child._handle), 1 << cpu):
                child.kill()
                child.communicate()
                raise ctypes.WinError()
        elif sys.platform != "linux":
            os.sched_setaffinity(child.pid, {cpu})
    expired = False
    try:
        stdout, stderr = child.communicate(timeout=timeout)
    except subprocess.TimeoutExpired:
        expired = True
        if sys.platform == "win32":
            subprocess.run(["taskkill", "/PID", str(child.pid), "/T", "/F"], capture_output=True)
        else:
            child.kill()
        stdout, stderr = child.communicate()
    error = stderr.decode("utf-8", "replace")
    record = next((line.split("\t") for line in error.splitlines()
                   if line.startswith("BENCH\t")), None)
    passed = (not expired and child.returncode == 0 and record is not None
              and len(record) == 5 and record[1] == name)
    if passed:
        number = RETURNS.get(name) if expected_number is None else expected_number
        expected = struct.pack(">d", float(number)).hex() if number is not None else "none"
        passed = record[4] == expected
    counts = None
    if allocations and passed:
        counts = next((line.split("\t")[1:] for line in error.splitlines()
                       if line.startswith("ALLOC\t")), None)
        passed = (record[2:4] == ["unavailable", "unavailable"] and counts is not None
                  and len(counts) == 3 and all(value.isdecimal() for value in counts))
    platform_failure = (sys.platform == "win32" and name == "files.lua"
                        and child.returncode == 1 and not expired
                        and any(line.startswith("FAIL\tRuntime\t59\t")
                                and line.endswith(": Permission denied") for line in error.splitlines()))
    row = dict(file=name, sample=sample, engine=engine, command=child_command, exit=child.returncode,
               timeout=expired, status="pass" if passed else
               "platform-expected-failure" if platform_failure else "fail",
               stdout=stdout.decode("utf-8", "replace"), stderr=error)
    if passed:
        row["returned"] = record[4]
        if allocations:
            row["allocations"] = dict(zip(("fresh", "resized", "growth_bytes"), map(int, counts)))
        else:
            row.update(nanoseconds=int(record[2]),
                       cycles=int(record[3]) if record[3] != "unavailable" else None)
    return row


def build_luajit(source: Path, bench: Path, directory: Path, target: str | None) -> tuple[Path, dict]:
    archive = source / "src/libluajit.a"
    binary = directory / "official_luajit"
    command = ["cc", "-std=c99", "-O2", "-Wall", "-Wextra", "-I", str(source / "src"),
               str(bench / "official_luajit.c"), str(archive), "-Wl,-E", "-lm", "-ldl",
               "-o", str(binary)]
    if target == "i686-unknown-linux-gnu":
        command.insert(1, "-m32")
    subprocess.run(command, check=True)
    revision = subprocess.run(["git", "-C", str(source), "rev-parse", "HEAD"],
                              capture_output=True, text=True)
    # A source archive can be a subdirectory of this repository, so only use
    # Git's answer when its checkout root is the LuaJIT directory itself.
    root = subprocess.run(["git", "-C", str(source), "rev-parse", "--show-toplevel"],
                          capture_output=True, text=True)
    commit = (revision.stdout.strip()
              if revision.returncode == root.returncode == 0
              and Path(root.stdout.strip()).resolve() == source else None)
    return binary, dict(source=str(source), revision=commit, archive_sha256=sha256(archive),
                        binary=str(binary), binary_sha256=sha256(binary), build_command=command,
                        jit="enabled", bootstrap_aliases={"math.mod": "math.fmod",
                                                          "string.gfind": "string.gmatch"})


def build_puc_lua(source: Path, bench: Path, directory: Path, target: str | None) -> tuple[Path, dict]:
    """Build the pinned reference from verified, privately staged sources."""
    manifest = json.loads((bench / "puc-lua-source.json").read_text(encoding="utf-8"))
    staged = directory / "puc-lua-source"
    for name, expected in manifest["files"].items():
        original = source / name
        if not original.is_file() or sha256(original) != expected:
            raise SystemExit(f"PUC Lua reference source checksum mismatch: {name}")
        dest = staged / name
        dest.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(original, dest)
        if sha256(dest) != expected:
            raise SystemExit(f"staged PUC Lua reference checksum mismatch: {name}")
    arch = ["-m32"] if target == "i686-unknown-linux-gnu" else []
    flags = " ".join(["-O3", "-Wall", "-DLUA_USE_LINUX", "-march=native", *arch])
    build = ["make", "-C", str(staged / "src"), "-j2", "liblua.a", "CC=cc", f"CFLAGS={flags}"]
    subprocess.run(build, check=True)
    archive = staged / "src/liblua.a"
    binary = directory / "official_puc_lua"
    command = ["cc", *arch, "-std=c99", "-O2", "-Wall", "-Wextra",
               "-DDEADLUA_PUC_REFERENCE", "-I", str(staged / "src"),
               str(bench / "official_luajit.c"), str(archive), "-Wl,-E", "-lm", "-ldl",
               "-o", str(binary)]
    subprocess.run(command, check=True)
    compiler = subprocess.run(["cc", "--version"], check=True, capture_output=True, text=True)
    return binary, dict(source=str(source), **manifest, archive_sha256=sha256(archive),
                        binary=str(binary), binary_sha256=sha256(binary),
                        library_build_command=build, build_command=command,
                        compiler=compiler.stdout.splitlines()[0], jit="not-available")


def reference_by_fixture(files: list[str], luajit: bool, puc_lua: bool) -> dict[str, str]:
    return {
        name: "puc_lua" if puc_lua and name in PUC_FALLBACK_FILES else "luajit"
        for name in files if luajit or (puc_lua and name in PUC_FALLBACK_FILES)
    }


def compare(rows: list[dict], files: list[str], samples: int, allocations: bool,
            references: dict[str, str] | None = None) -> dict:
    by_run = {(row["file"], row["sample"], row["engine"]): row for row in rows}

    def value(row: dict, metric: str) -> int | None:
        if metric == "cycles":
            return row["cycles"]
        counts = row["allocations"]
        return counts["fresh"] + counts["resized"] if metric == "requests" else counts[metric]

    result = {}
    for name in files:
        reference = "luajit" if references is None else references[name]
        pairs = [(by_run.get((name, sample, "deadlua")), by_run.get((name, sample, reference)))
                 for sample in range(samples)]
        passed = [(rust, jit) for rust, jit in pairs if rust and jit
                  and rust["status"] == jit["status"] == "pass"]
        if len(passed) != samples:
            result[name] = dict(status="incomplete", samples=len(passed), reference_engine=reference)
            continue
        metrics = {}
        for metric in ("requests", "growth_bytes") if allocations else ("cycles",):
            values = [(value(rust, metric), value(jit, metric)) for rust, jit in passed]
            if any(rust is None or jit is None or (metric == "cycles" and not min(rust, jit))
                   for rust, jit in values):
                result[name] = dict(status="counter-unavailable", samples=len(passed),
                                    reference_engine=reference)
                break
            ratios = [rust / jit if jit else (1.0 if rust == 0 else None)
                      for rust, jit in values]
            metrics[metric] = dict(
                deadlua_median=statistics.median(rust for rust, _ in values),
                **{f"{reference}_median": statistics.median(jit for _, jit in values)},
                median_ratio=None if None in ratios else statistics.median(ratios),
            )
        else:
            # A request count alone does not establish allocation parity:
            # the same number of requests can grow far more memory.
            metric_status = {
                metric: "within-1-percent" if values["median_ratio"] is not None
                and values["median_ratio"] <= 1.01 else "over-1-percent"
                for metric, values in metrics.items()
            }
            status = ("within-1-percent" if all(s == "within-1-percent"
                      for s in metric_status.values()) else "over-1-percent")
            result[name] = dict(status=status, samples=len(passed), reference_engine=reference,
                                metrics=metrics, metric_status=metric_status)
    return result


def independent_training(bench: Path, directory: Path) -> dict:
    """Stage a corpus that contains no official suite sources."""
    directory.mkdir()
    for name in PGO_INDEPENDENT:
        if name == "many_statements.lua":
            # Generate the large source itself, not a loop that runs at load
            # time. This exercises parsing and root emission at file scale.
            (directory / name).write_text(
                "local a=0\n" + "a = a + 1;\n" * 18_000
                + "assert(a == 18000)\nprint('OK')\n",
                encoding="utf-8", newline="\n",
            )
        else:
            shutil.copyfile(bench / "pgo" / name, directory / name)
    for name in PGO_GENERAL:
        shutil.copyfile(bench / name, directory / name)
    return {**PGO_INDEPENDENT, **{name: (1, 1, result) for name, result in PGO_GENERAL.items()}}


def project_asset_spec(bench: Path) -> tuple[Path, dict]:
    manifest_path = bench / "pgo" / "project-assets.json"
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    rounds, files = manifest["rounds"], manifest["files"]
    if not isinstance(rounds, int) or rounds < 1 or not files:
        raise SystemExit("invalid project asset training manifest")
    for name, digest in files.items():
        path = Path(name)
        if (path.is_absolute() or not path.parts or path.parts[0] != "assets"
                or ".." in path.parts or path.suffix != ".lua"
                or not name.isascii() or any(ord(c) < 32 for c in name)
                or len(digest) != 64):
            raise SystemExit(f"invalid project asset training input: {name}")
    return manifest_path, manifest


def project_asset_training(root: Path, bench: Path, directory: Path) -> tuple[str, int, dict]:
    """Stage the fixed, independent application corpus without executing it."""
    manifest_path, manifest = project_asset_spec(bench)
    directory.mkdir()
    files = manifest["files"]
    for name, expected in files.items():
        data = (root / name).read_bytes()
        if hashlib.sha256(data).hexdigest() != expected:
            raise SystemExit(f"project asset training checksum mismatch: {name}")
        target = directory / name
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(data)
    name = "project_compile_corpus.lua"
    lines = ["local paths = {"] + [
        "  " + json.dumps(path, ensure_ascii=True) + "," for path in files
    ] + [
        "}", "local n = 0", f"for round=1,{manifest['rounds']} do",
        "  for i=1,#paths do", "    local f, err = loadfile(paths[i])",
        '    assert(f, paths[i] .. ": " .. tostring(err))',
        "    n = n + 1", "  end", "end", "return n",
    ]
    driver = directory / name
    driver.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
    expected = len(files) * manifest["rounds"]
    return name, expected, dict(
        manifest_sha256=sha256(manifest_path), source_commit=manifest["source_commit"],
        source_hashes=files, driver_sha256=sha256(driver),
        rounds=manifest["rounds"], expected_loads=expected, weight=1,
    )


def profiled_build(
    root: Path, source: Path, directory: Path, suffix: str, command: list[str],
    environment: dict[str, str], timeout: float, allocations: bool = False,
    profile: Path | None = None, explicit_target: bool = False, target: str | None = None,
    independent: bool = False, project_assets: bool = False,
) -> tuple[Path, list[str], dict]:
    if project_assets and (not independent or profile is not None):
        raise ValueError("project assets require an independent profile generation")
    rustc = environment.get("RUSTC", "rustc")
    version = subprocess.check_output([rustc, "-vV"], cwd=root, text=True)
    host = next(line.removeprefix("host: ") for line in version.splitlines() if line.startswith("host: "))
    triple = target or host
    use_target_flag = target is not None or profile is None or explicit_target
    def build(flag: str, target_dir: Path) -> tuple[Path, list[str]]:
        env = environment.copy()
        args = command.copy()
        if use_target_flag:
            args += ["--target", triple]
        args += ["--target-dir", str(target_dir)]
        separator = "\x1f"
        if "CARGO_ENCODED_RUSTFLAGS" in env:
            flags = env["CARGO_ENCODED_RUSTFLAGS"]
            env["CARGO_ENCODED_RUSTFLAGS"] = separator.join(filter(None, [flags, flag]))
        elif "RUSTFLAGS" in env:
            env["CARGO_ENCODED_RUSTFLAGS"] = separator.join([*env["RUSTFLAGS"].split(), flag])
        else:
            # Cargo joins the target tuple's flags with matching cfg flags.
            args += ["--config", f"target.{triple}.rustflags={json.dumps([flag])}"]
        subprocess.run(args, cwd=root, env=env, check=True)
        build_dir = target_dir / triple if use_target_flag else target_dir
        return build_dir / f"release/examples/official_suite{suffix}", args

    merged = directory / "merged.profdata"
    if profile is None:
        libdir = subprocess.check_output([rustc, "--print", "target-libdir"], cwd=root, text=True)
        profdata = Path(libdir.strip()).parent / "bin" / f"llvm-profdata{suffix}"
        if not profdata.is_file():
            raise SystemExit("llvm-profdata is missing from this Rust toolchain. Install llvm-tools-preview.")
        raw = directory / "profiles"
        raw.mkdir()
        instrumented, instrument_command = build(f"-Cprofile-generate={raw}", directory / "generate")
        metadata = dict(instrument_command=instrument_command)
        if independent:
            training_inputs = directory / "training-inputs"
            corpus = independent_training(source.parent, training_inputs)
            metadata.update(
                training_files=list(corpus),
                training_samples={name: samples for name, (samples, _, _) in corpus.items()},
                training_weights={name: weight for name, (_, weight, _) in corpus.items()},
                training_source_hashes={name: sha256(training_inputs / name) for name in corpus},
                independent=True,
            )
        else:
            corpus = {name: (PGO_ITERATIONS, 1, None) for name in [*PGO_TRAINING, PGO_DYNAMIC]}
            metadata.update(training_files=list(corpus), training_samples=PGO_ITERATIONS)
        jobs = [(name, trial) for name, (samples, _, _) in corpus.items() for trial in range(samples)]
        random.Random(51051).shuffle(jobs)
        profiles = []
        for job, (name, trial) in enumerate(jobs):
            if independent:
                training_source = training_inputs
            else:
                training_source = source.parent / "pgo" if name == PGO_DYNAMIC else source
            _, weight, expected = corpus[name]
            stem = f"fixture-{job}-"
            training_env = dict(environment, LLVM_PROFILE_FILE=str(raw / f"{stem}%p-%m.profraw"))
            row = run_sample(instrumented, training_source, directory / "training", name, trial,
                             training_env, timeout, allocations=allocations, expected_number=expected)
            if row["status"] != "pass":
                raise SystemExit(f"PGO training failed on {name} (sample {trial})\n{row['stderr']}")
            if name in PGO_MARKERS and row["stdout"].splitlines() != [PGO_MARKERS[name]]:
                raise SystemExit(f"PGO training produced unexpected output on {name} (sample {trial})")
            generated = list(raw.glob(f"{stem}*.profraw"))
            if len(generated) != 1:
                raise SystemExit(f"PGO expected one profile from {name} (sample {trial}), found {len(generated)}")
            profiles.append(f"--weighted-input={weight},{generated[0]}" if weight != 1 else str(generated[0]))
        independent_profile = directory / "independent.profdata" if project_assets else merged
        subprocess.run([str(profdata), "merge", "-o", str(independent_profile), *profiles],
                       cwd=root, check=True)
        if project_assets:
            project_inputs = directory / "project-training-inputs"
            name, expected, project = project_asset_training(root, source.parent, project_inputs)
            project_raw = directory / "project-compile.profraw"
            project_env = dict(environment, LLVM_PROFILE_FILE=str(project_raw))
            row = run_sample(instrumented, project_inputs, directory / "project-training",
                             name, 0, project_env, timeout, allocations=allocations,
                             expected_number=expected)
            if row["status"] != "pass" or not project_raw.is_file():
                raise SystemExit(f"project asset PGO training failed\n{row['stderr']}")
            subprocess.run([str(profdata), "merge", "-o", str(merged),
                            str(independent_profile), str(project_raw)], cwd=root, check=True)
            project.update(independent_profile_sha256=sha256(independent_profile),
                           application_profile_sha256=sha256(project_raw))
            metadata["project_training"] = project
    else:
        shutil.copyfile(profile, merged)
        metadata = dict(input_profile=str(profile))

    binary, build_command = build(f"-Cprofile-use={merged}", directory / "optimized")
    metadata.update(rustc=version.strip(), profile=str(merged), profile_sha256=sha256(merged),
                    explicit_target=triple if use_target_flag else None)
    return binary, build_command, metadata


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--files", nargs="+", choices=[*FILES, OVERFLOW_FIXTURE], default=FILES)
    parser.add_argument("--samples", type=int, default=9)
    parser.add_argument("--timeout", type=float, default=120)
    parser.add_argument("--cpu", type=int, help="Pin benchmark children to one logical processor")
    parser.add_argument("--output", type=Path)
    pgo_options = parser.add_mutually_exclusive_group()
    pgo_options.add_argument("--pgo", action="store_true",
                             help="Train on the portable suite and short generated chunks with constructs.lua held out")
    pgo_options.add_argument("--pgo-independent", action="store_true",
                             help="Train only on independent compiler and application-style workloads")
    parser.add_argument("--pgo-project-assets", action="store_true",
                        help="Add the pinned, independent project Lua asset compilation corpus")
    pgo_options.add_argument("--pgo-profile", type=Path,
                             help="Build with an existing merged LLVM profile")
    parser.add_argument("--pgo-profile-explicit-target", action="store_true",
                        help="Use an explicit Cargo host target when applying a saved profile")
    parser.add_argument("--allocations", action="store_true",
                        help="Count allocator requests in a separate build without cycle timings")
    parser.add_argument("--target", choices=["i686-unknown-linux-gnu"],
                        help="Measure the explicit 32-bit Linux x86 ABI")
    parser.add_argument("--luajit-source", type=Path,
                        help="Measure against a checkout with a built src/libluajit.a (Linux x86-64)")
    parser.add_argument("--puc-lua-source", type=Path,
                        help="Use pinned PUC Lua 5.1.5 for the six incompatible LuaJIT fixtures")
    parser.add_argument("--require-parity", action="store_true",
                        help="Fail unless all requested files compare within 1%% in this mode")
    args = parser.parse_args()
    if args.samples < 1 or args.timeout <= 0 or (args.cpu is not None and args.cpu < 0):
        parser.error("samples and timeout must be positive; CPU must be nonnegative")
    if args.pgo_project_assets and not args.pgo_independent:
        parser.error("--pgo-project-assets requires --pgo-independent")
    if args.pgo_profile is not None and not args.pgo_profile.is_file():
        parser.error(f"profile file does not exist: {args.pgo_profile}")
    if args.pgo_profile_explicit_target and args.pgo_profile is None:
        parser.error("--pgo-profile-explicit-target requires --pgo-profile")
    references = reference_by_fixture(args.files, args.luajit_source is not None,
                                      args.puc_lua_source is not None)
    if args.puc_lua_source is not None and len(references) != len(set(args.files)):
        parser.error("--puc-lua-source requires --luajit-source for fixtures outside the six PUC fallback files")
    if args.require_parity and not references:
        parser.error("--require-parity requires --luajit-source or --puc-lua-source")
    if args.target is not None and (sys.platform != "linux" or os.uname().machine != "x86_64"):
        parser.error("--target requires an x86-64 Linux host")
    if args.luajit_source is not None:
        if sys.platform != "linux" or os.uname().machine != "x86_64":
            parser.error("--luajit-source requires Linux x86-64")
        args.luajit_source = args.luajit_source.resolve()
        if not (args.luajit_source / "src/libluajit.a").is_file():
            parser.error("--luajit-source requires a built src/libluajit.a")

    if args.puc_lua_source is not None:
        if sys.platform != "linux" or os.uname().machine != "x86_64":
            parser.error("--puc-lua-source requires Linux x86-64")
        args.puc_lua_source = args.puc_lua_source.resolve()
        if not (args.puc_lua_source / "src/Makefile").is_file():
            parser.error("--puc-lua-source requires the extracted Lua 5.1.5 release")

    bench = Path(__file__).resolve().parent
    root = bench.parents[2]
    source = bench / "lua5.1-tests"
    manifest = json.loads((bench / "lua51-source.json").read_text(encoding="utf-8"))
    for name, expected in manifest["files"].items():
        if sha256(source / name) != expected:
            raise SystemExit(f"upstream source checksum mismatch: {name}")
    if "files.lua" in args.files and Path("/a/b/c/d").resolve().parent.is_dir():
        raise SystemExit("files.lua requires the /a/b/c parent directory to be absent")

    crate = bench.parent
    paths = sorted((crate / "src").rglob("*.rs"))
    paths += [crate / "Cargo.toml", crate / "build.rs", crate / "examples/official_suite.rs",
              Path(__file__).resolve()]
    if references:
        paths.append(bench / "official_luajit.c")
    if args.puc_lua_source is not None:
        paths.append(bench / "puc-lua-source.json")
    if args.pgo:
        paths.append(bench / "pgo" / PGO_DYNAMIC)
    if args.pgo_independent:
        paths += [bench / "pgo" / name for name in PGO_INDEPENDENT if name != "many_statements.lua"]
        paths += [bench / name for name in PGO_GENERAL]
    if args.pgo_project_assets:
        asset_manifest, asset_spec = project_asset_spec(bench)
        paths += [asset_manifest, *(root / name for name in asset_spec["files"])]
    if args.allocations:
        paths.append(crate / "examples/official_suite/allocations.rs")
    elif sys.platform == "linux" and os.uname().machine == "x86_64":
        paths.append(crate / "examples/official_suite/linux_cycles.rs")
    hashes = {p.relative_to(root).as_posix(): sha256(p) for p in paths}
    command = ["cargo", "build", "--release", "--locked", "-p", "deadlib-lua",
               "--example", "official_suite", "-j2"]
    if args.allocations:
        command += ["--features", "bench-allocations"]
    target = (root / Path(os.environ.get("CARGO_TARGET_DIR", "target"))).resolve()
    suffix = ".exe" if sys.platform == "win32" else ""
    directory = target / "lua51-benchmark" / f"{time.time_ns()}-{os.getpid()}"
    directory.mkdir(parents=True)
    staged_source = directory / "upstream"
    shutil.copytree(source, staged_source)
    for name, expected in manifest["files"].items():
        if sha256(staged_source / name) != expected:
            raise SystemExit(f"staged source checksum mismatch: {name}")
    environment = {k: v for k, v in os.environ.items()
                   if not k.upper().startswith(("LUA_", "LUAJIT_", "LUNA_", "COMPARISON_SETUP"))}
    pgo = None
    if args.pgo or args.pgo_independent or args.pgo_profile is not None:
        built, command, pgo = profiled_build(root, source, directory, suffix, command,
                                            environment, args.timeout, args.allocations,
                                            args.pgo_profile.resolve() if args.pgo_profile is not None else None,
                                            args.pgo_profile_explicit_target, args.target,
                                            args.pgo_independent, args.pgo_project_assets)
    else:
        if args.target is not None:
            command += ["--target", args.target]
        subprocess.run(command, cwd=root, check=True)
        build_dir = target / args.target if args.target else target
        built = build_dir / f"release/examples/official_suite{suffix}"
    binary = directory / f"official_suite{suffix}"
    shutil.copy2(built, binary)
    engines = {"deadlua": binary}
    lua_jit = puc_lua = None
    if "luajit" in references.values():
        engines["luajit"], lua_jit = build_luajit(args.luajit_source, bench, directory, args.target)
    if "puc_lua" in references.values():
        engines["puc_lua"], puc_lua = build_puc_lua(args.puc_lua_source, bench, directory, args.target)
    jobs = [(name, sample) for sample in range(args.samples) for name in args.files]
    order = random.Random(51051)
    order.shuffle(jobs)
    rows = []
    failed = set()
    output = args.output.resolve() if args.output else directory / "results.json"
    output.parent.mkdir(parents=True, exist_ok=True)
    metadata = dict(
        method="Unchanged official Lua 5.1 sources; fresh VM/process and private source copy per sample; "
               "bootstrap and driver preparation outside clock; fixture compilation/execution inside; "
               "_U=true, T=nil, seeded RNG, C locale; no soft-mode workload reduction",
        source=manifest, source_hashes=hashes, build_command=command,
        binary=str(binary), binary_sha256=sha256(binary), target=args.target, cpu=args.cpu, rows=rows,
        build_rustflags={key: environment[key] for key in ("RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS")
                         if key in environment},
    )
    if pgo is not None:
        metadata["profile_guided"] = pgo
    if args.allocations:
        metadata["measurement"] = "successful Rust global allocator requests during each fixture"
    if lua_jit is not None:
        metadata["luajit"] = lua_jit
        if args.allocations:
            metadata["measurement"] += " and successful LuaJIT lua_Alloc requests during each fixture"
    if puc_lua is not None:
        metadata["puc_lua"] = puc_lua
        if args.allocations:
            metadata["measurement"] += " and successful PUC Lua lua_Alloc requests during each fixture"
    if references:
        metadata["reference_by_fixture"] = references
    for name, sample in jobs:
        pair = ["deadlua", references[name]] if name in references else ["deadlua"]
        order.shuffle(pair)
        for engine in pair:
            if (engine, name) in failed:
                continue
            row = run_sample(engines[engine], staged_source, directory / "runs" / engine, name, sample,
                             environment, args.timeout, args.cpu, args.allocations, engine)
            if row["status"] != "pass":
                failed.add((engine, name))
            rows.append(row)
            output.write_text(json.dumps(metadata, indent=2) + "\n", encoding="utf-8")
            print(engine, name, sample, row["status"], flush=True)
    if any(sha256(root / name) != expected for name, expected in hashes.items()):
        raise SystemExit("crate sources changed during benchmark; results cannot be attributed")
    summary = {}
    for name in args.files:
        passed = [row for row in rows if row["file"] == name and row["status"] == "pass"
                  and row["engine"] == "deadlua"]
        if not passed:
            continue
        if args.allocations:
            summary[name] = dict(samples=len(passed), **{
                f"median_{key}": statistics.median(row["allocations"][key] for row in passed)
                for key in ("fresh", "resized", "growth_bytes")
            })
            continue
        cycles = [row["cycles"] for row in passed if row["cycles"] is not None]
        summary[name] = dict(
            samples=len(passed),
            median_ms=statistics.median(row["nanoseconds"] for row in passed) / 1e6,
            median_cycles=statistics.median(cycles) if cycles else None,
        )
    metadata["summary"] = summary
    if references:
        metadata["comparison"] = compare(rows, args.files, args.samples, args.allocations, references)
    output.write_text(json.dumps(metadata, indent=2) + "\n", encoding="utf-8")
    print(output)
    if any(r["status"] == "fail" for r in rows):
        raise SystemExit(1)
    if args.require_parity and any(row["status"] != "within-1-percent"
                                   for row in metadata["comparison"].values()):
        raise SystemExit(1)


if __name__ == "__main__":
    main()
