import unittest

from benchmark_vulkan_feedback import feedback_metrics


class VulkanFeedbackTests(unittest.TestCase):
    def setUp(self):
        # 250 Hz with every second image output. Music advances by 2 ms,
        # then 6 ms. Feedback and gameplay have unrelated clock origins.
        self.frames = [dict(submitted=101 + i, music_ns=t * 1_000_000)
                       for i, t in enumerate([20, 21, 22, 25, 28])]
        self.records = [dict(id=101 + i, domain="PresentStageLocal", domain_id=7,
                             first_pixel_out_ns=t * 1_000_000)
                        for i, t in enumerate([8000, 0, 8004, 0, 8008])]

    def test_driver_ids_select_images_independently_of_event_order(self):
        row = feedback_metrics(reversed(self.records), self.frames, [True, True, True, False, True])
        self.assertEqual(row["first_pixel_count"], 3)
        self.assertEqual(row["two_draw_steps"], 2)
        self.assertEqual(row["order_mismatches"], 1)
        self.assertEqual(row["gap_max_ms"], 4)
        self.assertEqual(row["motion_p95_ms"], 2)
        self.assertEqual(row["motion_over_1ms"], 2)
        self.assertEqual(row["short_then_long"], 1)
        self.assertEqual(feedback_metrics(self.records, self.frames)["order_mismatches"], "")

    def test_missing_report_is_distinct_from_unavailable_stage(self):
        with self.assertRaisesRegex(ValueError, "Incomplete"):
            feedback_metrics(self.records[:1] + self.records[2:], self.frames)
        with self.assertRaisesRegex(ValueError, "Duplicate"):
            feedback_metrics(self.records + self.records[:1], self.frames)
        with self.assertRaisesRegex(ValueError, "consecutive"):
            feedback_metrics(self.records, self.frames[::2])

    def test_rejects_clock_discontinuities(self):
        self.records[-1]["first_pixel_out_ns"] = self.records[0]["first_pixel_out_ns"]
        with self.assertRaisesRegex(ValueError, "increasing"):
            feedback_metrics(self.records, self.frames)
        self.records[-1]["domain_id"] = 8
        with self.assertRaisesRegex(ValueError, "domain changed"):
            feedback_metrics(self.records, self.frames)


if __name__ == "__main__":
    unittest.main()
