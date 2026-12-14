#!/usr/bin/env python3
"""Rehearse the Ganzir release with Python 3.11.4+ and the pinned Rust toolchain.

By default it rehearses a tagged Git release: the README's first plugin pins
its Ganzir dependencies to one tag of the repository, and both consumers build
against a checkout of the candidate commit before the tag exists. `--crates-io`
rehearses publication to crates.io, adding the registry, packaging and archive steps.
"""

import argparse
from collections import Counter
import json
import os
from pathlib import Path
import platform
import re
import shlex
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time
import tomllib
from urllib.error import HTTPError
from urllib.request import HTTPRedirectHandler, Request, build_opener


ROOT = Path(__file__).resolve().parents[1]
REPORT = ROOT / "target/release-rehearsal/report.md"
WORKFLOW = ROOT / ".github/workflows/ci.yml"
EXAMPLE = ROOT / "examples/quickstart"
FIRST_PLUGIN_HEADING = "Write and test a plugin"
CONSUMER_DEPENDENCY_SECTIONS = ("dependencies", "dev-dependencies")
# The release being rehearsed: the workspace version, which Prepare release sets.
with (ROOT / "Cargo.toml").open("rb") as manifest:
    VERSION = tomllib.load(manifest)["workspace"]["package"]["version"]
REPOSITORY = "https://github.com/nathaniel-may/ganzir"
TAG = f"v{VERSION}"
# The declared MSRV: `rust-version` in the root Cargo.toml. The pinned toolchain
# in rust-toolchain.toml builds, tests and verifies; the `msrv` job checks this one.
MSRV = "1.89"
LICENSES = ("LICENSE-MIT", "LICENSE-APACHE")
# Holds the private-name patterns; read once, then removed from the environment.
PRIVATE_PATTERNS_VARIABLE = "GANZIR_PRIVATE_PATTERNS"
# Adding a crate to the release requires a deliberate edit here.
SHIPPED = (
    "ganzir",
    "ganzir-config",
    "ganzir-config-live",
    "ganzir-config-live-sim",
    "ganzir-config-live-tokio",
    "ganzir-configurable",
    "ganzir-ecosystem-sim",
    "ganzir-ecosystem-tokio",
    "ganzir-log",
    "ganzir-log-sim",
    "ganzir-log-tokio",
    "ganzir-macros",
    "ganzir-requests",
    "ganzir-run",
    "ganzir-signal",
    "ganzir-signal-sim",
    "ganzir-signal-tokio",
    "ganzir-sim",
    "ganzir-test",
    "ganzir-time",
    "ganzir-time-sim",
    "ganzir-time-tokio",
    "ganzir-tokio",
)
INSTALL_RUST = "rustup toolchain install\nrustc --version"
INSTALL_VERUS = "verification/install-verus.sh"
# The oldest nightly whose rustdoc JSON cargo-public-api 0.53 reads.
PUBLIC_API_NIGHTLY = "nightly-2025-11-22"
CI_SHELL = ("bash", "--noprofile", "--norc", "-eo", "pipefail", "-c")
VERSION_CHECK = "python3 -I scripts/release.py version-check"
CI_COMMANDS = {
    "quality-gate": (
        INSTALL_RUST,
        "python3 -I scripts/check-design-basis.py",
        "python3 -I -m unittest discover -s scripts -p 'test_*.py'",
        "python3 -I scripts/release.py check",
        "cargo fmt --all --check",
        "cargo clippy --workspace --all-targets -- -D warnings",
        "cargo test --workspace",
        "cargo test --workspace --doc",
        "cargo test -p ganzir-run --features random",
        'RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps',
        "cargo build --target thumbv7em-none-eabi -p ganzir -p ganzir-macros -p ganzir-requests"
        " -p ganzir-run -p ganzir-ecosystem-sim -p ganzir-sim -p ganzir-time -p ganzir-signal"
        " -p ganzir-time-sim -p ganzir-signal-sim"
        " -p ganzir-configurable -p ganzir-config-live",
        "cargo build --target thumbv7em-none-eabi -p ganzir --features serde",
        "cargo test -p ganzir --features serde",
        "cargo build --target thumbv7em-none-eabi -p ganzir-time -p ganzir-signal"
        " -p ganzir-configurable -p ganzir-config-live --features serde",
        "cargo test -p ganzir-time -p ganzir-signal --features serde",
    ),
    "verus": (
        INSTALL_RUST,
        INSTALL_VERUS,
        "python3 -I verification/check-obligations.py",
        "cargo verus verify -p ganzir --features verus --fwd-verus-args-to roots"
        """ --config 'build.rustflags=["--cap-lints","warn"]' -- --no-cheating""",
        "verification/check-canary.sh",
        "verification/check-note.sh",
    ),
    "msrv": (
        "rustup toolchain install 1.89.0 --profile minimal",
        "cargo +1.89.0 check --locked --lib --all-features " + " ".join(f"-p {name}" for name in SHIPPED),
        "cargo +1.89.0 build --locked -p ganzir --features verus",
    ),
    "public-api": (
        INSTALL_RUST,
        f"rustup toolchain install {PUBLIC_API_NIGHTLY} --profile minimal",
        "cargo install --locked cargo-public-api --version 0.53.0",
        f"cargo +{PUBLIC_API_NIGHTLY} public-api -p ganzir --features serde -sss > public-api/ganzir.txt",
        f"for crate in {' '.join(name for name in SHIPPED if name != 'ganzir')}; do"
        f' cargo +{PUBLIC_API_NIGHTLY} public-api -p "$crate" --all-features -sss > "public-api/$crate.txt"; done',
        'test -z "$(git status --porcelain -- public-api)"'
        " || { git status --short -- public-api; git diff -- public-api; exit 1; }",
    ),
    # cargo-semver-checks against the newest `v*` tag. At a release candidate
    # the version's bump gives the release type. Step 2 runs it, so it gates
    # releases. CI installs the tool and changie with Actions, so the
    # rehearsal needs both on PATH.
    "semver": (
        INSTALL_RUST,
        "python3 -I scripts/release.py semver",
    ),
    # ci() skips it: a release candidate passes only once Publish release has tagged it.
    "version": (VERSION_CHECK,),
}
STEPS = (
    "Preconditions",
    "CI checks",
    "Coverage",
    "Publishable crates",
    "Package metadata",
    "Registry names",
    "Package file lists",
    "Publication dry runs",
    "Package archives",
    "Private names",
    "Standalone Quickstart",
    "Dependency identity",
    "Final working tree",
    "Release report",
)
# Steps that only a crates.io release needs; a Git release skips them.
CRATES_IO_ONLY = frozenset(("Registry names", "Package file lists", "Publication dry runs", "Package archives"))


class CheckFailed(Exception):
    """A check identified a release blocker."""


class RegistryRedirects(HTTPRedirectHandler):
    def redirect_request(self, request, file, code, message, headers, url):
        return None


def require(condition, message):
    if not condition:
        raise CheckFailed(message)


def toml(path):
    with path.open("rb") as file:
        return tomllib.load(file)


def details(title, body):
    return f"<details>\n<summary>{title}</summary>\n\n````text\n{body}\n````\n\n</details>"


def package_args():
    return [option for name in SHIPPED for option in ("-p", name)]


def ci_commands(path):
    """Read run commands from the release workflow's block-style steps."""
    lines = path.read_text().splitlines()
    commands = {job: [] for job in CI_COMMANDS}
    mapping_key = re.compile(r"""(['"]?)([\w-]+)\1\s*:\s*(.*)""")
    in_jobs = False
    seen_jobs = set()
    in_steps = False
    job = None
    job_keys = set()
    step_keys = set()
    in_with = False
    index = 0
    while index < len(lines):
        number = index + 1
        line = lines[index]
        index += 1
        stripped = line.lstrip(" ")
        if not stripped.strip() or stripped.startswith("#"):
            continue
        indent = len(line) - len(stripped)
        if indent == 0:
            in_jobs = bool(re.fullmatch(r"""(?:jobs|'jobs'|"jobs")\s*:\s*(?:#.*)?""", line))
            job = None
            continue
        if not in_jobs:
            continue
        if indent == 2:
            heading = mapping_key.fullmatch(stripped)
            require(heading, f"ci.yml:{number} use a block-style release job: {stripped}")
            job = heading[2]
            require(job in commands, f"ci.yml:{number} unexpected release workflow job {job!r}")
            require(job not in seen_jobs, f"ci.yml:{number} duplicate release workflow job {job!r}")
            require(
                not heading[3] or heading[3].startswith("#"),
                f"ci.yml:{number} use a block-style release job for {job!r}",
            )
            seen_jobs.add(job)
            job_keys.clear()
            in_steps = False
            continue
        if job is None:
            continue
        if indent == 4:
            field = mapping_key.fullmatch(stripped)
            require(field, f"ci.yml:{number} {job}: unsupported job field {stripped!r}")
            key = field[2]
            require(key not in job_keys, f"ci.yml:{number} {job}: duplicate job key {key!r}")
            job_keys.add(key)
            in_steps = key == "steps"
            if in_steps:
                require(not field[3] or field[3].startswith("#"), f"ci.yml:{number} {job}: expected block-style steps")
                step_keys.clear()
                in_with = False
            continue
        if not in_steps:
            continue

        if indent == 6 and stripped.startswith("- "):
            step_keys.clear()
            field = mapping_key.fullmatch(stripped[2:])
            require(field, f"ci.yml:{number} {job}: use a block-style run step: {stripped}")
        elif indent == 8 and step_keys:
            field = mapping_key.fullmatch(stripped)
        elif indent > 8 and in_with:
            continue
        else:
            field = None
        require(field, f"ci.yml:{number} {job}: unsupported step syntax {stripped!r}")
        key, value = field.groups()[1:]
        require(key in {"name", "uses", "with", "run"}, f"ci.yml:{number} {job}: unsupported step key {key!r}")
        require(key not in step_keys, f"ci.yml:{number} {job}: duplicate step key {key!r}")
        require(not value.startswith(("&", "*")), f"ci.yml:{number} {job}: unsupported step value {value!r}")
        step_keys.add(key)
        in_with = key == "with"
        if key != "run":
            continue

        command = value
        if command == "|":
            body = []
            while index < len(lines):
                child = lines[index]
                if child.strip() and len(child) - len(child.lstrip()) <= 8:
                    break
                body.append(child.strip())
                index += 1
            command = "\n".join(body).rstrip("\n")
            require(command == INSTALL_RUST, f"ci.yml:{number} unexpected run block: {command!r}")
        else:
            for following in range(index, len(lines)):
                child = lines[following]
                content = child.strip()
                if content and not content.startswith("#"):
                    require(
                        len(child) - len(child.lstrip()) <= 8,
                        f"ci.yml:{number} run command continues at line {following + 1}: {content!r}",
                    )
                    break
        commands[job].append((number, command))

    for job, expected in CI_COMMANDS.items():
        actual = commands[job]
        for index, (number, command) in enumerate(actual):
            want = expected[index] if index < len(expected) else "(end of job)"
            require(command == want, f"ci.yml:{number} {job}: unexpected run command {command!r}; expected {want!r}")
        if len(actual) < len(expected):
            location = f":{actual[-1][0]}" if actual else ""
            raise CheckFailed(f"ci.yml{location} {job}: missing run command {expected[len(actual)]!r}")
    return [command for job in CI_COMMANDS for _, command in commands[job]]


def registry_path(name):
    if len(name) <= 2:
        return f"{len(name)}/{name}"
    if len(name) == 3:
        return f"3/{name[0]}/{name}"
    return f"{name[:2]}/{name[2:4]}/{name}"


def dependency_tables(manifest, sections):
    for scope in (manifest, *manifest.get("target", {}).values()):
        for section in sections:
            yield section, scope.get(section, {})


def dependency_spec(value):
    return {"version": value} if isinstance(value, str) else value


def readme_section_blocks(text, heading):
    heading_count = 0
    blocks = {"toml": [], "rust": []}
    section = None
    fence = None
    language = None
    body = []
    for line in text.splitlines(keepends=True):
        if fence:
            if re.fullmatch(r" {0,3}" + re.escape(fence[0]) + r"{" + str(len(fence)) + r",}\s*", line):
                if section == heading and language in blocks:
                    blocks[language].append("".join(body))
                fence = None
            else:
                body.append(line)
            continue
        opening = re.fullmatch(r" {0,3}(`{3,}|~{3,})([^\n]*)\n?", line)
        if opening:
            fence = opening[1]
            language = re.split(r"[,\s]", opening[2].strip(), maxsplit=1)[0]
            body = []
            continue
        section_heading = re.fullmatch(r" {0,3}#{1,6}\s+(.+?)\s*#*\s*", line)
        if section_heading:
            section = section_heading[1]
            heading_count += section == heading
    require(heading_count == 1, f"README.md must have exactly one {heading!r} heading")
    for language, label in (("toml", "TOML"), ("rust", "Rust")):
        require(len(blocks[language]) == 1, f"README.md {heading!r} must have exactly one fenced {label} block")
    return blocks["toml"][0], blocks["rust"][0]


def ganzir_dependency(spec, crates_io):
    """Whether a README dependency names a Ganzir release the way this mode publishes it."""
    if crates_io:
        return set(spec) <= {"version", "features", "default-features"} and spec.get("version") == VERSION
    return set(spec) <= {"git", "tag", "features", "default-features"} and spec.get("git") == REPOSITORY and spec.get("tag") == TAG


class Rehearsal:
    def __init__(self, scratch, patterns, crates_io=False, skip_private_names=False):
        self.scratch = scratch
        self.patterns = patterns
        self.skip_private_names = skip_private_names
        self.crates_io = crates_io
        self.candidate = None
        self.dev_only = set()
        self.env = dict(os.environ, CARGO_TERM_COLOR="never")
        self.lines = ["# Ganzir release rehearsal"]
        self.channel = toml(ROOT / "rust-toolchain.toml")["toolchain"]["channel"]
        self.archives = None
        self.consumer = scratch / "quickstart"
        self.external_env = dict(self.env, RUSTUP_TOOLCHAIN=self.channel)
        self.consumer_env = dict(self.external_env, CARGO_TARGET_DIR=str(self.consumer / "target"))
        if not crates_io:
            self.isolate_consumer()
        self.last_command = None
        self.started = time.monotonic()

    def isolate_consumer(self):
        """Give the consumer a Cargo home of its own and resolve the release tag from a local mirror.

        Cargo fetches a Git dependency's source even when `[patch]` replaces every
        crate in it, so the tag must exist. The mirror holds only the candidate
        commit under the tag. Its own Cargo home keeps that tag out of the
        caller's Git cache, where Cargo would keep treating it as the release.
        """
        home = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo"))
        isolated = self.scratch / "cargo-home"
        isolated.mkdir()
        for name in ("config.toml", "config"):
            if (home / name).is_file():
                shutil.copy2(home / name, isolated / name)
        count = int(self.consumer_env.get("GIT_CONFIG_COUNT", "0") or "0")
        self.consumer_env.update({
            "CARGO_HOME": str(isolated),
            "CARGO_NET_GIT_FETCH_WITH_CLI": "true",
            "GIT_CONFIG_COUNT": str(count + 1),
            f"GIT_CONFIG_KEY_{count}": f"url.{(self.scratch / 'mirror.git').as_uri()}.insteadOf",
            f"GIT_CONFIG_VALUE_{count}": REPOSITORY,
        })

    def checkout(self):
        """Check out the candidate commit, and mirror it under the release tag."""
        if self.candidate is None:
            head = self.run(["git", "rev-parse", "HEAD"]).stdout.strip()
            mirror = self.scratch / "mirror.git"
            self.run(["git", "init", "--quiet", "--bare", str(mirror)])
            self.run(["git", "push", "--quiet", str(mirror), f"{head}:refs/tags/{TAG}"])
            candidate = self.scratch / "candidate"
            self.run(["git", "-c", "advice.detachedHead=false", "clone", "--quiet", "--branch", TAG, str(mirror), str(candidate)])
            checked_out = self.run(["git", "rev-parse", "HEAD"], cwd=candidate).stdout.strip()
            require(checked_out == head, f"candidate checkout is at {checked_out}, expected {head}")
            self.record(f"Candidate `{head}` checked out and mirrored as tag `{TAG}`.")
            self.candidate = candidate
        return self.candidate

    def sources(self):
        """Each shipped crate's directory as the consumer receives it."""
        if self.crates_io:
            return self.unpack()
        crates = self.checkout() / "crates"
        return {name: crates / name for name in SHIPPED}

    def redact(self, message):
        for pattern in self.patterns:
            message = pattern.sub("[redacted]", message)
        return message

    def record(self, text):
        self.lines.append(text)

    def run(self, command, *, cwd=ROOT, env=None, timeout=None, record=True):
        self.last_command = shlex.join(command)
        if record:
            self.record(f"- `{self.last_command}`")
            print(self.redact(self.last_command), flush=True)
        result = subprocess.run(
            command, cwd=cwd, env=self.env if env is None else env, timeout=timeout,
            capture_output=True, text=True, errors="replace",
        )
        if result.returncode:
            output = "\n".join(part.strip() for part in (result.stdout, result.stderr) if part.strip())
            raise CheckFailed(f"exit {result.returncode}\n" + "\n".join(output.splitlines()[-30:]))
        return result

    def cargo(self, *args, **kwargs):
        return self.run(["cargo", *args], **kwargs)

    def clean(self):
        dirty = self.run(["git", "status", "--porcelain"]).stdout
        require(not dirty, f"dirty tree\n{dirty.rstrip()}")

    def identify(self):
        head = self.run(["git", "rev-parse", "HEAD"]).stdout.strip()
        self.record(f"Head `{head}`")
        self.record(f"Mode `{'crates.io' if self.crates_io else f'Git tag {TAG}'}`")
        self.record(f"OS `{platform.platform()}`")

    def preconditions(self):
        self.clean()
        self.identify()
        # CI installs these with Actions, so step 2 cannot run their install commands.
        for tool, probe in (("changie", ["changie", "--version"]), ("cargo-semver-checks", ["cargo", "semver-checks", "--version"])):
            installed = shutil.which(probe[0]) and subprocess.run(probe, capture_output=True).returncode == 0
            require(installed, f"{tool} is not installed; .github/workflows/ci.yml names the version CI uses")
        self.run(["rustup", "toolchain", "install", self.channel])
        rustc = self.run(["rustc", "--version"]).stdout.strip()
        self.record(f"Rust `{rustc}`")
        require(
            rustc.split()[:2] == ["rustc", self.channel],
            f"toolchain version mismatch: expected Rust {self.channel}, got {rustc}",
        )
        self.record(f"Cargo `{self.cargo('--version').stdout.strip()}`")

    def ci(self):
        for command in ci_commands(WORKFLOW):
            if command == VERSION_CHECK:
                self.record("Skipped: the Version check, which a release candidate passes once Publish release tags it.")
                continue
            if command == INSTALL_VERUS:
                # Check the install exit status before evaluating its PATH export.
                result = self.run([
                    *CI_SHELL, 'exports=$(verification/install-verus.sh); eval "$exports"; printf "%s\\n" "$PATH"',
                ])
                self.env["PATH"] = result.stdout.strip()
                version = self.run(["verus", "--version"])
                self.record(details("Verus version", (version.stdout + version.stderr).strip()))
                continue
            result = self.run([*CI_SHELL, command])
            decisive = [
                line for line in (result.stdout + result.stderr).splitlines()
                if re.search(r"test result:|verification results|^check-|^design basis:|^rustc ", line)
            ]
            if decisive:
                self.record(details("Check output", "\n".join(decisive)))

    def coverage(self):
        result = self.cargo("test", "--workspace", "--locked", "--", "--list", "--format", "terse")
        tests = [
            re.sub(r" \(line \d+\)(?=: (?:test|benchmark)$)", "", line)
            for line in result.stdout.splitlines() if line.endswith((": test", ": benchmark"))
        ]
        self.record(f"{len(tests)} tests and benchmarks.")
        self.record(details("Coverage", "\n".join(sorted(tests))))

    def metadata(self):
        return json.loads(self.cargo("metadata", "--no-deps", "--locked", "--format-version", "1").stdout)["packages"]

    def publishable(self):
        packages = self.metadata()
        publishable = {p["name"] for p in packages if p["publish"] is None}
        missing = sorted(set(SHIPPED) - publishable)
        extra = sorted(publishable - set(SHIPPED))
        require(not (missing or extra), f"publishable crate set differs: missing {missing}; extra {extra}")
        for package in packages:
            if package["name"] not in publishable:
                require(package["publish"] == [], f"{package['name']} must have publish disabled")
        self.record(", ".join(sorted(publishable)))

    def package_metadata(self):
        packages = {p["name"]: p for p in self.metadata()}
        fields = ("version", "license", "repository", "documentation", "rust_version", "readme", "description")
        self.record("| Crate | " + " | ".join(fields) + " |\n| " + " | ".join(["---"] * (len(fields) + 1)) + " |")
        for name in SHIPPED:
            package = packages[name]
            expected = {
                "version": VERSION,
                "license": "MIT OR Apache-2.0",
                "repository": REPOSITORY,
                "documentation": f"https://docs.rs/{name}",
                "rust_version": MSRV,
            }
            for field, value in expected.items():
                require(package[field] == value, f"{name} {field}: expected {value!r}, got {package[field]!r}")
            require(package["readme"], f"{name} readme is missing")
            description = package["description"]
            require(
                description and description.strip() and "ADR-" not in description and "design-basis" + ":" not in description,
                f"{name} description is missing or contains an internal citation",
            )
            cells = [str(package[field]).replace("|", r"\|").replace("\n", " ") for field in fields]
            self.lines[-1] += "\n| " + " | ".join((name, *cells)) + " |"

    def registry_names(self):
        index = build_opener(RegistryRedirects())
        for name in SHIPPED:
            url = f"https://index.crates.io/{registry_path(name)}"
            self.last_command = f"GET {url}"
            try:
                with index.open(Request(url, method="GET"), timeout=30) as response:
                    versions = [json.loads(line)["vers"] for line in response if line.strip()]
                    raise CheckFailed(f"{name} is already indexed (HTTP {response.status}); versions: {', '.join(versions)}")
            except HTTPError as error:
                with error:
                    require(error.code == 404, f"{name}: registry returned HTTP {error.code}")
            self.record(f"- {name} is free (HTTP 404)")

    def file_lists(self):
        required = {"Cargo.toml", "src/lib.rs", "README.md", *LICENSES}
        for name in SHIPPED:
            result = self.cargo("package", "--list", "--locked", "-p", name)
            files = result.stdout.splitlines()
            self.record(details(name, "\n".join(files)))
            missing = sorted(required - set(files))
            excluded = [file for file in files if file.startswith("tests/") or file.endswith("COMPLEXITY-BUDGET.md")]
            require(not missing, f"{name} package file list is missing {', '.join(missing)}")
            require(not excluded, f"{name} package file list includes excluded paths: {', '.join(excluded)}")

    def packaging_warnings(self, result):
        warnings = {
            line.strip() for line in (result.stdout + "\n" + result.stderr).splitlines()
            if "warning:" in line
            and not re.search(r"warning: ignoring test .* as [`']tests/.*[`'] is not included in the published package", line)
            and "warning: aborting upload due to dry run" not in line
        }
        if warnings:
            self.record(details("Packaging warnings", "\n".join(sorted(warnings))))
        missing = sorted(line for line in warnings if "warning: manifest has no " in line)
        require(not missing, "\n".join(missing))

    def dry_run(self):
        result = self.cargo("publish", "--dry-run", "--locked", *package_args())
        self.packaging_warnings(result)
        order = re.findall(r"^\s*Uploading\s+(\S+) v", result.stderr, re.M)
        require(Counter(order) == Counter(SHIPPED), f"unexpected publication order: {order}")
        self.record("Publish order\n\n" + "\n".join(f"{i}. {name}" for i, name in enumerate(order, 1)))
        self.packaging_warnings(self.cargo("publish", "--dry-run", "--locked", "-p", "ganzir"))

    def unpack(self):
        if self.archives is None:
            target = self.scratch / "packaging"
            result = self.cargo("package", "--no-verify", "--locked", "--target-dir", str(target), *package_args())
            self.packaging_warnings(result)
            self.archives = {}
            for name in SHIPPED:
                package = f"{name}-{VERSION}"
                destination = self.scratch / "archives" / name
                with tarfile.open(target / "package" / f"{package}.crate", "r:gz") as archive:
                    # The manifest, sources and dereferenced licenses are plain files.
                    for member in archive.getmembers():
                        path = Path(member.name)
                        require(
                            path.parts and path.parts[0] == package and ".." not in path.parts
                            and (member.isfile() or member.isdir()),
                            f"{name} archive has an unexpected member: {member.name}",
                        )
                    archive.extractall(destination, filter="data")
                self.archives[name] = destination / package
        return self.archives

    def check_archives(self):
        archives = self.unpack()
        workspace_names = {p["name"] for p in self.metadata()}
        for name, directory in archives.items():
            for filename in LICENSES:
                license_file = directory / filename
                require(
                    license_file.is_file() and not license_file.is_symlink()
                    and license_file.read_bytes() == (ROOT / filename).read_bytes(),
                    f"{name} archive {filename} must be a regular file identical to the root license",
                )
            for section, table in dependency_tables(
                toml(directory / "Cargo.toml"), ("dependencies", "dev-dependencies", "build-dependencies"),
            ):
                for alias, value in table.items():
                    spec = dependency_spec(value)
                    require("path" not in spec, f"{name} archive {section}.{alias} retains a path")
                    require(
                        section != "dev-dependencies" or spec.get("package", alias) not in workspace_names,
                        f"{name} archive retains Ganzir dev-dependency {alias}",
                    )
        self.cargo(
            "build", "--locked", "--features", "verus", "--target-dir", str(self.scratch / "verus-target"),
            cwd=archives["ganzir"], env=self.external_env,
        )
        self.record("Archive licenses and normalized dependency tables checked. The packaged kernel builds with `verus`.")

    def private_names(self):
        if self.skip_private_names and not self.crates_io:
            # CI runs with this flag: the scan is an optional local step.
            self.record("Skipped: `--skip-private-names`; the private-name scan is an optional local step.")
            return
        require(self.patterns, "no private-name patterns given")
        if self.crates_io:
            trees = {
                name: (directory, sorted(path.relative_to(directory) for path in directory.rglob("*")))
                for name, directory in self.unpack().items()
            }
        else:
            candidate = self.checkout()
            files = self.run(["git", "ls-files", "-z"], cwd=candidate).stdout.split("\0")
            trees = {"candidate": (candidate, sorted(Path(file) for file in files if file))}
        for name, (directory, paths) in trees.items():
            for relative_path in paths:
                path = directory / relative_path
                relative = str(relative_path)
                where = f"{name} archive" if self.crates_io else "the candidate commit"
                require(not any(pattern.search(relative) for pattern in self.patterns), f"{where} contains a private filename")
                if path.is_file():
                    text = path.read_bytes().decode("utf-8", errors="surrogateescape")
                    require(
                        not any(pattern.search(text) for pattern in self.patterns),
                        f"{where} {relative} matches a private-name pattern",
                    )
        scanned = "All archives" if self.crates_io else "The candidate commit's tracked files"
        self.record(f"{scanned} passed the scan with {len(self.patterns)} private-name patterns.")

    def first_plugin(self):
        block, source = readme_section_blocks((ROOT / "README.md").read_text(), FIRST_PLUGIN_HEADING)
        manifest = tomllib.loads(block)
        where = f"README.md {FIRST_PLUGIN_HEADING!r}"
        require(manifest.get("dependencies"), f"{where} TOML block must include [dependencies]")
        require(
            manifest.keys() <= set(CONSUMER_DEPENDENCY_SECTIONS),
            f"{where} TOML block must only declare [dependencies] and [dev-dependencies]",
        )
        release = "a crates.io" if self.crates_io else f"a {TAG} Git"
        roots = set()
        for section in CONSUMER_DEPENDENCY_SECTIONS:
            dependencies = manifest.get(section, {})
            require(isinstance(dependencies, dict), f"{where} [{section}] must be a table")
            for name, value in dependencies.items():
                spec = dependency_spec(value)
                require(isinstance(spec, dict), f"{where} [{section}] dependency {name} must be a version or table")
                package = spec.get("package", name)
                if name.startswith("ganzir") or package in SHIPPED:
                    require(
                        name in SHIPPED and ganzir_dependency(spec, self.crates_io),
                        f"{where} dependency {name} must be {release} dependency: {spec}",
                    )
                    roots.add(name)

        directory = self.scratch / "first-plugin"
        self.cargo("new", "--lib", "first-plugin", cwd=self.scratch, env=self.external_env)
        original = (directory / "Cargo.toml").read_text()
        empty_section = "[dependencies]\n"
        require(original.endswith(empty_section), "cargo new did not leave an empty [dependencies] section")
        (directory / "src/lib.rs").write_text(source)
        self.write_consumer_manifest(original.removesuffix(empty_section) + block, roots, directory=directory)
        env = dict(self.consumer_env, CARGO_TARGET_DIR=str(directory / "target"))
        test = self.consumer_cargo("test", cwd=directory, env=env)
        require(re.search(r"^test (?:\w+::)*stops_cleanly \.\.\. ok$", test.stdout, re.M), "first-plugin cargo test did not pass stops_cleanly")
        self.record(details("First plugin tests", test.stdout.strip()))

    def quickstart_manifest(self):
        workspace = toml(ROOT / "Cargo.toml")["workspace"]
        example = toml(EXAMPLE / "Cargo.toml")
        package = example["package"]
        lines = [
            "[package]",
            f'name = {json.dumps(package["name"])}',
            f'version = {json.dumps(package["version"])}',
            f'edition = {json.dumps(workspace["package"]["edition"])}',
            f'rust-version = "{MSRV}"',
            "publish = false",
        ]
        roots = set()
        for section in CONSUMER_DEPENDENCY_SECTIONS:
            lines.extend(("", f"[{section}]"))
            for name, value in example.get(section, {}).items():
                reference = dependency_spec(value)
                if name.startswith("ganzir"):
                    require(name in SHIPPED, f"Quickstart example dependency {name} is outside the published set")
                    require("path" in reference, f"Quickstart example dependency {name} must use a path")
                    release = {"version": VERSION} if self.crates_io else {"git": REPOSITORY, "tag": TAG}
                    inherited = {}
                else:
                    require(reference.get("workspace"), f"Quickstart example dependency {name} must use the workspace")
                    inherited = dependency_spec(workspace["dependencies"][name])
                    release = {"version": inherited["version"]}
                actual_package = reference.get("package", inherited.get("package", name))
                require(actual_package == name, f"Quickstart example dependency {name} names package {actual_package}")
                features = sorted(set(reference.get("features", [])) | set(inherited.get("features", [])))
                defaults = reference.get("default-features", inherited.get("default-features", True))
                if features:
                    release["features"] = features
                if not defaults:
                    release["default-features"] = defaults
                fields = ", ".join(f"{key} = {json.dumps(value)}" for key, value in release.items())
                lines.append(f"{name} = {{ {fields} }}")
                roots.add(name)

        block = "\n".join(lines) + "\n"
        manifest = tomllib.loads(block)
        for section in CONSUMER_DEPENDENCY_SECTIONS:
            declared = manifest[section]
            references = example.get(section, {})
            require(declared.keys() == references.keys(), f"Standalone Quickstart [{section}] names differ from the example")
            for name, spec in declared.items():
                reference = dependency_spec(references[name])
                inherited = dependency_spec(workspace["dependencies"][name]) if reference.get("workspace") else {}
                features = set(reference.get("features", [])) | set(inherited.get("features", []))
                require(set(spec.get("features", [])) == features, f"Standalone Quickstart dependency {name} features differ from the example")
                defaults = reference.get("default-features", inherited.get("default-features", True))
                require(spec.get("default-features", True) == defaults, f"Standalone Quickstart dependency {name} default-features differs from the example")
        self.dev_only = (manifest["dev-dependencies"].keys() & set(SHIPPED)) - manifest["dependencies"].keys()
        return block, roots

    def patch_closure(self, roots):
        sources = self.sources()
        pending = set(roots) & sources.keys()
        visited = set()
        while pending:
            name = pending.pop()
            visited.add(name)
            manifest = toml(sources[name] / "Cargo.toml")
            for _, dependencies in dependency_tables(manifest, ("dependencies", "build-dependencies")):
                for alias, value in dependencies.items():
                    package = dependency_spec(value).get("package", alias)
                    if package in sources and package not in visited:
                        pending.add(package)
        return {name: sources[name] for name in sorted(visited)}

    def release_dependency(self):
        if self.crates_io:
            return f'version = "{VERSION}"'
        return f'git = "{REPOSITORY}"\ntag = "{TAG}"'

    def write_consumer_manifest(self, block, roots, *, directory=None, serde=False, documented=()):
        """Write the consumer manifest followed by the rehearsal's additions.

        `documented` names dev-dependencies to add as normal dependencies too,
        because `cargo doc -p` cannot select a crate that is only a dev-dependency.
        """
        manifest = block
        roots = set(roots)
        for name in sorted(documented):
            manifest += f"\n[dependencies.{name}]\n{self.release_dependency()}\n"
        if serde:
            for name in ("ganzir-time", "ganzir-signal"):
                if name not in roots:
                    manifest += f"\n[dependencies.{name}]\n{self.release_dependency()}\noptional = true\n"
                    roots.add(name)
            manifest += '\n[features]\nserde = ["ganzir/serde", "ganzir-time/serde", "ganzir-signal/serde"]\n'
        manifest += "\n[patch.crates-io]\n" if self.crates_io else f'\n[patch."{REPOSITORY}"]\n'
        for name, path in self.patch_closure(roots).items():
            manifest += f'{name} = {{ path = {json.dumps(str(path), ensure_ascii=False)} }}\n'
        ((directory or self.consumer) / "Cargo.toml").write_text(manifest)

    def consumer_cargo(self, *args, cwd=None, env=None, **kwargs):
        result = self.cargo(*args, cwd=cwd or self.consumer, env=env or self.consumer_env, **kwargs)
        unused = [line for line in result.stderr.splitlines() if re.search(r"patch .* was not used in the crate graph", line)]
        require(not unused, "\n".join(unused))
        return result

    def prepare_consumer(self):
        block, roots = self.quickstart_manifest()
        self.consumer.mkdir()
        for directory in ("src", "tests"):
            shutil.copytree(EXAMPLE / directory, self.consumer / directory)
        self.write_consumer_manifest(block, roots)
        return block, roots

    def quickstart(self):
        self.first_plugin()
        block, roots = self.prepare_consumer()
        test = self.consumer_cargo("test")
        self.record(details("Quickstart tests", test.stdout.strip()))
        # Compile before timing the example so the limit measures the run.
        self.consumer_cargo("build")
        run = self.consumer_cargo("run", timeout=60)
        self.record(details("Quickstart output", run.stdout.strip()))
        meta = self.consumer_metadata()
        names = sorted({package["name"] for package in meta if package["name"] in SHIPPED})
        self.write_consumer_manifest(block, roots, documented=self.dev_only)
        self.consumer_env["RUSTDOCFLAGS"] = "-D warnings"
        for name in names:
            self.consumer_cargo("doc", "--no-deps", "-p", name)
        self.write_consumer_manifest(block, roots, serde=True)
        self.consumer_cargo("build", "--features", "serde")
        for label, lockfile in (("Consumer", self.consumer / "Cargo.lock"), ("Workspace", ROOT / "Cargo.lock")):
            versions = [p["version"] for p in toml(lockfile)["package"] if p["name"] == "tokio"]
            self.record(f"- {label} Tokio versions: {', '.join(versions)}")

    def consumer_metadata(self):
        result = self.consumer_cargo("metadata", "--format-version", "1")
        return json.loads(result.stdout)["packages"]

    def dependency_identity(self):
        if not self.consumer.exists():
            block, roots = self.prepare_consumer()
            self.write_consumer_manifest(block, roots, serde=True)
        # Resolve with the extra feature enabled as well as checking the default graph.
        for options in ((), ("--features", "serde")):
            result = self.consumer_cargo("metadata", "--format-version", "1", *options)
            metadata = json.loads(result.stdout)["packages"]
            local = sorted(p["name"] for p in metadata if Path(p["manifest_path"]).resolve().is_relative_to(ROOT))
            self.record(f"- Packages from the checkout: {local}")
            require(not local, f"consumer resolves packages from the checkout: {', '.join(local)}")
            kernels = [p for p in metadata if p["name"] == "ganzir"]
            require(len(kernels) == 1, f"consumer resolves {len(kernels)} ganzir packages; expected one")
            kernel = kernels[0]
            expected = self.sources()["ganzir"] / "Cargo.toml"
            origin = "the unpacked archive" if self.crates_io else "the candidate checkout"
            require(
                kernel["version"] == VERSION and Path(kernel["manifest_path"]).resolve() == expected.resolve(),
                f"consumer kernel identity is not ganzir {VERSION} from {origin}",
            )

        duplicates = self.consumer_cargo("tree", "-d", "-e", "normal,build")
        require(not duplicates.stdout.strip() and "nothing to print" in duplicates.stderr, f"duplicate dependency versions:\n{duplicates.stdout}")
        self.record(duplicates.stderr.strip())
        inverted = self.consumer_cargo("tree", "-i", "ganzir", "-e", "normal")
        kernel_line = f"ganzir v{VERSION} ({self.sources()['ganzir']})"
        require(inverted.stdout.splitlines()[:1] == [kernel_line], f"unexpected kernel in reverse dependency tree:\n{inverted.stdout}")
        origin = "its archive" if self.crates_io else "the candidate checkout"
        self.record(f"- Reverse dependency tree root: `ganzir v{VERSION}` from {origin}.")
        workspace = self.cargo("tree", "-d", "--workspace", "--locked")
        self.record(details("Workspace duplicate dependency versions", (workspace.stdout + workspace.stderr).strip()))

    def human_checklist(self):
        steps = [
            "Copy the snapshot, keeping or dereferencing the license symlinks.",
            "Record the source commit.",
            "Run this script on the public commit with the private-name patterns and `--crates-io`."
            if self.crates_io
            else "Optionally, run this script locally on the public commit with the private-name patterns"
            " (`--private-pattern` or `GANZIR_PRIVATE_PATTERNS`); without them, pass `--skip-private-names`. CI skips the scan.",
            f"Tag the public commit `{TAG}`." if self.crates_io
            else f"Approve the release pull request, then run Publish release on its branch: it tags `{TAG}`,"
            " publishes the GitHub Release and merges the pull request.",
            *(("Publish in the recorded order.",) if self.crates_io else ()),
        ]
        self.record("### For the human\n\n" + "\n".join(f"{i}. {step}" for i, step in enumerate(steps, 1)))

    def rehearse(self, start):
        checks = (
            self.preconditions, self.ci, self.coverage, self.publishable,
            self.package_metadata, self.registry_names, self.file_lists, self.dry_run,
            self.check_archives, self.private_names, self.quickstart, self.dependency_identity,
            self.clean, self.human_checklist,
        )
        status = 0
        if start > 1:
            self.record(f"Partial run starting at step {start}.")
            self.identify()
        for number, (name, check) in enumerate(zip(STEPS, checks, strict=True), 1):
            if number < start:
                continue
            self.last_command = None
            self.record(f"## {number}. {name}")
            print(f"Step {number} {name}", flush=True)
            if name in CRATES_IO_ONLY and not self.crates_io:
                self.record("Skipped: crates.io only (run with `--crates-io`).")
                continue
            try:
                check()
            except (CheckFailed, OSError, ValueError, KeyError, tarfile.TarError, subprocess.SubprocessError) as error:
                command = f" [`{self.last_command}`]" if self.last_command else ""
                message = f"Step {number} {name} failed{command}: {error}"
                print(self.redact(message), file=sys.stderr)
                self.record(details("Failure", message))
                status = 1
                break
            self.record("Passed.")
        self.record(f"Exit {status} in {time.monotonic() - self.started:.2f} seconds.")
        REPORT.parent.mkdir(parents=True, exist_ok=True)
        REPORT.write_text(self.redact("\n\n".join(self.lines)) + "\n")
        print(f"Report: {REPORT}", flush=True)
        return status


def private_patterns(given, environ):
    """The private-name patterns: `given` plus each line of `GANZIR_PRIVATE_PATTERNS`.

    Removes the variable from `environ`, so no command the rehearsal runs, and
    no build script or test of the candidate, inherits the patterns.
    """
    return list(given) + environ.pop(PRIVATE_PATTERNS_VARIABLE, "").splitlines()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    if sys.version_info < (3, 11, 4):
        parser.error("Python 3.11.4 or newer is required")
    parser.add_argument("--private-pattern", action="append", default=[], metavar="REGEX")
    parser.add_argument(
        "--skip-private-names", action="store_true",
        help="skip step 10's private-name scan, an optional local step that CI skips",
    )
    parser.add_argument("--from", dest="start", type=int, choices=range(1, len(STEPS) + 1), default=1)
    parser.add_argument(
        "--crates-io", action="store_true",
        help=f"rehearse publication to crates.io instead of the Git tag {TAG}",
    )
    args = parser.parse_args()
    if args.skip_private_names and args.crates_io:
        parser.error("--skip-private-names is for a Git release; a crates.io rehearsal scans its archives")
    # Before the rehearsal copies the environment for the commands it runs.
    patterns = private_patterns(args.private_pattern, os.environ)
    try:
        compiled = [re.compile(pattern) for pattern in patterns if pattern.strip()]
    except re.error as error:
        parser.error(f"invalid private-name regex ({error.msg})")
    temporary_base = Path(tempfile.gettempdir()).resolve()
    if temporary_base.is_relative_to(ROOT):
        temporary_base = ROOT.parent
    with tempfile.TemporaryDirectory(prefix="ganzir-release-", dir=temporary_base) as scratch:
        rehearsal = Rehearsal(Path(scratch).resolve(), compiled, args.crates_io, args.skip_private_names)
        return rehearsal.rehearse(args.start)


if __name__ == "__main__":
    sys.exit(main())
