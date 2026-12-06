"""Tests for official-suite reference routing and independent training inputs."""
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from run_lua51 import (
    FILES, OVERFLOW_FIXTURE, PUC_FALLBACK_FILES, build_puc_lua, compare,
    project_asset_training, reference_by_fixture, sha256,
)


class ProjectAssetTrainingTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.bench = self.root / "benches"
        self.manifest = self.bench / "pgo" / "project-assets.json"
        self.manifest.parent.mkdir(parents=True)
        self.file = self.root / "assets" / "a file.lua"
        self.file.parent.mkdir()
        self.file.write_bytes(b"return 42\n")
        self.spec = {
            "source_commit": "test-revision", "rounds": 3,
            "files": {"assets/a file.lua": sha256(self.file)}
        }

    def write_manifest(self):
        self.manifest.write_text(json.dumps(self.spec), encoding="utf-8")

    def test_stages_exact_sources_and_compile_only_driver(self):
        self.write_manifest()
        output = self.root / "training"
        name, count, metadata = project_asset_training(self.root, self.bench, output)
        self.assertEqual(count, 3)
        self.assertEqual((output / "assets/a file.lua").read_bytes(), self.file.read_bytes())
        self.assertEqual(metadata["source_hashes"], self.spec["files"])
        self.assertEqual(metadata["manifest_sha256"], sha256(self.manifest))
        driver = output / name
        expected = (
            'local paths = {\n  "assets/a file.lua",\n}\nlocal n = 0\n'
            'for round=1,3 do\n  for i=1,#paths do\n'
            '    local f, err = loadfile(paths[i])\n'
            '    assert(f, paths[i] .. ": " .. tostring(err))\n'
            '    n = n + 1\n  end\nend\nreturn n\n'
        )
        self.assertEqual(driver.read_bytes(), expected.encode("utf-8"))
        self.assertEqual(metadata["driver_sha256"], hashlib.sha256(expected.encode()).hexdigest())

    def test_rejects_changed_asset(self):
        self.write_manifest()
        self.file.write_bytes(b"return 43\n")
        with self.assertRaisesRegex(SystemExit, "checksum mismatch"):
            project_asset_training(self.root, self.bench, self.root / "training")

    def test_rejects_non_asset_path(self):
        self.spec["files"] = {"assets/../external.lua": "0" * 64}
        self.write_manifest()
        with self.assertRaisesRegex(SystemExit, "invalid project asset"):
            project_asset_training(self.root, self.bench, self.root / "training")

    def test_requires_independent_mode(self):
        runner = Path(__file__).with_name("run_lua51.py")
        result = subprocess.run([sys.executable, str(runner), "--pgo-project-assets"],
                                capture_output=True, text=True)
        self.assertEqual(result.returncode, 2)
        self.assertIn("requires --pgo-independent", result.stderr)


class ReferenceComparisonTests(unittest.TestCase):
    def test_mixed_reference_policy_is_fixed(self):
        files = [*FILES, OVERFLOW_FIXTURE]
        refs = reference_by_fixture(files, True, True)
        self.assertEqual({name for name, engine in refs.items() if engine == "puc_lua"},
                         PUC_FALLBACK_FILES)
        self.assertEqual(refs[OVERFLOW_FIXTURE], "luajit")
        self.assertTrue(all(engine == "luajit" for name, engine in refs.items()
                            if name not in PUC_FALLBACK_FILES))
        self.assertEqual(reference_by_fixture(files, True, False),
                         dict.fromkeys(files, "luajit"))
        self.assertEqual(reference_by_fixture(files, False, True),
                         dict.fromkeys(PUC_FALLBACK_FILES, "puc_lua"))

    @staticmethod
    def cycles(name, engine, cycles, status="pass"):
        return dict(file=name, sample=0, engine=engine, status=status, cycles=cycles)

    def test_compare_uses_only_the_selected_reference(self):
        rows = [
            self.cycles("events.lua", "deadlua", 101),
            self.cycles("events.lua", "luajit", 100),
            self.cycles("events.lua", "puc_lua", 1),
            self.cycles("closure.lua", "deadlua", 103),
            self.cycles("closure.lua", "puc_lua", 100),
            self.cycles("closure.lua", "luajit", 1000),
        ]
        files = ["events.lua", "closure.lua"]
        result = compare(rows, files, 1, False, reference_by_fixture(files, True, True))
        self.assertEqual(result["events.lua"]["status"], "within-1-percent")
        self.assertEqual(result["events.lua"]["metrics"]["cycles"]["luajit_median"], 100)
        self.assertEqual(result["closure.lua"]["status"], "over-1-percent")
        self.assertEqual(result["closure.lua"]["reference_engine"], "puc_lua")
        self.assertEqual(result["closure.lua"]["metrics"]["cycles"]["puc_lua_median"], 100)

    def test_selected_reference_failure_remains_incomplete(self):
        rows = [self.cycles("closure.lua", "deadlua", 100),
                self.cycles("closure.lua", "puc_lua", None, "fail"),
                self.cycles("closure.lua", "luajit", 100)]
        result = compare(rows, ["closure.lua"], 1, False, {"closure.lua": "puc_lua"})
        self.assertEqual(result["closure.lua"],
                         dict(status="incomplete", samples=0, reference_engine="puc_lua"))

    def test_puc_allocation_metrics_both_need_parity(self):
        rows = [
            dict(file="gc.lua", sample=0, engine="deadlua", status="pass",
                 allocations=dict(fresh=4, resized=1, growth_bytes=102)),
            dict(file="gc.lua", sample=0, engine="puc_lua", status="pass",
                 allocations=dict(fresh=5, resized=5, growth_bytes=100)),
        ]
        result = compare(rows, ["gc.lua"], 1, True, {"gc.lua": "puc_lua"})["gc.lua"]
        self.assertEqual(result["status"], "over-1-percent")
        self.assertEqual(result["metric_status"]["requests"], "within-1-percent")
        self.assertEqual(result["metric_status"]["growth_bytes"], "over-1-percent")
        self.assertEqual(result["metrics"]["requests"]["puc_lua_median"], 10)

    def test_puc_requires_luajit_for_other_fixtures(self):
        runner = Path(__file__).with_name("run_lua51.py")
        result = subprocess.run([sys.executable, str(runner), "--puc-lua-source", "unused",
                                 "--files", "events.lua"], capture_output=True, text=True)
        self.assertEqual(result.returncode, 2)
        self.assertIn("requires --luajit-source for fixtures outside", result.stderr)

    def test_puc_build_rejects_modified_source_before_compiling(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            bench = root / "bench"
            source = root / "upstream"
            (source / "src").mkdir(parents=True)
            bench.mkdir()
            (source / "src" / "lua.c").write_bytes(b"changed")
            (bench / "puc-lua-source.json").write_text(json.dumps({
                "files": {"src/lua.c": hashlib.sha256(b"original").hexdigest()}
            }), encoding="utf-8")
            with self.assertRaisesRegex(SystemExit, "reference source checksum mismatch"):
                build_puc_lua(source, bench, root / "build", None)


if __name__ == "__main__":
    unittest.main()
