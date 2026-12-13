"""Unit tests for scripts/scan-private-names.py. Run: python3 -I -m unittest discover -s scripts -p 'test_*.py'."""

import importlib.util
import os
from pathlib import Path
import re
import subprocess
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

    def test_contents_and_paths_match_without_printing_the_pattern(self):
        self.track("src/lib.rs", f"// from {SECRET}\n")
        self.track(f"docs/{SECRET}.md", "fine\n")
        matches = self.scan()
        self.assertEqual(len(matches), 2)
        self.assertTrue(all(SECRET not in match.split(":", 1)[1] for match in matches))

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
