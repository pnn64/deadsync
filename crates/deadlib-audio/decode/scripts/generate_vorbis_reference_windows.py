"""Extract the pinned libvorbis 1.3.7 half-window literals as little-endian f32."""

import argparse
import re
import struct
from pathlib import Path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("window_c", type=Path, help="libvorbis v1.3.7 lib/window.c")
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    source = args.window_c.read_text(encoding="ascii")
    values = bytearray()
    for size in (64, 128, 256, 512, 1024, 2048, 4096, 8192):
        match = re.search(rf"\bvwin{size}\[\d+\]\s*=\s*\{{([^}}]+)\}}", source)
        assert match, size
        numbers = [float(number.strip().rstrip("Ff")) for number in match[1].split(",") if number.strip()]
        assert len(numbers) == size // 2
        values.extend(struct.pack(f"<{len(numbers)}f", *numbers))
    args.output.write_bytes(values)


if __name__ == "__main__":
    main()
