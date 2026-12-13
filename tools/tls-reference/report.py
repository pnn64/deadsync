"""Summarize TLS comparisons from raw paired thread-cycle and heap counters."""
from collections import defaultdict
import csv
from statistics import median


def summarize(directory, pairs):
    timings = defaultdict(list)
    with (directory / "cycles.csv").open(newline="") as src:
        for label, index, n, old, new, old_ns, new_ns in csv.reader(src):
            if int(index) != len(timings[label]):
                raise ValueError(f"{label} pair missing or out of sequence")
            timings[label].append(tuple(int(x) / int(n) for x in (old, new, old_ns, new_ns)))
    heap = {}
    with (directory / "allocations.csv").open(newline="") as src:
        for label, side, n, calls, size, reallocs, growth, live, peak in csv.reader(src):
            heap[label, side] = (int(n), *(int(x) / int(n) for x in (calls, size, reallocs, growth)),
                                 int(live), int(peak))
    expected = {f"tls{version}_{work}" for version in (12, 13)
                for work in ("full", "resumed", "64", "16384")}
    fills = {"tls12_resumed_fill", "tls13_resumed_fill"}
    if set(timings) != expected or set(heap) != {
            (label, side) for label in expected | fills for side in ("old", "new")}:
        raise ValueError("incomplete TLS measurement set")
    lines = ["| Workload | Reference cycles | Second cycles | Paired change | Reference us | Second us |",
             "| --- | ---: | ---: | ---: | ---: | ---: |"]
    for label, rows in timings.items():
        if len(rows) != pairs:
            raise ValueError(f"{label} expected {pairs} pairs, found {len(rows)}")
        a, b, x, y = map(median, zip(*rows))
        ratio = median(new / old for old, new, _, _ in rows)
        lines.append(f"| {label} | {a:,.0f} | {b:,.0f} | {ratio-1:+.2%} | {x/1000:,.2f} | {y/1000:,.2f} |")
    lines += ["", "| Workload | Side | N | Allocations/op | Bytes/op | Reallocations/op | Growth B/op | Live delta B | Peak B |",
              "| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |"]
    for (label, side), (n, calls, size, reallocs, growth, live, peak) in heap.items():
        lines.append(f"| {label} | {side} | {n} | {calls:.2f} | {size:,.2f} | {reallocs:.2f} | "
                     f"{growth:,.2f} | {live:,} | {peak:,} |")
    return "\n".join(lines) + "\n"
