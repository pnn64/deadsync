"""Tests for independent official-suite benchmark training inputs."""
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from run_lua51 import project_asset_training, sha256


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


if __name__ == "__main__":
    unittest.main()
