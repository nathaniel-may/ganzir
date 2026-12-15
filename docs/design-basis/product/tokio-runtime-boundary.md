---
kind: product
parents: [connect-a-plugin-to-the-outside-world, replace-the-tokio-runtime, add-a-runtime]
related: []
evidence:
  - claim: public-hub
    tier: compiler
    at: crates/ganzir-ecosystem-tokio/src/lib.rs::TokioHub
    asserts: "TokioHub is public and its report queue is parameterized by the application enum on the runtime side."
  - claim: bounded-intake
    tier: test
    at: crates/ganzir-tokio/tests/tokio.rs::continuous_outcomes_starve_neither_the_queue_nor_the_deadline
    asserts: "A busy adapter still allows delivery and the shutdown deadline to end the run."
  - claim: tokio-roster
    tier: test
    at: crates/ganzir-tokio/tests/tokio.rs::a_witness_gets_the_roster_once_then_what_the_run_started_with
    asserts: "The roster precedes RunStart and the resolved config precedes delivery."
  - claim: send-message-enum
    tier: compiler
    at: crates/ganzir-tokio/src/lib.rs
    asserts: "The compile-fail doctest rejects a Tokio application whose Message enum includes an Rc-backed Fact."
---

# A Tokio runtime can be replaced without its adapters

## Scope

Covers the Tokio Ecosystem that runtimes and adapters share, and the first-party Tokio runtime's boundary. Policy inside a runtime, such as its idle policy, threading or instrumentation, belongs to that runtime.

## Decision

A Tokio adapter is written for the Tokio Ecosystem and its own Outcome type, and never names the runtime or the application's Message enum. The Hub a runtime holds is public, so a copied or new runtime for the Tokio Ecosystem builds it and keeps every Tokio adapter. A runtime that declares its own Ecosystem gets none of them.

Logic receives one Message at a time on the runtime's calling thread, while adapter work runs on Tokio's worker threads, so work an adapter spawns is `Send + 'static`. Each step takes only the Outcomes that had arrived when it began, so an adapter that never stops reporting cannot starve delivery or a deadline. A Witness receives the roster, then the run's start record with the resolved settings, before the first delivery.

The compiler rejects an application Message enum that lacks `Send` at `App::builder()` and an adapter written for another Ecosystem when the adapter is added. Work spawned by a Tokio adapter must implement `Send + 'static` to compile.

## Not promised

- That an Outcome an adapter reports after the runtime has exited goes anywhere. It is dropped.
- The first-party runtime's policy: how it batches Commands, what it logs and how long its default deadlines are.

## Stability

In particular, a release may not make a Tokio adapter name the runtime or the Message enum, make the Hub private, or let a step take in Outcomes that arrive during it. Any release may change the first-party runtime's policy.

## Rejected

Encoding the concrete runtime or Message enum in the adapter signature couples independent crates. Moving a portable guarantee into the runtime loop would make a runtime copy responsible for reimplementing it.

## Test

Can a standalone runtime drain the Hub and use unchanged adapters without the adapters naming its runtime or Message enum, and can adapter activity starve a step or a configured deadline? A requirement to name either, or starvation, fails.

## Cases

- Pass — A copied runtime constructs a TokioHub with its public API, and a constantly reporting adapter still allows deadline exit.
- Fail — An adapter that injects the application enum itself cannot serve a different application unchanged.

## Evidence

- **Public hub** (compiler). TokioHub is public and its report queue is parameterized by the application enum on the runtime side. [Source](../../../crates/ganzir-ecosystem-tokio/src/lib.rs)
- **Bounded intake** (test). A busy adapter still allows delivery and the shutdown deadline to end the run. [Source](../../../crates/ganzir-tokio/tests/tokio.rs)
- **Tokio roster** (test). The roster precedes RunStart and the resolved config precedes delivery. [Source](../../../crates/ganzir-tokio/tests/tokio.rs)
- **Send Message enum** (compiler). The compile-fail doctest rejects a Tokio application whose Message enum includes an Rc-backed Fact. [Source](../../../crates/ganzir-tokio/src/lib.rs)
