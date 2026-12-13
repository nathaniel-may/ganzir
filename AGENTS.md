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

A release is the Prepare release workflow (`.github/workflows/release-prepare.yml`), run on `main`. It takes the version from the fragments' `auto` levels unless one is typed, batches the changelog, renames the `Upgrade` section to `Upgrade from v<previous>` and numbers its steps, moves every version and pin, and opens a release pull request. Its `dry_run` input prints the result instead. After the pull request merges and its checks pass, Tag release (`release-tag.yml`) creates the annotated tag and the GitHub Release. Only the commit that added the version file takes the tag, and only when it leaves no fragment in `.changes/unreleased/`: the release rehearsal checks the pull request's merge result, so if another pull request adds a fragment to `main` first, update the release pull request from `main` (its rehearsal then fails), close it and run Prepare release again. If such a commit reaches `main` anyway, Tag release refuses to tag or publish it: revert that merge on `main`, which puts the batched fragments back, then run Prepare release again for the same version. An existing tag counts only on that commit. If its Tag release run fails or is cancelled before tagging, every later push fails Tag release until that run is re-run, after re-running any required check that failed. If the tag was pushed but the GitHub Release was not published, use **Re-run all jobs** on that same run: its plan then only publishes the Release. The release App needs Contents and Pull requests (read and write). Tag release reads the required checks from the rulesets that apply to `main`, with the workflow's own token, and always requires every `ci.yml` job and the release rehearsal; it does not read classic branch protection. A release needs no repository secret; the release App's credentials are the `release` environment's secrets. The release rehearsal in CI runs without secrets and with `--skip-private-names`. The private-name scan is an optional local step: run `scripts/rehearse-release.py` by hand with `--private-pattern` or `GANZIR_PRIVATE_PATTERNS` (one regular expression per line), which the script removes from its environment before running anything, or pass `--skip-private-names` to skip it (a Git release only; `--crates-io` always scans). `python3 -I scripts/release.py prepare --dry-run` shows the same result locally.

Every pull request runs `scripts/release.py check`: all versions agree with the newest version in `CHANGELOG.md`, the fragments batch, `CHANGELOG.md` is what `changie merge` writes, and every file under `.changes/` ends with one newline. The Semver job compares each pull request with the newest `v*` tag, or, while a merged release is not tagged yet, with that release commit; a release pull request (one that adds `.changes/v<version>.md`) is compared with the release before it. A release pull request also runs the release rehearsal (`release-rehearsal.yml`).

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
