"""Pack ITGmania's pinned libmad requantization table as little-endian u32s."""

import argparse
import hashlib
import re
import struct
from pathlib import Path


SOURCE_SHA256 = "c909734c2d12edcb4c02fabf58994e32db986438c6940c03ac2451c64030b35d"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("rq_table", type=Path, help="ITGmania extern/libmad/rq_table.dat")
    parser.add_argument(
        "--output",
        type=Path,
        default=Path(__file__).resolve().parents[1] / "src" / "requant.fpm-64bit.le",
    )
    args = parser.parse_args()
    source = args.rq_table.read_bytes().replace(b"\r\n", b"\n")
    if hashlib.sha256(source).hexdigest() != SOURCE_SHA256:
        parser.error("expected the rq_table.dat pinned in SOURCES.md")

    rows = re.findall(
        rb"/\*\s*(\d+)\s*\*/\s*\{\s*MAD_F\(0x([0-9a-f]+)\)\s*/\*[^*]+\*/\s*,\s*(\d+)\s*\}",
        source,
    )
    if [int(index) for index, _, _ in rows] != list(range(8207)):
        parser.error("incomplete requantization table")
    packed = bytearray()
    for _, mantissa, exponent in rows:
        magnitude, shift = int(mantissa, 16), int(exponent)
        if magnitude >= 1 << 27 or shift >= 1 << 5:
            parser.error("requantization entry exceeds its packed width")
        packed.extend(struct.pack("<I", magnitude | (shift << 27)))
    args.output.write_bytes(packed)


if __name__ == "__main__":
    main()
