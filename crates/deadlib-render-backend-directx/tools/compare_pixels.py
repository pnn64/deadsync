"""Check captures from compare_scene.rs without an image-library dependency."""
import collections
import pathlib
import sys

root = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else "target/directx-scene-ab")
prefix = sys.argv[2] if len(sys.argv) > 2 else "dx"
for task, expected, tolerance in (
    ("pixels", 168, 2),
    ("full-pixels", 168, 2),
    ("aft-pixels", 540, 0),
):
    native = root / ("native-" + task)
    preview = root / (prefix + "-" + task)
    names = sorted(p.name for p in native.glob("*.rgba"))
    assert len(names) == expected
    assert names == sorted(p.name for p in preview.glob("*.rgba"))
    counts = collections.Counter()
    exact = 0
    for name in names:
        a = (native / name).read_bytes()
        b = (preview / name).read_bytes()
        assert len(a) == len(b) == 96 * 96 * 4
        errors = collections.Counter(abs(x - y) for x, y in zip(a, b))
        assert max(errors) <= tolerance, (task, name, errors)
        assert a[3::4] == b[3::4], (task, name, "alpha")
        counts.update(errors)
        exact += max(errors) == 0
    print(task, "exact", exact, "/", expected, "channel deltas", dict(sorted(counts.items())))
