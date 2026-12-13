"""Unit tests for scripts/scan-private-names.py. Run: python3 -I -m unittest discover -s scripts -p 'test_*.py'."""

import importlib.util
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parent / "scan-private-names.py"
spec = importlib.util.spec_from_file_location("scan_private_names", SCRIPT)
scanner = importlib.util.module_from_spec(spec)
spec.loader.exec_module(scanner)

# Built from parts so this file never holds the name it scans for.
SECRET = "acme" + "-internal"


class Scan(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.tree = Path(self.directory.name)
        subprocess.run(["git", "init", "--quiet", str(self.tree)], check=True)
        self.patterns = [re.compile(re.escape(SECRET))]

    def tearDown(self):
        self.directory.cleanup()

    def track(self, name, text=None, link=None):
        path = self.tree / name
        path.parent.mkdir(parents=True, exist_ok=True)
        if link is not None:
            path.symlink_to(link)
        else:
            path.write_text(text)
        subprocess.run(["git", "-C", str(self.tree), "add", name], check=True)

    def scan(self):
        return scanner.scan(self.tree, scanner.tracked_files(self.tree), self.patterns)

    def test_a_clean_tree_passes(self):
        self.track("README.md", "Nothing private.\n")
        self.assertEqual(self.scan(), [])

    def test_a_path_with_a_carriage_return_is_read(self):
        self.track("odd\rname.txt", f"{SECRET}\n")
        self.assertEqual(len(self.scan()), 1)

    def test_an_invalid_pattern_is_named_by_position_only(self):
        hidden = "(?P=" + SECRET.replace("-", "_") + ")"
        with self.assertRaises(scanner.InvalidPattern) as raised:
            scanner.read_patterns([], {scanner.VARIABLE: f"fine\n{hidden}"})
        self.assertIn("pattern 2", str(raised.exception))
        self.assertNotIn(SECRET.replace("-", "_"), str(raised.exception))

    def test_contents_and_paths_match(self):
        self.track("src/lib.rs", f"// from {SECRET}\n")
        self.track(f"docs/{SECRET}.md", "fine\n")
        self.assertEqual(len(self.scan()), 2)

    def test_the_command_prints_only_a_count(self):
        self.track(f"docs/{SECRET}.md", f"{SECRET}\n")
        self.track("README.md", "fine\n")
        result = subprocess.run(
            [sys.executable, "-I", str(SCRIPT), str(self.tree)], capture_output=True, text=True,
            env=dict(os.environ, **{scanner.VARIABLE: SECRET}),
        )
        self.assertEqual(result.returncode, 1)
        self.assertNotIn(SECRET, result.stdout + result.stderr)
        self.assertIn("1 of 2 tracked files match", result.stderr)

    def test_untracked_files_are_not_scanned(self):
        self.track("README.md", "fine\n")
        (self.tree / "notes.txt").write_text(SECRET)
        self.assertEqual(self.scan(), [])

    def test_a_symlink_is_scanned_as_its_target_and_not_followed(self):
        with tempfile.TemporaryDirectory() as outside:
            target = Path(outside) / "elsewhere.txt"
            target.write_text(SECRET)
            self.track("link", link=target)
            self.assertEqual(self.scan(), [])
        self.track("named-link", link=f"/tmp/{SECRET}")
        self.assertEqual(self.scan(), ["named-link: matches a private-name pattern"])

    def test_the_variable_is_read_and_removed(self):
        environ = {scanner.VARIABLE: f"{SECRET}\n\n", "OTHER": "kept"}
        patterns = scanner.read_patterns(["given"], environ)
        self.assertEqual([pattern.pattern for pattern in patterns], ["given", SECRET])
        self.assertEqual(environ, {"OTHER": "kept"})


if __name__ == "__main__":
    unittest.main()
