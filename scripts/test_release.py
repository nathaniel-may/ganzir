"""Tests for scripts/release.py. Run: python3 -I -m unittest discover -s scripts -p 'test_*.py'.

They work in disposable repositories with a bare `origin`, and need Git, Cargo
and changie. GitHub is a stub, so nothing here reaches a network.
"""

import contextlib
import importlib.util
import io
import json
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest
from unittest import mock

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("release", HERE / "release.py")
release = importlib.util.module_from_spec(spec)
spec.loader.exec_module(release)
Refused = release.Refused

REPO = release.REPOSITORY


def pin(version, crate="ganzir"):
    # Split, so `release.py check` does not read this file as holding a pin.
    return f'{crate} = {{ git = "https://github.com/{REPO}", tag = ' + f'"v{version}" }}\n'


def member(name, *lines):
    return "\n".join(["[package]", f'name = "{name}"', 'edition = "2024"', *lines]) + "\n"


# A small Ganzir: the files `.changie.yaml` names, and an unpublished example.
FILES = {
    ".gitignore": "/target\n",
    ".changie.yaml": (HERE.parent / ".changie.yaml").read_text(),
    ".changes/header.md": "# Changelog\n\n## [Unreleased]\n",
    ".changes/v0.4.0.md": "## [0.4.0]\n\n### Upgrade from v0.3.0\n\n1. Replace `" + pin("0.3.0").strip() + "`.\n",
    ".changes/unreleased/.gitkeep": "",
    "README.md": pin("0.4.0") + pin("0.4.0", "ganzir-test"),
    "Cargo.toml": '[workspace]\nresolver = "3"\nmembers = ["crates/*", "examples/*"]\n\n'
                  '[workspace.package]\nversion = "0.4.0"\n\n'
                  '[workspace.dependencies]\nganzir = { path = "crates/ganzir", version = "0.4.0" }\n',
    "crates/ganzir/Cargo.toml": member("ganzir", "version.workspace = true"),
    "crates/ganzir/src/lib.rs": "",
    "crates/ganzir-requests/Cargo.toml":
        member("ganzir-requests", "version.workspace = true", "[dependencies]", "ganzir.workspace = true"),
    "crates/ganzir-requests/src/lib.rs": "//! " + pin("0.4.0", "ganzir-requests"),
    "crates/ganzir-test/Cargo.toml": member("ganzir-test", "version.workspace = true"),
    "crates/ganzir-test/src/lib.rs": "//! " + pin("0.4.0", "ganzir-test"),
    "examples/quickstart/Cargo.toml": member("quickstart", 'version = "0.0.0"', "publish = false"),
    "examples/quickstart/src/lib.rs": "",
}
FILES["CHANGELOG.md"] = FILES[".changes/header.md"] + "\n" + FILES[".changes/v0.4.0.md"]


class Repository(unittest.TestCase):
    """A clone at `main` with v0.4.0 tagged, and its bare origin."""

    @classmethod
    def setUpClass(cls):
        template = tempfile.TemporaryDirectory()
        cls.addClassCleanup(template.cleanup)
        cls.template = Path(template.name)
        root = cls.template / "work"
        for name, text in FILES.items():
            (root / name).parent.mkdir(parents=True, exist_ok=True)
            (root / name).write_text(text)
        release.run(["cargo", "generate-lockfile"], cwd=root)
        release.git(root, "init", "--quiet", "--initial-branch", "main")
        for key, value in (("user.name", "Test"), ("user.email", "test@invalid"), ("commit.gpgsign", "false")):
            release.git(root, "config", key, value)
        release.git(root, "add", "--all")
        release.git(root, "commit", "--quiet", "--message", "Release v0.4.0")
        release.git(root, "tag", "--annotate", "--message", "v0.4.0", "v0.4.0")
        release.git(root, "init", "--quiet", "--bare", "../origin.git")
        release.git(root, "remote", "add", "origin", "../origin.git")
        release.git(root, "push", "--quiet", "origin", "main", "v0.4.0")

    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        shutil.copytree(self.template, scratch.name, dirs_exist_ok=True)
        self.root = Path(scratch.name).resolve() / "work"

    def git(self, *args):
        return release.git(self.root, *args)

    def write(self, name, text):
        (self.root / name).parent.mkdir(parents=True, exist_ok=True)
        (self.root / name).write_text(text)

    def edit(self, name, old, new):
        text = (self.root / name).read_text()
        self.assertIn(old, text)
        self.write(name, text.replace(old, new))

    def fragment(self, kind="Fixed", name="one"):
        self.write(f".changes/unreleased/{name}.yaml", f"kind: {kind}\nbody: {name}\ntime: 2026-12-15T00:00:00Z\n")

    def commit(self, message="change", push=False):
        self.git("add", "--all")
        self.git("commit", "--quiet", "--message", message)
        if push:
            self.git("push", "--quiet", "origin", "HEAD:main")
        return self.git("rev-parse", "HEAD")

    def prepare(self, version):
        output = io.StringIO()
        with contextlib.redirect_stdout(output):
            release.prepare(self.root, version)
        return output.getvalue()


class Prepare(Repository):
    def test_writes_the_release_and_nothing_else(self):
        self.fragment("Added")
        head = self.commit(push=True)
        remote = self.git("ls-remote", "origin")
        output = self.prepare("0.4.1")
        self.assertIn("Prepared v0.4.1 after v0.4.0. The fragments suggest v0.4.1.", output)
        self.assertIn(str(self.root / ".changes/v0.4.1.md"), output)
        self.assertNotIn("WARNING", output)
        self.assertEqual((self.git("rev-parse", "HEAD"), self.git("ls-remote", "origin")), (head, remote))

        read = {name: (self.root / name).read_text() for name in [*FILES, "Cargo.lock"] if (self.root / name).exists()}
        for name in ("README.md", "crates/ganzir-requests/src/lib.rs", "crates/ganzir-test/src/lib.rs"):
            self.assertEqual(read[name], FILES[name].replace("v0.4.0", "v0.4.1"))
        self.assertEqual(read["Cargo.toml"], FILES["Cargo.toml"].replace("0.4.0", "0.4.1"))
        self.assertEqual(read["Cargo.lock"].count('version = "0.4.1"'), 3)
        self.assertEqual(read["examples/quickstart/Cargo.toml"], FILES["examples/quickstart/Cargo.toml"])
        # Released notes keep the pins they were written with.
        self.assertEqual(read[".changes/v0.4.0.md"], FILES[".changes/v0.4.0.md"])
        self.assertTrue(read["CHANGELOG.md"].endswith("## [0.4.1]\n\n### Added\n\n- one\n\n" + FILES[".changes/v0.4.0.md"]))
        self.assertFalse(release.has_fragments(self.root))

    def test_a_lower_bump_than_suggested_warns(self):
        self.fragment("Breaking changes")
        self.commit(push=True)
        self.assertIn("WARNING: v0.4.1 is a lower bump than the suggested v0.5.0", self.prepare("0.4.1"))

    def refuses(self, version, message):
        before = self.git("status", "--porcelain")
        with self.assertRaisesRegex(Refused, message):
            self.prepare(version)
        self.assertEqual(self.git("status", "--porcelain"), before)

    def test_refuses_a_bad_version(self):
        self.fragment()
        self.commit(push=True)
        self.refuses("0.5", "not a version like 0.5.0")
        self.refuses("0.5.0-rc.1", "not a version like 0.5.0")
        self.refuses("0.4.0", "tag v0.4.0 already exists")
        self.refuses("0.3.9", "not above the latest release 0.4.0")

    def test_refuses_an_empty_fragment_set(self):
        self.refuses("0.5.0", "has no fragments")

    def test_refuses_a_dirty_tree(self):
        self.fragment()
        self.refuses("0.5.0", "not clean")

    def test_refuses_a_head_behind_the_fetched_main(self):
        start = self.git("rev-parse", "HEAD")
        self.fragment()
        self.commit(push=True)
        self.git("reset", "--quiet", "--hard", start)
        self.git("update-ref", "refs/remotes/origin/main", start)
        self.refuses("0.5.0", "not the tip of main")

    def test_refuses_without_a_baseline(self):
        self.git("push", "--quiet", "origin", ":v0.4.0")
        self.git("tag", "--delete", "v0.4.0")
        self.refuses("0.5.0", r"no v\* release tag")

    def test_refuses_while_the_previous_release_is_unpublished(self):
        self.fragment()
        self.commit(push=True)
        self.prepare("0.5.0")
        self.commit("Release v0.5.0")
        self.fragment(name="two")
        self.commit(push=True)
        self.refuses("0.6.0", "finish v0.5.0 first")
        self.git("tag", "v0.5.0")  # A tag that was never pushed published nothing.
        self.refuses("0.6.0", "finish v0.5.0 first")

    def test_refuses_when_main_is_below_a_published_tag(self):
        self.git("push", "--quiet", "origin", "v0.4.0:refs/tags/v0.5.0")
        self.refuses("0.6.0", "0.4.0 is below the newest release tag v0.5.0")


class Check(Repository):
    def fails(self, message):
        with self.assertRaisesRegex(Refused, message):
            release.check(self.root)

    def test_passes_with_an_unpublished_example_at_its_own_version(self):
        self.fragment()
        self.assertEqual(release.check(self.root), (0, 4, 0))

    def test_a_stale_pin_fails_wherever_it_is(self):
        self.edit("README.md", pin("0.4.0", "ganzir-test"), pin("0.3.0", "ganzir-test"))
        self.write("docs/guide.md", "\n" + pin("0.2.0"))
        spellings = (pin("0.1.1").replace(" = ", "\t=\t"), pin("0.1.2").replace("tag", '"tag"'), "cargo add --tag" + "  v0.1.3\n")
        spellings += (pin("0.1.4").replace(", tag", ",tag"), "x = {tag" + ' = "v0.1.5"}\n', "tag" + ' = "v0.1.6"\n')
        self.write("docs/other.md", "".join(spellings))
        self.fails(r"README\.md:2:.*v0\.3\.0.*\n- docs/guide\.md:2:.*v0\.2\.0.*"
                   + "".join(rf"\n- docs/other\.md:{line}:.*v0\.1\.{line}.*" for line in range(1, 7)))

    def test_a_version_under_another_key_is_not_a_pin(self):
        for key in ("image_tag", "image-tag", '"image_tag"', "2tag"):
            with self.subTest(key):
                self.write("docs/other.md", key + ' = "v1.2.3"\n')
                release.check(self.root)

    def test_a_path_dependency_at_another_version_fails(self):
        self.edit("Cargo.toml", 'ganzir", version = "0.4.0"', 'ganzir", version = "0.4"')
        self.fails("Cargo.toml: ganzir has version 0.4, not 0.4.0")

    def test_a_members_own_path_dependency_at_another_version_fails(self):
        self.edit("crates/ganzir-requests/Cargo.toml", "ganzir.workspace = true", 'ganzir = { path = "../ganzir", version = "0.4" }')
        self.fails(r"crates/ganzir-requests/Cargo.toml: ganzir has version \^0.4, not 0.4.0")

    def test_a_published_member_with_a_literal_version_fails(self):
        self.edit("crates/ganzir-test/Cargo.toml", "version.workspace = true", 'version = "0.4.0"')
        self.fails("published crate ganzir-test must use `version.workspace = true`")

    def test_a_stale_lockfile_fails(self):
        self.edit("Cargo.lock", 'name = "ganzir-test"\nversion = "0.4.0"', 'name = "ganzir-test"\nversion = "0.3.0"')
        self.fails("Cargo.lock is out of date")

    def test_a_version_without_notes_fails(self):
        self.write(".changes/v0.5.0.md", "## [0.5.0]\n")
        self.fails(r"newest notes are .changes/v0.5.0.md, but the workspace version is 0.4.0")

    def test_a_hand_edited_changelog_fails(self):
        self.edit("CHANGELOG.md", "Replace", "Swap")
        self.fails("CHANGELOG.md is not")

    def test_a_malformed_fragment_fails(self):
        self.fragment("Improved")
        self.fails("do not batch")

    def test_a_fragment_changie_would_ignore_fails(self):
        self.write(".changes/unreleased/one.yml", "kind: Fixed\n")
        self.fails("one.yml must end in .yaml")

    def test_a_missing_final_newline_fails(self):
        self.write(".changes/unreleased/one.yaml", "kind: Fixed\nbody: one\ntime: 2026-12-15T00:00:00Z")
        self.fails("one.yaml must end with exactly one newline")


class Semver(Repository):
    """The baseline and release type. Below 1.0, type `major` allows a breaking change and `minor` does not."""

    def plan(self, base="HEAD"):
        baseline, kind = release.semver_plan(self.root, base)
        return release.show(baseline), kind

    def command(self):
        with contextlib.redirect_stdout(io.StringIO()):
            return release.semver_command(self.root, "HEAD")[1]

    def test_ordinary_changes_follow_the_fragments(self):
        self.assertEqual(self.plan(), ("0.4.0", "minor"))
        self.fragment("Fixed")
        self.assertEqual(self.plan(), ("0.4.0", "minor"))
        self.fragment("Breaking changes", "two")
        self.assertEqual(self.plan(), ("0.4.0", "major"))

    def test_a_release_candidate_follows_its_own_bump(self):
        self.fragment("Breaking changes")
        self.commit(push=True)
        for version, kind in (("0.4.1", "minor"), ("0.5.0", "major")):
            with self.subTest(version):
                self.prepare(version)
                self.assertEqual(self.plan(), ("0.4.0", kind))
                self.git("reset", "--quiet", "--hard")
                self.git("clean", "--quiet", "--force", "-d", ".changes")

    def test_a_tagged_candidate_is_never_its_own_baseline(self):
        self.fragment()
        self.commit(push=True)
        self.prepare("0.5.0")
        self.commit("Release v0.5.0")
        self.git("tag", "v0.5.0")
        self.assertEqual(self.plan("HEAD^1"), ("0.4.0", "major"))
        # The next ordinary change compares with it.
        self.assertEqual(self.plan("HEAD"), ("0.5.0", "minor"))

    def test_changes_after_an_unpublished_release_are_not_a_candidate(self):
        self.fragment()
        self.commit(push=True)
        self.prepare("0.4.1")
        self.commit("Release v0.4.1")
        self.fragment(name="two")
        self.assertEqual(self.plan(), ("0.4.0", "minor"))
        self.fragment("Breaking changes", "three")
        self.assertEqual(self.plan(), ("0.4.0", "major"))

    def test_a_candidate_with_fragments_is_refused(self):
        self.fragment()
        self.commit(push=True)
        self.prepare("0.5.0")
        self.fragment(name="late")
        with self.assertRaisesRegex(Refused, "prepare it again from the tip of main"):
            self.plan()

    def test_a_crate_new_since_the_baseline_is_left_out(self):
        self.edit("crates/ganzir/Cargo.toml", 'name = "ganzir"', "name='ganzir'")
        self.commit()
        self.git("tag", "--force", "v0.4.0")
        self.assertNotIn("--exclude", self.command())
        self.write("crates/ganzir-new/Cargo.toml", member("ganzir-new", "version.workspace = true"))
        self.write("crates/ganzir-new/src/lib.rs", "")
        release.run(["cargo", "update", "--workspace"], cwd=self.root)
        self.assertEqual(self.command()[-2:], ["--exclude", "ganzir-new"])

    def remove(self, path):
        shutil.rmtree(self.root / path)
        release.run(["cargo", "update", "--workspace"], cwd=self.root)

    def test_removing_a_published_crate_needs_a_breaking_bump(self):
        self.remove("crates/ganzir-test")
        self.fragment("Removed")
        with self.assertRaisesRegex(Refused, "^published in v0.4.0 but not any more: ganzir-test.*add a Breaking changes fragment, or prepare"):
            self.command()
        self.fragment("Breaking changes", "two")
        self.assertEqual(self.command()[-2:], ["--release-type", "major"])

    def test_unpublishing_a_crate_needs_a_breaking_bump(self):
        self.edit("crates/ganzir-test/Cargo.toml", "version.workspace = true", "version.workspace = true\npublish = false")
        with self.assertRaisesRegex(Refused, "^published in v0.4.0 but not any more: ganzir-test"):
            self.command()

    def test_removing_an_unpublished_example_needs_no_bump(self):
        # One that says so itself, and one that inherits it.
        self.edit("Cargo.toml", "[workspace.package]\n", "[workspace.package]\npublish = false\n")
        self.write("examples/second/Cargo.toml", member("second", 'version = "0.0.0"', "publish.workspace = true"))
        self.write("examples/second/src/lib.rs", "")
        self.commit()
        self.git("tag", "--force", "v0.4.0")
        self.edit("Cargo.toml", ', "examples/*"', "")
        self.remove("examples")
        self.assertEqual(self.command()[-2:], ["--release-type", "minor"])

    def test_release_types_from_one_point_zero_on(self):
        types = [release.release_type((1, 2, 3), target) for target in ((1, 2, 4), (1, 3, 0), (2, 0, 0))]
        self.assertEqual(types, ["patch", "minor", "major"])
        self.assertEqual(release.release_type((0, 9, 0), (1, 0, 0)), "major")

    def test_a_version_below_the_newest_tag_is_refused(self):
        # As after reverting a release that was already tagged.
        self.git("tag", "v0.5.0")
        with self.assertRaisesRegex(Refused, "0.4.0 is below the newest release tag v0.5.0.*finish publishing v0.5.0 or prepare a higher"):
            self.plan()


class Publish(Repository):
    """Publish release against a stubbed GitHub, with release pull request 1 merged as `self.sha`."""

    def setUp(self):
        super().setUp()
        self.pulls, self.ci, self.releases, self.failing, self.public = {}, {}, [], False, True
        for patch in (mock.patch.object(release, "gh", self.gh),
                      mock.patch.object(release, "has_public_release", lambda tag: self.public),
                      contextlib.redirect_stdout(io.StringIO())):
            patch.__enter__()
            self.addCleanup(patch.__exit__, None, None, None)
        self.fragment()
        self.commit(push=True)
        self.sha = self.merge(1, self.release_changes)

    def gh(self, *args, stdin=None):
        if args[:2] == ("release", "create"):
            if self.failing:
                raise Refused("GitHub is down")
            self.releases.append({"tag_name": args[2], "draft": False, "notes": stdin})
            return ""
        path = args[-1]
        if found := re.fullmatch(rf"repos/{REPO}/pulls/(\d+)", path):
            return json.dumps(self.pulls[int(found[1])])
        if found := re.search(r"/ci\.yml/runs\?head_sha=(\w+)&event=push&branch=main", path):
            return json.dumps({"workflow_runs": [self.ci[found[1]]] if found[1] in self.ci else []})
        self.assertIn(f"repos/{REPO}/releases?", path)
        return json.dumps([self.releases])

    def release_changes(self):
        release.prepare(self.root, "0.5.0")
        self.commit("Release v0.5.0")

    def merge(self, number, change, method="merge", start="main"):
        """Make `change` on a branch from `start`, merge it into main as GitHub would, and pass its CI."""
        self.git("switch", "--quiet", "--create", f"pull-{number}", start)
        change()
        if method == "rebase":
            # GitHub always changes the committer, so the original commits stay off main.
            self.git("-c", "user.name=GitHub", "rebase", "--quiet", "--force-rebase", "main")
        self.git("switch", "--quiet", "main")
        if method == "rebase":
            self.git("merge", "--quiet", "--ff-only", f"pull-{number}")
        elif method == "squash":
            self.git("merge", "--quiet", "--squash", f"pull-{number}")
            self.commit(f"Squash #{number}")
        else:
            self.git("merge", "--quiet", "--no-ff", "--message", f"Merge #{number}", f"pull-{number}")
        self.git("push", "--quiet", "origin", "main")
        sha = self.git("rev-parse", "HEAD")
        self.pulls[number] = {"merged": True, "base": {"ref": "main"}, "merge_commit_sha": sha}
        self.ci[sha] = {"status": "completed", "conclusion": "success", "html_url": f"run-{sha}"}
        return sha

    def select(self, number=1):
        return release.select(self.root, REPO, number)

    def publish(self, sha=None):
        release.publish(self.root, REPO, sha or self.sha)

    def tag(self, commit):
        self.git("tag", "--annotate", "--message", "v0.5.0", "v0.5.0", commit)
        self.git("push", "--quiet", "origin", "v0.5.0")

    def refuses(self, message, number=1):
        with self.assertRaisesRegex(Refused, message):
            self.select(number)

    def ordinary_change(self):
        self.fragment(name="later")
        self.commit("Later change")

    def test_publishes_the_release_while_main_moves_on(self):
        def change():
            self.edit("Cargo.toml", 'version = "0.5.0"\n\n', "version = '0.5.0'\n\n")  # The same version, respelled.
            self.ordinary_change()

        later = self.merge(2, change)
        self.ci[later]["conclusion"] = "failure"  # Evidence for another commit must not matter.
        self.assertEqual(self.select(), self.sha)
        self.publish()
        self.assertEqual(release.remote_tag(self.root, "v0.5.0"), self.sha)
        self.assertEqual(self.git("cat-file", "-t", "v0.5.0"), "tag")
        self.assertEqual(self.releases, [{"tag_name": "v0.5.0", "draft": False, "notes": "## [0.5.0]\n\n### Fixed\n\n- one\n"}])
        # The later change stays unreleased, and its own checks pass.
        self.assertTrue(release.has_fragments(self.root))
        self.assertEqual(release.check(self.root), (0, 5, 0))
        self.assertEqual(release.semver_plan(self.root, "HEAD^1"), ((0, 5, 0), "minor"))

    def merge_again(self, change, method):
        """Replace pull request 1 with `change`, merged by `method`."""
        self.git("reset", "--quiet", "--hard", f"{self.sha}^1")
        self.git("push", "--quiet", "--force", "origin", "main")
        self.git("branch", "--delete", "--force", "pull-1")
        self.sha = self.merge(1, change, method)

    def two_commits(self):
        self.release_changes()
        self.write("notes.txt", "reviewed\n")
        self.commit("Review")

    def test_selects_a_release_whose_merge_is_one_commit(self):
        for method, change in (("merge", self.two_commits), ("squash", self.two_commits), ("rebase", self.release_changes)):
            with self.subTest(method):
                self.merge_again(change, method)
                self.assertEqual(self.select(), self.sha)

    def test_refuses_a_release_rebased_as_several_commits(self):
        self.merge_again(self.two_commits, "rebase")
        self.refuses("rebase-merged with several commits: v0.5.0 has no tag yet, so revert .* with a merge commit")
        self.tag(self.sha)
        self.refuses("rebase-merged with several commits: v0.5.0 is already tagged, so don't revert.*"
                     f"`git fetch https://github.com/{REPO} refs/tags/v0.5.0 && git show FETCH_HEAD:.changes/v0.5.0.md "
                     f"> /tmp/v0.5.0.md && gh release create v0.5.0 --repo github.com/{REPO} ")

    def test_refuses_an_ordinary_pull_request_merged_before_publication(self):
        # One from before the release, whose merge commit has the release's version, and one from after it.
        self.merge(2, self.ordinary_change, start=f"{self.sha}^1")
        self.refuses("#2 is not the release's pull request: give the number of the one that prepared v0.5.0", 2)
        self.merge(3, lambda: self.write("new.txt", "x") or self.commit())
        self.refuses("#3 is not the release's pull request", 3)

    def test_refuses_a_follow_up_branched_from_a_squashed_release(self):
        self.merge_again(self.two_commits, "squash")
        self.merge(2, lambda: self.write("new.txt", "x") or self.commit(), "squash", start="pull-1")
        self.refuses("#2 is not the release's pull request", 2)
        self.assertEqual(self.select(), self.sha)

    def test_refuses_a_target_that_is_not_merged_into_main(self):
        self.pulls[1]["merged"] = False
        self.refuses("not merged into main")
        self.pulls[1].update(merged=True, base={"ref": "other"})
        self.refuses("not merged into main")
        self.pulls[1]["base"] = {"ref": "main"}
        # Off main at the selection, or rewound during the rehearsal.
        self.git("push", "--quiet", "--force", "origin", f"{self.sha}^1:main")
        self.refuses("is not on this repository's main")
        self.git("update-ref", "refs/remotes/origin/main", self.sha)  # As the checkout before the rewind had it.
        with self.assertRaisesRegex(Refused, "is not on this repository's main"):
            self.publish()
        self.assertIsNone(release.remote_tag(self.root, "v0.5.0"))

    def test_refuses_an_obsolete_candidate(self):
        def revert():
            self.git("revert", "--no-edit", "--mainline", "1", self.sha)

        self.merge(2, revert)
        self.refuses("obsolete")
        # Also when the revert came after the selection, during the rehearsal.
        with self.assertRaisesRegex(Refused, "obsolete"):
            self.publish()
        self.assertIsNone(release.remote_tag(self.root, "v0.5.0"))
        # The same version prepared again takes its place.
        again = self.merge(3, self.release_changes)
        self.refuses("obsolete")
        self.assertEqual(self.select(3), again)

    def test_refuses_fragments_the_release_left_behind(self):
        def release_with_fragment():
            release.prepare(self.root, "0.6.0")
            self.fragment(name="late")
            self.commit()

        self.publish()
        self.merge(2, self.ordinary_change)
        self.merge(3, release_with_fragment)
        self.refuses("has unreleased fragments", 3)

    def test_needs_successful_ci_on_the_exact_commit(self):
        run = self.ci[self.sha]
        run["conclusion"] = "failure"
        self.refuses("CI ended with failure.* v0.5.0 has no tag yet, so revert")
        run.update(status="in_progress", conclusion=None)
        self.refuses("CI is still running")
        del self.ci[self.sha]
        self.refuses("CI has no run")
        self.tag(self.sha)
        self.refuses("CI has no run.* v0.5.0 is already tagged, so don't revert its pull request: finish publishing it, or prepare")

    def test_a_retry_after_the_tag_creates_only_the_release(self):
        self.failing = True
        with self.assertRaisesRegex(Refused, "GitHub is down\nRun Publish release again.* create it by hand with .*gh release create v0.5.0 "):
            self.publish()
        before = self.git("ls-remote", "origin")
        self.public = False
        with self.assertRaisesRegex(Refused, "v0.5.0 is tagged but has no GitHub Release"):
            release.prepare(self.root, "0.6.0")
        self.failing = False
        self.assertEqual(self.select(), self.sha)
        self.publish()
        self.assertEqual(self.git("ls-remote", "origin"), before)
        self.assertEqual(len(self.releases), 1)

    def test_a_retry_after_publication_changes_nothing(self):
        self.publish()
        before = (self.git("ls-remote", "origin"), list(self.releases))
        self.assertEqual(self.select(), self.sha)
        self.publish()
        self.assertEqual((self.git("ls-remote", "origin"), self.releases), before)

    def test_a_tag_on_another_commit_stops(self):
        other = self.git("rev-parse", f"{self.sha}^1")
        self.tag(other)
        self.refuses(f"v0.5.0 already points at {other}")
        with self.assertRaisesRegex(Refused, f"v0.5.0 already points at {other}"):
            self.publish()
        self.assertEqual(self.releases, [])

    def test_a_draft_stops_before_tagging(self):
        self.releases = [{"tag_name": "v0.5.0", "draft": True}]
        with self.assertRaisesRegex(Refused, "delete the draft"):
            self.publish()
        self.assertEqual(self.releases, [{"tag_name": "v0.5.0", "draft": True}])
        self.assertIsNone(release.remote_tag(self.root, "v0.5.0"))


if __name__ == "__main__":
    unittest.main()
