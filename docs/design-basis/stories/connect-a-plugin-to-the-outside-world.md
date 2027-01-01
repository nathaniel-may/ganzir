---
kind: story
parents: [expressible-and-replayable, actionable-failures]
related: []
evidence: []
---

# Connect a plugin to the outside world

A library author gives a plugin an adapter for each Ecosystem it runs in. The logic gives its adapter Commands, and what the adapter did comes back as Outcomes, so simulation can stand in for the real world.

## Scope

Adapters, Commands, Outcomes, and the Tokio and simulation Ecosystems.

## Unsupported shapes

IO inside logic, an adapter used across Ecosystems, or an Outcome reported to another plugin.

## Product

- [simulation-replay](../product/simulation-replay.md)
- [fault-exploration](../product/fault-exploration.md)
- [tokio-runtime-boundary](../product/tokio-runtime-boundary.md)
