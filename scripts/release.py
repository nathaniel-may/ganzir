#!/usr/bin/env python3
"""Prepare, check and publish Ganzir releases with Python 3.11+, Git, Cargo and changie.

- `prepare <version>` turns the current branch, at the tip of `main`, into the
  release. It edits the working tree and stops: committing, pushing and
  opening the pull request are the maintainer's.
- `check` runs the cheap consistency checks of every pull request.
- `semver` runs cargo-semver-checks against the previous release.
- `select` and `publish` serve `.github/workflows/release-publish.yml`. They
  read the release commit through Git and run none of its code.

Every refusal says what to do.
"""

import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tomllib
from urllib.error import HTTPError
from urllib.request import urlopen


ROOT = Path(__file__).resolve().parents[1]
REPOSITORY = "nathaniel-may/ganzir"
# Releases up to this one are Git tags without a GitHub Release.
LAST_TAG_ONLY = (0, 4, 0)
UNRELEASED = ".changes/unreleased"
MAIN = "origin/main"
VERSION = re.compile(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)")
# A Git dependency pin on a release tag, as an extended regular expression for
# `git grep`. It knows nothing of `.changie.yaml`, so it also finds a pin that
# no replacement covers. Another key that ends in "tag" is not a pin.
PIN = r"""((^|[^[:alnum:]_-])tag["']?[[:space:]]*=[[:space:]]*["']+|--tag[[:space:]=]+["']?)v[0-9]+\.[0-9]+\.[0-9]+[0-9A-Za-z.+-]*["']?"""
TAGGER = ("github-actions[bot]", "41898282+github-actions[bot]@users.noreply.github.com")


class Refused(Exception):
    """A release step refused, or a check found a problem. The message says why."""


def run(command, *, cwd, stdin=None, check=True):
    """Run a command in `cwd` and return its stdout. A failure raises `Refused`."""
    try:
        result = subprocess.run(command, cwd=cwd, input=stdin, capture_output=True, text=True, errors="replace")
    except FileNotFoundError:
        raise Refused(f"{command[0]} is not installed") from None
    if check and result.returncode:
        raise Refused(f"`{' '.join(command)}` exited {result.returncode}\n{(result.stdout + result.stderr).strip()}")
    return result.stdout


def git(root, *args, **kwargs):
    return run(["git", *args], cwd=root, **kwargs).strip()


def gh(*args, stdin=None):
    """Run the GitHub CLI. The publication tests replace this function."""
    return run(["gh", *args], cwd=ROOT, stdin=stdin)


# Versions, tags and fragments


def parse_version(text):
    match = VERSION.fullmatch(text)
    if not match:
        raise Refused(f"{text!r} is not a version like 0.5.0")
    return tuple(int(part) for part in match.groups())


def show(version):
    return ".".join(str(part) for part in version)


def manifest_version(text):
    return parse_version(tomllib.loads(text)["workspace"]["package"]["version"])


def version_at(root, commit):
    return manifest_version(git(root, "show", f"{commit}:Cargo.toml"))


def releases(root, *, remote=False):
    """The versions with a `v<major>.<minor>.<patch>` tag, here or on origin, oldest first."""
    if remote:
        tags = re.findall(r"refs/tags/(\S+)$", git(root, "ls-remote", "--refs", "--tags", "origin"), re.M)
    else:
        tags = git(root, "tag", "--list").split()
    return sorted(parse_version(tag[1:]) for tag in tags if tag[0] == "v" and VERSION.fullmatch(tag[1:]))


def require_not_behind(version, newest):
    if version < newest:
        raise Refused(
            f"the workspace version {show(version)} is below the newest release tag v{show(newest)}, and a tagged release "
            f"can't be taken back; undo the change that lowered it, then finish publishing v{show(newest)} or prepare a "
            "higher version"
        )


def has_fragments(root):
    return any((root / UNRELEASED).glob("*.yaml"))


def suggested_version(root):
    """The version after the newest changelog section's that the unreleased fragments ask for."""
    return parse_version(run(["changie", "next", "auto"], cwd=root).strip().removeprefix("v"))


# The checks every pull request runs


def cargo_metadata(root):
    return json.loads(run(["cargo", "metadata", "--no-deps", "--locked", "--format-version", "1"], cwd=root))


def cargo_problems(root, version):
    """Members, dependencies and `Cargo.lock` against `version`, with Cargo resolving the workspace."""
    expected = show(version)
    problems = []
    metadata = cargo_metadata(root)
    for package in metadata["packages"]:
        manifest = Path(package["manifest_path"])
        where = manifest.relative_to(metadata["workspace_root"])
        # An unpublished member, such as an example, may keep its own version.
        published = package["publish"] != []
        if published and tomllib.loads(manifest.read_text())["package"].get("version") != {"workspace": True}:
            problems.append(f"{where}: the published crate {package['name']} must use `version.workspace = true`")
        for dependency in package["dependencies"]:
            if "path" in dependency and dependency["req"] not in ("*", f"^{expected}"):
                problems.append(f"{where}: {dependency['name']} has version {dependency['req']}, not {expected}")
    # Cargo's metadata leaves out an entry that no member uses.
    shared = tomllib.loads((root / "Cargo.toml").read_text())["workspace"].get("dependencies", {})
    for name, spec in shared.items():
        if "path" in spec and spec.get("version") != expected:
            problems.append(f"Cargo.toml: {name} has version {spec.get('version')}, not {expected}")
    try:
        run(["cargo", "update", "--workspace", "--locked"], cwd=root)
    except Refused as error:
        problems.append(f"Cargo.lock is out of date; run `cargo update --workspace`: {error}")
    return problems


def pin_problems(root, version):
    """The release pins that name another version, outside the changelog's history."""
    found = git(root, "grep", "-nIoE", "--untracked", "-e", PIN, "--", ":!CHANGELOG.md", ":!.changes", check=False)
    return [
        f"{pin}: should pin v{show(version)}; `.changie.yaml`'s replacements move every pin"
        for pin in found.splitlines() if not re.search(rf"v{re.escape(show(version))}[\"']?$", pin)
    ]


def changelog_problems(root, version):
    """Version files, `CHANGELOG.md`, file endings and fragments."""
    problems = []
    changes = root / ".changes"
    notes = {parse_version(path.stem[1:]): path.read_text() for path in changes.glob("v*.md")}
    newest = max(notes)
    if newest != version:
        problems.append(f"the newest notes are .changes/v{show(newest)}.md, but the workspace version is {show(version)}")
    sections = [(changes / "header.md").read_text(), *(notes[key] for key in sorted(notes, reverse=True))]
    if (root / "CHANGELOG.md").read_text() != "\n".join(sections):
        problems.append("CHANGELOG.md is not header.md and the version files; undo hand edits and run `changie merge`")
    for path in sorted(changes.rglob("*")):
        data = path.read_bytes() if path.is_file() else b""
        if data and data != data.rstrip(b"\n") + b"\n":
            problems.append(f"{path.relative_to(root)} must end with exactly one newline")
    for path in (root / UNRELEASED).glob("*.yml"):
        problems.append(f"{path.relative_to(root)} must end in .yaml, or changie ignores it")
    if has_fragments(root):
        try:
            run(["changie", "batch", "auto", "--dry-run"], cwd=root)
        except Refused as error:
            problems.append(f"the fragments in {UNRELEASED}/ do not batch: {error}")
    return problems


def check(root):
    version = manifest_version((root / "Cargo.toml").read_text())
    problems = cargo_problems(root, version) + pin_problems(root, version) + changelog_problems(root, version)
    if problems:
        raise Refused("the release checks failed:\n" + "\n".join(f"- {problem}" for problem in problems))
    return version


# Semver


def release_type(baseline, target):
    """cargo-semver-checks' `--release-type` for a release of `target` after `baseline`.

    Below 1.0 a minor bump is the breaking one, and a patch bump may add API.
    """
    if target[0] != baseline[0]:
        return "major"
    if target[1] != baseline[1]:
        return "minor" if target[0] else "major"
    return "patch" if target[0] else "minor"


def semver_plan(root, base):
    """The baseline release and the release type for the checkout, whose changes started at `base`.

    A version above `base`'s makes it a release candidate, which its own tag
    is never the baseline for. Otherwise the fragments say what comes next,
    and the version may already be waiting for its tag.
    """
    version = manifest_version((root / "Cargo.toml").read_text())
    candidate = version > version_at(root, base)
    if candidate and has_fragments(root):
        raise Refused(
            f"this releases v{show(version)} but {UNRELEASED}/ has fragments, so main gained changes after the release "
            "was prepared; prepare it again from the tip of main"
        )
    released = releases(root)
    if released:
        require_not_behind(version, released[-1])
    earlier = [release for release in released if release < version or not candidate]
    if not earlier:
        raise Refused("there is no earlier v* release tag to compare with; run `git fetch --tags`")
    target = suggested_version(root) if has_fragments(root) else version
    return earlier[-1], release_type(earlier[-1], target)


def baseline_crates(root, tag):
    """Every package that `tag` has, by name, and whether it was published."""
    files = git(root, "ls-tree", "-r", "--name-only", tag).splitlines()
    manifests = [tomllib.loads(git(root, "show", f"{tag}:{file}")) for file in files if Path(file).name == "Cargo.toml"]
    inherited = next(manifest["workspace"] for manifest in manifests if "workspace" in manifest)["package"].get("publish", True)
    crates = {}
    for package in (manifest["package"] for manifest in manifests if "package" in manifest):
        publish = package.get("publish", True)
        crates[package["name"]] = (inherited if publish == {"workspace": True} else publish) not in (False, [])
    return crates


def semver_command(root, base):
    """The baseline tag and the cargo-semver-checks command for the checkout, whose changes started at `base`.

    The command compares only the crates published now. It fails on one that the
    baseline doesn't have, so that is excluded. It passes over one that is no
    longer published, so that is refused here unless the bump is a breaking one.
    """
    baseline, kind = semver_plan(root, base)
    tag = f"v{show(baseline)}"
    command = ["cargo", "semver-checks", "--workspace", "--baseline-rev", tag, "--release-type", kind]
    earlier = baseline_crates(root, tag)
    published = {package["name"] for package in cargo_metadata(root)["packages"] if package["publish"] != []}
    removed = sorted(name for name in earlier if earlier[name] and name not in published)
    if removed and kind != "major":
        raise Refused(f"published in {tag} but not any more: {', '.join(removed)}. Removing a published crate is a breaking "
                      "change: add a Breaking changes fragment, or prepare the release with a higher version")
    for name in sorted(published - earlier.keys()):
        print(f"{name} is new since {tag}, so there is nothing to compare it with")
        command += ["--exclude", name]
    return tag, command


def semver(root, base):
    tag, command = semver_command(root, base)
    print(" ".join(command), flush=True)
    if subprocess.run(command, cwd=root).returncode:
        raise Refused(f"cargo-semver-checks failed against {tag}. If it found an incompatible change, add a Breaking "
                      "changes fragment, or prepare the release with a higher version")


# Prepare


def has_public_release(tag):
    """Whether GitHub shows everyone a Release for `tag`. Needs no credentials."""
    try:
        with urlopen(f"https://api.github.com/repos/{REPOSITORY}/releases/tags/{tag}", timeout=30):
            return True
    except HTTPError as error:
        if error.code == 404:
            return False
        reason = error
    except OSError as error:
        reason = error
    raise Refused(f"could not check the {tag} Release: {reason}; try again where api.github.com answers without credentials")


def prepare(root, requested):
    """Write the release of `requested` into the working tree, or refuse before editing it."""
    version = parse_version(requested)
    if git(root, "status", "--porcelain"):
        raise Refused("the working tree is not clean; commit or stash your changes first")
    git(root, "fetch", "--quiet", "--tags", "origin", f"+refs/heads/main:refs/remotes/{MAIN}")
    if git(root, "rev-parse", "HEAD") != git(root, "rev-parse", MAIN):
        raise Refused(f"HEAD is not the tip of main; start again with `git switch -c release-{requested} {MAIN}`")
    # Not the local tags, which may hold one that was never pushed.
    released = releases(root, remote=True)
    if not released:
        raise Refused("origin has no v* release tag to release after; push the previous release's tag first")
    previous = released[-1]
    current = manifest_version((root / "Cargo.toml").read_text())
    require_not_behind(current, previous)
    if current != previous:
        raise Refused(
            f"main is at v{show(current)} but the newest tag is v{show(previous)}; finish v{show(current)} first by "
            "running Publish release with its pull request's number"
        )
    if previous > LAST_TAG_ONLY and not has_public_release(f"v{show(previous)}"):
        raise Refused(f"v{show(previous)} is tagged but has no GitHub Release; finish it first by running Publish release "
                      "again with its pull request's number")
    if version in released:
        raise Refused(f"the tag v{requested} already exists; choose a version above {show(previous)}")
    if version < previous:
        raise Refused(f"{requested} is not above the latest release {show(previous)}; choose a higher version")
    if not has_fragments(root):
        raise Refused(f"there is nothing to release: {UNRELEASED}/ has no fragments; add one with `changie new`")
    suggested = suggested_version(root)

    try:
        run(["changie", "batch", f"v{requested}"], cwd=root)
        run(["changie", "merge"], cwd=root)
        run(["cargo", "update", "--workspace"], cwd=root)
        if check(root) != version:
            raise Refused("`.changie.yaml`'s replacements did not move the workspace version")
    except Refused as error:
        raise Refused(f"{error}\nThe release is half written; `git restore . && git clean -fd .changes` undoes it") from None
    print(f"Prepared v{requested} after v{show(previous)}. The fragments suggest v{show(suggested)}.")
    if version < suggested:
        print(f"WARNING: v{requested} is a lower bump than the suggested v{show(suggested)}. Semver decides whether it is compatible.")
    print(git(root, "diff", "--stat"))
    print(f"Release notes: {root / '.changes' / f'v{requested}.md'}")
    print("Nothing is committed. Review the diff, then commit it, push the branch and open a pull request.")


# Publish


def api(path):
    return json.loads(gh("api", path))


def remote_tag(root, tag):
    """The commit `tag` points at on origin, or None."""
    lines = git(root, "ls-remote", "origin", f"refs/tags/{tag}", f"refs/tags/{tag}^{{}}").splitlines()
    # An annotated tag's second line, `^{}`, is the commit it points at.
    return lines[-1].split()[0] if lines else None


def require_tag_free(tag, tagged, sha):
    if tagged not in (None, sha):
        raise Refused(f"{tag} already points at {tagged}, not the selected commit {sha}; find out who tagged it. "
                      "Never move a release tag: prepare a higher version instead")


def start_over(tag, tagged):
    """What to do about a merged release that can't be published as it is."""
    if tagged:
        # Names the repository for both tools, so a fork, a local tag or a missing one can't change what is published.
        return (f"{tag} is already tagged, so don't revert its pull request: finish publishing it, or prepare a higher version. "
                "If its GitHub Release is missing and Publish release keeps refusing, create it by hand with "
                f"`git fetch https://github.com/{REPOSITORY} refs/tags/{tag} && "
                f"git show FETCH_HEAD:.changes/{tag}.md > /tmp/{tag}.md && "
                f"gh release create {tag} --repo github.com/{REPOSITORY} --verify-tag --title {tag} --notes-file /tmp/{tag}.md`")
    return f"{tag} has no tag yet, so revert its pull request and prepare the release again from the tip of main"


def require_on_main(root, sha):
    git(root, "fetch", "--quiet", "origin", f"+refs/heads/main:refs/remotes/{MAIN}")
    if git(root, "merge-base", sha, MAIN) != sha:
        raise Refused(f"the merge commit {sha} is not on this repository's main; publish a release that is")


def require_current(root, version, sha):
    """Refuse to tag `sha` unless it is on main, above the latest release, and main has kept its version since."""
    require_on_main(root, sha)
    newest = releases(root)[-1]
    if version <= newest:
        raise Refused(f"v{show(version)} is not above the latest release v{show(newest)}; prepare a higher version")
    later = git(root, "log", "--first-parent", "--format=%H", f"{sha}..{MAIN}", "--", "Cargo.toml").split()
    if any(version_at(root, commit) != version for commit in later):
        raise Refused(f"main's version has changed since {sha} merged, so this candidate is obsolete; "
                      "publish the newest release pull request")


def select(root, repo, number):
    """The merge commit of release pull request `number`, once it may be published."""
    pull = api(f"repos/{repo}/pulls/{number}")
    if not pull["merged"] or pull["base"]["ref"] != "main":
        raise Refused(f"#{number} is not merged into main; merge the release pull request first")
    sha = pull["merge_commit_sha"]
    require_on_main(root, sha)
    version = version_at(root, sha)
    tag = f"v{show(version)}"
    tagged = remote_tag(root, tag)
    if not version > version_at(root, f"{sha}^1"):
        raise Refused(f"#{number}'s merge commit {sha} does not raise main's version. Either #{number} is not the release's "
                      f"pull request: give the number of the one that prepared {tag}. Or it is, and was rebase-merged with "
                      f"several commits: {start_over(tag, tagged)}. Always merge a release with a merge commit")
    require_tag_free(tag, tagged, sha)
    if tagged is None:
        require_current(root, version, sha)
    files = git(root, "ls-tree", "--name-only", sha, f".changes/{tag}.md", f"{UNRELEASED}/").splitlines()
    if f".changes/{tag}.md" not in files:
        raise Refused(f"{sha} has no release notes .changes/{tag}.md; {start_over(tag, tagged)}")
    if any(file.endswith(".yaml") for file in files):
        raise Refused(f"{sha} has unreleased fragments, so {tag}'s notes are incomplete; {start_over(tag, tagged)}")
    require_ci(repo, sha, start_over(tag, tagged))
    print(f"#{number} releases {tag} at {sha}")
    return sha


def require_ci(repo, sha, otherwise):
    """The one evidence for the full gate, Semver and Verus: CI's run of the push that merged `sha`."""
    runs = api(f"repos/{repo}/actions/workflows/ci.yml/runs?head_sha={sha}&event=push&branch=main&per_page=1")["workflow_runs"]
    if not runs:
        raise Refused(f"CI has no run for the push of {sha}; if it merged a moment ago, run Publish release again shortly. "
                      f"If its CI was skipped: {otherwise}")
    if runs[0]["status"] != "completed":
        raise Refused(f"CI is still running on {sha}: {runs[0]['html_url']}; run Publish release again once it passes")
    if runs[0]["conclusion"] != "success":
        raise Refused(f"CI ended with {runs[0]['conclusion']} on {sha}: {runs[0]['html_url']}; re-run its failed jobs if the "
                      f"failure was transient. Otherwise, {otherwise}")


def publish(root, repo, sha):
    """Create whichever of the tag and the GitHub Release `sha` is missing, and change neither if it exists."""
    version = version_at(root, sha)
    tag = f"v{show(version)}"
    tagged = remote_tag(root, tag)
    require_tag_free(tag, tagged, sha)
    pages = json.loads(gh("api", "--paginate", "--slurp", f"repos/{repo}/releases?per_page=100"))
    existing = [release for page in pages for release in page if release["tag_name"] == tag]
    if any(release["draft"] for release in existing):
        raise Refused(f"{tag} has a draft Release, which this leaves alone; delete the draft on GitHub, then run "
                      "Publish release again")
    if tagged is None:
        require_current(root, version, sha)  # The rehearsal took a while, and main may have dropped the release.
        name, email = TAGGER
        git(root, "-c", f"user.name={name}", "-c", f"user.email={email}", "tag", "--annotate", "--message", f"Ganzir {tag}", tag, sha)
        try:
            git(root, "push", "origin", f"refs/tags/{tag}")
        except Refused as error:
            raise Refused(f"{error}\nCheck that the repository's rules let GitHub Actions create {tag}, or push the annotated "
                          f"tag on {sha} yourself, then run Publish release again") from None
        tagged = remote_tag(root, tag)
        if tagged != sha:
            raise Refused(f"{tag} points at {tagged} on origin after the push, not {sha}; find out why before publishing")
        print(f"Tagged {sha} as {tag}")
    if existing:
        print(f"The {tag} Release already exists")
        return
    notes = run(["git", "show", f"{sha}:.changes/{tag}.md"], cwd=root)
    try:
        gh("release", "create", tag, "--repo", repo, "--verify-tag", "--title", tag, "--notes-file", "-", stdin=notes)
    except Refused as error:
        raise Refused(f"{error}\nRun Publish release again, which creates only what is missing. {start_over(tag, tagged)}") from None
    print(f"Published the {tag} Release")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    if sys.version_info < (3, 11):
        parser.error("Python 3.11 or newer is required")
    commands = parser.add_subparsers(dest="command", required=True)
    command = commands.add_parser("prepare", help="write a release into the working tree")
    command.add_argument("version", help="the version to release, like 0.5.0")
    commands.add_parser("check", help="the consistency checks every pull request runs")
    command = commands.add_parser("semver", help="run cargo-semver-checks against the previous release")
    command.add_argument("--base", default="HEAD^1", help="the commit the changes started from (default: HEAD^1)")
    command = commands.add_parser("select", help="Publish release: resolve and validate a merged release pull request")
    command.add_argument("--pull", type=int, required=True, help="the pull request's number")
    command = commands.add_parser("publish", help="Publish release: create the missing tag and GitHub Release")
    command.add_argument("--sha", required=True, help="the commit `select` printed")
    args = parser.parse_args()
    try:
        if args.command == "prepare":
            prepare(ROOT, args.version)
        elif args.command == "check":
            print(f"release checks: versions agree at v{show(check(ROOT))}")
        elif args.command == "semver":
            semver(ROOT, args.base)
        elif args.command == "select":
            sha = select(ROOT, os.environ["GITHUB_REPOSITORY"], args.pull)
            with open(os.environ["GITHUB_OUTPUT"], "a") as output:
                output.write(f"sha={sha}\n")
        else:
            publish(ROOT, os.environ["GITHUB_REPOSITORY"], args.sha)
    except Refused as error:
        print(f"release.py {args.command}: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
