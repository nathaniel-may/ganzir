"""Unit tests for scripts/release.py. Run: python3 -I -m unittest discover -s scripts -p 'test_*.py'."""

import json
import subprocess
from pathlib import Path
import tempfile
import unittest
from unittest import mock

import release
from release import Refused

ROOT = Path(__file__).resolve().parents[1]
LEVELS = {"Breaking changes": "minor", "Upgrade": "patch", "Added": "patch", "Fixed": "patch"}
FRAGMENTS = [("a-breaking.yaml", "Breaking changes"), ("b-upgrade.yaml", "Upgrade"), ("c-added.yaml", "Added")]
TAGS = ["v0.1.0", "v0.2.0", "v0.3.0", "v0.4.0"]
# Built in two parts so this file holds no pin for the agreement check to find.
REPOSITORY = 'git = "https://github.com/nathaniel-may/ganzir", tag = "'
PIN_FIND = r'(git = "https://github\.com/nathaniel-may/ganzir", tag = ")v[0-9]+\.[0-9]+\.[0-9]+(")'


def choose(requested=None, *, found=FRAGMENTS, tags=TAGS, latest=(0, 4, 0), default=(0, 5, 0)):
    return release.choose_version(
        requested=requested, default=default, latest=latest, tags=tags, found=found, levels=LEVELS,
    )


class VersionRule(unittest.TestCase):
    def test_default_comes_from_the_fragments(self):
        choice = choose()
        self.assertEqual(choice.version, (0, 5, 0))
        self.assertEqual(choice.previous, (0, 4, 0))
        self.assertIn("default", choice.how)
        self.assertIsNone(choice.note)

    def test_a_higher_typed_version_wins_without_a_note(self):
        choice = choose("1.0.0")
        self.assertEqual(choice.version, (1, 0, 0))
        self.assertIn("typed", choice.how)
        self.assertIsNone(choice.note)

    def test_a_lower_typed_version_wins_with_a_note_naming_the_fragments(self):
        choice = choose("v0.4.1")
        self.assertEqual(choice.version, (0, 4, 1))
        self.assertIn("v0.4.1 is a patch release", choice.note)
        self.assertIn("v0.5.0", choice.note)
        self.assertIn("`a-breaking.yaml` (Breaking changes)", choice.note)
        self.assertNotIn("c-added.yaml", choice.note)

    def test_an_equal_version_is_refused(self):
        with self.assertRaisesRegex(Refused, "tag v0.4.0 already exists"):
            choose("0.4.0")

    def test_a_lower_version_is_refused(self):
        with self.assertRaisesRegex(Refused, "not above the newest tag v0.4.0"):
            choose("0.3.5")

    def test_an_existing_tag_is_refused(self):
        with self.assertRaisesRegex(Refused, "tag v0.3.0 already exists"):
            choose("0.3.0")

    def test_no_fragments_is_refused(self):
        with self.assertRaisesRegex(Refused, "no fragments"):
            choose(found=[])

    def test_an_untagged_changelog_version_is_refused(self):
        with self.assertRaisesRegex(Refused, "newest changelog version is v0.5.0 but the newest tag is v0.4.0"):
            choose(latest=(0, 5, 0), default=(0, 5, 1))

    def test_tags_compare_as_versions_not_text(self):
        choice = choose(tags=["v0.9.0", "v0.10.0", "not-a-release"], latest=(0, 10, 0), default=(0, 10, 1))
        self.assertEqual(choice.previous, (0, 10, 0))

    def test_an_unknown_kind_is_refused(self):
        with self.assertRaisesRegex(Refused, "unknown kind 'Mystery'"):
            choose(found=[("x.yaml", "Mystery")])

    def test_a_malformed_version_is_refused(self):
        with self.assertRaisesRegex(Refused, "not a version"):
            choose("0.5")


class UpgradeEdit(unittest.TestCase):
    SECTION = (
        "## [0.5.0]\n\n### Breaking changes\n\n- Something.\n\n"
        "### Upgrade\n\n1. First step.\n1. Second step,\n   which wraps.\n1. Third step.\n\n"
        "### Added\n\n1. Not an upgrade step.\n"
    )

    def test_renames_and_numbers_the_steps(self):
        edited = release.edit_upgrade(self.SECTION, "v0.4.0")
        self.assertIn("### Upgrade from v0.4.0\n\n1. First step.\n2. Second step,\n   which wraps.\n3. Third step.\n", edited)
        self.assertIn("### Added\n\n1. Not an upgrade step.\n", edited)
        self.assertNotIn("### Upgrade\n", edited)

    def test_without_an_upgrade_section_nothing_changes(self):
        text = "## [0.4.1]\n\n### Fixed\n\n- A fix.\n"
        self.assertEqual(release.edit_upgrade(text, "v0.4.0"), text)

    def test_two_upgrade_sections_are_refused(self):
        with self.assertRaises(Refused):
            release.edit_upgrade("### Upgrade\n\n1. a\n\n### Upgrade\n\n1. b\n", "v0.4.0")

    def test_one_final_newline(self):
        self.assertEqual(release.one_final_newline("text\n\n\n"), "text\n")
        self.assertEqual(release.one_final_newline("text"), "text\n")


class Agreement(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.root = Path(self.directory.name)
        self.entries = [{"path": "README.md", "find": PIN_FIND, "replace": "${1}{{.Version}}${2}"}]

    def tearDown(self):
        self.directory.cleanup()

    def write(self, name, text):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
        return name

    def problems(self, *files):
        return release.pin_problems(self.root, (0, 4, 0), self.entries, list(files))

    def test_listed_pins_at_the_version_pass(self):
        readme = self.write("README.md", f"ganzir = {{ {REPOSITORY}v0.4.0\" }}\n")
        self.assertEqual(self.problems(readme), [])

    def test_a_listed_pin_at_another_version_fails(self):
        readme = self.write("README.md", f"ganzir = {{ {REPOSITORY}v0.3.0\" }}\n")
        [problem] = self.problems(readme)
        self.assertIn("README.md:1:", problem)
        self.assertIn("v0.4.0", problem)

    def test_a_stray_pin_fails(self):
        readme = self.write("README.md", f"ganzir = {{ {REPOSITORY}v0.4.0\" }}\n")
        stray = self.write("docs/guide.md", f"\nganzir = {{ {REPOSITORY}v0.4.0\" }}\n")
        [problem] = self.problems(readme, stray)
        self.assertIn("docs/guide.md:2:", problem)
        self.assertIn("not in .changie.yaml's replacements", problem)

    def test_the_changelog_may_quote_old_pins(self):
        readme = self.write("README.md", f"ganzir = {{ {REPOSITORY}v0.4.0\" }}\n")
        history = self.write("CHANGELOG.md", f"ganzir = {{ {REPOSITORY}v0.1.0\" }}\n")
        version_file = self.write(".changes/v0.1.0.md", f"ganzir = {{ {REPOSITORY}v0.1.0\" }}\n")
        self.assertEqual(self.problems(readme, history, version_file), [])

    def test_a_replacement_that_matches_nothing_fails(self):
        readme = self.write("README.md", "No pins here.\n")
        [problem] = self.problems(readme)
        self.assertIn("matches nothing", problem)

    def test_a_replacement_path_that_matches_no_file_fails(self):
        self.entries[0]["path"] = "MISSING.md"
        [problem] = self.problems()
        self.assertIn("matches no file", problem)

    def test_workspace_versions(self):
        self.write("Cargo.toml", (
            '[workspace]\nmembers = ["crates/a"]\n\n[workspace.package]\nversion = "0.4.0"\n\n'
            '[workspace.dependencies]\na = { path = "crates/a", version = "0.3.0" }\n'
        ))
        self.write("crates/a/Cargo.toml", '[package]\nname = "a"\nversion.workspace = true\n')
        self.write("Cargo.lock", 'version = 4\n\n[[package]]\nname = "a"\nversion = "0.3.0"\n')
        problems = release.workspace_problems(self.root, (0, 4, 0))
        self.assertEqual(len(problems), 2, problems)
        self.assertIn("a has version 0.3.0", problems[0])
        self.assertIn("Cargo.lock: a is 0.3.0", problems[1])


class Repository(unittest.TestCase):
    """The repository's own configuration."""

    def test_every_kind_has_an_auto_level(self):
        levels = release.auto_levels((ROOT / release.CONFIG).read_text())
        self.assertEqual(levels["Breaking changes"], "minor")
        self.assertEqual({level for kind, level in levels.items() if kind != "Breaking changes"}, {"patch"})

    def test_the_replacements_parse(self):
        entries = release.replacements((ROOT / release.CONFIG).read_text())
        self.assertIn("Cargo.toml", {entry["path"] for entry in entries})

    def test_a_multi_line_replacement_is_refused(self):
        with self.assertRaisesRegex(Refused, "one line"):
            release.replacements("replacements:\n  - path: README.md\n    find: x\n    replace: y\n")


class Templates(unittest.TestCase):
    def test_render_and_expand(self):
        template = release.render("${1}{{.Version}}/{{ .VersionNoPrefix }}${2}$$", (0, 5, 0))
        self.assertEqual(template, "${1}v0.5.0/0.5.0${2}$$")
        match = release.re.search(r"(a)(b)", "ab")
        self.assertEqual(release.expand(template, match), "av0.5.0/0.5.0b$")

    def test_an_unknown_field_is_refused(self):
        with self.assertRaises(Refused):
            release.render("{{.Date}}", (0, 5, 0))


class Endings(unittest.TestCase):
    def test_each_file_ends_with_one_newline(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            changes = root / ".changes" / "unreleased"
            changes.mkdir(parents=True)
            (changes / ".gitkeep").write_text("")
            (changes / "good.yaml").write_text("kind: Added\n")
            (changes / "none.yaml").write_text("kind: Added")
            (root / ".changes" / "v0.1.0.md").write_text("## [0.1.0]\n\n")
            problems = release.ending_problems(root)
        self.assertEqual(sorted(problem.split()[0] for problem in problems),
                         [".changes/unreleased/none.yaml", ".changes/v0.1.0.md"])


class Semver(unittest.TestCase):
    def test_a_release_derives_its_type_from_the_version(self):
        self.assertIsNone(release.semver_release_type((0, 5, 0), (0, 4, 0), "patch", releasing=True))

    def test_an_unreleased_change_takes_its_type_from_the_fragments(self):
        self.assertEqual(release.semver_release_type((0, 4, 0), (0, 4, 0), "minor", releasing=False), "major")
        self.assertEqual(release.semver_release_type((0, 4, 0), (0, 4, 0), "patch", releasing=False), "minor")
        self.assertEqual(release.semver_release_type((0, 4, 0), (0, 4, 0), None, releasing=False), "minor")
        self.assertEqual(release.semver_release_type((1, 2, 0), (1, 2, 0), "minor", releasing=False), "minor")
        # On a merged release that is not tagged yet.
        self.assertEqual(release.semver_release_type((0, 5, 0), (0, 4, 0), None, releasing=False), "minor")

    def test_a_version_below_the_tag_is_refused(self):
        with self.assertRaises(Refused):
            release.semver_release_type((0, 3, 0), (0, 4, 0), None, releasing=False)


class SemverCommand(unittest.TestCase):
    """A repository with v0.4.0 tagged, a merged v0.5.0 release commit, and a later change."""

    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.root = Path(self.directory.name)
        self.git("init", "--quiet")
        (self.root / release.CONFIG).write_text('kinds:\n  - label: Fixed\n    auto: patch\n  - label: Breaking changes\n    auto: minor\n')
        (self.root / ".changes/unreleased").mkdir(parents=True)
        (self.root / ".changes/unreleased/.gitkeep").write_text("")
        self.commit("v0.4.0", version="0.4.0")
        self.git("tag", "v0.4.0")
        self.tagged = self.git("rev-parse", "HEAD")
        (self.root / ".changes/v0.5.0.md").write_text("## v0.5.0\n")
        self.release_commit = self.commit("Release v0.5.0", version="0.5.0")
        # An ordinary change with a Fixed fragment, but its API break has no Breaking changes fragment.
        (self.root / ".changes/unreleased/Fixed-1.yaml").write_text("kind: Fixed\nbody: a fix\n")
        self.commit("A breaking change without a Breaking changes fragment", version="0.5.0")

    def tearDown(self):
        self.directory.cleanup()

    def git(self, *args):
        return subprocess.run(
            ["git", "-C", str(self.root), "-c", "user.name=t", "-c", "user.email=t@example.com",
             "-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false", *args],
            check=True, capture_output=True, text=True,
        ).stdout.strip()

    def commit(self, message, version):
        (self.root / "Cargo.toml").write_text(f'[workspace.package]\nversion = "{version}"\n')
        self.git("add", ".")
        self.git("commit", "--quiet", "-m", message)
        return self.git("rev-parse", "HEAD")

    def command(self, base, on_crates_io=False):
        with mock.patch("sys.stderr"):
            return release.semver_command(self.root, base, lambda: on_crates_io)[0]

    def test_a_change_after_an_untagged_release_is_checked_against_that_release(self):
        # The pull request starts from the release commit and adds no version file.
        command = self.command(self.release_commit)
        self.assertEqual(command[command.index("--baseline-rev") + 1], self.release_commit)
        # 0.x: `minor` forbids a breaking change, so the change fails without a Breaking changes fragment.
        self.assertEqual(command[command.index("--release-type") + 1], "minor")
        # Even once Ganzir is on crates.io, where the release isn't published yet.
        self.assertIn(self.release_commit, self.command(self.release_commit, on_crates_io=True))

    def test_the_release_pull_request_takes_its_type_from_the_version(self):
        self.git("checkout", "--quiet", self.release_commit)
        command = self.command(self.tagged)
        self.assertNotIn("--release-type", command)
        self.assertEqual(command[command.index("--baseline-rev") + 1], "v0.4.0")

    def test_a_tagged_release_keeps_the_previous_release_as_its_baseline(self):
        self.git("checkout", "--quiet", self.release_commit)
        self.git("tag", "v0.5.0")
        # A re-run of the push check, and the rehearsal without a base.
        for base in (self.tagged, None):
            command = self.command(base)
            self.assertNotIn("--release-type", command)
            self.assertEqual(command[command.index("--baseline-rev") + 1], "v0.4.0")
        # A later change compares with the new tag.
        self.git("checkout", "--quiet", "-")
        command = self.command(self.release_commit)
        self.assertEqual(command[command.index("--baseline-rev") + 1], "v0.5.0")
        self.assertEqual(command[command.index("--release-type") + 1], "minor")

    def test_older_notes_added_after_a_release_are_not_a_release(self):
        self.git("tag", "v0.5.0", self.release_commit)
        base = self.git("rev-parse", "HEAD")
        (self.root / ".changes/v0.3.1.md").write_text("## v0.3.1\n")
        self.commit("Import the v0.3.1 notes", version="0.5.0")
        command = self.command(base)
        self.assertEqual(command[command.index("--baseline-rev") + 1], "v0.5.0")
        self.assertEqual(command[command.index("--release-type") + 1], "minor")

    def test_a_release_candidate_keeps_its_baseline_after_a_squash_merge_is_tagged(self):
        # The rehearsal re-runs on the pull request head; the squash commit carries the tag.
        self.git("checkout", "--quiet", self.release_commit)
        self.git("commit", "--quiet", "--allow-empty", "-m", "the squash merge")
        self.git("tag", "v0.5.0")
        self.git("checkout", "--quiet", self.release_commit)
        with mock.patch("sys.stderr"):
            command = release.semver_command(self.root, None, lambda: False, candidate=True)[0]
        self.assertNotIn("--release-type", command)
        self.assertEqual(command[command.index("--baseline-rev") + 1], "v0.4.0")

    def test_without_a_base_a_version_above_the_tag_is_a_release(self):
        for base in (None, "0" * 40, "f" * 40):
            self.assertNotIn("--release-type", self.command(base))


class ConfiguredChecks(unittest.TestCase):
    RULES = [
        {"type": "pull_request", "parameters": {}},
        {"type": "required_status_checks", "parameters": {"required_status_checks": [
            {"context": "Quality gate", "integration_id": 15368},
            {"context": "External CI"},
            {"context": "Anyone", "integration_id": -1},
        ]}},
    ]

    def gh(self, pages, returncode=0):
        """Stand in for `gh api --paginate --slurp`, which prints a JSON array of pages."""
        calls = []

        def run(command, **kwargs):
            calls.append(command)
            return release.subprocess.CompletedProcess(command, returncode, json.dumps(pages), "HTTP 403")

        return calls, mock.patch.object(release.subprocess, "run", run)

    def test_a_ruleset_only_branch(self):
        calls, patch = self.gh([self.RULES])
        with patch:
            required = release.configured_checks("owner/repo", "main")
        self.assertEqual(calls, [["gh", "api", "--paginate", "--slurp", "repos/owner/repo/rules/branches/main?per_page=100"]])
        self.assertEqual(required, {
            release.Required("Quality gate", 15368),
            release.Required("External CI", None),
            release.Required("Anyone", None),
        })

    def test_a_required_check_on_the_second_page(self):
        second = [{"type": "required_status_checks", "parameters": {"required_status_checks": [
            {"context": "Late check", "integration_id": 7},
        ]}}]
        _, patch = self.gh([[{"type": "deletion", "parameters": {}}] * 100, second])
        with patch:
            self.assertEqual(release.configured_checks("owner/repo", "main"), {release.Required("Late check", 7)})

    def test_a_branch_without_rules(self):
        _, patch = self.gh([[]])
        with patch:
            self.assertEqual(release.configured_checks("owner/repo", "main"), set())

    def test_a_failed_rules_read_fails(self):
        _, patch = self.gh([], returncode=1)
        with patch, self.assertRaisesRegex(Refused, "HTTP 403"):
            release.configured_checks("owner/repo", "main")


class ObservedChecks(unittest.TestCase):
    def test_results_on_every_page_are_read(self):
        def run(command, **kwargs):
            if "/check-runs?" in command[-1]:
                pages = [
                    {"check_runs": [{"name": f"Job {n}", "app": {"id": 15368}, "status": "queued"} for n in range(100)]},
                    {"check_runs": [{"name": "Late", "app": {"id": 15368}, "status": "completed", "conclusion": "success"}]},
                ]
            else:
                pages = [{"statuses": []}, {"statuses": [{"context": "External", "state": "success"}]}]
            self.assertEqual(command[:4], ["gh", "api", "--paginate", "--slurp"])
            return release.subprocess.CompletedProcess(command, 0, json.dumps(pages), "")

        with mock.patch.object(release.subprocess, "run", run):
            observed = release.observed_checks("owner/repo", "abc")
        self.assertEqual(len(observed), 102)
        self.assertIn(release.Result("Late", 15368, "success"), observed)
        self.assertIn(release.Result("External", None, "success", is_status=True), observed)


class Tagging(unittest.TestCase):
    def test_tag_action(self):
        self.assertEqual(release.tag_action(None, "abc", "abc", False), "tag")
        self.assertEqual(release.tag_action("abc", "abc", "abc", False), "release")
        self.assertEqual(release.tag_action("rel", "later", "rel", False), "none")
        # A version tagged before its file was added, like v0.4.0.
        self.assertEqual(release.tag_action("old", "later", "rel", True), "none")

    def test_a_tag_off_the_release_commit_is_refused(self):
        # On the commit after the release commit: never a publish-only retry.
        with self.assertRaisesRegex(Refused, "the tag is on next, not on its release commit rel"):
            release.tag_action("next", "next", "rel", False)
        with self.assertRaisesRegex(Refused, "not on its release commit"):
            release.tag_action("other", "later", "rel", False)
        # A tag pushed by hand on an older commit before the release commit's run.
        with self.assertRaisesRegex(Refused, "the tag is on old, an earlier commit than its release commit rel"):
            release.tag_action("old", "rel", "rel", True)

    def test_a_later_commit_never_takes_an_untagged_release(self):
        with self.assertRaisesRegex(Refused, "release commit rel was never tagged, and later is a later commit"):
            release.tag_action(None, "later", "rel", False)

    def tag_plan(self, root, sha):
        with mock.patch.object(release, "ROOT", root):
            release.command_tag_plan(mock.Mock(sha=sha, github_output=None))

    def test_a_new_version_tagged_before_its_release_commit_stays_refused(self):
        with tempfile.TemporaryDirectory() as directory, mock.patch("sys.stdout"):
            root = Path(directory)
            git = lambda *args: subprocess.run(
                ["git", "-C", directory, "-c", "user.name=t", "-c", "user.email=t@example.com",
                 "-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false", *args],
                check=True, capture_output=True, text=True,
            ).stdout.strip()
            git("init", "--quiet")
            (root / ".changes/unreleased").mkdir(parents=True)
            (root / ".changes/unreleased/.gitkeep").write_text("")
            (root / "CHANGELOG.md").write_text("# Changelog\n\n## [0.4.0]\n")
            git("add", ".")
            git("commit", "--quiet", "-m", "before")
            git("tag", "v0.4.1")
            (root / "CHANGELOG.md").write_text("# Changelog\n\n## [0.4.1]\n\n## [0.4.0]\n")
            (root / ".changes/v0.4.1.md").write_text("## [0.4.1]\n")
            git("add", ".")
            git("commit", "--quiet", "-m", "release")
            # Only the versions Changie imported may have a tag before their file.
            with self.assertRaisesRegex(Refused, "v0.4.1: the tag is on .*, not on its release commit"):
                self.tag_plan(root, "HEAD")
            git("commit", "--quiet", "--allow-empty", "-m", "later")
            with self.assertRaisesRegex(Refused, "v0.4.1: the tag is on .*, not on its release commit"):
                self.tag_plan(root, "HEAD")
            # A hand-made tag on a release commit that leaves fragments publishes nothing.
            git("reset", "--quiet", "--hard", "HEAD~1")
            (root / ".changes/unreleased/Fixed-1.yaml").write_text("kind: Fixed\n")
            git("add", ".")
            git("commit", "--quiet", "--amend", "-m", "release with a leftover fragment")
            git("tag", "-f", "v0.4.1", "HEAD")
            with self.assertRaisesRegex(Refused, "v0.4.1: the release commit leaves fragments"):
                self.tag_plan(root, "HEAD")

    def test_unbatched_fragments_are_read_from_the_commit(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            git = lambda *args: subprocess.run(["git", "-C", directory, *args], check=True, capture_output=True)
            git("init", "--quiet")
            (root / ".changes/unreleased").mkdir(parents=True)
            (root / ".changes/unreleased/.gitkeep").write_text("")
            git("add", ".")
            git("-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false", "commit", "--quiet", "-m", "empty")
            self.assertEqual(release.unbatched_fragments(root, "HEAD"), [])
            (root / ".changes/unreleased/Fixed-1.yaml").write_text("kind: Fixed\n")
            git("add", ".")
            git("-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false", "commit", "--quiet", "-m", "fragment")
            self.assertEqual(release.unbatched_fragments(root, "HEAD"), ["Fixed-1.yaml"])
            self.assertEqual(release.unbatched_fragments(root, "HEAD~1"), [])

    def test_is_release(self):
        self.assertTrue(release.adds_version_file([".changes/v0.5.0.md", "CHANGELOG.md"], (0, 5, 0)))
        self.assertFalse(release.adds_version_file([".changes/unreleased/x.yaml", "README.md"], (0, 5, 0)))
        # Imported notes for an older version are not a release.
        self.assertFalse(release.adds_version_file([".changes/v0.3.1.md"], (0, 5, 0)))

    def test_checks_verdict(self):
        verdict = release.checks_verdict
        Required, Result = release.Required, release.Result
        ci = {Required("CI", 15368)}
        self.assertEqual(verdict(ci, [Result("CI", 15368, "success"), Result("Other", 1, "failure")], waited=0, grace=60)[0], "pass")
        self.assertEqual(verdict(ci, [], waited=0, grace=60)[0], "wait")
        self.assertEqual(verdict(ci, [Result("CI", 15368, "pending")], waited=999, grace=60)[0], "wait")
        self.assertEqual(verdict(ci, [Result("CI", 15368, "failure")], waited=0, grace=60)[0], "fail")
        self.assertEqual(verdict(ci, [], waited=60, grace=60), ("fail", "no checks ran on this commit"))
        self.assertEqual(verdict(set(), [Result("CI", 15368, "success")], waited=0, grace=60)[0], "fail")

    def test_a_missing_required_check_is_never_a_pass(self):
        required = {release.Required("CI", 15368), release.Required("Release rehearsal", 15368, strict=True)}
        observed = [release.Result("CI", 15368, "success")]
        self.assertEqual(release.checks_verdict(required, observed, waited=9999, grace=60),
                         ("wait", "waiting for: Release rehearsal (Actions, must succeed) (missing)"))

    def test_a_result_from_another_app_does_not_count(self):
        required = {release.Required("CI", 15368)}
        observed = [release.Result("CI", 999, "success")]
        self.assertEqual(release.checks_verdict(required, observed, waited=0, grace=60)[0], "wait")
        self.assertEqual(release.checks_verdict({release.Required("CI", None)}, observed, waited=0, grace=60)[0], "pass")

    def test_the_same_name_from_two_apps_needs_both(self):
        required = {release.Required("Quality gate", 42), release.Required("Quality gate", 15368, strict=True)}
        actions_only = [release.Result("Quality gate", 15368, "success")]
        self.assertEqual(release.checks_verdict(required, actions_only, waited=0, grace=60)[0], "wait")
        both = actions_only + [release.Result("Quality gate", 42, "success")]
        self.assertEqual(release.checks_verdict(required, both, waited=0, grace=60)[0], "pass")

    def test_requirements_with_the_same_label_are_judged_separately(self):
        # Both render the label "Quality gate (App 42)".
        pinned = release.Required("Quality gate", 42)
        literal = release.Required("Quality gate (App 42)", None)
        self.assertEqual(release.describe(pinned), release.describe(literal))
        observed = [release.Result("Quality gate (App 42)", 15368, "success")]
        # A list, so the literal check is judged last: a label-keyed map would let its success overwrite.
        verdict, reason = release.checks_verdict([pinned, literal], observed, waited=0, grace=60)
        self.assertEqual(verdict, "wait")
        self.assertEqual(reason, "waiting for: Quality gate (App 42) (missing)")
        both = observed + [release.Result("Quality gate", 42, "success")]
        self.assertEqual(release.checks_verdict([pinned, literal], both, waited=0, grace=60)[0], "pass")

    def test_an_app_pinned_check_met_only_by_a_commit_status_fails_at_once(self):
        required = {release.Required("External CI", 42)}
        observed = [release.Result("External CI", None, "success", is_status=True)]
        verdict, reason = release.checks_verdict(required, observed, waited=0, grace=60)
        self.assertEqual(verdict, "fail")
        self.assertIn("reported as a commit status", reason)
        self.assertIn("External CI (App 42)", reason)
        # A check run from the pinned App still meets it, whatever the statuses say.
        with_run = observed + [release.Result("External CI", 42, "success")]
        self.assertEqual(release.checks_verdict(required, with_run, waited=0, grace=60)[0], "pass")
        # A requirement for any App accepts the status.
        self.assertEqual(release.checks_verdict({release.Required("External CI", None)}, observed,
                                                waited=0, grace=60)[0], "pass")

    def test_a_strict_check_fails_when_neutral(self):
        observed = [release.Result("Semver", 15368, "neutral")]
        self.assertEqual(release.checks_verdict({release.Required("Semver", 15368, strict=True)},
                                                observed, waited=0, grace=60)[0], "fail")
        self.assertEqual(release.checks_verdict({release.Required("Semver", 15368)},
                                                observed, waited=0, grace=60)[0], "pass")

    def test_a_strict_check_fails_when_skipped(self):
        observed = [release.Result("Release rehearsal", 15368, "skipped")]
        self.assertEqual(release.checks_verdict({release.Required("Release rehearsal", 15368, strict=True)},
                                                observed, waited=0, grace=60)[0], "fail")
        self.assertEqual(release.checks_verdict({release.Required("Release rehearsal", 15368)},
                                                observed, waited=0, grace=60)[0], "pass")

if __name__ == "__main__":
    unittest.main()
