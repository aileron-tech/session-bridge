"""REQ-023: release verification and assets follow the user's platform cadence."""

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from release_platforms import release_plan


class ReleasePlatformsTest(unittest.TestCase):
    # REQ-023: patch product builds and tests select macOS only.
    def test_patch_releases_only_select_macos(self) -> None:
        for version in ("0.8.4", "0.9.1", "1.0.1", "10.20.30"):
            with self.subTest(version=version):
                plan = release_plan(version)
                self.assertIsNotNone(plan)
                assert plan is not None
                self.assertFalse(plan.all_platforms)
                self.assertEqual(plan.test_os, ("macos-15-intel",))
                self.assertEqual(
                    {target.target for target in plan.builds},
                    {"aarch64-apple-darwin", "x86_64-apple-darwin"},
                )

    # REQ-023: every .0 cut, including 0.9.0, verifies and builds all platforms.
    def test_zero_patch_releases_include_windows_and_linux(self) -> None:
        for version in ("0.9.0", "0.10.0", "1.0.0"):
            with self.subTest(version=version):
                plan = release_plan(version)
                self.assertIsNotNone(plan)
                assert plan is not None
                self.assertTrue(plan.all_platforms)
                self.assertEqual(
                    set(plan.test_os),
                    {"macos-latest", "windows-latest", "ubuntu-latest"},
                )
                self.assertEqual(len(plan.builds), 4)
                self.assertIn(
                    "session-bridge-x86_64-unknown-linux-gnu",
                    {target.asset for target in plan.builds},
                )

    # REQ-023: malformed versions cannot silently select a smaller release scope.
    def test_invalid_versions_are_refused(self) -> None:
        for version in ("0.9", "v0.9.0", "0.9.0-rc1", "0.9.0\n", "0.09.0", "-1.0.0"):
            with self.subTest(version=version):
                self.assertIsNone(release_plan(version))

    # REQ-023: both workflows consume the selector's actual GitHub output format.
    def test_command_emits_patch_and_major_matrices(self) -> None:
        script = Path(__file__).with_name("release_platforms.py").resolve()
        for version, count in (("0.8.4", 2), ("0.9.0", 4)):
            with self.subTest(
                version=version
            ), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                (root / "Cargo.toml").write_text(f'[package]\nversion = "{version}"\n')
                output = root / "output"
                result = subprocess.run(
                    [sys.executable, str(script)],
                    cwd=root,
                    env={
                        **os.environ,
                        "GITHUB_OUTPUT": str(output),
                        "RELEASE_TAG": f"v{version}",
                    },
                    capture_output=True,
                    text=True,
                )
                self.assertEqual(result.returncode, 0, result.stderr)
                values = dict(
                    line.split("=", 1) for line in output.read_text().splitlines()
                )
                self.assertEqual(
                    len(json.loads(values["build_matrix"])["include"]), count
                )
                self.assertEqual(
                    values["all_platforms"], "true" if count == 4 else "false"
                )
                self.assertEqual(
                    len(json.loads(values["test_matrix"])["os"]), 3 if count == 4 else 1
                )
                self.assertEqual(
                    values["macos_runner"],
                    "macos-latest" if count == 4 else "macos-15-intel",
                )

    # REQ-023: a mismatched release tag cannot publish the selected source build.
    def test_command_refuses_mismatched_release_tag(self) -> None:
        script = Path(__file__).with_name("release_platforms.py").resolve()
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "Cargo.toml").write_text('[package]\nversion = "0.8.4"\n')
            output = root / "output"
            result = subprocess.run(
                [sys.executable, str(script)],
                cwd=root,
                env={
                    **os.environ,
                    "GITHUB_OUTPUT": str(output),
                    "RELEASE_TAG": "v0.9.0",
                },
                capture_output=True,
                text=True,
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("does not match", result.stderr)
            self.assertFalse(output.exists())


if __name__ == "__main__":
    unittest.main()
