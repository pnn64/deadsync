import unittest

from benchmark_opengl_threading import phase_stats, presentation_events, presenter, timing_trend
from benchmark_opengl_worker import timeline


class ThreadingTests(unittest.TestCase):
    def setUp(self):
        self.events = []
        self.swaps = []
        self.trace = []
        for i in range(3):
            tick = i * 100
            self.swaps.append(dict(start=tick, end=tick + 50, hz=10_000_000))
            for offset, event in enumerate((88, 230, 166, 184), 1):
                self.events.append(dict(id=event, qpc=tick + 10 * offset,
                                        tid=2, window_tid=1, object=i + 1 if event == 88 else 0))
            if i:
                # PresentMon skips the first present. The next one is dropped.
                self.trace.append(((tick + 25) * 100, None if i == 1 else 25000, "copy"))
                self.events.append(dict(id=90, qpc=tick + 45, tid=2, window_tid=1, object=i))
        self.events.append(dict(id=90, qpc=249, tid=2, window_tid=1, object=3))

    def test_require_the_observed_thread(self):
        self.assertEqual(presenter(self.events, self.swaps, self.trace, "on"), "worker")
        with self.assertRaisesRegex(ValueError, "thread"):
            presenter(self.events, self.swaps, self.trace, "off")
        for event in self.events:
            event["tid"] = 1
        self.assertEqual(presenter(self.events, self.swaps, self.trace, "off"), "window")
        self.assertEqual(presenter(self.events, self.swaps, self.trace, "auto"), "window")
        with self.assertRaisesRegex(ValueError, "separate"):
            timeline(self.events, 3)
        self.swaps[-1]["end"] -= 30
        with self.assertRaisesRegex(ValueError, "outside swap"):
            presenter(self.events, self.swaps, self.trace, "off")

    def test_reject_missing_or_shifted_presentmon_rows(self):
        with self.assertRaisesRegex(ValueError, "Incomplete"):
            presenter(self.events, self.swaps, self.trace[1:], "on")
        self.trace[0] = (13000, None, "copy")
        with self.assertRaisesRegex(ValueError, "outside driver"):
            presenter(self.events, self.swaps, self.trace, "on")

    def test_require_exact_transfer_batches(self):
        extra = [dict(id=230, qpc=141 + i, tid=2, window_tid=1, object=0) for i in range(3)]
        recorded = self.events[:8] + extra + self.events[8:]
        self.assertEqual(presentation_events(recorded, 1), self.events)
        with self.assertRaisesRegex(ValueError, "count"):
            presentation_events(recorded, 2)
        with self.assertRaisesRegex(ValueError, "sequence"):
            presentation_events(recorded[:10] + recorded[11:], 1)
        extra[1]["tid"] = 3
        with self.assertRaisesRegex(ValueError, "sequence"):
            presentation_events(recorded, 1)

    def test_phase_uses_song_time_and_resists_an_isolated_late_frame(self):
        ms = 1_000_000
        images = [(t * ms, (t + 1) * ms, (t + 2) * ms, (t + lag) * ms)
                  for t, lag in [(0, 10), (4, 10), (8, 24), (100, 11), (104, 11)]]
        self.assertEqual(phase_stats(images),
                         dict(sample_to_event_ms=1, event_to_display_ms=9, phase_bins=2, phase_peak_ms=1))
        with self.assertRaisesRegex(ValueError, "timing"):
            phase_stats([(0, 5, 4, 10)])

    def test_sustained_drift_and_image_age_are_independent(self):
        frames, trace = [], []
        for i in range(8):
            song = (i + 2) * 10**9
            host = song + 10**9 - (1_000_000 if i >= 4 else 0)
            shown = host + 10_000_000 + (3_000_000 if i >= 4 else 0)
            frames.append(dict(music_ns=song, audio_sample_host_ns=host, submitted=i + 2))
            trace.append((host + 1, shown, "copy"))
        row = timing_trend(frames, trace, 2, 10)
        self.assertEqual(row["audio_trend_ms"], 1)
        self.assertEqual(row["age_trend_ms"], 3)
        self.assertEqual(row["phase_trend_ms"], 2)
        self.assertEqual(row["phase_range_ms"], 2)
        trace[1] = (trace[1][0], None, "copy")
        with self.assertRaisesRegex(ValueError, "Missing display second"):
            timing_trend(frames, trace, 2, 10)


if __name__ == "__main__":
    unittest.main()
