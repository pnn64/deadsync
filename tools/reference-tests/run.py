"""Run Cargo against the full test suite with its own dependency graph.

The generated workspace shares source and fixture directories with the checkout.
Keeping the same relative layout lets private unit tests and path-based fixtures
work unchanged. Only Cargo manifests, the lockfile and loose files are copied.
"""
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tomllib

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
OUT = ROOT / "target" / "reference-tests"
TREE = OUT / "workspace"


def write(path, data):
    if not path.exists() or path.read_bytes() != data:
        path.write_bytes(data)


def link(source, target):
    if target.exists():
        if not target.samefile(source):
            raise SystemExit(f"Unexpected path in generated workspace: {target}")
        return
    if os.name == "nt":
        # Directory junctions work without Developer Mode or elevation.
        import _winapi
        _winapi.CreateJunction(str(source), str(target))
    else:
        target.symlink_to(source, target_is_directory=True)


def toml_value(value):
    """Dependency specs use strings, booleans, inline tables and feature lists."""
    if isinstance(value, dict):
        fields = ", ".join(f"{key} = {toml_value(v)}" for key, v in value.items())
        return "{ " + fields + " }"
    return json.dumps(value, ensure_ascii=False)


def reference_manifest(manifest, packages):
    spec = tomllib.loads(manifest)
    name = spec["package"]["name"]
    if name not in packages:
        return manifest
    # Re-enable Cargo discovery, including targets with a custom harness,
    # explicit path, or required features in the main manifest's metadata.
    manifest = re.sub(r"(?m)^auto(?:tests|examples) = false\n", "", manifest)
    manifest = manifest.replace("[[package.metadata.reference.", "[[")
    if "dev-dependencies" not in spec:
        manifest += "\n[dev-dependencies]\n"
    dependencies = "".join(
        f"{key} = {toml_value(value)}\n" for key, value in packages.pop(name).items()
    )
    manifest = manifest.replace("[dev-dependencies]\n", "[dev-dependencies]\n" + dependencies)
    if 'cfg(feature, values("reference-tests"))' in manifest:
        if "features" not in spec:
            manifest += "\n[features]\n"
        defaults = spec.get("features", {}).get("default", [])
        if "default" in spec.get("features", {}):
            manifest = re.sub(r"(?m)^default\s*=\s*\[[^]]*\]\s*\n", "", manifest)
        features = toml_value([*defaults, "reference-tests"])
        manifest = manifest.replace(
            "[features]\n", f"[features]\ndefault = {features}\nreference-tests = []\n"
        )
    return manifest


def prepare():
    packages = tomllib.loads((HERE / "dependencies.toml").read_text(encoding="utf-8"))
    root = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    members = {ROOT / path for path in tomllib.loads(root)["workspace"]["members"]}
    parents = {p for member in members for p in member.parents if ROOT in p.parents}
    for directory in sorted(members | parents):
        dest = TREE / directory.relative_to(ROOT)
        dest.mkdir(exist_ok=True, parents=True)
        for source in directory.iterdir():
            if source in members or source in parents or source.name in ("target", "Cargo.lock"):
                continue
            if source.name.startswith(".") or (directory == ROOT and source.name in ("save", "songs")):
                continue
            path = dest / source.name
            if source.is_dir():
                link(source, path)
            elif source.name == "Cargo.toml":
                manifest = reference_manifest(source.read_text(encoding="utf-8"), packages)
                if directory == ROOT:
                    manifest += "\n" + (HERE / "workspace.toml").read_text(encoding="utf-8")
                write(path, manifest.encode())
            else:
                write(path, source.read_bytes())
    if packages:
        raise SystemExit(f"Unknown reference packages: {sorted(packages)}")
    write(TREE / "Cargo.lock", (HERE / "Cargo.lock").read_bytes())


def main(args):
    if not args:
        raise SystemExit("Usage: python tools/reference-tests/run.py test -p <package> [Cargo options]")
    prefix = []
    if args[0].startswith("+"):
        prefix.append(args.pop(0))
    if args and args[0] == "miri":
        prefix.append(args.pop(0))
    if not args:
        raise SystemExit("Expected a Cargo subcommand")
    command, *args = args
    prepare()
    refresh = command == "refresh-lock"
    env = os.environ.copy()
    env["DEADSYNC_REFERENCE_SOURCE"] = str(ROOT)
    env.setdefault("CARGO_TARGET_DIR", str(OUT / "build"))
    manifest = ["--manifest-path", str(TREE / "Cargo.toml")]
    if refresh:
        cmd = ["metadata", "--format-version", "1", *manifest, *args]
    else:
        flags = [] if "--locked" in args else ["--locked"]
        cmd = [command, *flags, *manifest, *args]
    result = subprocess.run(
        ["cargo", *prefix, *cmd], cwd=ROOT, env=env,
        stdout=subprocess.DEVNULL if refresh else None,
    )
    if refresh and result.returncode == 0:
        write(HERE / "Cargo.lock", (TREE / "Cargo.lock").read_bytes())
    return result.returncode


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
