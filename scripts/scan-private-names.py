#!/usr/bin/env python3
"""Scan a checkout's tracked files for private names, reading them as data.

The Private names workflow runs this script from the trusted side (the base
branch, or `main` itself) against a pull request's checkout, so nothing the
pull request changed runs while the patterns are in reach. The patterns are
`--private-pattern` values plus each line of `GANZIR_PRIVATE_PATTERNS`, which
the script removes from its environment before running Git. It reports only
how many tracked files match: their paths can hold the private names, and CI
logs are public. Run it locally with the patterns to see which files match.

    python3 -I scripts/scan-private-names.py <checkout>
"""

import argparse
import os
from pathlib import Path
import re
import subprocess
import sys

VARIABLE = "GANZIR_PRIVATE_PATTERNS"


class InvalidPattern(Exception):
    """A pattern that doesn't compile, named by its position so its text stays private."""


def read_patterns(given, environ):
    """`given` plus each non-blank line of the variable, which is removed from `environ`."""
    lines = list(given) + environ.pop(VARIABLE, "").splitlines()
    patterns = []
    for number, line in enumerate(lines, 1):
        if not line.strip():
            continue
        try:
            patterns.append(re.compile(line))
        except re.error as error:
            # The error's message can quote the pattern, so only its position is reported.
            raise InvalidPattern(f"private-name pattern {number} is not a valid regex (at character {error.pos})") from None
    return patterns


def tracked_files(tree):
    """The checkout's tracked paths, from Git's index: Git runs, nothing in the tree does."""
    # Bytes, split on NUL: text mode would turn a carriage return in a path into a line feed.
    result = subprocess.run(["git", "-C", str(tree), "ls-files", "-z"], capture_output=True, check=True)
    return sorted(os.fsdecode(name) for name in result.stdout.split(b"\0") if name)


def scan(tree, names, patterns):
    """The tracked paths whose name or contents match a pattern.

    A symbolic link is scanned as its target text and never followed, so a
    link cannot point the scan at a file outside the checkout.
    """
    matches = []
    for name in names:
        path = tree / name
        if any(pattern.search(name) for pattern in patterns):
            matches.append(f"{name}: its path matches a private-name pattern")
            continue
        if path.is_symlink():
            text = os.readlink(path)
        elif path.is_file():
            text = path.read_bytes().decode("utf-8", errors="surrogateescape")
        else:
            continue
        if any(pattern.search(text) for pattern in patterns):
            matches.append(f"{name}: matches a private-name pattern")
    return matches


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("tree", type=Path, help="the checkout to scan")
    parser.add_argument("--private-pattern", action="append", default=[], metavar="REGEX")
    parser.add_argument("--show-paths", action="store_true", help="print the matching paths; never in CI")
    args = parser.parse_args()
    try:
        patterns = read_patterns(args.private_pattern, os.environ)
    except InvalidPattern as error:
        parser.error(str(error))
    if not patterns:
        parser.error(f"no private-name patterns given: set {VARIABLE} or pass --private-pattern")
    names = tracked_files(args.tree)
    matches = scan(args.tree, names, patterns)
    if matches:
        print(f"{len(matches)} of {len(names)} tracked files match a private-name pattern.", file=sys.stderr)
        if args.show_paths:
            for match in matches:
                print(match, file=sys.stderr)
        return 1
    print(f"{len(names)} tracked files passed the scan with {len(patterns)} private-name patterns.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
