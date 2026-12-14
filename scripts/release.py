#!/usr/bin/env python3
"""Prepare and check Ganzir releases with Python 3.11+, Git and changie.

A release is two buttons and one reviewed pull request; nothing publishes on
a push to `main`. The same commands run locally and in CI:

- `prepare --sha <sha> --version <v>` refuses unless the release can start,
  then batches the changelog, edits its Upgrade section, moves every version
  and pin, and writes the release pull request's body. With `--dry-run` it
  works on a throwaway copy and prints the diff. Prepare release runs it.
- `check` runs the pull request checks: versions agree, fragments parse, the
  changelog is generated, and `.changes/` files end with one newline.
- `version-check` is the `Version` check: the workspace version is the
  newest tag's, or HEAD is the commit tagged with it.
- `semver` runs cargo-semver-checks against the newest `v*` tag.
- `publish-check` and `rerun-version-check` serve Publish release.

Every refusal says what to do.

`.changie.yaml`'s `replacements` list every place that names the version.
`changie merge` applies them, and `check` reads the same list.
"""

import argparse
from dataclasses import dataclass
from datetime import datetime, timedelta, timezone
import glob
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import time
import tomllib


ROOT = Path(__file__).resolve().parents[1]
CONFIG = ".changie.yaml"
CHANGES = ".changes"
UNRELEASED = ".changes/unreleased"
CHANGELOG = "CHANGELOG.md"
MAIN = "origin/main"
FULL_SHA = re.compile(r"[0-9a-f]{40}")
# changie's bump levels, lowest first.
LEVELS = ("patch", "minor", "major")
VERSION = re.compile(r"v?(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)")
CHANGELOG_VERSION = re.compile(r"^## \[(\d+\.\d+\.\d+)\]", re.M)
# A Git dependency pin on a release tag, in any tracked file.
PIN = re.compile(r'\btag\s*=\s*"v\d+\.\d+\.\d+[^"]*"')
UPGRADE_HEADING = "### Upgrade"
TEMPLATE_FIELD = re.compile(r"\{\{\s*\.(\w+)\s*\}\}")
GO_EXPANSION = re.compile(r"\$(?:(\$)|\{(\w+)\}|(\w+))")


class Refused(Exception):
    """A release step refused, or a check found a problem. The message says why."""


def run(command, *, cwd, capture=True, check=True):
    """Run a command in `cwd` and return its stdout. A failure raises `Refused`."""
    try:
        result = subprocess.run(command, cwd=cwd, capture_output=capture, text=True, errors="replace")
    except FileNotFoundError:
        raise Refused(f"{command[0]} is not installed") from None
    if check and result.returncode:
        output = "\n".join(part.strip() for part in (result.stdout or "", result.stderr or "") if part and part.strip())
        raise Refused(f"`{' '.join(command)}` exited {result.returncode}" + (f"\n{output}" if output else ""))
    return result.stdout if capture else ""


# Versions


def parse_version(text):
    """`0.5.0` or `v0.5.0` as a `(major, minor, patch)` tuple."""
    match = VERSION.fullmatch(text.strip())
    if not match:
        raise Refused(f"{text!r} is not a version like 0.5.0")
    return tuple(int(part) for part in match.groups())


def show(version):
    return ".".join(str(part) for part in version)


def bump_level(previous, version):
    """The changie level that takes `previous` to `version`, assuming `version` is higher."""
    if version[0] != previous[0]:
        return "major"
    if version[1] != previous[1]:
        return "minor"
    return "patch"


def release_tags(tags):
    """The `v<major>.<minor>.<patch>` tags among `tags`, as versions."""
    return sorted(parse_version(tag) for tag in tags if VERSION.fullmatch(tag) and tag.startswith("v"))


# .changie.yaml, fragments and the changelog


def config_section(text, key):
    """The lines of a top-level key's block in `.changie.yaml`, comments dropped."""
    lines = []
    inside = False
    for line in text.splitlines():
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        if not line.startswith((" ", "-")):
            inside = line.split(":", 1)[0].strip() == key
            continue
        if inside:
            lines.append(line)
    return lines


def unquote(value):
    value = value.strip()
    if len(value) >= 2 and value[0] == value[-1] and value[0] in "'\"":
        return value[1:-1]
    return value


def auto_levels(text):
    """Each kind's `auto` level from `.changie.yaml`, by label."""
    levels = {}
    label = None
    for line in config_section(text, "kinds"):
        entry = re.fullmatch(r"\s*-\s+label:\s*(.+)", line)
        field = re.fullmatch(r"\s+auto:\s*(.+)", line)
        if entry:
            label = unquote(entry[1])
            levels[label] = None
        elif field and label is not None:
            levels[label] = unquote(field[1])
    for label, level in levels.items():
        if level not in LEVELS:
            raise Refused(f"{CONFIG}: kind {label!r} needs `auto` set to one of {', '.join(LEVELS)}")
    return levels


def replacements(text):
    """`.changie.yaml`'s replacements, each written on one line as a JSON object."""
    entries = []
    for line in config_section(text, "replacements"):
        if not line.startswith("  - {"):
            raise Refused(f"{CONFIG}: write each replacement on one line as a JSON object: {line.strip()!r}")
        try:
            entry = json.loads(line[4:])
        except json.JSONDecodeError as error:
            raise Refused(f"{CONFIG}: a replacement is not one JSON object ({error.msg}): {line.strip()!r}") from None
        if not {"path", "find", "replace"} <= entry.keys() <= {"path", "find", "replace", "flags"}:
            raise Refused(f"{CONFIG}: a replacement needs path, find and replace: {line.strip()!r}")
        entries.append(entry)
    if not entries:
        raise Refused(f"{CONFIG} has no replacements")
    return entries


def fragments(root):
    """Each unreleased fragment's file name and kind, in name order."""
    found = []
    for path in sorted((root / UNRELEASED).glob("*.yaml")):
        kind = re.search(r"^kind:\s*(.+?)\s*$", path.read_text(), re.M)
        if not kind:
            raise Refused(f"{path.relative_to(root)} has no kind")
        found.append((path.name, unquote(kind[1])))
    return found


def changelog_version(text):
    """The newest released version in `CHANGELOG.md`'s text."""
    match = CHANGELOG_VERSION.search(text)
    if not match:
        raise Refused(f"{CHANGELOG} names no released version")
    return parse_version(match[1])


def highest_level(found, levels):
    """The highest `auto` level among the fragments, or None without fragments."""
    ranks = []
    for name, kind in found:
        if kind not in levels:
            raise Refused(f"{UNRELEASED}/{name}: unknown kind {kind!r}")
        ranks.append(LEVELS.index(levels[kind]))
    return LEVELS[max(ranks)] if ranks else None


# The version rule


@dataclass
class Choice:
    version: tuple
    previous: tuple
    suggested: tuple
    note: str | None


def choose_version(*, requested, default, latest, tags, found, levels):
    """Check the typed release version, or refuse, and name a lower bump than the fragments suggest.

    `requested` is the typed version, `default` what `changie next auto` gives,
    `latest` the newest version in `CHANGELOG.md`, `tags` every tag, and
    `found` the unreleased fragments with their kinds.
    """
    released = release_tags(tags)
    if not released:
        raise Refused("there is no v* release tag to release after; fetch the tags (`fetch-depth: 0`)")
    previous = released[-1]
    version = parse_version(requested)
    if f"v{show(version)}" in tags:
        raise Refused(f"the tag v{show(version)} already exists; type a version that has not been released")
    if version <= previous:
        raise Refused(f"v{show(version)} is not above the newest tag v{show(previous)}; type a higher version")
    if not found:
        raise Refused(f"there is nothing to release: {UNRELEASED}/ has no fragments at this commit; pick a later commit of main")
    if latest != previous:
        raise Refused(
            f"the newest changelog version is v{show(latest)} but the newest tag is v{show(previous)}; "
            f"publish or abandon v{show(latest)} before preparing another release"
        )
    if version >= default:
        return Choice(version, previous, default, None)
    level = bump_level(previous, version)
    higher = [f"`{name}` ({kind})" for name, kind in found if LEVELS.index(levels[kind]) > LEVELS.index(level)]
    note = (
        f"**Lower bump than the fragments suggest.** v{show(version)} is a {level} release, "
        f"but the fragments suggest v{show(default)}"
        + (f", because of {', '.join(higher)}." if higher else ".")
    )
    return Choice(version, previous, default, note)


# The Upgrade section


def edit_upgrade(text, previous_tag):
    """Rename the version file's Upgrade section and number its steps in order."""
    lines = text.split("\n")
    headings = [index for index, line in enumerate(lines) if line == UPGRADE_HEADING]
    if len(headings) > 1:
        raise Refused(f"the version file has {len(headings)} {UPGRADE_HEADING!r} sections")
    if not headings:
        return text
    start = headings[0]
    lines[start] = f"{UPGRADE_HEADING} from {previous_tag}"
    step = 0
    for index in range(start + 1, len(lines)):
        if lines[index].startswith(("## ", "### ")):
            break
        item = re.match(r"\d+\. ", lines[index])
        if item:
            step += 1
            lines[index] = f"{step}. " + lines[index][item.end():]
    return "\n".join(lines)


def one_final_newline(text):
    return text.rstrip("\n") + "\n"


# The checks


def ending_problems(root):
    """Files under `.changes/` that do not end with exactly one newline. Empty files pass."""
    problems = []
    for path in sorted((root / CHANGES).rglob("*")):
        if not path.is_file():
            continue
        data = path.read_bytes()
        if data and (not data.endswith(b"\n") or data.endswith(b"\n\n")):
            problems.append(f"{path.relative_to(root)} must end with exactly one newline")
    return problems


def render(template, version):
    """Fill a replacement's template fields for `version`, as changie does."""
    values = {
        "Version": f"v{show(version)}",
        "VersionNoPrefix": show(version),
        "Major": str(version[0]),
        "Minor": str(version[1]),
        "Patch": str(version[2]),
        "Prerelease": "",
        "Metadata": "",
    }

    def field(match):
        if match[1] not in values:
            raise Refused(f"{CONFIG}: unsupported replacement field {match[0]!r}")
        return values[match[1]]

    return TEMPLATE_FIELD.sub(field, template)


def expand(template, match):
    """Expand `$1`, `${1}`, `${name}` and `$$` in `template` as Go's `Regexp.Expand` does."""

    def group(reference):
        if reference[1]:
            return "$"
        name = reference[2] or reference[3]
        try:
            value = match.group(int(name)) if name.isdigit() else match.group(name)
        except IndexError:
            value = None
        return value or ""

    return GO_EXPANSION.sub(group, template)


def compile_find(entry):
    flags = entry.get("flags", "m")
    unknown = set(flags) - set("ims")
    if unknown:
        raise Refused(f"{CONFIG}: unsupported replacement flags {''.join(sorted(unknown))!r}")
    value = 0
    for letter in flags:
        value |= {"i": re.I, "m": re.M, "s": re.S}[letter]
    try:
        return re.compile(entry["find"], value)
    except re.error as error:
        raise Refused(f"{CONFIG}: replacement for {entry['path']} has a bad find pattern ({error})") from None


def line_of(text, offset):
    return text.count("\n", 0, offset) + 1


def tracked_files(root):
    output = run(["git", "ls-files", "-z", "--cached", "--others", "--exclude-standard"], cwd=root)
    return sorted({name for name in output.split("\0") if name and (root / name).is_file()})


def dependency_tables(data):
    """Every dependency table of a manifest, `[target.*]` ones included."""
    for table in [data, data.get("workspace", {}), *data.get("target", {}).values()]:
        for section in ("dependencies", "dev-dependencies", "build-dependencies"):
            yield table.get(section, {})


def workspace_members(root, workspace, root_package=False):
    """Each workspace member's directory, relative to `root`, as Cargo resolves them.

    That is the root package, when the root manifest has one, the listed members
    (a glob's matches only when not excluded) plus every path dependency of a
    member that lies under the workspace root and isn't excluded, which Cargo
    makes a member too. A directory at or under a member listed by its path is
    never excluded. A `foo.workspace = true` dependency takes its path from
    `[workspace.dependencies]`, relative to the root.
    """
    root = root.resolve()
    excluded = [(root / path).resolve() for path in workspace.get("exclude", [])]
    inherited = {name: (root / spec["path"]).resolve()
                 for name, spec in workspace.get("dependencies", {}).items() if isinstance(spec, dict) and "path" in spec}
    # As in Cargo, a directory at or under a member listed by its path counts even under an excluded path;
    # a glob's match does not.
    listed = [(root / pattern).resolve() for pattern in workspace.get("members", []) if not glob.has_magic(pattern)]
    queue = [root] if root_package else []
    # Cargo's globs match dot-directories, and `**` any depth.
    queue += [root / path for pattern in workspace.get("members", [])
              for path in sorted(glob.glob(pattern, root_dir=root, recursive=True, include_hidden=True))]
    members = []
    while queue:
        directory = queue.pop(0).resolve()
        if (not (root_package and directory == root) and not any(directory.is_relative_to(path) for path in listed)
                and any(directory.is_relative_to(path) for path in excluded)):
            continue
        relative = directory.relative_to(root)
        if relative in members or not (directory / "Cargo.toml").is_file():
            continue
        members.append(relative)
        for table in dependency_tables(tomllib.loads((directory / "Cargo.toml").read_text())):
            for name, spec in table.items():
                if not isinstance(spec, dict):
                    continue
                if "path" in spec:
                    target = (directory / spec["path"]).resolve()
                elif spec.get("workspace") is True and name in inherited:
                    target = inherited[name]
                else:
                    continue
                if target.is_relative_to(root):
                    queue.append(target)
    return members


def workspace_problems(root, version):
    """The workspace version, the path dependencies' versions and `Cargo.lock` against `version`."""
    root = root.resolve()
    problems = []
    expected = show(version)
    manifest = tomllib.loads((root / "Cargo.toml").read_text())
    workspace = manifest.get("workspace", {})
    actual = workspace.get("package", {}).get("version")
    if actual != expected:
        problems.append(f"Cargo.toml: the workspace version is {actual}, not {expected}")
    # The members whose version is the release's: those that inherit it, and every published one.
    released = set()
    members = workspace_members(root, workspace, root_package="package" in manifest)
    for member in members:
        package = tomllib.loads((root / member / "Cargo.toml").read_text()).get("package", {})
        publish = package.get("publish", True)
        if publish == {"workspace": True}:
            publish = workspace.get("package", {}).get("publish", True)
        if publish == []:
            publish = False  # An empty registry list publishes nowhere.
        # An unpublished member, such as an example, keeps its own version.
        if package.get("version") == {"workspace": True} or publish is not False:
            released.add(package.get("name"))
        # Every published crate inherits the release version.
        if publish is not False and package.get("version") != {"workspace": True}:
            problems.append(f"{member / 'Cargo.toml'}: the published crate {package.get('name')} must use "
                            "`version.workspace = true`")
    for path in [root / "Cargo.toml", *(root / member / "Cargo.toml" for member in members if member != Path("."))]:
        for table in dependency_tables(tomllib.loads(path.read_text())):
            for name, spec in table.items():
                if isinstance(spec, dict) and "path" in spec and "version" in spec and spec["version"] != expected:
                    problems.append(f"{path.relative_to(root)}: {name} has version {spec['version']}, not {expected}")
    lock = root / "Cargo.lock"
    if lock.exists():
        for package in tomllib.loads(lock.read_text()).get("package", []):
            if "source" in package or package["name"] not in released:
                continue
            if package["version"] != expected:
                problems.append(
                    f"Cargo.lock: {package['name']} is {package['version']}, not {expected}; run `cargo update --workspace`"
                )
    return problems


def pin_problems(root, version, entries, files):
    """Each replacement against `version`, and the `tag = "v…"` pins no replacement covers."""
    problems = []
    covered = {}
    for entry in entries:
        pattern = compile_find(entry)
        template = render(entry["replace"], version)
        paths = sorted(glob.glob(entry["path"], root_dir=root))
        if not paths:
            problems.append(f"{CONFIG}: replacement path {entry['path']!r} matches no file")
        for name in paths:
            text = (root / name).read_text()
            matches = list(pattern.finditer(text))
            if not matches:
                problems.append(f"{CONFIG}: the replacement for {name} matches nothing: {entry['find']}")
            for match in matches:
                covered.setdefault(name, []).append(match.span())
                wanted = expand(template, match)
                if wanted != match[0]:
                    problems.append(f"{name}:{line_of(text, match.start())}: {match[0]!r} should be {wanted!r}")
    for name in files:
        # Changelog history quotes old pins; it does not name the current version.
        if name == CHANGELOG or name.startswith(f"{CHANGES}/"):
            continue
        try:
            text = (root / name).read_text()
        except (UnicodeDecodeError, OSError):
            continue
        for match in PIN.finditer(text):
            if not any(start <= match.start() and match.end() <= end for start, end in covered.get(name, ())):
                problems.append(
                    f"{name}:{line_of(text, match.start())}: the pin {match[0]} is not in {CONFIG}'s replacements"
                )
    return problems


def version_problems(root, files=None):
    """Whether every version agrees with the newest version in `CHANGELOG.md`."""
    version = changelog_version((root / CHANGELOG).read_text())
    entries = replacements((root / CONFIG).read_text())
    files = tracked_files(root) if files is None else files
    return workspace_problems(root, version) + pin_problems(root, version, entries, files)


def changie_problems(root):
    """Fragments parse and `CHANGELOG.md` is what `changie merge` writes."""
    problems = []
    if fragments(root):
        try:
            run(["changie", "batch", "auto", "--dry-run"], cwd=root)
        except Refused as error:
            problems.append(f"the unreleased fragments do not batch: {error}")
    try:
        merged = run(["changie", "merge", "--dry-run"], cwd=root)
    except Refused as error:
        problems.append(f"changie merge failed: {error}")
    else:
        if merged != (root / CHANGELOG).read_text():
            problems.append(f"{CHANGELOG} is not what `changie merge` writes; run `changie merge` and commit it")
    return problems


# Commands


def default_version(root):
    return parse_version(run(["changie", "next", "auto"], cwd=root))


def choose(root, requested):
    found = fragments(root)
    levels = auto_levels((root / CONFIG).read_text())
    tags = run(["git", "tag", "--list", "v*"], cwd=root).split()
    return choose_version(
        requested=requested,
        default=default_version(root) if found else None,
        latest=parse_version(run(["changie", "latest"], cwd=root)),
        tags=tags,
        found=found,
        levels=levels,
    )


def apply_release(root, choice):
    """Batch the changelog, edit its Upgrade section, move every version, and check the result."""
    tag = f"v{show(choice.version)}"
    run(["changie", "batch", tag], cwd=root)
    version_file = root / CHANGES / f"{tag}.md"
    text = version_file.read_text()
    version_file.write_text(one_final_newline(edit_upgrade(text, f"v{show(choice.previous)}")))
    run(["changie", "merge"], cwd=root)
    run(["cargo", "update", "--workspace"], cwd=root)
    problems = version_problems(root) + ending_problems(root) + changie_problems(root)
    if problems:
        raise Refused("the prepared release fails its checks:\n" + "\n".join(problems))
    body = version_file.read_text()
    return f"{choice.note}\n\n{body}" if choice.note else body


def is_ancestor(root, commit, of):
    return subprocess.run(["git", "merge-base", "--is-ancestor", commit, of], cwd=root, capture_output=True).returncode == 0


def check_prepare_start(*, sha, head, on_main):
    """Prepare's refusals about the commit: a full SHA, checked out, on `main`."""
    if not FULL_SHA.fullmatch(sha or ""):
        raise Refused(f"{sha!r} is not a full commit SHA; copy the 40-character SHA of a commit on main")
    if head != sha:
        raise Refused(f"HEAD is {head}, not {sha}; check out {sha} first")
    if not on_main:
        raise Refused(f"{sha} is not on main; pick a commit from main's history")


def check_release_workflows(root):
    """Prepare's refusal of a commit whose release branch could not be published."""
    ci = root / ".github/workflows/ci.yml"
    has_version = ci.exists() and re.search(r"^ {4}name: Version\s*$", ci.read_text(), re.M)
    if not (root / ".github/workflows/release-publish.yml").exists() or not has_version:
        raise Refused(
            "this commit predates Publish release and the Version check, so its release branch could not be "
            "published; pick a later commit of main"
        )


def check_no_release_branch(branches):
    """Prepare's last refusal: one release at a time, so no `release/*` branch may exist."""
    if branches:
        raise Refused(
            f"{', '.join(branches)} already exist{'s' if len(branches) == 1 else ''}; one release at a time: publish "
            "it, or close its pull request and delete the branch, before preparing a release"
        )


def release_branches(root):
    """The `release/*` branches on origin, as `git fetch` last saw them."""
    output = run(["git", "for-each-ref", "--format=%(refname)", "refs/remotes/origin/release/"], cwd=root)
    return [ref.removeprefix("refs/remotes/origin/") for ref in output.split()]


def command_prepare(args):
    check_prepare_start(
        sha=args.sha,
        head=run(["git", "rev-parse", "HEAD"], cwd=ROOT).strip(),
        on_main=FULL_SHA.fullmatch(args.sha or "") is not None and is_ancestor(ROOT, args.sha, MAIN),
    )
    check_release_workflows(ROOT)
    choose(ROOT, args.version)
    check_no_release_branch(release_branches(ROOT))
    if args.dry_run:
        with tempfile.TemporaryDirectory(prefix="ganzir-release-") as scratch:
            copy = Path(scratch) / "ganzir"
            # A repository of its own, so nothing reaches the caller's Git metadata (a linked
            # worktree's `.git` file would), holding the working tree as it is and every tag.
            for name in tracked_files(ROOT):
                (copy / name).parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(ROOT / name, copy / name, follow_symlinks=False)
            run(["git", "init", "--quiet"], cwd=copy)
            run(["git", "fetch", "--quiet", "--no-write-fetch-head", str(ROOT), "+refs/tags/*:refs/tags/*"], cwd=copy)
            # Commit the copy as it is, so the diff shows only what the release changes.
            run(["git", "add", "--all"], cwd=copy)
            run(["git", "-c", "user.name=dry run", "-c", "user.email=dry-run@invalid", "-c", "commit.gpgsign=false",
                 "commit", "--quiet",
                 "--no-verify", "--allow-empty", "--message", "dry run base"], cwd=copy)
            choice = choose(copy, args.version)
            body = apply_release(copy, choice)
            run(["git", "add", "--all"], cwd=copy)
            diff = run(["git", "diff", "--cached", "--no-color"], cwd=copy)
    else:
        choice = choose(ROOT, args.version)
        body = apply_release(ROOT, choice)
        diff = None
    tag = f"v{show(choice.version)}"
    print(f"Version: {tag}")
    print(f"The fragments suggest: v{show(choice.suggested)}")
    print(f"Bump note: {choice.note or '(none)'}")
    if args.body_file:
        Path(args.body_file).write_text(body)
    if args.github_output:
        with open(args.github_output, "a") as output:
            output.write(f"version={show(choice.version)}\ntag={tag}\n")
    print(f"\nRelease pull request body:\n\n{body}")
    if diff is not None:
        print(f"Dry run: nothing was written. The release would make this diff:\n\n{diff}")


def command_check(args):
    problems = version_problems(ROOT) + ending_problems(ROOT) + changie_problems(ROOT)
    if problems:
        raise Refused("release checks failed:\n" + "\n".join(f"- {problem}" for problem in problems))
    print(f"release checks: versions agree at v{show(changelog_version((ROOT / CHANGELOG).read_text()))}")


def workspace_version(root):
    return parse_version(tomllib.loads((root / "Cargo.toml").read_text())["workspace"]["package"]["version"])


def tag_commit(root, tag):
    """The commit `tag` points at, or None when there is no such tag."""
    return subprocess.run(
        ["git", "rev-parse", "--quiet", "--verify", f"refs/tags/{tag}^{{commit}}"],
        cwd=root, capture_output=True, text=True,
    ).stdout.strip() or None


def head_commit(root):
    return run(["git", "rev-parse", "HEAD"], cwd=root).strip()


def newest_tag(root):
    released = release_tags(run(["git", "tag", "--list", "v*"], cwd=root).split())
    if not released:
        raise Refused("there is no v* release tag; fetch the tags (`fetch-depth: 0`)")
    return released[-1]


# The Version check


def version_verdict(*, version, newest, head, tagged):
    """The `Version` check: refuse unless the workspace version is the newest tag's, or HEAD is its tag's commit.

    `tagged` is the commit `v<version>` points at, or None.
    """
    if version == newest or tagged == head:
        return
    if version < newest:
        raise Refused(
            f"the workspace version {show(version)} is below the newest tag v{show(newest)}, which was released after "
            "this branch started; merge main into this branch"
        )
    if tagged is None:
        on_head = f"there is no tag v{show(version)}"
    else:
        on_head = f"v{show(version)} tags {tagged}, not this commit {head}"
    raise Refused(
        f"the workspace version {show(version)} is not the newest tag's version {show(newest)}, and {on_head}. "
        "A release pull request's Version check passes once Publish release has tagged it; any other "
        f"pull request keeps the workspace version at {show(newest)}."
    )


def command_version_check(args):
    version = workspace_version(ROOT)
    newest = newest_tag(ROOT)
    head = head_commit(ROOT)
    version_verdict(version=version, newest=newest, head=head, tagged=tag_commit(ROOT, f"v{show(version)}"))
    print(f"Version: the workspace version {show(version)} is released (newest tag v{show(newest)})")


# Semver


def semver_release_type(*, version, newest, level):
    """cargo-semver-checks' `--release-type` against the newest tag.

    A change keeps the newest tag's version and takes its type from the
    unreleased fragments' highest `auto` level, `patch` with none. A release
    tip, whose version is above the newest tag, has batched its fragments, so
    its version's bump stands in for them. Below 1.0, a changie `minor` bump is
    a breaking release and a `patch` bump may add API.
    """
    if version < newest:
        raise Refused(
            f"the workspace version {show(version)} is below the newest tag v{show(newest)}; "
            "merge main into this branch"
        )
    if version > newest:
        if level:
            raise Refused(
                f"the workspace version {show(version)} is above the newest tag v{show(newest)} but "
                f"{UNRELEASED}/ still has fragments; prepare the release again from a commit of main"
            )
        level = bump_level(newest, version)
    level = level or "patch"
    if version[0] == 0:
        return {"patch": "minor", "minor": "major", "major": "major"}[level]
    return level


def semver_command(root):
    """The cargo-semver-checks command for `root`'s HEAD, and the lines that explain it."""
    version = workspace_version(root)
    tags = run(["git", "tag", "--list", "v*"], cwd=root).split()
    # A re-run of Publish after tagging: the release is still compared with the release before it.
    if tag_commit(root, f"v{show(version)}") == head_commit(root):
        tags = [tag for tag in tags if tag != f"v{show(version)}"]
    released = release_tags(tags)
    if not released:
        raise Refused("there is no v* release tag to compare with; fetch the tags (`fetch-depth: 0`)")
    newest = released[-1]
    level = highest_level(fragments(root), auto_levels((root / CONFIG).read_text()))
    release_type = semver_release_type(version=version, newest=newest, level=level)
    command = ["cargo", "semver-checks", "--workspace", "--baseline-rev", f"v{show(newest)}", "--release-type", release_type]
    source = f"the v{show(version)} release" if version > newest else f"the unreleased fragments' highest level ({level or 'none'})"
    return command, [f"Baseline: the newest tag, v{show(newest)}.", f"Release type: {release_type}, from {source}."]


def command_semver(args):
    command, lines = semver_command(ROOT)
    for line in lines:
        print(line)
    print(" ".join(command), flush=True)
    run(command, cwd=ROOT, capture=False)


# Publish release's checks, in the order it runs them. Each stops Publish with what to do.


def check_branch_name(ref, version):
    """Check 1: Publish runs on `release/v<version>`, for the version `Cargo.toml` has at the tip."""
    if not ref.startswith("release/"):
        raise Refused(f"Publish release runs only on a release/* branch, not {ref}; run it on the release pull request's branch")
    if ref != f"release/v{show(version)}":
        raise Refused(
            f"the branch {ref} does not match the workspace version {show(version)}; "
            "close its pull request, delete the branch and run Prepare release again"
        )


def check_release_commit(*, parents, parent_on_main, head_on_main, author, committer, expected):
    """Check 2: the branch is one commit, by the release App, on a commit reachable from `main`."""
    if head_on_main:
        raise Refused("the release commit is already on main; delete the release branch, there is nothing to publish")
    if len(parents) != 1 or not parent_on_main:
        raise Refused(
            "the release branch must be exactly one commit on a commit of main; "
            "close its pull request, delete the branch and run Prepare release again"
        )
    for role, identity in (("author", author), ("committer", committer)):
        if identity != expected:
            raise Refused(
                f"the release commit's {role} is {identity}, not the release App ({expected}); "
                "close its pull request, delete the branch and run Prepare release again"
            )


def check_tag(tag, tagged, head):
    """Check 3: the tag doesn't exist. A tag already on this tip is a re-run: return "release" to skip tagging."""
    if tagged is None:
        return "tag"
    if tagged == head:
        return "release"
    raise Refused(
        f"the tag {tag} already exists on {tagged}, not on this release commit {head}; "
        "close the pull request, delete the branch and prepare a higher version"
    )


def check_no_fragments(found):
    """Check 4: the release batched every fragment."""
    if found:
        names = ", ".join(name for name, _ in found)
        raise Refused(
            f"{UNRELEASED}/ still has fragments at the tip ({names}); "
            "close the pull request, delete the branch and run Prepare release again"
        )


# What to do when the release doesn't merge into main and nothing is tagged yet.
PREPARE_AGAIN = "Close the pull request, delete the branch and run Prepare release again from a newer commit of main."


def check_previous_release_merged(newest, on_main):
    """Before tagging: the newest `v*` tag is on main, so the release before this one has merged."""
    if not on_main:
        raise Refused(
            f"the newest tag {newest} is not on main: its release has not merged; one release at a time, so finish "
            f"{newest} first, by running Publish release on release/{newest} again or following its recovery"
        )


def check_merges(clean):
    """Check 4, continued: the release commit merges into main without a conflict. The caller adds what to do."""
    if not clean:
        raise Refused("the release branch conflicts with main")


def check_merge_result(problems):
    """Check 4, continued: the merge into main passes the release checks every pull request runs. The caller adds what to do."""
    if problems:
        raise Refused("merged with main, the release fails its checks:\n" + "\n".join(f"- {problem}" for problem in problems))


def merged_problems(root, tree):
    """The release checks' problems in `tree`, the merge of the release commit into main."""
    with tempfile.TemporaryDirectory(prefix="ganzir-merge-") as scratch:
        copy = Path(scratch) / "merged"
        run(["git", "worktree", "add", "--quiet", "--detach", str(copy), "HEAD"], cwd=root)
        try:
            run(["git", "read-tree", "-u", "--reset", tree], cwd=copy)
            return version_problems(copy) + ending_problems(copy) + changie_problems(copy)
        finally:
            run(["git", "worktree", "remove", "--force", str(copy)], cwd=root)


def check_approval(pulls, reviews, head, branch):
    """Check 5: the open pull request from the branch has an approving review of the tip.

    Approved means some reviewer's latest decisive review approves the tip and
    no reviewer's latest decisive review requests changes. Returns its number.
    """
    if len(pulls) != 1:
        raise Refused(
            f"expected one open pull request from {branch} into main, found {len(pulls)}; "
            f"open one from {branch} into main, or close the extras"
        )
    latest = {}
    for review in sorted(reviews, key=lambda review: review.get("submitted_at") or ""):
        if review.get("state") in ("APPROVED", "CHANGES_REQUESTED", "DISMISSED"):
            latest[(review.get("user") or {}).get("login")] = review
    number = pulls[0]["number"]
    if (pulls[0].get("head") or {}).get("sha") != head:
        raise Refused(
            f"#{number}'s head is {(pulls[0].get('head') or {}).get('sha')}, not the dispatched commit {head}; "
            "run Publish release again on the branch"
        )
    blocking = [login for login, review in latest.items() if review["state"] == "CHANGES_REQUESTED"]
    if blocking:
        raise Refused(f"#{number} has changes requested by {', '.join(blocking)}; resolve them and get an approval of the tip")
    if not any(review["state"] == "APPROVED" and review.get("commit_id") == head for review in latest.values()):
        raise Refused(f"#{number} has no approving review of the tip {head}; approve the pull request, then run Publish again")
    return number


def gh_list(path, key=None):
    """Every item of a paged GitHub list endpoint, following each page. A failed read raises.

    `key` names the list within each page when the endpoint wraps it in an object.
    """
    result = subprocess.run(["gh", "api", "--paginate", "--slurp", path], capture_output=True, text=True)
    if result.returncode:
        raise Refused(f"`gh api --paginate {path}` failed: {result.stderr.strip()}")
    return [item for page in json.loads(result.stdout) for item in (page[key] if key else page)]


def identity(root, field):
    return run(["git", "show", "--no-patch", f"--format=%{field}N <%{field}E>", "HEAD"], cwd=root).strip()


def command_publish_check(args):
    version = workspace_version(ROOT)
    check_branch_name(args.ref, version)
    head = head_commit(ROOT)
    parents = run(["git", "rev-list", "--parents", "-n", "1", "HEAD"], cwd=ROOT).split()[1:]
    check_release_commit(
        parents=parents,
        parent_on_main=len(parents) == 1 and is_ancestor(ROOT, parents[0], MAIN),
        head_on_main=is_ancestor(ROOT, head, MAIN),
        author=identity(ROOT, "a"),
        committer=identity(ROOT, "c"),
        expected=args.author,
    )
    tag = f"v{show(version)}"
    action = check_tag(tag, tag_commit(ROOT, tag), head)
    check_no_fragments(fragments(ROOT))
    # Once the tip is tagged (a re-run), Publish goes on to create any missing Release, and
    # `merge-check` checks the merge with main just before merging, giving the recovery.
    if action == "tag":
        newest = f"v{show(newest_tag(ROOT))}"
        check_previous_release_merged(newest, is_ancestor(ROOT, newest, MAIN))
        try:
            check_merge_with_main(ROOT, head)
        except Refused as error:
            raise Refused(f"{error}\n{PREPARE_AGAIN}") from None
    owner = args.repo.split("/")[0]
    pulls = gh_list(f"repos/{args.repo}/pulls?state=open&base=main&head={owner}:{args.ref}&per_page=100")
    reviews = gh_list(f"repos/{args.repo}/pulls/{pulls[0]['number']}/reviews?per_page=100") if len(pulls) == 1 else []
    number = check_approval(pulls, reviews, head, args.ref)
    version_run(ci_runs(args.repo, head), number, datetime.now(timezone.utc))
    print(f"Publish checks passed: {tag} at {head}, pull request #{number}" + (", already tagged" if action == "release" else ""))
    if args.github_output:
        with open(args.github_output, "a") as output:
            output.write(f"version={show(version)}\ntag={tag}\npull={number}\ntag_action={action}\n")


def check_merge_with_main(root, head):
    """Check 4, continued: `head` merges into main without a conflict, into a tree that passes the release checks."""
    merge = subprocess.run(["git", "merge-tree", "--write-tree", MAIN, head], cwd=root, capture_output=True, text=True)
    if merge.returncode not in (0, 1):
        raise Refused(f"`git merge-tree` failed: {merge.stderr.strip()}; install Git 2.38 or newer")
    check_merges(merge.returncode == 0)
    check_merge_result(merged_problems(root, merge.stdout.split()[0]))


def recovery(tag, branch):
    """The one recovery once `tag` is released but its pull request can't merge. It writes nothing to `branch`."""
    return (
        f"{tag} is already tagged and released, so preparing again would not help. Recover without writing to {branch}:\n"
        f"1. Create a branch from main: `git fetch origin main --tags && git switch -c merge-{tag} origin/main`.\n"
        f"2. Merge the release into it: `git merge {tag}`. Resolve any conflicts, keeping version {tag[1:]} "
        "everywhere `release.py check` looks, and commit.\n"
        f"3. Push merge-{tag}, open a pull request into main and, once its checks pass (its Version check passes, "
        "since its workspace version is the newest tag's), merge it with the merge method.\n"
        f"4. Close the release pull request and delete {branch} by hand."
    )


def command_merge_check(args):
    try:
        check_merge_with_main(ROOT, args.sha)
    except Refused as error:
        raise Refused(f"{error}\n{recovery(args.tag, args.ref)}") from None
    print(f"{args.sha} merges into main, and the merge passes the release checks")


# The release pull request's Version check


# GitHub refuses to re-run a workflow run older than 30 days; Publish takes hours, so keep a day's margin.
RERUN_AGE = timedelta(days=29)


def version_job(jobs):
    found = [job for job in jobs if job.get("name") == "Version"]
    return found[0] if found else None


def ci_runs(repo, sha):
    """The `ci.yml` pull request runs at `sha`, each with its Version job."""
    runs = gh_list(f"repos/{repo}/actions/workflows/ci.yml/runs?head_sha={sha}&event=pull_request&per_page=100",
                   "workflow_runs")
    for item in runs:
        item["version_job"] = version_job(gh_list(f"repos/{repo}/actions/runs/{item['id']}/jobs?filter=latest&per_page=100",
                                                  "jobs"))
    return runs


def version_run(runs, pull, now):
    """The newest CI run of pull request `pull` among `runs`, refusing unless its Version job can be re-run."""
    # A run from a fork lists no pull requests; release branches are never forks.
    mine = [item for item in runs if any(request.get("number") == pull for request in item.get("pull_requests") or [])]
    advice = "push nothing to the branch, re-run CI on the pull request, then run Publish release again"
    if not mine:
        raise Refused(f"no CI run of pull request #{pull} at its head; {advice}")
    newest = max(mine, key=lambda item: item["id"])
    created = datetime.fromisoformat(newest["created_at"].replace("Z", "+00:00"))
    if now - created > RERUN_AGE:
        raise Refused(
            f"CI run {newest['html_url']} of #{pull} is too old to re-run; push nothing to the branch, close and reopen "
            "the pull request so CI runs again, then run Publish release again"
        )
    if newest.get("version_job") is None:
        raise Refused(f"CI run {newest['html_url']} of #{pull} has no Version job; {advice}")
    if newest["version_job"].get("status") != "completed":
        raise Refused(
            f"the Version job {newest['version_job'].get('html_url')} of #{pull} has not finished; let it finish, "
            "then run Publish release again"
        )
    return newest


def command_rerun_version_check(args):
    newest = version_run(ci_runs(args.repo, args.sha), args.pull, datetime.now(timezone.utc))
    jobs_path = f"repos/{args.repo}/actions/runs/{newest['id']}/jobs?filter=latest&per_page=100"
    before = newest["version_job"]
    if before.get("conclusion") == "success":
        # A Publish re-run after the check already passed at this tagged head.
        print(f"The Version check already passed: {before['html_url']}")
        return
    if before.get("status") != "completed":
        raise Refused(f"the Version job {before['html_url']} is still running; let it finish, then run Publish again")
    result = subprocess.run(["gh", "api", "--method", "POST", f"repos/{args.repo}/actions/jobs/{before['id']}/rerun"],
                            capture_output=True, text=True)
    if result.returncode:
        raise Refused(
            f"could not re-run {before['html_url']}: {result.stderr.strip()}; re-run it by hand, then run Publish "
            "release again (it skips the tag)"
        )
    print(f"Re-running the Version check: {before['html_url']}", flush=True)
    deadline = time.monotonic() + args.timeout
    while time.monotonic() < deadline:
        time.sleep(args.interval)
        job = version_job(gh_list(jobs_path, "jobs"))
        if job is None or job["id"] == before["id"] or job.get("status") != "completed":
            continue
        if job.get("conclusion") != "success":
            raise Refused(
                f"the re-run Version check concluded {job.get('conclusion')}: {job['html_url']}; read its log, fix what "
                "it reports without pushing to the release branch, then run Publish release again (it skips the tag)"
            )
        print(f"The Version check passed: {job['html_url']}")
        return
    raise Refused(
        f"the re-run Version check did not finish within {args.timeout} seconds; once it passes, run Publish release "
        "again (it skips the tag)"
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    if sys.version_info < (3, 11):
        parser.error("Python 3.11 or newer is required")
    parser.add_argument(
        "--root", type=Path,
        help="the checkout to work on (default: this script's); Publish release runs main's script on the release tip",
    )
    commands = parser.add_subparsers(dest="command", required=True)

    prepare = commands.add_parser("prepare", help="refuse or prepare the release of SHA as VERSION")
    prepare.add_argument("--sha", required=True, help="the full SHA of a commit on main, checked out")
    prepare.add_argument("--version", required=True, help="the version to release, like 0.5.0")
    prepare.add_argument("--dry-run", action="store_true", help="work on a throwaway copy and print the diff")
    prepare.add_argument("--body-file", help="write the release pull request's body here")
    prepare.add_argument("--github-output", help="append version= and tag= here")
    prepare.set_defaults(handler=command_prepare)

    check = commands.add_parser("check", help="the release checks every pull request runs")
    check.set_defaults(handler=command_check)

    version_check = commands.add_parser("version-check", help="the Version check: HEAD's version is released")
    version_check.set_defaults(handler=command_version_check)

    semver = commands.add_parser("semver", help="run cargo-semver-checks against the newest v* tag")
    semver.set_defaults(handler=command_semver)

    publish = commands.add_parser("publish-check", help="Publish release's checks 1-5, in order")
    publish.add_argument("--repo", required=True, help="owner/name")
    publish.add_argument("--ref", required=True, help="the branch Publish runs on")
    publish.add_argument("--author", required=True, help="the release App's Git identity, `name <email>`")
    publish.add_argument("--github-output", help="append version=, tag=, pull= and tag_action= here")
    publish.set_defaults(handler=command_publish_check)

    merge_check = commands.add_parser("merge-check", help="check SHA's merge into main just before the merge")
    merge_check.add_argument("--sha", required=True, help="the tagged release commit")
    merge_check.add_argument("--tag", required=True, help="its tag, for the recovery steps")
    merge_check.add_argument("--ref", required=True, help="the release branch, for the recovery steps")
    merge_check.set_defaults(handler=command_merge_check)

    recovered = commands.add_parser("recovery", help="print the recovery when a released tag's pull request can't merge")
    recovered.add_argument("--tag", required=True)
    recovered.add_argument("--ref", required=True, help="the release branch")
    recovered.set_defaults(handler=lambda args: print(recovery(args.tag, args.ref)))

    rerun = commands.add_parser("rerun-version-check", help="re-run the pull request's Version check and wait")
    rerun.add_argument("--repo", required=True, help="owner/name")
    rerun.add_argument("--sha", required=True, help="the pull request's head commit")
    rerun.add_argument("--pull", type=int, required=True, help="the pull request's number")
    rerun.add_argument("--timeout", type=int, default=30 * 60, help="seconds")
    rerun.add_argument("--interval", type=int, default=15, help="seconds between polls")
    rerun.set_defaults(handler=command_rerun_version_check)

    args = parser.parse_args()
    if args.root:
        global ROOT
        ROOT = args.root.resolve()
    try:
        return args.handler(args) or 0
    except Refused as error:
        print(f"release.py {args.command}: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
