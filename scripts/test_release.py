"""Unit tests for scripts/release.py. Run: python3 -I -m unittest discover -s scripts -p 'test_*.py'."""

import json
import subprocess
from datetime import datetime, timedelta, timezone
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


def choose(requested="0.5.0", *, found=FRAGMENTS, tags=TAGS, latest=(0, 4, 0), default=(0, 5, 0)):
    return release.choose_version(
        requested=requested, default=default, latest=latest, tags=tags, found=found, levels=LEVELS,
    )


class VersionRule(unittest.TestCase):
    def test_the_suggested_version_has_no_note(self):
        choice = choose()
        self.assertEqual(choice.version, (0, 5, 0))
        self.assertEqual(choice.previous, (0, 4, 0))
        self.assertEqual(choice.suggested, (0, 5, 0))
        self.assertIsNone(choice.note)

    def test_a_higher_typed_version_wins_without_a_note(self):
        choice = choose("1.0.0")
        self.assertEqual(choice.version, (1, 0, 0))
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

    def test_a_version_below_the_newest_tag_without_its_own_tag_is_refused(self):
        with self.assertRaisesRegex(Refused, "v0.3.5 is not above the newest tag v0.4.0; type a higher version"):
            choose("0.3.5")

    def test_an_existing_tag_is_refused(self):
        with self.assertRaisesRegex(Refused, "tag v0.3.0 already exists"):
            choose("0.3.0")

    def test_no_fragments_is_refused(self):
        with self.assertRaisesRegex(Refused, "has no fragments at this commit; pick a later commit of main"):
            choose(found=[])

    def test_an_untagged_changelog_version_is_refused(self):
        with self.assertRaisesRegex(Refused, "newest changelog version is v0.5.0 but the newest tag is v0.4.0"):
            choose(latest=(0, 5, 0), default=(0, 5, 1))

    def test_tags_compare_as_versions_not_text(self):
        choice = choose("0.10.1", tags=["v0.9.0", "v0.10.0", "not-a-release"], latest=(0, 10, 0), default=(0, 10, 1))
        self.assertEqual(choice.previous, (0, 10, 0))

    def test_an_unknown_kind_is_refused(self):
        with self.assertRaisesRegex(Refused, "unknown kind 'Mystery'"):
            release.highest_level([("x.yaml", "Mystery")], LEVELS)

    def test_no_tags_is_refused(self):
        with self.assertRaisesRegex(Refused, "fetch the tags"):
            choose(tags=[])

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

    def test_an_implicit_member_is_checked(self):
        # Cargo makes a path dependency under the workspace root a member, listed or not.
        self.write("Cargo.toml", '[workspace]\nmembers = ["crates/a"]\n\n[workspace.package]\nversion = "0.4.0"\n')
        self.write("crates/a/Cargo.toml", '[package]\nname = "a"\nversion.workspace = true\n\n'
                                          '[dev-dependencies]\nb = { path = "../b" }\n')
        self.write("crates/b/Cargo.toml", '[package]\nname = "b"\nversion = "0.4.1"\n')
        self.write("Cargo.lock", 'version = 4\n\n[[package]]\nname = "a"\nversion = "0.4.0"\n\n'
                                 '[[package]]\nname = "b"\nversion = "0.4.1"\n')
        self.assertEqual(release.workspace_problems(self.root, (0, 4, 0)), [
            "crates/b/Cargo.toml: the published crate b must use `version.workspace = true`",
            "Cargo.lock: b is 0.4.1, not 0.4.0; run `cargo update --workspace`",
        ])
        # Inherited from `[workspace.dependencies]`, the path dependency is a member too.
        self.write("Cargo.toml", '[workspace]\nmembers = ["crates/a"]\n\n[workspace.package]\nversion = "0.4.0"\n\n'
                                 '[workspace.dependencies]\nb = { path = "crates/b", version = "0.4.0" }\n')
        self.write("crates/a/Cargo.toml", '[package]\nname = "a"\nversion.workspace = true\n\n'
                                          '[dependencies]\nb.workspace = true\n')
        self.assertEqual(release.workspace_problems(self.root, (0, 4, 0)), [
            "crates/b/Cargo.toml: the published crate b must use `version.workspace = true`",
            "Cargo.lock: b is 0.4.1, not 0.4.0; run `cargo update --workspace`",
        ])
        # A listed member under an excluded path is still a member.
        self.write("Cargo.toml", '[workspace]\nmembers = ["crates/a", "crates/b"]\nexclude = ["crates"]\n\n'
                                 '[workspace.package]\nversion = "0.4.0"\n')
        self.assertEqual(len(release.workspace_problems(self.root, (0, 4, 0))), 2)
        self.write("crates/a/Cargo.toml", '[package]\nname = "a"\nversion.workspace = true\n\n'
                                          '[dev-dependencies]\nb = { path = "../b" }\n')
        # Excluded, it is not a member.
        self.write("Cargo.toml", '[workspace]\nmembers = ["crates/a"]\nexclude = ["crates/b"]\n\n'
                                 '[workspace.package]\nversion = "0.4.0"\n')
        self.assertEqual(release.workspace_problems(self.root, (0, 4, 0)), [])

    def test_a_published_member_must_inherit_the_version(self):
        self.write("Cargo.toml", '[workspace]\nmembers = ["crates/a"]\n\n[workspace.package]\nversion = "0.4.0"\n')
        self.write("crates/a/Cargo.toml", '[package]\nname = "a"\nversion = "0.4.1"\n')
        self.write("Cargo.lock", 'version = 4\n\n[[package]]\nname = "a"\nversion = "0.4.1"\n')
        problems = release.workspace_problems(self.root, (0, 4, 0))
        self.assertEqual(problems, ["crates/a/Cargo.toml: the published crate a must use `version.workspace = true`",
                                    "Cargo.lock: a is 0.4.1, not 0.4.0; run `cargo update --workspace`"])
        # Even an explicit version equal to the release fails: Prepare moves only inherited versions.
        self.write("Cargo.lock", 'version = 4\n\n[[package]]\nname = "a"\nversion = "0.4.0"\n')
        self.write("crates/a/Cargo.toml", '[package]\nname = "a"\nversion = "0.4.0"\n')
        self.assertEqual(release.workspace_problems(self.root, (0, 4, 0)),
                         ["crates/a/Cargo.toml: the published crate a must use `version.workspace = true`"])
        # A published crate with no version at all fails too.
        self.write("crates/a/Cargo.toml", '[package]\nname = "a"\n')
        self.assertEqual(release.workspace_problems(self.root, (0, 4, 0)),
                         ["crates/a/Cargo.toml: the published crate a must use `version.workspace = true`"])
        self.write("crates/a/Cargo.toml", '[package]\nname = "a"\nversion.workspace = true\n')
        self.assertEqual(release.workspace_problems(self.root, (0, 4, 0)), [])
        # An unpublished member, such as an example, keeps its own version.
        self.write("crates/a/Cargo.toml", '[package]\nname = "a"\nversion = "0.0.0"\npublish = false\n')
        self.write("Cargo.lock", 'version = 4\n\n[[package]]\nname = "a"\nversion = "0.0.0"\n')
        self.assertEqual(release.workspace_problems(self.root, (0, 4, 0)), [])


    def test_the_root_package_must_inherit_the_version(self):
        # Cargo makes the root manifest's package a member, listed or not.
        self.write("Cargo.toml", '[workspace]\nmembers = []\n\n[workspace.package]\nversion = "0.4.0"\n\n'
                                 '[package]\nname = "root"\nversion = "0.4.0"\n')
        self.assertEqual(release.workspace_problems(self.root, (0, 4, 0)),
                         ["Cargo.toml: the published crate root must use `version.workspace = true`"])
        self.write("Cargo.toml", '[workspace]\nmembers = []\n\n[workspace.package]\nversion = "0.4.0"\n\n'
                                 '[package]\nname = "root"\nversion.workspace = true\n')
        self.assertEqual(release.workspace_problems(self.root, (0, 4, 0)), [])

    def test_an_excluded_glob_match_is_not_a_member(self):
        # As in Cargo, `exclude` removes a glob's match but not a member listed by its path.
        self.write("Cargo.toml", '[workspace]\nmembers = ["crates/*"]\nexclude = ["crates/b"]\n\n'
                                 '[workspace.package]\nversion = "0.4.0"\n')
        self.write("crates/a/Cargo.toml", '[package]\nname = "a"\nversion.workspace = true\n')
        self.write("crates/b/Cargo.toml", '[package]\nname = "b"\nversion = "0.1.0"\n')
        self.assertEqual(release.workspace_problems(self.root, (0, 4, 0)), [])
        self.write("Cargo.toml", '[workspace]\nmembers = ["crates/*"]\n\n[workspace.package]\nversion = "0.4.0"\n')
        self.assertEqual(release.workspace_problems(self.root, (0, 4, 0)),
                         ["crates/b/Cargo.toml: the published crate b must use `version.workspace = true`"])
        # Cargo's globs match dot-directories, and `**` any depth.
        self.write("crates/b/Cargo.toml", '[package]\nname = "b"\nversion.workspace = true\n')
        self.write("crates/.hidden/Cargo.toml", '[package]\nname = "hidden"\nversion = "0.1.0"\n')
        self.write("crates/nested/deep/plugin/Cargo.toml", '[package]\nname = "plugin"\nversion = "0.1.0"\n')
        self.write("Cargo.toml", '[workspace]\nmembers = ["crates/*", "crates/**/plugin"]\n\n'
                                 '[workspace.package]\nversion = "0.4.0"\n')
        self.assertEqual(release.workspace_problems(self.root, (0, 4, 0)), [
            "crates/.hidden/Cargo.toml: the published crate hidden must use `version.workspace = true`",
            "crates/nested/deep/plugin/Cargo.toml: the published crate plugin must use `version.workspace = true`",
        ])
        self.write("crates/.hidden/Cargo.toml", '[package]\nname = "hidden"\nversion.workspace = true\n')
        self.write("crates/nested/deep/plugin/Cargo.toml", '[package]\nname = "plugin"\nversion.workspace = true\n')
        # A path dependency under a member listed by its path stays a member, even under an excluded path.
        self.write("Cargo.toml", '[workspace]\nmembers = ["crates/a"]\nexclude = ["crates/a/x"]\n\n'
                                 '[workspace.package]\nversion = "0.4.0"\n')
        self.write("crates/a/Cargo.toml", '[package]\nname = "a"\nversion.workspace = true\n\n'
                                          '[dependencies]\nx = { path = "x" }\n')
        self.write("crates/a/x/Cargo.toml", '[package]\nname = "x"\nversion = "0.1.0"\n')
        self.assertEqual(release.workspace_problems(self.root, (0, 4, 0)),
                         ["crates/a/x/Cargo.toml: the published crate x must use `version.workspace = true`"])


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

class PrepareStart(unittest.TestCase):
    SHA = "a" * 40

    def test_a_short_sha_is_refused(self):
        with self.assertRaisesRegex(Refused, "not a full commit SHA; copy the 40-character SHA"):
            release.check_prepare_start(sha="abc1234", head=self.SHA, on_main=True)

    def test_another_checkout_is_refused(self):
        with self.assertRaisesRegex(Refused, f"HEAD is {'b' * 40}, not {self.SHA}; check out {self.SHA} first"):
            release.check_prepare_start(sha=self.SHA, head="b" * 40, on_main=True)

    def test_a_commit_off_main_is_refused(self):
        with self.assertRaisesRegex(Refused, "is not on main; pick a commit from main's history"):
            release.check_prepare_start(sha=self.SHA, head=self.SHA, on_main=False)

    def test_a_commit_of_main_passes(self):
        release.check_prepare_start(sha=self.SHA, head=self.SHA, on_main=True)

    def test_a_commit_without_publish_release_is_refused(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / ".github/workflows").mkdir(parents=True)
            (root / ".github/workflows/ci.yml").write_text("jobs:\n  version:\n    name: Version\n")
            with self.assertRaisesRegex(Refused, "predates Publish release and the Version check.*pick a later commit of main"):
                release.check_release_workflows(root)
            (root / ".github/workflows/release-publish.yml").write_text("")
            release.check_release_workflows(root)
            (root / ".github/workflows/ci.yml").write_text("jobs:\n  semver:\n    name: Semver\n")
            with self.assertRaisesRegex(Refused, "predates Publish release"):
                release.check_release_workflows(root)

    def test_this_repository_can_be_published(self):
        release.check_release_workflows(ROOT)

    def test_any_release_branch_is_refused_by_name(self):
        with self.assertRaisesRegex(Refused, "release/v0.5.0 already exists; one release at a time: publish it, or close "
                                             "its pull request and delete the branch"):
            release.check_no_release_branch(["release/v0.5.0"])
        with self.assertRaisesRegex(Refused, "release/v0.5.0, release/v0.6.0 already exist;"):
            release.check_no_release_branch(["release/v0.5.0", "release/v0.6.0"])
        release.check_no_release_branch([])

    def test_release_branches_are_read_from_origin(self):
        repo = Repo()
        self.addCleanup(repo.directory.cleanup)
        head = repo.commit("v0.4.0", "0.4.0")
        self.assertEqual(release.release_branches(repo.root), [])
        repo.git("update-ref", "refs/remotes/origin/release/v0.6.0", head)
        repo.git("update-ref", "refs/remotes/origin/main", head)
        repo.git("update-ref", "refs/heads/release/v0.7.0", head)
        self.assertEqual(release.release_branches(repo.root), ["release/v0.6.0"])


class Repo:
    """A scratch Git repository with a workspace version and `.changes/`."""

    def __init__(self):
        self.directory = tempfile.TemporaryDirectory()
        self.root = Path(self.directory.name)
        self.git("init", "--quiet", "--initial-branch=main")
        (self.root / release.CONFIG).write_text('kinds:\n  - label: Fixed\n    auto: patch\n  - label: Breaking changes\n    auto: minor\n')
        (self.root / ".changes/unreleased").mkdir(parents=True)
        (self.root / ".changes/unreleased/.gitkeep").write_text("")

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


class VersionCheck(unittest.TestCase):
    HEAD = "a" * 40

    def test_the_newest_tags_version_passes(self):
        release.version_verdict(version=(0, 4, 0), newest=(0, 4, 0), head=self.HEAD, tagged="b" * 40)

    def test_the_tagged_release_commit_passes(self):
        release.version_verdict(version=(0, 5, 0), newest=(0, 5, 0), head=self.HEAD, tagged=self.HEAD)
        release.version_verdict(version=(0, 5, 0), newest=(0, 4, 0), head=self.HEAD, tagged=self.HEAD)

    def test_an_untagged_version_fails_and_says_why(self):
        with self.assertRaises(Refused) as caught:
            release.version_verdict(version=(0, 5, 0), newest=(0, 4, 0), head=self.HEAD, tagged=None)
        message = str(caught.exception)
        self.assertIn("0.5.0 is not the newest tag's version 0.4.0, and there is no tag v0.5.0", message)
        self.assertIn("passes once Publish release has tagged it", message)

    def test_a_branch_from_before_the_latest_release_says_to_merge_main(self):
        with self.assertRaisesRegex(Refused, "0.4.0 is below the newest tag v0.5.0, which was released after this branch "
                                             "started; merge main into this branch"):
            release.version_verdict(version=(0, 4, 0), newest=(0, 5, 0), head=self.HEAD, tagged="b" * 40)

    def test_a_tag_on_another_commit_fails_and_says_where(self):
        with self.assertRaisesRegex(Refused, f"v0.5.0 tags {'b' * 40}, not this commit {self.HEAD}"):
            release.version_verdict(version=(0, 5, 0), newest=(0, 4, 0), head=self.HEAD, tagged="b" * 40)

    def test_in_a_repository(self):
        repo = Repo()
        self.addCleanup(repo.directory.cleanup)
        repo.commit("v0.4.0", "0.4.0")
        repo.git("tag", "-a", "v0.4.0", "-m", "v0.4.0")
        release_commit = repo.commit("Release v0.5.0", "0.5.0")
        with mock.patch.object(release, "ROOT", repo.root), mock.patch("sys.stdout"):
            with self.assertRaisesRegex(Refused, "there is no tag v0.5.0"):
                release.command_version_check(None)
            repo.git("tag", "-a", "v0.5.0", "-m", "v0.5.0", release_commit)
            release.command_version_check(None)


class Semver(unittest.TestCase):
    def test_a_change_takes_its_type_from_the_fragments(self):
        self.assertEqual(release.semver_release_type(version=(0, 4, 0), newest=(0, 4, 0), level="minor"), "major")
        self.assertEqual(release.semver_release_type(version=(0, 4, 0), newest=(0, 4, 0), level="patch"), "minor")
        self.assertEqual(release.semver_release_type(version=(0, 4, 0), newest=(0, 4, 0), level=None), "minor")
        self.assertEqual(release.semver_release_type(version=(1, 2, 0), newest=(1, 2, 0), level="minor"), "minor")
        self.assertEqual(release.semver_release_type(version=(1, 2, 0), newest=(1, 2, 0), level=None), "patch")

    def test_a_release_tip_takes_its_type_from_its_version(self):
        self.assertEqual(release.semver_release_type(version=(0, 5, 0), newest=(0, 4, 0), level=None), "major")
        self.assertEqual(release.semver_release_type(version=(0, 4, 1), newest=(0, 4, 0), level=None), "minor")
        self.assertEqual(release.semver_release_type(version=(2, 0, 0), newest=(1, 2, 0), level=None), "major")

    def test_fragments_left_at_a_release_tip_are_refused(self):
        with self.assertRaisesRegex(Refused, "still has fragments; prepare the release again"):
            release.semver_release_type(version=(0, 5, 0), newest=(0, 4, 0), level="patch")

    def test_a_version_below_the_tag_is_refused(self):
        with self.assertRaisesRegex(Refused, "below the newest tag v0.4.0; merge main into this branch"):
            release.semver_release_type(version=(0, 3, 0), newest=(0, 4, 0), level=None)

    def test_the_command_compares_with_the_newest_tag(self):
        repo = Repo()
        self.addCleanup(repo.directory.cleanup)
        repo.commit("v0.3.0", "0.3.0")
        repo.git("tag", "v0.3.0")
        repo.commit("v0.4.0", "0.4.0")
        repo.git("tag", "v0.4.0")
        (repo.root / ".changes/unreleased/Breaking-1.yaml").write_text("kind: Breaking changes\nbody: b\n")
        repo.commit("A breaking change", "0.4.0")
        command, lines = release.semver_command(repo.root)
        self.assertEqual(command[-4:], ["--baseline-rev", "v0.4.0", "--release-type", "major"])
        self.assertIn("highest level (minor)", lines[1])

    def test_a_tagged_release_tip_keeps_the_release_before_it_as_its_baseline(self):
        repo = Repo()
        self.addCleanup(repo.directory.cleanup)
        repo.commit("v0.4.0", "0.4.0")
        repo.git("tag", "v0.4.0")
        repo.commit("Release v0.5.0", "0.5.0")
        self.assertEqual(release.semver_command(repo.root)[0][-4:], ["--baseline-rev", "v0.4.0", "--release-type", "major"])
        # A re-run of Publish after it tagged the tip.
        repo.git("tag", "v0.5.0")
        self.assertEqual(release.semver_command(repo.root)[0][-4:], ["--baseline-rev", "v0.4.0", "--release-type", "major"])
        # Any later commit compares with the release.
        (repo.root / "fix.txt").write_text("a fix\n")
        repo.commit("A fix", "0.5.0")
        self.assertEqual(release.semver_command(repo.root)[0][-4:], ["--baseline-rev", "v0.5.0", "--release-type", "minor"])


class PublishChecks(unittest.TestCase):
    """Publish release's checks 1-5, each refusing with what to do."""

    HEAD = "a" * 40
    BOT = "release-app[bot] <1+release-app[bot]@users.noreply.github.com>"

    def commit(self, **changes):
        fields = dict(parents=["p" * 40], parent_on_main=True, head_on_main=False,
                      author=self.BOT, committer=self.BOT, expected=self.BOT)
        fields.update(changes)
        release.check_release_commit(**fields)

    def test_1_a_branch_other_than_release_is_refused(self):
        with self.assertRaisesRegex(Refused, "runs only on a release/\\* branch, not main; run it on the release pull request's branch"):
            release.check_branch_name("main", (0, 5, 0))

    def test_1_a_branch_that_does_not_match_the_version_is_refused(self):
        with self.assertRaisesRegex(Refused, "release/v0.6.0 does not match the workspace version 0.5.0; close its pull request"):
            release.check_branch_name("release/v0.6.0", (0, 5, 0))
        release.check_branch_name("release/v0.5.0", (0, 5, 0))

    def test_2_the_one_release_commit_passes(self):
        self.commit()

    def test_2_a_second_commit_is_refused(self):
        with self.assertRaisesRegex(Refused, "exactly one commit on a commit of main; close its pull request"):
            self.commit(parent_on_main=False)

    def test_2_a_merge_commit_is_refused(self):
        with self.assertRaisesRegex(Refused, "exactly one commit on a commit of main"):
            self.commit(parents=["p" * 40, "q" * 40])

    def test_2_a_merged_release_is_refused(self):
        with self.assertRaisesRegex(Refused, "already on main; delete the release branch"):
            self.commit(head_on_main=True)

    def test_2_another_author_or_committer_is_refused(self):
        with self.assertRaisesRegex(Refused, "author is someone <s@example.com>, not the release App"):
            self.commit(author="someone <s@example.com>")
        with self.assertRaisesRegex(Refused, "committer is someone <s@example.com>, not the release App"):
            self.commit(committer="someone <s@example.com>")

    def test_3_the_tag_is_created_when_missing(self):
        self.assertEqual(release.check_tag("v0.5.0", None, self.HEAD), "tag")

    def test_3_a_tag_on_this_tip_is_a_rerun(self):
        self.assertEqual(release.check_tag("v0.5.0", self.HEAD, self.HEAD), "release")

    def test_3_a_tag_elsewhere_is_refused(self):
        with self.assertRaisesRegex(Refused, "already exists on b+, not on this release commit .*prepare a higher version"):
            release.check_tag("v0.5.0", "b" * 40, self.HEAD)

    def test_4_fragments_at_the_tip_are_refused(self):
        with self.assertRaisesRegex(Refused, "still has fragments at the tip \\(Fixed-1.yaml\\); close the pull request"):
            release.check_no_fragments([("Fixed-1.yaml", "Fixed")])
        release.check_no_fragments([])

    def test_3_a_newest_tag_not_on_main_is_refused(self):
        with self.assertRaisesRegex(Refused, "the newest tag v0.5.0 is not on main: its release has not merged; one release "
                                             "at a time, so finish v0.5.0 first, by running Publish release on "
                                             "release/v0.5.0 again or following its recovery"):
            release.check_previous_release_merged("v0.5.0", on_main=False)
        release.check_previous_release_merged("v0.5.0", on_main=True)

    def test_4_a_merge_that_fails_the_release_checks_is_refused(self):
        with self.assertRaisesRegex(Refused, "merged with main, the release fails its checks:\n- README.md:3: a stale pin"):
            release.check_merge_result(["README.md:3: a stale pin"])
        release.check_merge_result([])

    def test_4_a_conflict_with_main_is_refused(self):
        with self.assertRaisesRegex(Refused, "the release branch conflicts with main"):
            release.check_merges(False)
        release.check_merges(True)

    def review(self, login, state, commit, at):
        return {"user": {"login": login}, "state": state, "commit_id": commit, "submitted_at": at}

    def approval(self, reviews, pulls=None):
        pulls = [{"number": 7, "head": {"sha": self.HEAD}}] if pulls is None else pulls
        return release.check_approval(pulls, reviews, self.HEAD, "release/v0.5.0")

    def test_5_an_approval_of_the_tip_passes(self):
        self.assertEqual(self.approval([self.review("m", "APPROVED", self.HEAD, "2026-12-01T00:00:00Z")]), 7)

    def test_5_no_open_pull_request_is_refused(self):
        with self.assertRaisesRegex(Refused, "expected one open pull request from release/v0.5.0 into main, found 0"):
            self.approval([], pulls=[])

    def test_5_a_pull_request_that_moved_on_is_refused(self):
        with self.assertRaisesRegex(Refused, "#7's head is b+, not the dispatched commit a+; run Publish release again"):
            self.approval([self.review("m", "APPROVED", self.HEAD, "2026-12-01T00:00:00Z")],
                          pulls=[{"number": 7, "head": {"sha": "b" * 40}}])

    def test_5_no_approval_is_refused(self):
        with self.assertRaisesRegex(Refused, "#7 has no approving review of the tip"):
            self.approval([self.review("m", "COMMENTED", self.HEAD, "2026-12-01T00:00:00Z")])

    def test_5_an_approval_of_an_older_commit_is_refused(self):
        with self.assertRaisesRegex(Refused, "no approving review of the tip"):
            self.approval([self.review("m", "APPROVED", "b" * 40, "2026-12-01T00:00:00Z")])

    def test_5_a_dismissed_approval_is_refused(self):
        with self.assertRaisesRegex(Refused, "no approving review of the tip"):
            self.approval([
                self.review("m", "APPROVED", self.HEAD, "2026-12-01T00:00:00Z"),
                self.review("m", "DISMISSED", self.HEAD, "2026-12-02T00:00:00Z"),
            ])

    def test_5_changes_requested_are_refused(self):
        with self.assertRaisesRegex(Refused, "#7 has changes requested by r"):
            self.approval([
                self.review("m", "APPROVED", self.HEAD, "2026-12-01T00:00:00Z"),
                self.review("r", "CHANGES_REQUESTED", self.HEAD, "2026-12-02T00:00:00Z"),
            ])

    def test_5_a_comment_after_an_approval_keeps_it(self):
        self.assertEqual(self.approval([
            self.review("m", "APPROVED", self.HEAD, "2026-12-01T00:00:00Z"),
            self.review("m", "COMMENTED", self.HEAD, "2026-12-02T00:00:00Z"),
        ]), 7)


class PublishCheckCommand(unittest.TestCase):
    """publish-check against a scratch repository, with the GitHub reads stubbed."""

    BOT = "release-app[bot] <1+release-app[bot]@users.noreply.github.com>"

    def setUp(self):
        self.repo = Repo()
        self.addCleanup(self.repo.directory.cleanup)
        self.repo.commit("v0.4.0", "0.4.0")
        self.repo.git("tag", "-a", "v0.4.0", "-m", "v0.4.0")
        self.main = self.repo.git("rev-parse", "HEAD")
        self.repo.git("update-ref", "refs/remotes/origin/main", self.main)
        self.repo.git("checkout", "--quiet", "-b", "release/v0.5.0")
        (self.repo.root / "Cargo.toml").write_text('[workspace.package]\nversion = "0.5.0"\n')
        self.repo.git("add", ".")
        subprocess.run(
            ["git", "-C", str(self.repo.root), "-c", "commit.gpgsign=false", "commit", "--quiet", "-m", "Release v0.5.0"],
            check=True, capture_output=True,
            env={"PATH": "/usr/bin:/bin", "GIT_AUTHOR_NAME": "release-app[bot]", "GIT_COMMITTER_NAME": "release-app[bot]",
                 "GIT_AUTHOR_EMAIL": "1+release-app[bot]@users.noreply.github.com",
                 "GIT_COMMITTER_EMAIL": "1+release-app[bot]@users.noreply.github.com", "HOME": self.repo.directory.name},
        )
        self.head = self.repo.git("rev-parse", "HEAD")

    runs = None

    def run_check(self, reviews):
        fresh = datetime.now(timezone.utc).isoformat()
        runs = self.runs if self.runs is not None else [
            {"id": 3, "created_at": fresh, "html_url": "run", "pull_requests": [{"number": 7}]}]

        def gh_list(path, key=None):
            if path.endswith("/reviews?per_page=100"):
                return reviews
            if "/actions/workflows/ci.yml/runs?" in path:
                return [dict(item) for item in runs]
            if "/jobs?" in path:
                return [{"id": 1, "name": "Version", "status": "completed", "html_url": "job"}]
            return [{"number": 7, "head": {"sha": self.head}}]
        output = self.repo.root / "output"
        args = mock.Mock(repo="o/r", ref="release/v0.5.0", author=self.BOT, github_output=str(output))
        with mock.patch.object(release, "ROOT", self.repo.root), mock.patch.object(release, "gh_list", gh_list), \
                mock.patch.object(release, "merged_problems", self.merged_problems), mock.patch("sys.stdout"):
            release.command_publish_check(args)
        return output.read_text()

    def test_writes_the_outputs(self):
        approved = [{"user": {"login": "m"}, "state": "APPROVED", "commit_id": self.head, "submitted_at": "x"}]
        self.assertEqual(self.run_check(approved), "version=0.5.0\ntag=v0.5.0\npull=7\ntag_action=tag\n")

    def test_refuses_without_an_approval(self):
        with self.assertRaisesRegex(Refused, "no approving review of the tip"):
            self.run_check([])

    def test_refuses_before_tagging_without_a_rerunnable_version_run(self):
        approved = [{"user": {"login": "m"}, "state": "APPROVED", "commit_id": self.head, "submitted_at": "x"}]
        self.runs = [{"id": 3, "created_at": "2020-01-01T00:00:00Z", "html_url": "run", "pull_requests": [{"number": 7}]}]
        with self.assertRaisesRegex(Refused, "too old to re-run; push nothing to the branch"):
            self.run_check(approved)
        self.runs = [{"id": 3, "created_at": datetime.now(timezone.utc).isoformat(), "html_url": "run",
                      "pull_requests": [{"number": 8}]}]
        with self.assertRaisesRegex(Refused, "no CI run of pull request #7"):
            self.run_check(approved)

    def merged_problems(self, root, tree):
        self.merged_tree = tree
        return self.problems

    problems = []

    def test_checks_the_merge_with_main(self):
        approved = [{"user": {"login": "m"}, "state": "APPROVED", "commit_id": self.head, "submitted_at": "x"}]
        self.run_check(approved)
        self.assertEqual(self.merged_tree, self.repo.git("rev-parse", "HEAD^{tree}"))
        self.problems = ["README.md:3: a stale pin"]
        with self.assertRaisesRegex(Refused, "merged with main, the release fails its checks"):
            self.run_check(approved)

    def test_after_tagging_the_merge_is_left_to_merge_check(self):
        # A re-run must still reach the Release step, so a failing merge doesn't stop it here.
        approved = [{"user": {"login": "m"}, "state": "APPROVED", "commit_id": self.head, "submitted_at": "x"}]
        self.repo.git("tag", "-a", "v0.5.0", "-m", "v0.5.0")
        self.problems = ["README.md:3: a stale pin"]
        self.assertIn("tag_action=release", self.run_check(approved))

    def test_refuses_to_tag_while_the_previous_release_is_unmerged(self):
        approved = [{"user": {"login": "m"}, "state": "APPROVED", "commit_id": self.head, "submitted_at": "x"}]
        # An earlier release, v0.4.1, tagged on its own branch and never merged into main.
        self.repo.git("checkout", "--quiet", "--detach", self.main)
        (self.repo.root / "fix.txt").write_text("a fix\n")
        unmerged = self.repo.commit("Release v0.4.1", "0.4.1")
        self.repo.git("tag", "-a", "v0.4.1", "-m", "v0.4.1", unmerged)
        self.repo.git("checkout", "--quiet", "release/v0.5.0")
        with self.assertRaisesRegex(Refused, "the newest tag v0.4.1 is not on main.*finish v0.4.1 first"):
            self.run_check(approved)

    def test_a_tagged_rerun_skips_the_previous_release_check(self):
        approved = [{"user": {"login": "m"}, "state": "APPROVED", "commit_id": self.head, "submitted_at": "x"}]
        # v0.5.0 is tagged on this tip but not yet merged: the newest tag is off main, and a re-run still goes on.
        self.repo.git("tag", "-a", "v0.5.0", "-m", "v0.5.0")
        self.assertIn("tag_action=release", self.run_check(approved))

    def test_refuses_a_conflict_with_main_before_tagging(self):
        self.repo.git("checkout", "--quiet", "--detach", self.main)
        (self.repo.root / "Cargo.toml").write_text('[workspace.package]\nversion = "0.4.1"\n')
        newer = self.repo.commit("A conflicting change on main", "0.4.1")
        self.repo.git("update-ref", "refs/remotes/origin/main", newer)
        self.repo.git("checkout", "--quiet", "release/v0.5.0")
        with self.assertRaisesRegex(Refused, "the release branch conflicts with main\nClose the pull request, delete the "
                                             "branch and run Prepare release again"):
            self.run_check([])


class VersionRun(unittest.TestCase):
    """Which CI run's Version job Publish re-runs, and when it refuses before tagging."""

    NOW = datetime(2026, 12, 14, tzinfo=timezone.utc)
    JOB = {"id": 1, "name": "Version", "status": "completed", "conclusion": "failure", "html_url": "job1"}

    def run_of(self, ident, pulls, age=timedelta(days=1), job=JOB):
        return {"id": ident, "created_at": (self.NOW - age).isoformat().replace("+00:00", "Z"), "html_url": f"run{ident}",
                "pull_requests": [{"number": number} for number in pulls], "version_job": job}

    def test_picks_the_newest_run_of_that_pull_request(self):
        runs = [self.run_of(1, [7]), self.run_of(5, [9]), self.run_of(3, [7])]
        self.assertEqual(release.version_run(runs, 7, self.NOW)["id"], 3)

    def test_a_run_of_another_pull_request_at_the_same_sha_does_not_count(self):
        with self.assertRaisesRegex(Refused, "no CI run of pull request #7 at its head; push nothing to the branch, "
                                             "re-run CI on the pull request, then run Publish release again"):
            release.version_run([self.run_of(5, [9]), self.run_of(6, [])], 7, self.NOW)

    def test_a_run_too_old_to_rerun_is_refused(self):
        with self.assertRaisesRegex(Refused, "run3 of #7 is too old to re-run; push nothing to the branch, close and reopen"):
            release.version_run([self.run_of(3, [7], age=timedelta(days=29, hours=1))], 7, self.NOW)
        release.version_run([self.run_of(3, [7], age=timedelta(days=28))], 7, self.NOW)

    def test_an_unfinished_version_job_is_refused(self):
        for status in ("queued", "in_progress"):
            job = dict(self.JOB, status=status)
            with self.assertRaisesRegex(Refused, "the Version job job1 of #7 has not finished; let it finish, then run Publish release again"):
                release.version_run([self.run_of(3, [7], job=job)], 7, self.NOW)

    def test_a_run_without_a_version_job_is_refused(self):
        with self.assertRaisesRegex(Refused, "run3 of #7 has no Version job; push nothing to the branch"):
            release.version_run([self.run_of(3, [7], job=None)], 7, self.NOW)


class RerunVersionCheck(unittest.TestCase):
    """rerun-version-check with the GitHub calls stubbed."""

    def stub(self, polls, runs=None):
        fresh = datetime.now(timezone.utc).isoformat()
        runs = runs or [{"id": 10, "created_at": fresh, "html_url": "run", "pull_requests": [{"number": 7}]},
                        {"id": 11, "created_at": fresh, "html_url": "other", "pull_requests": [{"number": 8}]}]
        self.jobs_paths = []

        def gh_list(path, key=None):
            if "/runs?" in path:
                return [dict(item) for item in runs]
            self.jobs_paths.append(path)
            return polls.pop(0)
        return gh_list

    def rerun(self, gh_list, posted):
        args = mock.Mock(repo="o/r", sha="a" * 40, pull=7, timeout=60, interval=0)
        with mock.patch.object(release, "gh_list", gh_list), mock.patch("sys.stdout"), \
                mock.patch.object(release.subprocess, "run", lambda command, **_: posted.append(command) or mock.Mock(returncode=0)):
            release.command_rerun_version_check(args)

    def test_waits_past_the_old_job_for_the_new_one_of_that_pull_request(self):
        old = {"id": 1, "name": "Version", "status": "completed", "conclusion": "failure", "html_url": "old"}
        other = {"id": 9, "name": "Version", "status": "completed", "conclusion": "failure", "html_url": "other"}
        new_running = {"id": 2, "name": "Version", "status": "in_progress", "html_url": "new"}
        new_done = {"id": 2, "name": "Version", "status": "completed", "conclusion": "success", "html_url": "new"}
        polls = [[old], [other], [old], [old], [new_running], [new_done]]
        posted = []
        self.rerun(self.stub(polls), posted)
        self.assertEqual(posted, [["gh", "api", "--method", "POST", "repos/o/r/actions/jobs/1/rerun"]])
        self.assertEqual(polls, [])
        self.assertTrue(all("/runs/10/" in path for path in self.jobs_paths[2:]))

    def test_a_version_check_that_already_passed_is_not_rerun(self):
        passed = {"id": 1, "name": "Version", "status": "completed", "conclusion": "success", "html_url": "passed"}
        posted = []
        self.rerun(self.stub([[passed], [passed]]), posted)
        self.assertEqual(posted, [])

    def test_a_failed_rerun_is_refused(self):
        old = {"id": 1, "name": "Version", "status": "completed", "conclusion": "failure", "html_url": "old"}
        new = {"id": 2, "name": "Version", "status": "completed", "conclusion": "failure", "html_url": "new"}
        with self.assertRaisesRegex(Refused, "re-run Version check concluded failure: new; read its log.*run Publish release again"):
            self.rerun(self.stub([[old], [old], [new]]), [])

    def test_no_run_of_the_pull_request_is_refused(self):
        fresh = datetime.now(timezone.utc).isoformat()
        with self.assertRaisesRegex(Refused, "no CI run of pull request #7"):
            self.rerun(self.stub([[]], runs=[{"id": 11, "created_at": fresh, "html_url": "x", "pull_requests": [{"number": 8}]}]), [])


class Recovery(unittest.TestCase):
    """The one recovery once a release is tagged but its pull request can't merge."""

    def test_the_steps_keep_the_tag_and_write_nothing_to_the_release_branch(self):
        text = release.recovery("v0.5.0", "release/v0.5.0")
        self.assertIn("git switch -c merge-v0.5.0 origin/main", text)
        self.assertIn("`git merge v0.5.0`", text)
        self.assertIn("merge it with the merge method", text)
        self.assertIn("delete release/v0.5.0 by hand", text)
        self.assertNotIn("git push origin release/", text)

    def test_merge_check_refuses_with_the_recovery(self):
        release_tag = "v0.5.0"  # Not `tag=`, which the agreement check would read as a pin.
        args = mock.Mock(sha="a" * 40, ref="release/v0.5.0")
        args.tag = release_tag
        with mock.patch.object(release, "check_merge_with_main", mock.Mock(side_effect=Refused("the release branch conflicts with main"))):
            with self.assertRaisesRegex(Refused, r"conflicts with main\nv0.5.0 is already tagged and released.*\n1\. Create a branch from main"):
                release.command_merge_check(args)

    def test_a_merge_of_the_tag_into_a_branch_from_main_passes_version(self):
        repo = Repo()
        self.addCleanup(repo.directory.cleanup)
        repo.commit("v0.4.0", "0.4.0")
        repo.git("tag", "-a", "v0.4.0", "-m", "v0.4.0")
        fork = repo.git("rev-parse", "HEAD")
        repo.git("checkout", "--quiet", "-b", "release/v0.5.0")
        repo.commit("Release v0.5.0", "0.5.0")
        repo.git("tag", "-a", "v0.5.0", "-m", "v0.5.0")
        # main moves on, conflicting with the release's Cargo.toml.
        repo.git("checkout", "--quiet", "-b", "main-moved", fork)
        (repo.root / "Cargo.toml").write_text('[workspace.package]\nversion = "0.4.0"\nedition = "2024"\n')
        repo.git("commit", "--quiet", "-am", "A change on main")
        # The recovery: a branch from main that merges the tag, resolved to the release's version.
        repo.git("checkout", "--quiet", "-b", "merge-v0.5.0")
        merged = subprocess.run(["git", "-C", str(repo.root), "-c", "user.name=t", "-c", "user.email=t@example.com",
                                 "merge", "--no-edit", "v0.5.0"], capture_output=True, text=True)
        self.assertNotEqual(merged.returncode, 0, "expected a conflict")
        (repo.root / "Cargo.toml").write_text('[workspace.package]\nversion = "0.5.0"\nedition = "2024"\n')
        repo.git("add", "Cargo.toml")
        repo.git("commit", "--quiet", "--no-edit")
        self.assertEqual(len(repo.git("rev-list", "--parents", "-n", "1", "HEAD").split()), 3)
        with mock.patch.object(release, "ROOT", repo.root), mock.patch("sys.stdout"):
            release.command_version_check(None)


if __name__ == "__main__":
    unittest.main()
