"""Unit tests for scripts/rehearse-release.py. Run: python3 -I -m unittest discover -s scripts -p 'test_*.py'."""

import importlib.util
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

SCRIPT = Path(__file__).resolve().parent / "rehearse-release.py"
spec = importlib.util.spec_from_file_location("rehearse_release", SCRIPT)
rehearse = importlib.util.module_from_spec(spec)
spec.loader.exec_module(rehearse)

VARIABLE = rehearse.PRIVATE_PATTERNS_VARIABLE


class PrivatePatterns(unittest.TestCase):
    def test_reads_the_variable_and_removes_it(self):
        environ = {VARIABLE: "secret-one\nsecret-two", "OTHER": "kept"}
        self.assertEqual(rehearse.private_patterns(["given"], environ), ["given", "secret-one", "secret-two"])
        self.assertEqual(environ, {"OTHER": "kept"})

    def test_without_the_variable(self):
        self.assertEqual(rehearse.private_patterns([], {}), [])

    def test_no_rehearsal_command_inherits_the_patterns(self):
        with mock.patch.dict(os.environ, {VARIABLE: "secret-pattern"}), tempfile.TemporaryDirectory() as scratch:
            patterns = rehearse.private_patterns([], os.environ)
            self.assertEqual(patterns, ["secret-pattern"])
            rehearsal = rehearse.Rehearsal(Path(scratch), [], crates_io=False)
            for name in ("env", "external_env", "consumer_env"):
                self.assertNotIn(VARIABLE, getattr(rehearsal, name), name)
            # A command the rehearsal runs, as a build script or test would, sees no patterns.
            probe = [sys.executable, "-I", "-c", f"import os; print(os.environ.get({VARIABLE!r}, 'absent'))"]
            self.assertEqual(rehearsal.run(probe, record=False).stdout.strip(), "absent")
            self.assertEqual(
                rehearsal.run(probe, env=rehearsal.consumer_env, record=False).stdout.strip(), "absent",
            )


    def test_the_skip_flag_skips_the_scan_without_patterns(self):
        with tempfile.TemporaryDirectory() as scratch:
            rehearsal = rehearse.Rehearsal(Path(scratch), [], crates_io=False, skip_private_names=True)
            rehearsal.private_names()
            self.assertIn("Skipped", rehearsal.lines[-1])
        with tempfile.TemporaryDirectory() as scratch:
            without = rehearse.Rehearsal(Path(scratch), [], crates_io=False)
            with self.assertRaisesRegex(rehearse.CheckFailed, "no private-name patterns"):
                without.private_names()

    def test_a_crates_io_rehearsal_never_skips_the_scan(self):
        with tempfile.TemporaryDirectory() as scratch:
            rehearsal = rehearse.Rehearsal(Path(scratch), [], crates_io=True, skip_private_names=True)
            with self.assertRaisesRegex(rehearse.CheckFailed, "no private-name patterns"):
                rehearsal.private_names()
        result = subprocess.run(
            [sys.executable, "-I", str(SCRIPT), "--crates-io", "--skip-private-names"],
            capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 2)
        self.assertIn("--skip-private-names is for a Git release", result.stderr)


if __name__ == "__main__":
    unittest.main()
