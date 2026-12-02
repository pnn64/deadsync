#!/usr/bin/env python3
"""Package the native audio dependency closure for offline checks on another OS.

The archive contains current working-tree sources, a minimal workspace, and a
SHA-256 manifest. It excludes the game's assets, decoders, and unrelated crates.
Run `cargo test --workspace --offline` after extraction; use audio-backend-probe
to exercise an explicitly selected native output with silence.
"""

from __future__ import annotations

import argparse
import hashlib
import io
import json
from pathlib import Path
import subprocess
import tarfile
import time


CRATES = [
    "deadlib-os",
    "deadlib-spsc",
    "deadlib-audio-core",
    "deadlib-audio-backend-alsa",
    "deadlib-audio-backend-coreaudio",
    "deadlib-audio-backend-freebsd-pcm",
    "deadlib-audio-backend-jack",
    "deadlib-audio-backend-pipewire",
    "deadlib-audio-backend-pulse",
    "deadlib-audio-backend-wasapi",
]


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    root = Path(__file__).resolve().parents[1]
    members = [f"crates/{name}" for name in CRATES] + ["tools/audio-backend-probe"]
    for member in members:
        if not (root / member / "Cargo.toml").is_file():
            raise SystemExit(f"missing workspace member: {member}")
    listed = subprocess.check_output(
        ["git", "ls-files", "-z", "--cached", "--others", "--exclude-standard",
         "--", *members, "scripts/alsa_fixture.c", "tests/support/allocations.rs"], cwd=root,
    ).decode("utf-8").split("\0")
    paths = sorted({name for name in listed if name and (root / name).is_file()})
    sources = {name: (root / name).read_bytes() for name in paths}
    sources["Cargo.toml"] = (
        '[workspace]\nresolver = "3"\nmembers = [\n'
        + "".join(f'    "{member}",\n' for member in members)
        + "]\n"
    ).encode("utf-8")
    manifest = {
        "base_commit": subprocess.check_output(
            ["git", "rev-parse", "HEAD"], cwd=root, text=True,
        ).strip(),
        "description": "Current working-tree audio backend checks; no registry dependencies",
        "files": {name: hashlib.sha256(data).hexdigest()
                  for name, data in sorted(sources.items())},
    }
    sources["SOURCE_SHA256.json"] = (json.dumps(manifest, indent=2) + "\n").encode("utf-8")
    output = args.output.resolve()
    output.parent.mkdir(parents=True, exist_ok=True)
    packaged_at = int(time.time())
    with tarfile.open(output, "w:gz") as archive:
        for name, data in sorted(sources.items()):
            info = tarfile.TarInfo(name)
            info.size = len(data)
            info.mode = 0o644
            # Cargo uses mtimes for freshness; replacing an older snapshot must
            # not leave changed sources at tarfile's default epoch timestamp.
            info.mtime = packaged_at
            archive.addfile(info, io.BytesIO(data))
    print(json.dumps({
        "archive": str(output),
        "source_files": len(manifest["files"]),
        "bytes": output.stat().st_size,
        "sha256": hashlib.sha256(output.read_bytes()).hexdigest(),
    }))


if __name__ == "__main__":
    main()
