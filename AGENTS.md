# Ganzir

A Rust library for building and replaying message-driven applications from plugins composed at compile time.

Before a design decision or a docs change, read and use the [design basis](docs/design-basis/README.md) to judge the change. Use the terms in [the glossary](docs/design-basis/glossary.md), including its Avoid lists.

## Where a change belongs

- The kernel provides the mechanism and expressive power that independent plugins and runtimes need. Apply [kernel admission](docs/design-basis/principles.md#admission) to new kernel API and update its [complexity budget](crates/ganzir/COMPLEXITY-BUDGET.md).
- A first-party crate is optional and replaceable through a documented boundary. Plugins preserve observable protocols, runtimes drive an App and honor the runtime contract, and Ecosystems define interfaces shared by adapters and runtimes. Macros expand to trait impls and test kits use public APIs. Extension methods that need only public API can live in first-party crates.
- Ganzir ships first-party plugins for starting, running and stopping with only the process. External work integrations belong in examples or application code. Examples are meant to read and copy.

## README versions

Dependency snippets pin the latest release tag. In-repo examples, including the Quickstart's clone, track the default branch. A release's preparation moves every pin to the new tag.

## Changelog

Add a Changie fragment for each pull request unless it touches only `docs/design-basis/`. Write for someone upgrading Ganzir. Run `changie new` or create a uniquely named `.yaml` file under `.changes/unreleased/` with `kind` (a label from `.changie.yaml`), `body` (the entry text), and `time` (an RFC 3339 timestamp).

For a release, run `changie batch v<version>`. If the batched version file has an `Upgrade` section, rename it to `Upgrade from v<previous>` and number its steps in order. Run `changie merge` and commit the changelog and changes under `.changes/`.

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
