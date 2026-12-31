import unittest

from benchmark_opengl_schedule import join, nearby_gpu


class ScheduleTests(unittest.TestCase):
    def setUp(self):
        self.rows = [dict(serial=i + 1, slot=i % 2, interval=0, hz=10_000_000,
                          start=i*100 + 5, end=i*100 + 10, retired_gpu_ns=i*1000)
                     for i in range(5)]
        self.draws = [dict(submitted=i + 1, draw_start_host_ns=i*10_000,
                           present_return_host_ns=i*10_000 + 1100) for i in range(1, 4)]

    def test_skip_startup_and_attribute_timers_to_their_original_slot(self):
        rows = join(self.draws, self.rows)
        self.assertEqual([r["gpu_ns"] for r in rows], [3000, 4000, 0])
        self.assertEqual((rows[0]["start_ns"], rows[0]["end_ns"]), (10500, 11000))

    def test_gpu_events_include_brackets_and_dropped_presents(self):
        stamps = [1, 3, 5, 7, 9]
        metrics = [(9, 9), (0.25, 2.5), (1.25, 0), (0, 0.1), (12, 12)]
        slow = [dict(start_ns=4, end_ns=6)]
        row = nearby_gpu(slow, (stamps, metrics))
        self.assertEqual(row["near_complete_over_2ms"], 1)
        self.assertEqual(row["near_gpu_active_max_ms"], 1.25)
        self.assertEqual(row["near_gpu_active_over_2ms"], 0)
        self.assertEqual(nearby_gpu(slow, None)["near_gpu_active_over_2ms"], "")
        with self.assertRaisesRegex(ValueError, "bracket"):
            nearby_gpu(slow, (stamps[:3], metrics[:3]))

    def test_wrong_swap_interval(self):
        self.rows[0]["interval"] = 1
        with self.assertRaisesRegex(ValueError, "interval"):
            join(self.draws, self.rows)

    def test_wrong_slot_or_serial(self):
        self.rows[2]["slot"] = 1
        with self.assertRaisesRegex(ValueError, "sequence"):
            join(self.draws, self.rows)
        self.rows[2].update(slot=0, serial=4)
        with self.assertRaisesRegex(ValueError, "sequence"):
            join(self.draws, self.rows)

    def test_draw_mapping_must_agree_with_host_clock(self):
        self.draws[0]["present_return_host_ns"] -= 200
        with self.assertRaisesRegex(ValueError, "outside"):
            join(self.draws, self.rows)


if __name__ == "__main__":
    unittest.main()
