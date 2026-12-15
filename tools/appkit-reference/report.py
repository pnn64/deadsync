"""Summarize paired macos.rs CSVs without averaging away per-run variation."""
import argparse
import csv
from collections import defaultdict
from pathlib import Path
from statistics import median


def rows(path):
    with path.open(newline="") as src:
        yield from csv.DictReader(src)


def cycles(paths):
    samples = defaultdict(list)
    by_run = defaultdict(lambda: defaultdict(list))
    for path in paths:
        for row in rows(path):
            label = row["label"]
            n = int(row["n"])
            old, new = int(row["old_cycles"]), int(row["new_cycles"])
            change = 100 * (new / old - 1)
            samples[label].append((old / n, new / n, change))
            by_run[label][path].append(change)
    print("operation,pairs,objc,rust,paired_pct,min_run_pct,max_run_pct")
    for label, data in samples.items():
        old, new, change = map(median, zip(*data))
        runs = [median(batch) for batch in by_run[label].values()]
        if len(runs) != len(paths):
            raise ValueError(f"{label} missing in one or more files")
        print(f"{label},{len(data)},{old:.1f},{new:.1f},{change:.2f},"
              f"{min(runs):.2f},{max(runs):.2f}")


def heap(path):
    batches = defaultdict(list)
    fields = ("calls", "bytes", "reallocs", "growth")
    for row in rows(path):
        if int(row.get("unknown", 0)):
            raise ValueError(f"Untracked reallocation in {path} at {row}")
        key = row["label"], row["side"], row["n"]
        batches[key].append(tuple(int(row[f]) for f in fields))
    print("operation,side,batch_size,batches,calls,bytes,reallocs,growth")
    for key, data in batches.items():
        print(*key, len(data), *map(median, zip(*data)), sep=",")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    folder = parser.parse_args().directory
    cycles([folder / f"cycles{i}.csv" for i in range(1, 6)])
    for name in ("heaps.csv", "rust.csv"):
        heap(folder / name)
