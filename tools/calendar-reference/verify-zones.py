#!/usr/bin/env python3
"""Compare all zone1970.tab zones in independent processes (Unix)."""
import os
import pathlib
import subprocess
import sys

if len(sys.argv) != 2:
    raise SystemExit("usage: verify-zones.py /path/to/calendar-reference")
binary = str(pathlib.Path(sys.argv[1]).resolve())
zones = [
    line.split("\t")[2]
    for line in pathlib.Path("/usr/share/zoneinfo/zone1970.tab").read_text().splitlines()
    if line and not line.startswith("#")
]
failed = []
for zone in zones:
    result = subprocess.run(
        [binary, "--verify-only"], env={**os.environ, "TZ": zone},
        stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True,
    )
    if result.returncode:
        failed.append(zone)
        print(f"{zone}: {result.stderr.strip()}", flush=True)
print(f"{len(zones) - len(failed)}/{len(zones)} zones passed")
raise SystemExit(bool(failed))
