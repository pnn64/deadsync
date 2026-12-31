import unittest

from benchmark_opengl_swap import stalls


class SwapTests(unittest.TestCase):
    def setUp(self):
        self.frames = [
            dict(frame=i, audio_sample_host_ns=8000000 + t, music_ns=t, flags=0,
                 present_us=swap, gpu_wait_us=wait)
            for i, (t, swap, wait) in enumerate([
                (0, 3001, 0), (4000000, 2000, 0), (6000000, 10, 3001),
                (9500000, 2100, 0), (1000000000, 8000, 0),
            ])
        ]

    def test_swap_and_whole_interval_are_independent(self):
        row = stalls(self.frames, 0, 1)
        self.assertEqual(row["swap_over_2ms"], 2)
        self.assertEqual(row["swap_over_3ms"], 1)
        self.assertEqual(row["wait_over_3ms"], 1)
        self.assertEqual(row["gap_over_2ms"], 2)
        self.assertEqual(row["gap_and_swap_over_2ms"], 1)
        self.assertEqual(row["gap_max_ms"], 4)
        self.assertEqual(row["swap_max_ms"], 3.001)

    def test_rejects_missing_or_deferred_draws(self):
        with self.assertRaisesRegex(ValueError, "consecutive"):
            stalls(self.frames[:1] + self.frames[2:], 0, 1)
        self.frames[2]["flags"] |= 32
        with self.assertRaisesRegex(ValueError, "deferred"):
            stalls(self.frames, 0, 1)

    def test_spacing_uses_host_clock_and_stays_within_section(self):
        for r, ms in zip(self.frames, (0, 1000, 2100, 3150, 4200)):
            r.update(present_us=2001, audio_sample_host_ns=1 + ms * 1_000_000)
        row = stalls(self.frames, 0, 1)
        self.assertEqual(row["swap_pairs"], 3)
        self.assertEqual(row["swap_pairs_1000_1100ms"], 2)

    def test_present_pause_must_overlap_a_slow_swap(self):
        self.frames[0]["present_return_host_ns"] = 11_501_000
        self.frames[3]["present_return_host_ns"] = 20_000_000
        events = [ms * 1_000_000 for ms in (8, 9, 12, 16, 17, 18, 19, 20, 23)]
        row = stalls(self.frames, 0, 1, events)
        self.assertEqual(row["swap_with_present_gap_over_2ms"], 1)
        with self.assertRaisesRegex(ValueError, "bracket"):
            stalls(self.frames, 0, 1, events[:-2])

    def test_bad_sample_clock(self):
        self.frames[2]["audio_sample_host_ns"] = self.frames[1]["audio_sample_host_ns"]
        with self.assertRaisesRegex(ValueError, "Nonmonotonic"):
            stalls(self.frames, 0, 1)


if __name__ == "__main__":
    unittest.main()
