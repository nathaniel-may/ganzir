"""Unit tests for scripts/rehearse-release.py. Run: python3 -I -m unittest discover -s scripts -p 'test_*.py'."""

import importlib.util
from pathlib import Path
import tempfile
import unittest

spec = importlib.util.spec_from_file_location("rehearse_release", Path(__file__).with_name("rehearse-release.py"))
rehearse = importlib.util.module_from_spec(spec)
spec.loader.exec_module(rehearse)


class PrivateNames(unittest.TestCase):
    def test_only_a_git_release_may_skip_the_scan(self):
        with tempfile.TemporaryDirectory() as scratch:
            rehearsal = rehearse.Rehearsal(Path(scratch), [], crates_io=False)
            rehearsal.private_names()
            self.assertIn("Skipped", rehearsal.lines[-1])
        with tempfile.TemporaryDirectory() as scratch:
            with self.assertRaisesRegex(rehearse.CheckFailed, "no private-name patterns"):
                rehearse.Rehearsal(Path(scratch), [], crates_io=True).private_names()


if __name__ == "__main__":
    unittest.main()
