import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import benchmark_dense as dense


class DenseBenchmarkTests(unittest.TestCase):
    def test_chart_and_effect_boundaries(self):
        with tempfile.TemporaryDirectory() as root, patch.object(dense, "BASE", Path(root)):
            folder = Path(root) / "dense-fixture"
            folder.mkdir()
            for name in ("motion.mp4", "still.png", "silence.wav"):
                (folder / name).touch()
            (chart, _), chart_hash = dense.fixture()
            self.assertEqual(chart_hash, "304b1c4f68772d05")
            self.assertEqual(len(dense.MEASURE.splitlines()), 32)
            self.assertIn("36.000=still.png", chart.read_text())
            self.assertIn("linear(12)", (folder / "motion.lua").read_text())

    def test_startup_is_independent_of_trace_length_with_ids(self):
        result = dict(warmup_frames=256)
        frames = [dict(submitted=363), dict(submitted=364)]
        self.assertEqual(dense.startup_count(result, frames, []), (106, "id"))
        frames[1]["submitted"] += 1
        with self.assertRaisesRegex(ValueError, "present IDs"):
            dense.startup_count(result, frames, [])
        self.assertEqual(dense.startup_count(result, [{}, {}], [None] * 363), (106, "count"))
        with self.assertRaisesRegex(ValueError, "Incomplete"):
            dense.startup_count(result, [{}, {}], [])

    def test_unpaired_capture_does_not_invent_steps(self):
        self.assertEqual(dense.motion(dict(age_p50_ms="", order_shown=""))["method"], "unpaired")
        self.assertEqual(dense.step_metrics([], [])["over_2ms"], "")

    def test_long_step_includes_intervening_dropped_draws(self):
        frames = [dict(music_ns=t * 1_000_000, present_us=wait)
                  for t, wait in [(0, 100), (1, 3500), (7, 100), (8, 100), (15, 4000)]]
        outputs = [(0, 0), (2, 4_000_000), (3, 8_000_000), (4, 12_000_000)]
        row = dense.step_metrics(frames, outputs)
        self.assertEqual(row["over_2ms"], 3)
        self.assertEqual(row["over_3ms"], 0)
        self.assertEqual(row["long_steps_over_2ms"], 2)
        self.assertEqual(row["long_with_present_over_2ms"], 1)


if __name__ == "__main__":
    unittest.main()
