import ctypes
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import Mock, patch

import benchmark_drift as drift
import benchmark_present as bench


class CpuMaskTests(unittest.TestCase):
    def setUp(self):
        self.mask = 0xf
        kernel = Mock()

        def query(handle, process, system):
            ctypes.cast(process, ctypes.POINTER(ctypes.c_size_t))[0] = self.mask if handle.value != 42 else 5
            return True

        def assign(handle, mask):
            self.mask = mask.value
            return True

        kernel.GetProcessAffinityMask.side_effect = query
        kernel.SetProcessAffinityMask.side_effect = assign
        api = patch.object(ctypes, "WinDLL", create=True, return_value=kernel)
        api.start()
        self.addCleanup(api.stop)

    def test_limit_game_only(self):
        with patch.object(drift.subprocess, "Popen") as start:
            def launch(*args, **kwargs):
                self.assertEqual(self.mask, 5)
                return start.return_value

            start.return_value._handle = 42
            start.side_effect = launch
            with drift.game_process(["game"], {}, 5):
                self.assertEqual(self.mask, 0xf)

    def test_restore_when_launch_fails(self):
        with patch.object(drift.subprocess, "Popen", side_effect=OSError):
            with self.assertRaises(OSError), drift.game_process(["missing"], {}, 5):
                self.fail("Game should not start")
            self.assertEqual(self.mask, 0xf)

    def test_reject_out_of_range_mask(self):
        for mask in (0, -1, 16):
            with self.assertRaises(ValueError), drift.game_process(["game"], {}, mask):
                self.fail("Invalid CPU mask")


class DisplayTimingTests(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.directory = Path(scratch.name)
        results = self.directory / "results"
        results.mkdir()
        (self.directory / "frequency.txt").write_text("10000000")
        # 200 Hz, 9 ms of fixed delay. Include both boundaries of [0, 8).
        self.events = []
        frames = []
        for i in range(-1, 1601):
            music = i * 5_000_000
            sample = music + 20_000_000_000
            frames.append(dict(
                music_ns=music, audio_sample_host_ns=sample,
                draw_start_host_ns=sample + 100_000, draw_return_host_ns=sample + 400_000,
                present_return_host_ns=sample + 350_000, present_us=100, gpu_wait_us=0,
            ))
            self.events.append(dict(QPCTime=(sample + 300_000) // 100,
                                    msUntilDisplayed=8.7, Dropped=0, PresentMode="test"))
        result = dict(
            expected_runtime=dict(renderer="Vulkan", vsync=False, max_fps=0,
                                  present_mode="mailbox", display_refresh_millihertz=200000),
            measured_frames=len(frames), warmup_frames=1, music_rate=1.0,
            build=dict(version="test", executable_sha256="test"),
            pacing=dict(present_mode="mailbox"),
        )
        (results / "result.json").write_text(json.dumps(result))
        drift.write_csv(results / "frames.csv", frames)

    def report(self, outliers=None):
        drift.write_csv(self.directory / "display.csv", self.events)
        return drift.analyze(self.directory, 0, 8, outliers)[0]

    def set_renderer(self, renderer):
        path = self.directory / "results/result.json"
        result = json.loads(path.read_bytes())
        result["expected_runtime"]["renderer"] = renderer
        path.write_text(json.dumps(result))

    def test_interpolate_song_at_display_without_extrapolation(self):
        frames = [dict(audio_sample_host_ns=t, music_ns=m)
                  for t, m in [(10, 0), (20, 10), (30, 18)]]
        events = [(11, 25, ""), (21, 32, "")]
        self.assertEqual(list(drift.displayed_song_lags(frames, events, [0, 1])), [14])
        row = self.report()
        self.assertEqual(row["interpolated"], 1599)
        self.assertEqual(row["song_lag_p50_ms"], 9)

    def test_directx_deferred_draw_is_not_an_image(self):
        self.set_renderer("DirectX")
        _, frames = drift.read_frames(self.directory)
        for i, frame in enumerate(frames):
            frame["flags"] = 32 if i == 500 else 0
        drift.write_csv(self.directory / "results/frames.csv", frames)
        del self.events[500]
        row = self.report()
        self.assertEqual(row["attempts"], 1600)
        self.assertEqual(row["deferred"], 1)
        self.assertEqual(row["shown"], 1599)
        self.assertEqual(row["song_lag_p50_ms"], 9)
        self.assertEqual(row["motion_error_max_ms"], 0)

    def test_dxgi_call_must_overlap_game_present(self):
        self.set_renderer("DirectX")
        for event in self.events:
            event.update(Runtime="DXGI", msInPresentAPI=0.1, AllowsTearing="1")
        self.events[10]["QPCTime"] -= 700
        row = self.report()
        self.assertEqual(row["overlap_only"], 1)
        self.assertEqual(row["tearing_allowed"], 1600)
        self.assertEqual(row["display_gap_over_1ms"], "")
        self.events[10]["msInPresentAPI"] = 0.01
        with self.assertRaisesRegex(ValueError, "outside present call"):
            self.report()

    def test_driver_thread_cadence_is_independent_of_draw_pairing(self):
        for event in self.events:
            event["QPCTime"] += 5000
            event["Runtime"] = "DXGI"
        for renderer in ("OpenGL", "Vulkan (Preview)", "Vulkan"):
            self.set_renderer(renderer)
            row = self.report()
            self.assertEqual(row["matched"], 0)
            self.assertEqual(row["shown"], 1599)
            self.assertEqual(row["age_p50_ms"], "")
            self.assertEqual(row["song_lag_p50_ms"], "")

    def test_driver_order_estimate_preserves_drops_and_rejects_discontinuities(self):
        self.set_renderer("OpenGL")
        path = self.directory / "results/result.json"
        result = json.loads(path.read_bytes())
        result["warmup_frames"] = 2
        path.write_text(json.dumps(result))
        for event in self.events:
            event.update(msBetweenPresents=5.0, SwapChainAddress="0")
            event["QPCTime"] += 5000  # Driver event after draw return
        first = self.events[0]
        self.events.insert(0, dict(first, QPCTime=first["QPCTime"] - 50_000))
        self.events[100]["Dropped"] = 1
        row = self.report()
        self.assertEqual(row["order_shown"], 1599)
        self.assertEqual(row["order_two_draw_steps"], 1)
        self.assertEqual(row["order_song_step_p05_ms"], 5)
        self.assertEqual(row["order_song_step_p95_ms"], 5)
        self.assertEqual(row["order_age_p50_ms"], 9.5)
        self.assertEqual(row["order_motion_p95_ms"], 0)
        self.assertEqual(row["order_motion_p999_ms"], 0)
        self.assertEqual(row["age_p50_ms"], "")
        # A separate loading frame preceded the declared warmup. Only
        # accepting that exact prefix can recover the same ordered trace.
        self.events.insert(0, dict(first, QPCTime=first["QPCTime"] - 100_000))
        with self.assertRaisesRegex(ValueError, "driver events"):
            self.report()
        capture = drift.load_capture(self.directory)
        recovered, _ = drift.analyze(self.directory, 0, 8, capture=capture, startup_draws=1)
        self.assertEqual(recovered["order_age_p50_ms"], row["order_age_p50_ms"])
        self.assertEqual(recovered["order_shown"], row["order_shown"])
        del self.events[0]
        self.events[50]["msBetweenPresents"] = 2
        self.assertEqual(self.report()["order_age_p50_ms"], "")
        self.events[50]["msBetweenPresents"] = 5
        self.events[50]["SwapChainAddress"] = "1"
        self.assertEqual(self.report()["order_age_p50_ms"], "")
        del self.events[50]
        with self.assertRaisesRegex(ValueError, "driver events"):
            self.report()

    def test_software_without_a_display_trace(self):
        self.set_renderer("Software")
        row, _ = drift.analyze(self.directory, 0, 8)
        self.assertEqual(row["sample_to_draw_return_p50_ms"], 0.4)
        self.assertEqual(row["audio_change_ms"], 0)
        self.assertEqual(row["shown"], "")
        self.assertEqual(row["display_gap_over_1ms"], "")
        self.assertEqual(row["song_lag_p50_ms"], "")

    def test_sustained_shift(self):
        for event in self.events[801:]:
            event["msUntilDisplayed"] += 1.8
        row = self.report()
        self.assertEqual(row["phase_change_ms"], 1.8)
        self.assertEqual(row["phase_over_1ms"], 800)
        self.assertEqual(row["phase_over_2ms"], 0)
        self.assertEqual(row["audio_change_ms"], 0)

    def test_shift_that_recovers_after_100_ms(self):
        for event in self.events[801:821]:
            event["msUntilDisplayed"] += 1.8
        row = self.report()
        self.assertEqual(row["phase_change_ms"], 0)
        self.assertEqual(row["phase_100ms_peak_ms"], 1.8)
        self.assertEqual(row["phase_over_1ms"], 20)
        self.assertEqual(row["motion_error_max_ms"], 1.8)

    def test_dropped_image_keeps_correct_song_time(self):
        self.events[490]["Dropped"] = 1
        row = self.report()
        self.assertEqual(row["long_gaps"], 1)
        self.assertEqual(row["shown"], 1599)
        self.assertEqual(row["motion_error_max_ms"], 0)
        self.assertEqual(row["phase_100ms_peak_ms"], 0)

    def test_isolated_late_image_preserves_adjacent_display_intervals(self):
        self.events[490]["msUntilDisplayed"] += 3.4
        outliers = []
        row = self.report(outliers)
        self.assertEqual(row["phase_over_2ms"], 1)
        self.assertEqual(row["phase_100ms_peak_ms"], 0)
        self.assertEqual(len(outliers), 1)
        self.assertEqual(outliers[0]["phase_ms"], 3.4)
        self.assertEqual(outliers[0]["next_phase_ms"], 0)
        self.assertEqual(outliers[0]["display_gap_ms"], 8.4)
        self.assertEqual(outliers[0]["next_gap_ms"], 1.6)

    def test_irregular_display_intervals_with_even_song_steps(self):
        for event in self.events[1::2]:
            event["msUntilDisplayed"] -= 1.8
        row = self.report()
        self.assertEqual(row["display_gap_error_p95_ms"], 1.8)
        self.assertEqual(row["motion_error_p95_ms"], 1.8)
        self.assertEqual(row["song_step_error_p95_ms"], 0)
        self.assertEqual(row["short_long_pairs"], 799)
        self.assertEqual(row["pair_spacing_frames"], 2)
        self.assertEqual(row["pair_median_ms"], 10)

    def test_missing_legacy_queue_row_is_rejected(self):
        results = self.directory / "results"
        (results / "frames.csv").rename(results / "drift.csv")
        drift.write_csv(results / "frames.csv", [dict(frame=1, gpu_wait_us=0, present_us=100)])
        with self.assertRaisesRegex(ValueError, "mismatched timing rows"):
            drift.read_frames(self.directory)

    def test_duplicate_event_cannot_fill_a_missing_draw(self):
        self.events[490] = self.events[491]
        with self.assertRaisesRegex(ValueError, "ambiguous frame identity"):
            self.report()

    def test_client_movement_invalidates_position_comparison(self):
        trace = dict(after=[0, 31], samples=[[0, 31], [8, 31], [0, 31]])
        (self.directory / "client.json").write_text(json.dumps(trace))
        with self.assertRaisesRegex(ValueError, "window moved"):
            self.report()

    def test_passive_capture_must_retain_initial_origin(self):
        path = self.directory / "client.json"
        trace = dict(initial=[8, 31], after=[0, 31], samples=[[0, 31]], observe_only=True)
        path.write_text(json.dumps(trace))
        with self.assertRaisesRegex(ValueError, "window moved"):
            self.report()
        trace["initial"] = [0, 31]
        path.write_text(json.dumps(trace))
        row = self.report()
        self.assertTrue(row["observe_only"])
        self.assertEqual((row["client_x"], row["client_y"]), (0, 31))

    def test_queue_override_requires_observed_counters(self):
        path = self.directory / "results/result.json"
        result = json.loads(path.read_bytes())
        result["expected_runtime"]["vulkan_wait_after_present"] = False
        path.write_text(json.dumps(result))
        with self.assertRaisesRegex(ValueError, "queue observations"):
            self.report()


class PerformanceCaseTests(unittest.TestCase):
    def test_software_capture_uses_explicit_warmup_and_threads(self):
        def capture(_, env, directory):
            (directory / "results").mkdir()
            (directory / "results/result.json").write_text("{}")

        with tempfile.TemporaryDirectory() as temp, patch.object(bench, "BASE", Path(temp)):
            fixture = Path(temp) / "fixture"
            fixture.write_bytes(b"test")
            path = Path(temp) / "cpu"
            settings = bench.launch("test", "cpu", "Software", "mailbox", 0, 100,
                                    (fixture, fixture), "display", 240000,
                                    "[Options]\nSoftwareRendererThreads=1\n", capture,
                                    warmup=64, software_threads=8)
            self.assertIn("SoftwareRendererThreads=8", settings)
            self.assertEqual(json.loads((path / "case.json").read_bytes())["warmup_frames"], 64)

    def test_optional_wait_and_display_overrides_are_isolated(self):
        def capture(_, env, directory):
            (directory / "results").mkdir()
            (directory / "results/result.json").write_text("{}")

        with tempfile.TemporaryDirectory() as temp, patch.object(bench, "BASE", Path(temp)):
            fixture = Path(temp) / "fixture"
            fixture.write_bytes(b"test")
            args = ("Vulkan", "mailbox", 0, 100, (fixture, fixture), "display", 240000)
            template = bench.launch("test", "default", *args, capture=capture)
            settings = bench.launch("test", "changed", *args, template, capture,
                                    display="Borderless", size=(1920, 1080), vulkan_wait=False)
            original = json.loads((Path(temp) / "default/case.json").read_bytes())["expected_runtime"]
            changed = json.loads((Path(temp) / "changed/case.json").read_bytes())["expected_runtime"]
            self.assertNotIn("vulkan_wait_after_present", original)
            self.assertEqual(original["display_mode"], "Windowed")
            self.assertIs(changed["vulkan_wait_after_present"], False)
            self.assertEqual(changed["display_mode"], "Borderless")
            self.assertEqual(changed["display_width"], 1920)
            self.assertIn("DisplayHeight=1080", settings)
            self.assertIn("Windowed=0", settings)
            self.assertIn("FullscreenType=Borderless", settings)


if __name__ == "__main__":
    unittest.main()
