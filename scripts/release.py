#!/usr/bin/env python3
"""Prepare and check Ganzir releases with Python 3.11+, Git and changie.

The same commands run locally and in CI:

- `version` chooses the next version and says why, or refuses.
- `prepare` batches the changelog, edits its Upgrade section, moves every
  version and pin, and writes the release pull request's body. With
  `--dry-run` it works on a throwaway copy and prints the diff.
- `check` runs the pull request checks: versions agree, fragments parse, the
  changelog is generated, and `.changes/` files end with one newline.
- `semver` runs cargo-semver-checks against the newest `v*` tag.
- `latest`, `is-release`, `unbatched`, `tag-plan`, `required-checks` and `wait-for-checks`
  serve the Tag release and release rehearsal workflows.

`.changie.yaml`'s `replacements` list every place that names the version.
`changie merge` applies them, and `check` reads the same list.
"""

import argparse
from dataclasses import dataclass
import glob
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import time
import tomllib
from urllib.error import HTTPError
from urllib.request import Request, urlopen


ROOT = Path(__file__).resolve().parents[1]
CONFIG = ".changie.yaml"
CHANGES = ".changes"
UNRELEASED = ".changes/unreleased"
CHANGELOG = "CHANGELOG.md"
CRATES_IO_INDEX = "https://index.crates.io/ga/nz/ganzir"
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
    how: str
    note: str | None


def choose_version(*, requested, default, latest, tags, found, levels):
    """Choose the release version, or refuse.

    `requested` is the typed version or None, `default` what `changie next auto`
    gives, `latest` the newest version file in `.changes/`, `tags` every tag,
    and `found` the unreleased fragments with their kinds.
    """
    if not found:
        raise Refused(f"there is nothing to release: {UNRELEASED}/ has no fragments")
    released = release_tags(tags)
    if not released:
        raise Refused("there is no v* release tag to release after")
    previous = released[-1]
    if latest != previous:
        raise Refused(
            f"the newest changelog version is v{show(latest)} but the newest tag is v{show(previous)}; "
            "Tag release tags a merged release before the next one is prepared"
        )
    version = parse_version(requested) if requested else default
    if f"v{show(version)}" in tags:
        raise Refused(f"the tag v{show(version)} already exists")
    if version <= previous:
        raise Refused(f"v{show(version)} is not above the newest tag v{show(previous)}")
    level = highest_level(found, levels)
    if not requested:
        return Choice(version, previous, f"the default: a {level} bump from v{show(previous)}, from the fragments' `auto` levels", None)
    how = f"typed; the default from the fragments was v{show(default)}"
    if version >= default:
        return Choice(version, previous, how, None)
    chosen = bump_level(previous, version)
    higher = [f"`{name}` ({kind})" for name, kind in found if LEVELS.index(levels[kind]) > LEVELS.index(chosen)]
    note = (
        f"**Lower bump than the fragments suggest.** v{show(version)} is a {chosen} release, "
        f"but the default was v{show(default)}"
        + (f", suggested by {', '.join(higher)}." if higher else ".")
    )
    return Choice(version, previous, how, note)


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


def workspace_problems(root, version):
    """The workspace version, the path dependencies' versions and `Cargo.lock` against `version`."""
    problems = []
    expected = show(version)
    manifest = tomllib.loads((root / "Cargo.toml").read_text())
    workspace = manifest.get("workspace", {})
    actual = workspace.get("package", {}).get("version")
    if actual != expected:
        problems.append(f"Cargo.toml: the workspace version is {actual}, not {expected}")
    members = {}
    for member in workspace.get("members", []):
        package = tomllib.loads((root / member / "Cargo.toml").read_text()).get("package", {})
        members[package.get("name")] = package.get("version")
    for path in [root / "Cargo.toml", *(root / member / "Cargo.toml" for member in workspace.get("members", []))]:
        data = tomllib.loads(path.read_text())
        tables = [data, data.get("workspace", {}), *data.get("target", {}).values()]
        for table in tables:
            for section in ("dependencies", "dev-dependencies", "build-dependencies"):
                for name, spec in table.get(section, {}).items():
                    if isinstance(spec, dict) and "path" in spec and "version" in spec and spec["version"] != expected:
                        problems.append(f"{path.relative_to(root)}: {name} has version {spec['version']}, not {expected}")
    lock = root / "Cargo.lock"
    if lock.exists():
        for package in tomllib.loads(lock.read_text()).get("package", []):
            if "source" in package or members.get(package["name"]) != {"workspace": True}:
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
    if not found:
        raise Refused(f"there is nothing to release: {UNRELEASED}/ has no fragments")
    return choose_version(
        requested=requested or None,
        default=default_version(root),
        latest=parse_version(run(["changie", "latest"], cwd=root)),
        tags=tags,
        found=found,
        levels=levels,
    )


def command_version(args):
    choice = choose(ROOT, args.version)
    print(f"Version: v{show(choice.version)}")
    print(f"Chosen: {choice.how}")
    if choice.note:
        print(choice.note)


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


def command_prepare(args):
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
            run(["git", "-c", "user.name=dry run", "-c", "user.email=dry-run@invalid", "commit", "--quiet",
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
    print(f"Chosen: {choice.how}")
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


def semver_release_type(version, previous, level, releasing):
    """cargo-semver-checks' `--release-type` for an unreleased change, or None for a release.

    For a release, the version says what kind of release it is. Any other
    change takes its type from the fragments: below 1.0 a changie `minor` bump
    is a breaking release and a `patch` bump may add API.
    """
    if version < previous:
        raise Refused(f"the workspace version {show(version)} is below the newest tag v{show(previous)}")
    if releasing:
        return None
    level = level or "patch"
    if version[0] == 0:
        return {"patch": "minor", "minor": "major", "major": "major"}[level]
    return level


def crates_io_has_ganzir():
    request = Request(CRATES_IO_INDEX, headers={"User-Agent": "ganzir-release-checks"})
    try:
        with urlopen(request, timeout=30) as response:
            return response.status == 200
    except HTTPError as error:
        if error.code == 404:
            return False
        raise Refused(f"the crates.io index returned HTTP {error.code}") from None


def semver_command(root, base, on_crates_io, candidate=False):
    """The cargo-semver-checks command for `root`'s HEAD, and the lines that explain it.

    With a known `base`, the change is a release only when it adds a
    `.changes/v<version>.md` for the workspace version. `candidate` (the
    release rehearsal, which runs only on a release candidate) makes it a
    release whatever the tags say, so a re-run after a squash merge and its
    tag keeps the same baseline. Without either, as in a local run, a version
    above the newest tag is a release, and so is HEAD when it already carries
    its version's tag. A
    release is compared with the release before it, never with its own tag,
    so tagging a candidate doesn't change its baseline. Any other change above
    the newest tag sits on a merged release that is not tagged yet, so its
    baseline is that release commit rather than the older tag or crates.io,
    where the release isn't published yet.
    `on_crates_io` is called only when the baseline depends on it.
    """
    version = workspace_version(root)
    released = release_tags(run(["git", "tag", "--list", "v*"], cwd=root).split())
    if not released:
        raise Refused("there is no v* tag to compare with; fetch the tags (`fetch-depth: 0`)")
    level = highest_level(fragments(root), auto_levels((root / CONFIG).read_text()))
    adds = True if candidate else adds_version_since(root, base)
    if adds is None:
        own_tag = subprocess.run(
            ["git", "rev-parse", "--quiet", "--verify", f"refs/tags/v{show(version)}^{{commit}}"],
            cwd=root, capture_output=True, text=True,
        ).stdout.strip()
        releasing = version > released[-1] or own_tag == run(["git", "rev-parse", "HEAD"], cwd=root).strip()
    else:
        releasing = adds
    # A release's baseline is the release before it, even once its own tag exists.
    earlier = [tag for tag in released if tag < version] if releasing else released
    if not earlier:
        raise Refused(f"there is no v* tag below v{show(version)} to compare the release with")
    previous = earlier[-1]
    command = ["cargo", "semver-checks", "--workspace"]
    lines = []
    if version > previous and not releasing:
        version_file = f"{CHANGES}/v{show(version)}.md"
        release_commit = run(
            ["git", "log", "--first-parent", "--diff-filter=A", "--format=%H", "-1", "HEAD", "--", version_file],
            cwd=root,
        ).strip()
        if not release_commit:
            raise Refused(f"the workspace version {show(version)} is above the newest tag, but no commit adds {version_file}")
        command += ["--baseline-rev", release_commit]
        lines.append(f"Baseline: the release commit of v{show(version)}, {release_commit}, which is not tagged yet.")
    elif on_crates_io():
        lines.append("Baseline: each crate's latest version on crates.io.")
    else:
        command += ["--baseline-rev", f"v{show(previous)}"]
        lines.append(f"Baseline: the newest release tag, v{show(previous)}. Ganzir is not on crates.io yet.")
    release_type = semver_release_type(version, previous, level, releasing)
    if release_type:
        command += ["--release-type", release_type]
        lines.append(f"Release type: {release_type}, from the unreleased fragments' highest level ({level or 'none'}).")
    else:
        lines.append(f"Release: v{show(version)}; the version gives the release type.")
    return command, lines


def command_semver(args):
    command, lines = semver_command(ROOT, args.base, crates_io_has_ganzir, args.release_candidate)
    for line in lines:
        print(line)
    print(" ".join(command), flush=True)
    return subprocess.run(command, cwd=ROOT).returncode


def command_latest(args):
    print(show(changelog_version((ROOT / CHANGELOG).read_text())))


def adds_version_file(names, version):
    """Whether `names` include the version file of `version`, the workspace version being released.

    Another version's file, such as imported notes for an older release,
    doesn't make a change a release.
    """
    return f"{CHANGES}/v{show(version)}.md" in names


def workspace_version(root):
    return parse_version(tomllib.loads((root / "Cargo.toml").read_text())["workspace"]["package"]["version"])


def adds_version_since(root, base):
    """Whether the changes from `base` to HEAD add the workspace version's file.

    None when there is no `base` to compare with.
    """
    if not base or re.fullmatch(r"0+", base):
        return None
    reachable = subprocess.run(["git", "cat-file", "-e", f"{base}^{{commit}}"], cwd=root, capture_output=True)
    if reachable.returncode:
        # After a force push the previous head may be gone; there is nothing to compare with.
        print(f"{base} is not in this checkout; there is nothing to compare with", file=sys.stderr)
        return None
    names = run(["git", "diff", "--name-only", "--diff-filter=A", f"{base}...HEAD", "--", CHANGES], cwd=root)
    return adds_version_file(names.split(), workspace_version(root))


def command_is_release(args):
    print("true" if adds_version_since(ROOT, args.base) else "false")


def unbatched_fragments(root, rev):
    """The unreleased fragments in `rev`'s tree: changes a release made from it would leave out."""
    names = run(["git", "ls-tree", "-z", "--name-only", rev, "--", f"{UNRELEASED}/"], cwd=root)
    return sorted(Path(name).name for name in names.split("\0") if name.endswith(".yaml"))


def command_unbatched(args):
    left = unbatched_fragments(ROOT, args.rev)
    if left:
        raise Refused(
            f"{args.rev} leaves fragments in {UNRELEASED}: {', '.join(left)}. "
            "Their changes would ship without notes; close this release pull request and run Prepare release again."
        )
    print(f"No fragments left in {UNRELEASED}.")


# Versions tagged before Changie's import added their files: their tags sit
# on an earlier commit than the one that added `.changes/v<version>.md`.
TAGGED_BEFORE_THEIR_FILES = frozenset({"v0.1.0", "v0.2.0", "v0.3.0", "v0.4.0"})


def tag_action(tag_commit, sha, release_commit, tag_predates_release):
    """What Tag release does on `sha`: `tag`, `release` (the tag is on this commit), or `none`.

    `release_commit` is the commit on `main` that added the version's file, the
    only commit the tag may go on. A later commit never takes the tag: its
    changes were not in the release pull request. An existing tag counts only
    on the release commit, or, for a version in `TAGGED_BEFORE_THEIR_FILES`
    (`tag_predates_release`: the tag is a strict ancestor of the release
    commit), as an earlier release with nothing to do.
    """
    if tag_commit is None:
        if release_commit == sha:
            return "tag"
        raise Refused(
            f"its release commit {release_commit} was never tagged, and {sha} is a later commit; "
            f"re-run Tag release for the push of {release_commit}"
        )
    if tag_commit == release_commit:
        return "release" if tag_commit == sha else "none"
    if tag_predates_release and sha != release_commit:
        return "none"
    if tag_predates_release:
        raise Refused(f"the tag is on {tag_commit}, an earlier commit than its release commit {sha}")
    raise Refused(f"the tag is on {tag_commit}, not on its release commit {release_commit}")


def command_tag_plan(args):
    version = show(changelog_version((ROOT / CHANGELOG).read_text()))
    tag = f"v{version}"
    sha = run(["git", "rev-parse", f"{args.sha}^{{commit}}"], cwd=ROOT).strip()
    found = subprocess.run(
        ["git", "rev-parse", "--quiet", "--verify", f"refs/tags/{tag}^{{commit}}"],
        cwd=ROOT, capture_output=True, text=True,
    )
    tag_commit = found.stdout.strip() if found.returncode == 0 else None
    # The first-parent commit that added the version file: the squash or merge
    # commit of the release pull request.
    release_commit = run(
        ["git", "log", "--first-parent", "--diff-filter=A", "--format=%H", "-1", sha, "--", f"{CHANGES}/{tag}.md"],
        cwd=ROOT,
    ).strip()
    if not release_commit:
        raise Refused(f"{tag}: no commit on {sha}'s first-parent history adds {CHANGES}/{tag}.md")
    tag_predates_release = tag in TAGGED_BEFORE_THEIR_FILES and tag_commit not in (None, release_commit) and subprocess.run(
        ["git", "merge-base", "--is-ancestor", tag_commit, release_commit], cwd=ROOT,
    ).returncode == 0
    try:
        action = tag_action(tag_commit, sha, release_commit, tag_predates_release)
        # Publishing from an existing tag checks too, so a tag pushed by hand
        # never publishes a release that leaves fragments out.
        left = unbatched_fragments(ROOT, sha) if action in ("tag", "release") else []
        if left:
            raise Refused(f"the release commit leaves fragments in {UNRELEASED}: {', '.join(left)}")
    except Refused as error:
        raise Refused(f"{tag}: {error}") from None
    print({"tag": f"{tag} has no tag yet: tag {sha}.", "release": f"{tag} is already on {sha}.",
           "none": f"{tag} was released at {tag_commit}; nothing to do."}[action])
    if args.github_output:
        with open(args.github_output, "a") as output:
            output.write(f"action={action}\nversion={version}\ntag={tag}\n")


# Waiting for checks

# GitHub Actions' App: the checks named with `--require` are jobs of this repository's workflows.
ACTIONS_APP_ID = 15368


@dataclass(frozen=True)
class Required:
    """A check the tagged commit needs: its name, the App that must report it, and whether a skip counts."""

    name: str
    app_id: int | None
    # A strict check passes only with `success`; a skipped job does not count.
    strict: bool = False


@dataclass(frozen=True)
class Result:
    name: str
    app_id: int | None
    state: str  # success, neutral, skipped, failure or pending
    # A check run names its App; a commit status carries none.
    is_status: bool = False


def run_state(run_):
    if run_.get("status") != "completed":
        return "pending"
    return {"success": "success", "neutral": "neutral", "skipped": "skipped"}.get(run_.get("conclusion"), "failure")


def status_state(status):
    return {"success": "success", "pending": "pending"}.get(status.get("state"), "failure")


def requirement_state(requirement, observed):
    """One required check's state across every result that matches its name and App.

    A commit status names no App, so it can't meet a requirement pinned to
    one. When such a requirement has no check run but a commit status of its
    name exists, it fails at once rather than wait for a match that never comes.
    """
    states = {
        result.state for result in observed
        if result.name == requirement.name and (requirement.app_id is None or result.app_id == requirement.app_id)
    }
    if not states:
        if requirement.app_id is not None and any(r.is_status and r.name == requirement.name for r in observed):
            return "status"
        return "missing"
    # A strict check needs a literal success; a configured one also accepts neutral and skipped.
    if "failure" in states or (requirement.strict and states & {"neutral", "skipped"}):
        return "failure"
    if "pending" in states:
        return "pending"
    return "success"


def checks_verdict(required, observed, *, waited, grace):
    """Decide from the results on a commit: `("pass" | "wait" | "fail", reason)`.

    Every required check must be present and pass. Nothing at all after
    `grace` seconds means no checks ran.
    """
    if not required:
        return "fail", "no required checks to wait for"
    # Keyed by the requirement itself (name, App and strictness), never by its label:
    # two requirements can render the same label, and each must be judged on its own.
    states = {requirement: requirement_state(requirement, observed) for requirement in required}

    def labels(wanted, *, suffix=False):
        return ", ".join(sorted(
            describe(requirement) + (f" ({state})" if suffix else "")
            for requirement, state in states.items() if state in wanted
        ))

    if any(state == "status" for state in states.values()):
        return "fail", (
            f"reported as a commit status, which names no App, so it can't meet a check pinned to one: "
            f"{labels({'status'})}"
        )
    if any(state == "failure" for state in states.values()):
        return "fail", f"failed: {labels({'failure'})}"
    if not observed and waited >= grace:
        return "fail", "no checks ran on this commit"
    if any(state != "success" for state in states.values()):
        return "wait", f"waiting for: {labels({'missing', 'pending'}, suffix=True)}"
    return "pass", f"passed: {labels({'success'})}"


def describe(requirement):
    if requirement.app_id is None:
        return requirement.name
    if requirement.app_id == ACTIONS_APP_ID:
        return f"{requirement.name} (Actions{', must succeed' if requirement.strict else ''})"
    return f"{requirement.name} (App {requirement.app_id})"


def gh_json(path):
    """Read a GitHub API path with `gh`. A failed read raises."""
    result = subprocess.run(["gh", "api", path], capture_output=True, text=True)
    if result.returncode:
        raise Refused(f"`gh api {path}` failed: {result.stderr.strip()}")
    return json.loads(result.stdout)


def gh_list(path, key=None):
    """Every item of a paged GitHub list endpoint, following each page. A failed read raises.

    `key` names the list within each page when the endpoint wraps it in an object.
    """
    result = subprocess.run(["gh", "api", "--paginate", "--slurp", path], capture_output=True, text=True)
    if result.returncode:
        raise Refused(f"`gh api --paginate {path}` failed: {result.stderr.strip()}")
    return [item for page in json.loads(result.stdout) for item in (page[key] if key else page)]


def app_or_any(app_id):
    # A ruleset writes no integration_id (or -1) for "any App".
    return None if app_id in (None, -1) else app_id


def configured_checks(repo, branch):
    """The branch's required checks from the rulesets that apply to it, each with its App.

    Rulesets are readable with the job's `GITHUB_TOKEN`. Classic branch
    protection is not read: `main` is governed by a ruleset, and the
    `--require` list is the floor whatever the rules say.
    """
    required = set()
    for rule in gh_list(f"repos/{repo}/rules/branches/{branch}?per_page=100"):
        if rule.get("type") == "required_status_checks":
            for check in rule.get("parameters", {}).get("required_status_checks", []):
                required.add(Required(check["context"], app_or_any(check.get("integration_id"))))
    return required


def observed_checks(repo, sha):
    observed = []
    for run_ in gh_list(f"repos/{repo}/commits/{sha}/check-runs?per_page=100", "check_runs"):
        observed.append(Result(run_["name"], (run_.get("app") or {}).get("id"), run_state(run_)))
    for status in gh_list(f"repos/{repo}/commits/{sha}/status?per_page=100", "statuses"):
        observed.append(Result(status["context"], None, status_state(status), is_status=True))
    return observed


def command_required_checks(args):
    required = {requirement for requirement in configured_checks(args.repo, args.branch) if requirement.name not in args.exclude}
    # Each name given with --require must also be a successful Actions job, beside whatever the rules require.
    required |= {Required(name, ACTIONS_APP_ID, strict=True) for name in args.require}
    entries = sorted((requirement.__dict__ for requirement in required), key=lambda entry: (entry["name"], str(entry["app_id"])))
    Path(args.output).write_text(json.dumps(entries, indent=2) + "\n")
    for requirement in sorted(required, key=describe):
        print(f"Required: {describe(requirement)}")


def command_wait_for_checks(args):
    required = {Required(**entry) for entry in json.loads(Path(args.required_file).read_text())}
    started = time.monotonic()
    failed_reads = 0
    while True:
        waited = time.monotonic() - started
        try:
            observed = observed_checks(args.repo, args.sha)
        except Refused as error:
            # One failed read can be a blip; three in a row fail the wait.
            failed_reads += 1
            if failed_reads >= 3:
                raise
            print(f"{error}; retrying", flush=True)
            time.sleep(args.interval)
            continue
        failed_reads = 0
        verdict, reason = checks_verdict(required, observed, waited=waited, grace=args.grace)
        print(reason, flush=True)
        if verdict == "pass":
            return
        if verdict == "fail":
            raise Refused(f"the checks on {args.sha} did not pass: {reason}")
        if waited >= args.timeout:
            raise Refused(f"gave up after {args.timeout} seconds; {reason}")
        time.sleep(args.interval)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    if sys.version_info < (3, 11):
        parser.error("Python 3.11 or newer is required")
    commands = parser.add_subparsers(dest="command", required=True)

    version = commands.add_parser("version", help="choose the next version and say why")
    version.add_argument("--version", default="", help="the version to release; empty takes the default")
    version.set_defaults(handler=command_version)

    prepare = commands.add_parser("prepare", help="batch the changelog and move every version")
    prepare.add_argument("--version", default="", help="the version to release; empty takes the default")
    prepare.add_argument("--dry-run", action="store_true", help="work on a throwaway copy and print the diff")
    prepare.add_argument("--body-file", help="write the release pull request's body here")
    prepare.add_argument("--github-output", help="append version= and tag= here")
    prepare.set_defaults(handler=command_prepare)

    check = commands.add_parser("check", help="the release checks every pull request runs")
    check.set_defaults(handler=command_check)

    semver = commands.add_parser("semver", help="run cargo-semver-checks against the newest release")
    semver.add_argument(
        "--base", default=os.environ.get("RELEASE_BASE"),
        help="the commit the change starts from, to tell a release pull request from any other "
        "(default: $RELEASE_BASE; without one, a version above the newest tag is a release)",
    )
    semver.add_argument(
        "--release-candidate", action="store_true", default=bool(os.environ.get("RELEASE_CANDIDATE")),
        help="check HEAD as a release, against the release before it (default: set when $RELEASE_CANDIDATE is)",
    )
    semver.set_defaults(handler=command_semver)

    latest = commands.add_parser("latest", help="print the newest version in CHANGELOG.md")
    latest.set_defaults(handler=command_latest)

    is_release = commands.add_parser("is-release", help="print whether the changes since BASE add the workspace version's version file")
    is_release.add_argument("--base", required=True)
    is_release.set_defaults(handler=command_is_release)

    unbatched = commands.add_parser("unbatched", help="fail when REV's tree has unreleased fragments")
    unbatched.add_argument("--rev", default="HEAD")
    unbatched.set_defaults(handler=command_unbatched)

    tag_plan = commands.add_parser("tag-plan", help="decide whether Tag release tags SHA")
    tag_plan.add_argument("--sha", required=True)
    tag_plan.add_argument("--github-output", help="append action=, version= and tag= here")
    tag_plan.set_defaults(handler=command_tag_plan)

    required = commands.add_parser("required-checks", help="write the checks a tagged commit needs")
    required.add_argument("--repo", required=True, help="owner/name")
    required.add_argument("--branch", default="main")
    required.add_argument("--require", action="append", default=[],
                          help="an Actions job that must succeed even if no rule requires it")
    required.add_argument("--exclude", action="append", default=[], help="a configured check to ignore")
    required.add_argument("--output", required=True, help="the JSON file wait-for-checks reads")
    required.set_defaults(handler=command_required_checks)

    wait = commands.add_parser("wait-for-checks", help="wait for the required checks on SHA to pass")
    wait.add_argument("--repo", required=True, help="owner/name")
    wait.add_argument("--sha", required=True)
    wait.add_argument("--required-file", required=True, help="written by required-checks")
    wait.add_argument("--timeout", type=int, default=3 * 60 * 60, help="seconds")
    wait.add_argument("--grace", type=int, default=10 * 60, help="seconds to wait for a first check")
    wait.add_argument("--interval", type=int, default=30, help="seconds between polls")
    wait.set_defaults(handler=command_wait_for_checks)

    args = parser.parse_args()
    try:
        return args.handler(args) or 0
    except Refused as error:
        print(f"release.py {args.command}: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
