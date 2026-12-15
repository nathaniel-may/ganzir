---
kind: architecture
parents: [downstream-control, actionable-failures, admission]
related: [outcomes-re-enter, types-preserved-through-composition]
evidence:
  - claim: ecosystem-mismatch
    tier: compiler
    at: crates/ganzir/src/app.rs::add_plugin
    asserts: "The Plugin documentation’s compile-fail example adds an incompatible adapter to the AppBuilder, whose add_plugin bound requires a plugin for the same Ecosystem and Message enum."
  - claim: local-message-enum
    tier: test
    at: crates/ganzir-sim/tests/sim.rs::signal_plugin_runs_with_a_non_send_message_enum
    asserts: "The signal adapter runs an application whose Message enum includes an Rc-backed Fact."
---

# Adapters are keyed on an open Ecosystem

An application's `App` has one Ecosystem. Logic declares its Command and Outcome in `LogicDefinition`; an adapter for that logic implements the shared kernel `Adapter` trait and satisfies `AdapterFor<L>`. A plugin constructor receives the adapter. Pure logic without an adapter fits any Ecosystem. An Ecosystem's marker and its context and Hub types give adapters and runtimes a common interface. A downstream crate can implement the same Ecosystem's adapter, a new runtime for it, or a new Ecosystem.

An Ecosystem implements `Executes<M>` for the application Message enums its Hub can carry. `App::builder()` checks that bound at composition. Simulation can carry a Fact containing `Rc<str>` even when the application uses the signal adapter. Tokio requires `Send` on the enum because its Hub receives Outcomes from worker threads.

## Scope

Applies to composition and adapter typing. Each runtime drives its own App and the adapter may structure IO freely.

## Test

Can a copied runtime use the same Ecosystem adapters, and does the compiler reject a mismatched adapter at composition? A runtime-specific adapter or a mismatch the compiler accepts fails.

## Cases

- Pass — The example uses one composition function with interchangeable sim and tokio adapters.
- Fail — Keying on the concrete runtime would make a newtype or copy lose every adapter.

## Rejected

Supplying adapters separately permits missing or duplicate adapters. First-party markers in the kernel would force it to know Ecosystem-specific context types.

## Evidence

- **Ecosystem mismatch** (compiler). The Plugin documentation’s compile-fail example adds an incompatible adapter to the AppBuilder, whose add_plugin bound requires a plugin for the same Ecosystem and Message enum. [Source](../../../crates/ganzir/src/app.rs)
- **Local Message enum** (test). The signal adapter runs an application whose Message enum includes an Rc-backed Fact. [Source](../../../crates/ganzir-sim/tests/sim.rs)
