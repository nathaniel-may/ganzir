# Ganzir

Ganzir is a Rust library for building message-driven control-plane applications. For teams using coding agents, its plugin model gives each change a clear place: application rules live in Logic, and Adapters handle interactions with the outside world. The same Logic runs on Tokio and in simulation, so it's easy to write unit tests for timing-sensitive errors.

## Architecture and Design

This design trades elegant, human-friendly developer ergonomics away to obtain these agent-friendly shapes. The ease of writing an application on top of Ganzir without the aid of an agent is not a goal of the library.

Ganzir is best suited for control-plane applications where interactions with the outside world define the main performance characteristics. It is not well suited for high-throughput data-plane applications since all messages go through a single-threaded queue with strict serializability guarantees by default.

## Getting Started

See the [Glossary](docs/design-basis/glossary.md) for Ganzir's terms.
Ganzir needs Rust 1.89 or later. See [the release policy](#release-and-maintenance).

### Write and test a plugin

This plugin has one rule: when the application starts, request a clean shutdown. It uses two crates, ganzir for the plugin API and ganzir-macros for the application’s Message enum. The tests use ganzir-test to drive the handler directly and ganzir-sim to run the application.

Create a library with `cargo new --lib first-plugin`. Replace the empty `[dependencies]` section in `Cargo.toml` with this block:

```toml
[dependencies]
ganzir = { git = "https://github.com/nathaniel-may/ganzir", tag = "v0.4.0" }
ganzir-macros = { git = "https://github.com/nathaniel-may/ganzir", tag = "v0.4.0" }

[dev-dependencies]
ganzir-test = { git = "https://github.com/nathaniel-may/ganzir", tag = "v0.4.0" }
ganzir-sim = { git = "https://github.com/nathaniel-may/ganzir", tag = "v0.4.0" }
```

Put the plugin and its tests in `src/lib.rs`:

```rust,ignore
use std::{borrow::Cow, convert::Infallible};

use ganzir::{Logic, LogicDefinition, Out, ShutdownRequested, Started, Wiring};

// The macro includes the Lifecycle Messages. This plugin needs no others.
ganzir_macros::messages! { pub enum Msg {} }

pub struct StopOnStart;

impl LogicDefinition for StopOnStart {
    type Command = Infallible;
    type Outcome = Infallible;

    fn name() -> Cow<'static, str> {
        "stop-on-start".into()
    }
}

impl Logic<Msg> for StopOnStart {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
            out.send(ShutdownRequested);
        });
    }
}

#[test]
fn started_requests_shutdown() {
    let handled = ganzir_test::deliver(&mut StopOnStart, Msg::Started(Started))
        .expect("wired Started handler");
    assert!(handled.sent().eq([&Msg::ShutdownRequested(ShutdownRequested)]));
}

#[test]
fn stops_cleanly() {
    use ganzir::{App, ExitReason};
    use ganzir_sim::{Recorder, SimConfig, SimExit, run};

    let app = App::<_, Msg>::builder()
        .add_plugin(StopOnStart)
        .build()
        .expect("valid wiring");
    let result = run(app, SimConfig::default(), &mut Recorder::new());

    assert_eq!(result.exit, SimExit::Exited(ExitReason::Clean));
}
```

Run `cargo test`. Remove `out.send(ShutdownRequested)` and rerun the tests to see both fail. The direct test sees no shutdown request. The simulation test reports `Stalled` because the instance finishes starting with no work scheduled and no shutdown requested.

### Quickstart

[The Quickstart example](examples/quickstart/src/lib.rs) runs four timed work items on Tokio: a canceled trial and three regular items. A full run takes about 5 seconds. The work provider answers Requests through `OpenRequests`, and a separate plugin prints the `Progress` Facts.

```sh
git clone https://github.com/nathaniel-may/ganzir
cd ganzir
cargo run -p quickstart
cargo test -p quickstart
```

```text
Trial canceled
Item 1 completed
Item 2 completed
Item 3 completed
exited cleanly
```

Press Ctrl+C during a work item and a Hold keeps Stopping open until that work drains. For example, during item 2 the last two lines are `Item 2 drained during Stopping` and `exited cleanly`.

## Change one rule and see the test catch it

The release gate releases a candidate only when a check passed for that exact revision. [the release-check example](examples/release-check/src/lib.rs)
The gate releases if the check passed for the candidate revision, refuses as stale if it passed for another revision, or refuses as failed if the check failed.
The release gate's Logic decides with one function:

```rust,ignore
pub fn decide(candidate: &Revision, report: &CheckReport) -> ReleaseCommand {
    match report {
        CheckReport::Passed(checked) if checked == candidate => {
            ReleaseCommand::Release(candidate.clone())
        }
        CheckReport::Passed(checked) => ReleaseCommand::Refuse(Refusal::Stale {
            checked: checked.clone(),
        }),
        CheckReport::Failed(_) => ReleaseCommand::Refuse(Refusal::Failed),
    }
}
```

On `Started` the Logic commands its Adapter to read the check, and the Adapter reports the check as an Outcome.
The Logic hands that report to `decide` and commands the result.
Its simulated Adapter stands in for the check service.

A Witness sees every Command, so [the tests](examples/release-check/tests/release_check.rs) run the application in simulation under several seeds with a `Recorder` and compare the Commands it recorded:

```rust,ignore
#[test]
fn a_passing_check_for_an_older_revision_is_stale() {
    assert_eq!(
        commands(&CheckReport::Passed(OLDER)),
        ["ReadCheck", r#"Refuse(Stale { checked: Revision("a1b3d5e") })"#]
    );
}
```

Run them with `cargo test -p release-check`.
Then remove the revision comparison, so the first arm reads `CheckReport::Passed(_) =>`, and run them again.
The compiler prints `warning: unreachable pattern` for the second arm, and the stale test fails, because the gate now releases on a check for the wrong revision:

```text
---- a_passing_check_for_an_older_revision_is_stale stdout ----
assertion `left == right` failed
  left: ["ReadCheck", "Release(Revision(\"b2c4e6f\"))"]
 right: ["ReadCheck", "Refuse(Stale { checked: Revision(\"a1b3d5e\") })"]
```

## How an application fits together

An application is built from plugins, each a Logic and, optionally, an Adapter for one Ecosystem such as Tokio or the simulation.
`App::builder()` gives an `AppBuilder` to add them to, and `build()` checks that they fit together and gives the `App` a runtime runs.
Here is one check report in the release-check example, from the outside world to the record:

1. The Adapter executes the `ReadCheck` Command and reports `ReleaseOutcome::CheckRead(report)`. The Outcome waits in the Ecosystem's Hub.
2. At its next step, the runtime hands the Hub's Outcomes to the driver, which puts each one on its own plugin's flow. No other plugin can see an Outcome.
3. The driver delivers the Outcome to the plugin's Logic. Just before delivery, the Witness sees it, and a `Recorder` stores it as `Record::Delivered`.
4. The Logic's handler calls `decide` and issues `ReleaseCommand::Release` or `ReleaseCommand::Refuse`. The Witness sees the Command, and a `Recorder` stores it as `Record::Commanded` with the Command's `Debug` text.
5. The runtime gives the Command to the Adapter, which carries it out and reports `ReleaseOutcome::Done`. The Logic then sends `ShutdownRequested`, and the instance stops and exits.

Each crate serves one task, and an application may use, replace or ignore any crate but the kernel.

| Task | Crate | Role |
| --- | --- | --- |
| Writing a plugin | [`ganzir`](crates/ganzir/Cargo.toml) | Kernel, plugin composition, and Message delivery |
| Writing a plugin | [`ganzir-macros`](crates/ganzir-macros/Cargo.toml) | Macros for declaring Messages and wiring their types |
| Writing a plugin | [`ganzir-requests`](crates/ganzir-requests/Cargo.toml) | Helpers for tracking open and sent Requests |
| Writing a plugin | [`ganzir-test`](crates/ganzir-test/Cargo.toml) | Determinism and handler tests |
| Running simulation | [`ganzir-sim`](crates/ganzir-sim/Cargo.toml) | Virtual-time runtime with seeded scheduling, recording, and replay |
| Running simulation | [`ganzir-ecosystem-sim`](crates/ganzir-ecosystem-sim/Cargo.toml) | Simulation Ecosystem, clock, and Adapter context |
| Running simulation | [`ganzir-time-sim`](crates/ganzir-time-sim/Cargo.toml) | Simulation Adapter for the time plugin |
| Running simulation | [`ganzir-signal-sim`](crates/ganzir-signal-sim/Cargo.toml) | Simulation Adapter that delivers a signal at a chosen time |
| Running simulation | [`ganzir-config-live-sim`](crates/ganzir-config-live-sim/Cargo.toml) | Simulation Adapter for scripted config file revisions |
| Running simulation | [`ganzir-log-sim`](crates/ganzir-log-sim/Cargo.toml) | In-memory log capture for simulations |
| Deploying on Tokio | [`ganzir-tokio`](crates/ganzir-tokio/Cargo.toml) | Tokio runtime |
| Deploying on Tokio | [`ganzir-ecosystem-tokio`](crates/ganzir-ecosystem-tokio/Cargo.toml) | Tokio Ecosystem and Adapter context |
| Deploying on Tokio | [`ganzir-time-tokio`](crates/ganzir-time-tokio/Cargo.toml) | Tokio Adapter for the time plugin |
| Deploying on Tokio | [`ganzir-signal-tokio`](crates/ganzir-signal-tokio/Cargo.toml) | Tokio Adapter for Ctrl+C and Unix SIGTERM |
| Deploying on Tokio | [`ganzir-config-live-tokio`](crates/ganzir-config-live-tokio/Cargo.toml) | Tokio Adapter for watching and reloading config files |
| Deploying on Tokio | [`ganzir-log-tokio`](crates/ganzir-log-tokio/Cargo.toml) | Tokio logging adapter and tracing sink |
| Any runtime | [`ganzir-run`](crates/ganzir-run/Cargo.toml) | Instance IDs, runtime defaults, and run metadata for Witnesses |
| Any runtime | [`ganzir-time`](crates/ganzir-time/Cargo.toml) | Time plugin for clock readings and timers |
| Any runtime | [`ganzir-signal`](crates/ganzir-signal/Cargo.toml) | Signal plugin that requests shutdown |
| Any runtime | [`ganzir-configurable`](crates/ganzir-configurable/Cargo.toml) | Typed startup and live config schemas |
| Any runtime | [`ganzir-config`](crates/ganzir-config/Cargo.toml) | TOML bootstrap config loader and startup command resolution |
| Any runtime | [`ganzir-config-live`](crates/ganzir-config-live/Cargo.toml) | Config plugin that reports file revisions as Facts |
| Any runtime | [`ganzir-log`](crates/ganzir-log/Cargo.toml) | Log Witness, renderer, and live level plugin |

## Guarantees and limits

**Preflight.** When an application is built, before its first delivery, Preflight checks that its plugins fit together: every Request the application sends has exactly one handler, every Outcome is handled, and the application's ordering level satisfies every plugin.
Each plugin can also check the finished application's roster and report what to change.
Building returns the problems it found, so a runtime only ever gets a checked `App`, and an ordinary test shows that an application fits together:

```rust,ignore
fn application() -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>> {
    App::builder().add_plugin(StopOnStart)
}

#[test]
fn the_application_fits_together() -> Result<(), PreflightReport> {
    let _ = application().build()?;
    Ok(())
}
```

Any simulation test shows the same, since it needs an `App`.
A function that shares setup between tests returns an `AppBuilder`, as `application` does, so a test can add a plugin before it calls `build()`.

**Determinism checks.** `ganzir_test::determinism_test!` runs an application in simulation under several seeds and reports the failing seed with a `cargo test` command and a snippet that reruns that seed.
A passing check shows the run repeats, not that it is right: Logic that reads a wall clock can still pass under seeds that happen to see the same values.

**Replay.** A `Recorder` captures every choice the scheduler made and each run's simulation config, and `ganzir_sim::run_replay` reruns a recorded run from them.

**What the simulation represents.** The simulation runs the same Logic against simulated Adapters on a virtual clock. A test can exercise the delays, failures, and Outcomes those Adapters model.

**Proof.** Verus checks some properties of the key kernel functions. However, formal verification is extremely easy to accidentally weaken, and should be considered bonus coverage beyond the existing correctness measures.

**Queue growth under overload.** One plugin cannot starve the messages of other plugins, but memory use is not bounded ([queue backpressure](docs/design-basis/mitigations/queue-backpressure.md)).

**Secrets.** A Witness records the config `main` passes to `ganzir_sim::run_with` or `ganzir_tokio::run` as its `Debug` text, and a `Recorder` keeps it.
Pass secret _references_ in config and Messages. Resolve each reference inside the Adapter that needs it, and keep the resolved value out of recorded data, including Command Debug output.

## Release and maintenance

**Maturity.** Ganzir is released as Git tags of this repository and is not on crates.io. [The changelog](CHANGELOG.md) lists each release and how to upgrade to it.

**Compatibility.** For a published crate, a breaking change bumps the minor version before 1.0 (for example, 0.1 to 0.2) and the major version from 1.0 onward. Adding a Fact, Request or Outcome that an existing application must add to its enum is a breaking change for a published plugin. The [Message enum contract](docs/design-basis/architecture/message-enum-written-out.md) gives the mechanical edit. Cancellation support uses the driver’s existing Message variants and adds no enum entry. Local plugins carry no release obligation.

**Exhaustiveness.** A public type that application and library authors mostly read or print is `#[non_exhaustive]`, so a release can add a variant or field to it. A type where a new variant must break downstream code at compile time stays exhaustive, as `ChoicePoint` does for schedulers, and so does a config struct built with `..Default::default()`. Each such type's rustdoc says which it is. [`cargo-semver-checks`](https://github.com/obi1kenobi/cargo-semver-checks) decides what counts as breaking.

**Deprecations.** When a check moves to an earlier failure, for example when a `Miswired` exit becomes a Preflight error, its old variant stays, marked `#[deprecated]` and never constructed, until the next breaking release. Moving the check earlier preserves compatibility while the old variant remains available. Removing the variant in the same release would be a [breaking change](docs/design-basis/glossary.md) because code that matches on it stops compiling.

**MSRV.** The minimum supported Rust version (MSRV) is the `rust-version` in the root `Cargo.toml`, now 1.89. CI's MSRV job checks the published crates on it. Raising the MSRV is a breaking change and bumps the version as above. `rust-toolchain.toml` pins the newer toolchain that development, CI and Verus use, and bumping it does not change the MSRV.

**Release checks.** `cargo-semver-checks` gates releases: CI's Semver job checks every pull request against the newest release tag, and a breaking change passes only with a Breaking changes changelog entry. CI's Version job passes only when the workspace version is already released, so only a release pull request, once tagged, can change it.

**Cutting a release.** A release is two buttons with a review between them, and nothing publishes on a push to `main`. A maintainer runs **Prepare release** with a commit of `main` and the new version. It opens a release pull request with one commit that updates the changelog, the crate versions and every version pin. Once a maintainer approves it, they run **Publish release** on its branch. Publish rehearses the release, tags the commit `v<version>`, publishes a GitHub Release with that version's notes, and merges the pull request. Repository setup the release needs:

- `Version` is a required check in `main`'s ruleset.
- The release App has Contents and Pull requests (read and write).
- Release pull requests merge with the merge method, never squash or rebase; Publish release does this. If its merge fails after tagging, Publish prints the recovery that `AGENTS.md` also gives: merge the tag `v<version>` into a new branch from `main`, resolve, open a pull request and merge it with the merge method, then delete the release branch by hand.
- The `release` environment deploys only from `main` and `release/*`, and a ruleset lets only the release App create or update `release/*` branches; maintainers can still delete one. Publish release runs its workflow file as the release branch has it, so these settings decide who can change it.

**Public API.** Each published crate's public API is recorded in `public-api/<crate>.txt`. CI's Public API job regenerates the files and fails when they differ, so a change to the public API updates its file in the same pull request.

**Defaults.** Call out a changed default in the pull request. A [run record](docs/design-basis/product/instance-id.md) reports the resolved configuration.

**Features.** The Ganzir crates have no default features.

| Crate | Feature | What it adds |
| --- | --- | --- |
| `ganzir` | `serde` | Encode-only `Serialize` derives for `PluginId`, `Reply`, `RequestId`, Lifecycle Messages, `Cancel`, `Cancellation`, and `Canceled` |
| `ganzir` | `verus` | The `vstd` dependency for the Verus proof job, reserved for verification |
| `ganzir-run` | `random` | `InstanceId::random` using the operating system's generator |
| `ganzir-time` | `serde` | `Serialize` derives for the time plugin's Messages and `ganzir/serde` |
| `ganzir-signal` | `serde` | `Serialize` derives for the signal plugin's Messages and `ganzir/serde` |
| `ganzir-configurable` | `serde` | `Serialize` support for `TimeLimit` |
| `ganzir-config-live` | `serde` | `Serialize` support for live config Messages, plus the `ganzir/serde` and `ganzir-configurable/serde` features |

The log family uses Serde in its regular dependencies. `ganzir-log` enables `ganzir/serde` and `ganzir-config-live/serde` when used.

**License.** Licensed under either of

- Apache License, Version 2.0 (`LICENSE-APACHE` or <https://www.apache.org/licenses/LICENSE-2.0>)
- MIT license (`LICENSE-MIT` or <https://opensource.org/licenses/MIT>)

at your option.

**Maintainer and reports.** Ganzir is maintained by [@nathaniel-may](https://github.com/nathaniel-may).
Report bugs and ask questions in [GitHub issues](https://github.com/nathaniel-may/ganzir/issues).
Report a security problem, or anything that should not be public, privately through [GitHub's private vulnerability reporting](https://github.com/nathaniel-may/ganzir/security/advisories/new).

**LLM authorship.** All of Ganzir's code, tests and documentation were written by LLM coding agents at the direction of the maintainer.

**Further reading.**

- [Changelog](CHANGELOG.md)
- [Glossary](docs/design-basis/glossary.md)
- [Design basis](docs/design-basis/README.md)
- [Contributing](CONTRIBUTING.md)
- API docs for a revision: run `cargo doc --open -p ganzir` (or any crate's name) in a checkout of its tag.

## Inspired by

Ganzir draws on these papers and projects.

- The minimality principle keeps a concept in the kernel only if moving it out would prevent the system from working.
  Ganzir keeps the coordination every plugin would otherwise have to share and leaves the rest to plugins. [Jochen Liedtke, *On µ-Kernel Construction* (SOSP 1995)](https://dl.acm.org/doi/10.1145/224056.224075)
- The precedent for checking Ganzir's Lifecycle and Holds with a prover comes from the formally verified [seL4 microkernel](https://sel4.systems/).
- Ganzir fixes its plugins at compile time, following the example of tasks fixed at build time in [Hubris (Oxide Computer)](https://github.com/oxidecomputer/hubris).
- Ganzir takes the `App` and `Plugin` composition pattern and checks it at compile time and during Preflight.
  Bevy registers plugins at run time. Ganzir's composition checks run after all plugins have been added, following Bevy's `Plugin::finish` hook, which runs once all registered plugins are ready. Bevy gives that hook mutable access to its application. In Ganzir, a plugin reads the Plugin roster and reports problems. [Bevy](https://bevyengine.org/) · [`Plugin::finish`](https://docs.rs/bevy_app/0.17.2/bevy_app/trait.Plugin.html#method.finish)
- Ganzir's Requests, Facts, and Lifecycle draw on `gen_server` calls and casts and supervised start and stop in [Erlang/OTP](https://www.erlang.org/doc/system/design_principles.html).
- Ganzir's split between pure Logic and effectful Adapters draws on the caller-driven, I/O-free protocol logic of [Sans-IO](https://sans-io.readthedocs.io/).
- Specification monitors that observe a run and exploration of message orderings informed Ganzir's Witnesses and seeded scheduling. [The P language](https://github.com/p-org/P) · [Stateright](https://github.com/stateright/stateright)
- Deterministic simulation of async Rust informed Ganzir's approach. Ganzir keeps its kernel deterministic and simulates through a runtime and its Adapters. [madsim](https://github.com/madsim-rs/madsim) · [turmoil](https://github.com/tokio-rs/turmoil)
- Ganzir checks its kernel proof with [Verus](https://github.com/verus-lang/verus).
