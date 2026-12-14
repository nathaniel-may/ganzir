# Ganzir

A Rust library for building and replaying message-driven applications from plugins composed at compile time.

Before a design decision or a docs change, read and use the [design basis](docs/design-basis/README.md) to judge the change. Use the terms in [the glossary](docs/design-basis/glossary.md), including its Avoid lists.

## Where a change belongs

- The kernel provides the mechanism and expressive power that independent plugins and runtimes need. Apply [kernel admission](docs/design-basis/principles.md#admission) to new kernel API and update its [complexity budget](crates/ganzir/COMPLEXITY-BUDGET.md).
- A first-party crate is optional and replaceable through a documented boundary. Plugins preserve observable protocols, runtimes drive an App and honor the runtime contract, and Ecosystems define interfaces shared by adapters and runtimes. Macros expand to trait impls and test kits use public APIs. Extension methods that need only public API can live in first-party crates.
- Ganzir ships first-party plugins for starting, running and stopping with only the process. External work integrations belong in examples or application code. Examples are meant to read and copy.

## README versions

Dependency snippets pin the latest release tag. In-repo examples, including the Quickstart's clone, track the default branch. `.changie.yaml`'s `replacements` list every place that names the release version: the workspace and path dependency versions in `Cargo.toml` and each `tag = "v…"` pin. A release moves them all. A new pin needs a new entry there, or `scripts/release.py check` fails.

## Changelog

Add a Changie fragment for each pull request unless it touches only `docs/design-basis/`. Write for someone upgrading Ganzir. Run `changie new` or create a uniquely named `.yaml` file under `.changes/unreleased/` with `kind` (a label from `.changie.yaml`), `body` (the entry text), and `time` (an RFC 3339 timestamp). End the file with one newline. Don't edit `CHANGELOG.md` or the `.changes/v*.md` files by hand outside a release pull request.

A release is two buttons with a review between them. Nothing runs a release step on a push to `main`.

1. **Prepare release** (`.github/workflows/release-prepare.yml`), run on `main` with `sha` (a full SHA of a commit on `main`), `version` and `dry_run`. It refuses unless the version is above the newest `v*` tag, its tag doesn't exist, no `release/*` branch exists (one release at a time), `.changes/unreleased/` at that commit has fragments, and the commit has `release-publish.yml` and the Version job. It creates `release/v<version>` at the commit with one commit, made with the release App's identity: `changie batch`, the `Upgrade` section renamed to `Upgrade from v<previous>` with numbered steps, `changie merge`, every version and pin, and `Cargo.lock`. Then it opens a pull request into `main` whose body is the version's changelog section. When the fragments suggest a higher bump than the typed version, the body's first line says so and names them; that never refuses. `dry_run` prints the version, the note, the section and the diff and opens nothing. `python3 -I scripts/release.py prepare --sha <sha> --version <version> --dry-run` does the same locally. Both workflows run `main`'s copy of `scripts/release.py` (`--root` points it at the checkout).
2. **Review and approval** of the release pull request. Its Version check fails until Publish release tags it.
3. **Publish release** (`release-publish.yml`), run on the `release/v<version>` branch. It stops at the first failed check, saying what to do: the branch name matches `Cargo.toml`'s version, the branch is one commit by the release App on a commit of `main`, the tag doesn't exist, no fragments are left and, unless the tip is already tagged (a re-run), the newest `v*` tag is on `main` (the previous release has merged; otherwise finish it first by running its Publish again or following its recovery), the branch merges into `main` without a conflict into a tree that passes `release.py check`, the open pull request's head is the tip and has an approval of it, its CI run at the tip has a finished Version job and is young enough to re-run (under 29 days), and the release rehearsal (Semver against the previous tag among it) passes. Checks 1–5 run `main`'s copy of `scripts/release.py`, so the release commit can't change them; the workflow file itself runs as the branch has it, which the repository settings below protect. It then creates the annotated tag, publishes the GitHub Release with `.changes/v<version>.md` as its notes, re-runs that pull request's Version check and waits for it, checks the merge with the newest `main` once more, and at once merges the pull request with the merge method using the App's token and deletes the branch. A re-run is safe: a tag already on the tip skips the tag and creates only a missing Release (or publishes a draft one with the approved notes), and a tag anywhere else refuses.

If the merge fails after tagging, Publish prints the one recovery. It keeps the tagged commit and writes nothing to `release/*`:

1. Create a branch from `main`: `git fetch origin main --tags && git switch -c merge-v<version> origin/main`.
2. Merge the release into it: `git merge v<version>`. Resolve any conflicts, keeping version `<version>` everywhere `release.py check` looks, and commit.
3. Push `merge-v<version>`, open a pull request into `main`, and merge it with the merge method once its checks pass. Its Version check passes, since its workspace version is the newest tag's.
4. Close the release pull request and delete `release/v<version>` by hand.

For the maintainer: add `Version` to `main`'s ruleset as a required check; give the release App Contents and Pull requests (read and write); merge release pull requests with the merge method, never squash or rebase; let the `release` environment deploy only from `main` and `release/*`; and add a ruleset that lets only the release App create or update `release/*` branches (leave deletion to maintainers, who delete a stale release branch by hand), since Publish runs its workflow file as the branch has it. A release needs no repository secret; the release App's credentials are the `release` environment's secrets (`RELEASE_APP_ID`, `RELEASE_APP_PRIVATE_KEY`). Publish's rehearsal runs without secrets and with `--skip-private-names`. The private-name scan is an optional local step: run `scripts/rehearse-release.py` by hand with `--private-pattern` or `GANZIR_PRIVATE_PATTERNS` (one regular expression per line), which the script removes from its environment before running anything, or pass `--skip-private-names` to skip it (a Git release only; `--crates-io` always scans).

Every pull request runs `scripts/release.py check`: all versions agree with the newest version in `CHANGELOG.md` (every published member uses `version.workspace = true`; unpublished members, such as the examples, keep their own), the fragments batch, `CHANGELOG.md` is what `changie merge` writes, and every file under `.changes/` ends with one newline. The Semver job compares each pull request with the newest `v*` tag, with `--release-type` from the unreleased fragments' highest `auto` level (`patch` with none); a release pull request has no fragments left, so its version's bump gives the type. The Version job (`release.py version-check`) passes only when the workspace version equals the newest `v*` tag's, or the pull request's head is exactly the commit tagged `v<workspace version>`.

## Rust

The exact stable toolchain in `rust-toolchain.toml` supplies rustfmt, Clippy and the `thumbv7em-none-eabi` target. Use it locally and in CI. A toolchain bump is a separate change.

Keep handlers private and use `#![deny(dead_code)]`. Every plugin's integration tests include `ganzir_test::determinism_test!`. A function that shares an application's setup between tests returns an `AppBuilder`. The [logic rules](docs/design-basis/principles.md#pure-logic) and [Message wiring](docs/design-basis/architecture/one-queue.md) give the design contracts.

Read [verification/AGENTS.md](verification/AGENTS.md) when changing or adding a function marked `verus_verify`, or when the Verus CI check fails.

## Dependencies

Fix advisories and yanks in `Cargo.lock`. Raise a `Cargo.toml` minimum only when Ganzir's code needs the newer version.

## Public API snapshots

To refresh the snapshots, install the Public API job's pinned nightly and `cargo-public-api`, run its `cargo +nightly-2025-11-22 public-api` commands from [the CI workflow](.github/workflows/ci.yml), and commit the files.

## Quality gate

Run before opening a PR, from the repository root:

- `python3 -I scripts/check-design-basis.py`
- `python3 -I -m unittest discover -s scripts -p 'test_*.py'` (the release script's unit tests)
- `python3 -I scripts/release.py check` (versions agree and the changelog is generated; needs [changie](https://changie.dev) 1.27.0)
- `cargo fmt --all --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --workspace`
- `cargo test --workspace --doc` (every doc example compiles and runs)
- `cargo test -p ganzir-run --features random` (the `random` feature is off by default, so its test runs here)
- `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps` (a broken intra-doc link fails the build)
- `cargo build --target thumbv7em-none-eabi -p ganzir -p ganzir-macros -p ganzir-requests -p ganzir-run -p ganzir-ecosystem-sim -p ganzir-sim -p ganzir-time -p ganzir-signal -p ganzir-time-sim -p ganzir-signal-sim -p ganzir-configurable -p ganzir-config-live` (proves the pure crates are `no_std`; the target comes with the pinned toolchain)
- `cargo build --target thumbv7em-none-eabi -p ganzir --features serde` (the kernel stays `no_std` with its optional `serde` feature on)
- `cargo test -p ganzir --features serde` (the kernel's own tests with its optional `serde` feature on)
- `cargo build --target thumbv7em-none-eabi -p ganzir-time -p ganzir-signal -p ganzir-configurable -p ganzir-config-live --features serde` (the time, signal and config crates stay `no_std` with their optional `serde` features on)
- `cargo test -p ganzir-time -p ganzir-signal --features serde` (the two plugins' own tests with their optional `serde` features on)

CI (`.github/workflows/ci.yml`) runs the same commands on every pull request and every push to `main`. A change to this list changes `ci.yml` in the same PR. A separate `Verus` job runs the commands in `verification/AGENTS.md`.
