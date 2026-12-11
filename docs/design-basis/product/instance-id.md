---
kind: product
parents: [record-and-replay, run-many-instances, add-a-runtime, restart-itself, implement-a-distributed-protocol, replace-the-tokio-runtime]
related: [witness-command-type]
evidence:
  - claim: required-run-hook
    tier: compiler
    at: crates/ganzir-run/src/lib.rs::RunWitness
    asserts: "An implementation must provide run_started."
  - claim: seed-id
    tier: test
    at: crates/ganzir-run/tests/instance_id.rs::from_seed_is_pinned_by_test_vectors
    asserts: "Fixed seeds produce the pinned UUID values."
  - claim: resolved-record
    tier: test
    at: crates/ganzir-sim/tests/sim.rs::the_recorder_keeps_the_settings_and_config_that_ran_before_any_delivery
    asserts: "The recorded run contains the overridden settings and supplied config before delivery."
  - claim: portable-run
    tier: ci
    at: .github/workflows/ci.yml
    asserts: "The default build compiles without the random feature, and a separate check turns it on."
  - claim: recorded-driver-settings
    tier: test
    at: crates/ganzir-sim/tests/run_start.rs::the_recorded_config_replays_under_the_settings_that_ran
    asserts: "Replay uses the recorded simulation config, including its 250 ms Stopping deadline, and produces the same records."
---

# An instance has one id and a record of what ran

## Scope

Covers one run and its record. A persistent deployment name belongs in an application’s own config. Separate simulated instances sharing a trace need distinct seeds or distinct ids set in the `SimConfig::instance` field.

## Decision

`main` owns one `InstanceId` per instance. It makes the id before building the application, passes it to any constructor that needs it and gives the same id to the runtime. `ganzir-run` makes one from entropy behind its `random` feature, which is off by default, from a caller-supplied UUID, or deterministically from a seed for simulation. The id means nothing except as a label.

The kernel requires complete driver settings when an instance starts and supplies no defaults. Each Ecosystem states its own defaults through `ganzir-run`'s `DriverDefaults`, and the runtime resolves them with any overrides.

The runtime reports what ran through a required hook, `RunWitness::run_started`, once, after the roster and before the first delivery: the id, the resolved driver settings, the runtime's own config and the bootstrap config `main` supplied. Every kernel Witness hook also has a required body. A Witness that leaves out a hook, including a wrapper that forgets to forward one, fails to compile. A runtime that reports values other than the ones it used is wrong behavior against this documented contract, which only that runtime's tests catch.

## Not promised

- That `ganzir-run` builds on `no_std` targets. `no_std` enforces the [pure-logic](../principles.md#pure-logic) principle and is not a promise to application or library authors.
- Anything about an id beyond being a label, such as how a random id is generated.
- The format of a runtime config's `Debug` text. A Witness that needs the config reads the typed value back through `RuntimeConfig::as_any`.

## Stability

In particular, a release may not change the id `from_seed` gives any seed. Replay resolves the id from the recorded config and derives it from the recorded seed when there is no explicit id. A release may not make a Witness hook optional or report `run_started` after the first delivery.

## Cost

Every Witness writes every hook, even one with an empty body, and every Witness that implements `RunWitness` writes `run_started`. Accepted for [actionable failures](../goals.md#actionable-failures): a wrapper that doesn't forward a hook fails to compile instead of silently dropping the record.

## Rejected

- Having `main` construct the Witness with its own settings could record different values from the runtime's effective settings.
- A default empty `run_started` allows a wrapper to silently drop the record.
- A runtime-generated identity Fact would add a declaration and need ordering ahead of Starting. Constructors can already receive the id.
- A kernel config hook would forward a value but cannot report runtime-only settings.
- A distinct id type in each runtime would give a shared Witness or plugin two types for one label.
- A crate named `ganzir-witness` would obscure the use of its instance id by plugins and its driver defaults by Ecosystems.
- Defaults in `Driver::start` would make an Ecosystem-only policy part of the kernel.

## Test

Does the first-party runtime report the id and settings it actually uses before the first delivery? Omitting or substituting input fails.

## Cases

- Pass — A sim Witness sees the resolved settings and config before any delivery.
- Fail — Recording what main expected in a separate constructor could disagree with runtime overrides.

## Evidence

- **Required run hook** (compiler). An implementation must provide run_started. [Source](../../../crates/ganzir-run/src/lib.rs)
- **Seed id** (test). Fixed seeds produce the pinned UUID values. [Source](../../../crates/ganzir-run/tests/instance_id.rs)
- **Resolved record** (test). The recorded run contains the overridden settings and supplied config before delivery. [Source](../../../crates/ganzir-sim/tests/sim.rs)
- **Portable run** (ci). The default build compiles without the random feature, and a separate check turns it on. [Source](../../../.github/workflows/ci.yml)
- **Recorded driver settings** (test). Replay uses the recorded simulation config, including its 250 ms Stopping deadline, and produces the same records. [Source](../../../crates/ganzir-sim/tests/run_start.rs)
