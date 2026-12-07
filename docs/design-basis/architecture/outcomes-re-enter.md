---
kind: architecture
parents: [pure-logic, actionable-failures]
related: [pure-logic, one-queue, adapters-keyed-on-ecosystem, flows-served-in-turn]
evidence:
  - claim: outcome-owner
    tier: test
    at: crates/ganzir-sim/tests/sim.rs::plugins_sharing_an_outcome_type_each_receive_only_their_own
    asserts: "Each plugin reports the value from its own adapter despite sharing the Outcome type."
  - claim: wrong-owner
    tier: test
    at: crates/ganzir-sim/tests/sim.rs::an_outcome_from_the_wrong_owner_is_dropped
    asserts: "An Outcome tagged with a different owner produces no delivery to that owner."
  - claim: inert-construction
    tier: none
    asserts: "No generic check prevents arbitrary external adapter constructors from performing IO."
---

# Adapter Outcomes re-enter the queue

Logic gives its own adapter Commands. The adapter reports plain-data Outcomes through its Ecosystem. The runtime passes each Outcome with the owner it came from. The driver checks the declared type for that owner and admits valid Outcomes to its flow. Two plugins can use the same Outcome type. Commands run outside the queue and Witnesses see them; Outcomes are Messages for the owner's logic, also visible to Witnesses.

Construction takes plain values and is inert. IO begins once the instance is Starting. Every first-party plugin has a simulation adapter. One Command can run a complete linear operation with progress and completion Outcomes. Model a step in logic when its decisions need simulation or replay.

## Scope

Applies to effects during the instance and to constructor IO. Routing encapsulates a conversation within a trusted process.

## Test

Can outside input reach normal logic without an Outcome queued for that owner, or does an adapter constructor perform IO? Either fails when tracing its call sites through Preflight and delivery.

## Cases

- Pass — Two adapters reporting the same Outcome type each reach their own logic.
- Fail — Routing by Outcome type alone would make those plugins conflict in Preflight.

## Rejected

Ordinary Request handlers for adapters would make IO types shared protocol. A private sum type would make traces and tests unable to name the queue type without additional machinery. Routing by type alone would require an ownership map and Preflight uniqueness rule, losing the ability to use the same Outcome type in multiple plugins. Public Facts or Responses for adapter output would expose raw Outcomes and keep adapter Commands out of the Witness record.

## Evidence

- **Outcome owner** (test). Each plugin reports the value from its own adapter despite sharing the Outcome type. [Source](../../../crates/ganzir-sim/tests/sim.rs)
- **Wrong owner** (test). An Outcome tagged with a different owner produces no delivery to that owner. [Source](../../../crates/ganzir-sim/tests/sim.rs)
- **Inert construction** (none). No generic check prevents arbitrary external adapter constructors from performing IO.
