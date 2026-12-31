import unittest

from benchmark_opengl_worker import flat_ticks, measure, summarize, timeline


def events():
    # Three presents. The final two semaphore lifetimes end in reverse order.
    return [dict(id=event, object=tag, qpc=i, tid=2, window_tid=1)
            for i, (event, tag) in enumerate([
                (88, 1), (230, 0), (166, 0), (184, 0),
                (88, 2), (230, 0), (166, 0), (184, 0), (90, 1),
                (88, 3), (230, 0), (166, 0), (184, 0), (90, 3), (90, 2)])]


class WorkerTests(unittest.TestCase):
    def test_require_complete_order_and_matching_objects(self):
        rows = events()
        self.assertEqual(timeline(rows, 3), ([3, 7, 12], [8, 13, 14]))
        with self.assertRaisesRegex(ValueError, "Incomplete"):
            timeline(rows[:-1], 3)
        rows[8]["object"] = 2
        with self.assertRaisesRegex(ValueError, "lifetime"):
            timeline(rows, 3)

    def test_reject_ambiguous_threads_and_wrong_event_type(self):
        rows = events()
        rows[3]["tid"] = 3
        with self.assertRaisesRegex(ValueError, "thread"):
            timeline(rows, 3)
        rows = events()
        rows[2]["id"] = 230
        with self.assertRaisesRegex(ValueError, "order"):
            timeline(rows, 3)

    def test_cycle_plateau_must_be_contained_and_both_counters_must_match(self):
        samples = [dict(start=i * 10, end=i * 10 + 1, worker=w, window=m)
                   for i, (w, m) in enumerate([(0, 0), (0, 0), (1, 0), (1, 0), (1, 1), (1, 1)])]
        self.assertEqual(flat_ticks(samples, 0, 51), 9)
        self.assertEqual(flat_ticks(samples, 1, 30), 0)

    def test_clip_spans_and_use_previous_object(self):
        # Stops 2 and 3 follow presents 3 and 4. Only 1500 + 1000 ticks
        # of those spans fall inside swap 5.
        swap = dict(start=1500, end=5020, serial=5, hz=1_000_000, switches=2)
        row = measure(swap, [0, 500, 1000, 4000, 6000, 8000],
                      [750, 3000, 5000, 7000, 9000, 9100], [], [])
        self.assertEqual(row["post"], 2500)
        self.assertEqual(row["lag"], 20)
        self.assertTrue(row["near"] and row["two_back"])
        stats = summarize([row], swap["hz"], False)
        self.assertEqual(stats["slow_both_flat"], "")
        self.assertEqual(stats["slow"], 1)
        self.assertEqual(stats["fast_post_pct"], "")

    def test_no_slow_swaps(self):
        row = dict(duration=2000, post=1000, near=True, switched=True)
        stats = summarize([row], 1_000_000, True)
        self.assertEqual(stats["slow"], 0)
        self.assertEqual(stats["fast_switched_near"], 1)
        self.assertEqual(stats["fast_switched_post_us"], 1000)
        self.assertEqual(stats["slow_post_pct"], "")
        self.assertEqual(stats["slow_median_lag_us"], "")


if __name__ == "__main__":
    unittest.main()
