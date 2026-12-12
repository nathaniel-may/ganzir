---
kind: architecture
parents: [downstream-control, actionable-failures, admission]
related: [one-queue, public-api-components, messages-contract]
evidence:
  - claim: missing-message
    tier: compiler
    at: crates/ganzir/src/message.rs::Contains
    asserts: "The Contains bound requires injection and projection for the Message and carries a diagnostic for a missing enum entry."
---

# An application writes out its Message enum

Declare protocol types and the application enum using `ganzir_macros::fact!`, `request!`, `outcome!`, `uses!` and `messages!`, or implement the equivalent kernel traits. The application enum lists the types its plugins use, their adapter Outcomes included. The macro supplies the kernel's Lifecycle Messages, Cancel and Cancellation. The kernel keeps traits and their diagnostics. The [release policy](../../../README.md#release-and-maintenance) records when adding a Message constitutes a breaking change.

## Scope

Applies to compile-time composition. It does not prescribe how an external generator produces the same local definition.

## Test

Does a missing type fail at composition with a diagnostic naming the declaration to edit? A change that silently accepts a plugin whose Messages cannot enter the enum fails.

## Cases

- Pass — Adding an adapter Outcome to a local application needs one local enum edit.
- Fail — Hiding the enum inside the plugin list would prevent readers of a trace from naming its Message type independently.

## Rejected

An implicit type-level sum makes enum types and diagnostics depend on the composition chain. A generator of the written enum belongs outside the kernel.

## Evidence

- **Missing message** (compiler). The Contains bound requires injection and projection for the Message and carries a diagnostic for a missing enum entry. [Source](../../../crates/ganzir/src/message.rs)
