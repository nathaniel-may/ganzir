# Ganzir

A Rust library for building and replaying message-driven applications from plugins composed at compile time.

Before a design decision or a docs change, read and use the [design basis](docs/design-basis/README.md) to judge the change. Use the terms in [the glossary](docs/design-basis/glossary.md), including its Avoid lists.

## Where a change belongs

- The kernel provides the mechanism and expressive power that independent plugins and runtimes need. Apply [kernel admission](docs/design-basis/principles.md#admission) to new kernel API and update its [complexity budget](crates/ganzir/COMPLEXITY-BUDGET.md).
- A first-party crate is optional and replaceable through a documented boundary. Plugins preserve observable protocols, runtimes drive an App and honor the runtime contract, and Ecosystems define interfaces shared by adapters and runtimes. Macros expand to trait impls and test kits use public APIs. Extension methods that need only public API can live in first-party crates.
- Ganzir ships first-party plugins for starting, running and stopping with only the process. External work integrations belong in examples or application code. Examples are meant to read and copy.

## README versions

Dependency snippets pin the release the workspace version names. In-repo examples, including the Quickstart's clone, track the default branch. `.changie.yaml`'s `replacements` move the workspace version, the path dependency versions and every pin at a release. A new pin needs an entry there.

## Changelog

Add a Changie fragment for each pull request unless it touches only `docs/design-basis/`. Write for someone upgrading Ganzir. Run `changie new` or create a uniquely named `.yaml` file under `.changes/unreleased/` with `kind` (a label from `.changie.yaml`), `body` (the entry text), and `time` (an RFC 3339 timestamp). End the file with one newline. Don't edit `CHANGELOG.md` or the `.changes/v*.md` files by hand outside a release pull request.

### Releasing

1. **Prepare** on a clean branch at the tip of `main`. This needs [changie](https://changie.dev) 1.27.0 and no release credentials.

   ```sh
   git fetch origin main --tags && git switch -c release-0.5.0 origin/main
   python3 -I scripts/release.py prepare 0.5.0
   ```

   It edits the working tree and commits nothing. Each refusal says what to do. Review the diff and `.changes/v0.5.0.md`.
2. **Review.** Commit, push and open an ordinary pull request. Once its checks pass, merge it with a merge commit: Publish release requires the selected commit to raise the version of its first parent on `main`. If `main` moved, update the branch first so the checks run on what will merge. If that brings in a fragment, Semver fails: prepare again from the new tip.
3. **Publish.** Once CI passes on the merge commit, run the **Publish release** workflow on `main` with the pull request's number. It selects that commit, rehearses a consumer against it, tags it and creates the GitHub Release.

Between the merge and the publication, `main`'s version and dependency snippets name a tag that doesn't exist yet. Ordinary pull requests can keep merging. Publish before preparing the next release.

If publication fails, do what the message says and run it again with the same number. It creates only what is missing. It stops on a draft Release, or on a tag that points at another commit. Never move or delete a release tag. If the merged release can't be published and its tag doesn't exist yet, revert its pull request and prepare again. Never revert a tagged release: finish publishing it, or prepare a higher version. Semver fails when `main`'s version is below the newest tag.

If Publish keeps failing for a tagged release that has no GitHub Release, create the Release by hand from the tag's own notes:

```sh
TAG=v0.5.0
git fetch https://github.com/nathaniel-may/ganzir "refs/tags/$TAG" &&
  git show "FETCH_HEAD:.changes/$TAG.md" > "/tmp/$TAG.md" &&
  gh release create "$TAG" --repo github.com/nathaniel-may/ganzir --verify-tag --title "$TAG" --notes-file "/tmp/$TAG.md"
```

Repository settings: `main` requires the Quality gate, Verus, MSRV, Public API and Semver checks, and any rule on `v*` tags must let GitHub Actions create them. A release needs no secret, App or environment. To scan a candidate for private names, run `scripts/rehearse-release.py` locally with `--private-pattern` or `GANZIR_PRIVATE_PATTERNS` (one regular expression per line).

### What CI enforces

`scripts/release.py check` finds versions, pins, notes or a changelog that disagree. The Semver job compares each change with the previous release. A pull request that raises the version is checked against its own bump, and any other against the bump its unreleased fragments ask for (`changie next auto`). So compatibility is enforced per release: CI misses a breaking change without a fragment when an earlier unreleased fragment already asks for as large a bump, or while a release with as large a bump awaits publication. Write the fragment, and look for a missing one in review.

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
- `python3 -I -m unittest discover -s scripts -p 'test_*.py'` (the release scripts' tests; needs [changie](https://changie.dev) 1.27.0)
- `python3 -I scripts/release.py check` (versions, pins and the changelog agree)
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
