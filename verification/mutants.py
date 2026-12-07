#!/usr/bin/env python3
"""Mutation testing of the driver against the proofs.

cargo-mutants generates the mutants; this script is the test command it
cannot take (its test tools are cargo and nextest). For each mutant of
crates/ganzir/src/driver.rs it applies the diff, runs Verus on the
kernel with `--no-cheating`, puts the file back, and records:

- caught:   Verus rejects the mutant (some obligation fails);
- missed:   Verus accepts it (every obligation still holds);
- unviable: it does not compile;
- timeout:  Verus did not finish in time.

    python3 -I verification/mutants.py [--jobs N] [--out FILE] [--re REGEX]

Needs cargo-mutants, verus and cargo-verus on PATH. With --jobs above 1 it
works in copies of the repository under target/mutants-workers/. It prints a
summary, lists every missed mutant, and writes the full results as JSON to
FILE (default target/mutants.json). It exits 0 whatever the score: a missed
mutant is something to look at, often code the proofs do not cover.
"""

import argparse
import concurrent.futures
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
TARGET = "crates/ganzir/src/driver.rs"
# `focus` checks the kernel and not vstd again, with the Verus arguments
# going to the kernel alone.
VERIFY = [
    "cargo", "verus", "focus", "-p", "ganzir", "--features", "verus",
    "--config", 'build.rustflags=["--cap-lints","warn"]',
]
RESULTS = re.compile(r"verification results:: (\d+) verified, (\d+) errors")
TIMEOUT = 900


def list_mutants():
    out = subprocess.run(
        ["cargo", "mutants", "--list", "--diff", "--json", "-f", TARGET],
        cwd=ROOT, capture_output=True, text=True, check=True,
    ).stdout
    return json.loads(out)


def worker_root(n, jobs):
    if jobs == 1:
        return ROOT
    dest = ROOT / "target" / "mutants-workers" / f"w{n}"
    # A fresh copy of the sources every run: a copy left by an earlier run
    # would verify old code. Its own `target` is kept, for the build cache.
    if dest.exists():
        for entry in dest.iterdir():
            if entry.name == "target":
                continue
            if entry.is_dir() and not entry.is_symlink():
                shutil.rmtree(entry)
            else:
                entry.unlink()
    shutil.copytree(ROOT, dest, ignore=shutil.ignore_patterns("target", ".git"), dirs_exist_ok=True)
    return dest


def run_one(root, mutant):
    path = root / TARGET
    original = path.read_text()
    with tempfile.NamedTemporaryFile("w", suffix=".diff", delete=False) as f:
        f.write(mutant["diff"])
        diff = f.name
    try:
        applied = subprocess.run(["patch", "-s", "-p0", str(path), diff], capture_output=True, text=True)
        if applied.returncode != 0:
            return "unviable", "patch did not apply"
        try:
            run = subprocess.run(
                VERIFY + ["--target-dir", str(root / "target" / "verus-mutants"), "--", "--no-cheating"],
                cwd=root, capture_output=True, text=True, timeout=TIMEOUT,
                env={**os.environ, "CARGO_TERM_COLOR": "never"},
            )
        except subprocess.TimeoutExpired:
            return "timeout", ""
        text = run.stdout + run.stderr
        # Each crate Verus checks prints a results line; the kernel's is last.
        found = RESULTS.findall(text)
        if not found:
            return "unviable", "did not compile"
        errors = int(found[-1][1])
        return ("caught" if errors > 0 else "missed"), ""
    finally:
        path.write_text(original)
        pathlib.Path(diff).unlink(missing_ok=True)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--jobs", type=int, default=1)
    ap.add_argument("--out", default=str(ROOT / "target" / "mutants.json"))
    ap.add_argument("--re", default=None, help="only mutants whose name matches")
    args = ap.parse_args()
    mutants = list_mutants()
    if args.re:
        mutants = [m for m in mutants if re.search(args.re, m["name"])]
    roots = [worker_root(n, args.jobs) for n in range(args.jobs)]
    results = [None] * len(mutants)

    def job(i):
        root = roots[i % args.jobs]
        return i, run_one(root, mutants[i])

    # One mutant at a time per worker copy.
    with concurrent.futures.ThreadPoolExecutor(max_workers=args.jobs) as pool:
        queues = [list(range(w, len(mutants), args.jobs)) for w in range(args.jobs)]

        def drain(q):
            for i in q:
                _, r = job(i)
                results[i] = r
                print(f"{r[0]:8} {mutants[i]['name']}", flush=True)

        list(pool.map(drain, queues))

    counts = {}
    for outcome, _ in results:
        counts[outcome] = counts.get(outcome, 0) + 1
    report = [
        {"name": m["name"], "outcome": r[0], "detail": r[1]}
        for m, r in zip(mutants, results)
    ]
    pathlib.Path(args.out).parent.mkdir(parents=True, exist_ok=True)
    pathlib.Path(args.out).write_text(json.dumps(report, indent=1))
    print("\n" + ", ".join(f"{k}: {v}" for k, v in sorted(counts.items())))
    missed = [r["name"] for r in report if r["outcome"] == "missed"]
    if missed:
        print("\nmissed:")
        for name in missed:
            print(f"  {name}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
