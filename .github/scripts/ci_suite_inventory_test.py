"""Issue #109: observe missing integration suites in CI."""

import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from ci_suite_inventory import compare, selectors


class SuiteInventoryTest(unittest.TestCase):
    # REQ-063: parse only test-job Cargo selectors, excluding comments.
    def test_selectors_limit_to_test_job_and_ignore_comments(self) -> None:
        workflow = """jobs:
  test:
    steps:
      - run: |
          cargo test --locked \\
            --test control # --test comment
          cargo test --test routing
      - run: echo --test echo_only
  other:
    steps:
      - run: cargo test --test elsewhere
"""
        self.assertEqual(selectors(workflow), {"control", "routing"})

    # REQ-063: report missing and unknown suites in sorted order.
    def test_missing_and_unknown_names_are_sorted(self) -> None:
        missing, unknown = compare(
            {"control", "codex_remote", "new_suite"}, {"control", "old"}
        )
        self.assertEqual(missing, ("codex_remote", "new_suite"))
        self.assertEqual(unknown, ("old",))

    # REQ-063: identify an omitted integration suite.
    def test_controlled_omission_names_codex_remote(self) -> None:
        workflow = (
            "jobs:\n  test:\n    steps:\n      - run: cargo test --test control\n"
        )
        missing, unknown = compare({"control", "codex_remote"}, selectors(workflow))
        self.assertEqual(missing, ("codex_remote",))
        self.assertEqual(unknown, ())

    # REQ-063: fail for a new suite and exclude helper directories.
    def test_command_reports_failure_and_ignores_helper_directories(self) -> None:
        script = Path(__file__).with_name("ci_suite_inventory.py").resolve()
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "tests/lan").mkdir(parents=True)
            (root / "tests/lan/common.rs").touch()
            (root / "tests/control.rs").touch()
            (root / "tests/new_suite.rs").touch()
            (root / ".github/workflows").mkdir(parents=True)
            (root / ".github/workflows/ci.yml").write_text(
                "jobs:\n  test:\n    steps:\n      - run: cargo test --test control\n"
            )
            result = subprocess.run(
                [sys.executable, str(script)], cwd=root, capture_output=True, text=True
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("new_suite", result.stdout)
            self.assertNotIn("common", result.stdout)

    # REQ-063: surface malformed inventory input.
    def test_malformed_workflow_fails(self) -> None:
        with self.assertRaises(ValueError):
            selectors("jobs:\n  other:\n    steps: []\n")


if __name__ == "__main__":
    unittest.main()
