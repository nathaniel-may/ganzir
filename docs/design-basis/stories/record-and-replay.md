---
kind: story
parents: [actionable-failures, expressible-and-replayable, deployment-agnostic]
related: []
evidence: []
---

# Record and replay

An application author records which instance ran and how it behaved. A library author can implement a Witness that preserves enough information to diagnose or replay a run.

## Scope

Resolved settings, record boundaries, Command rendering and seed/choice reproducibility.

## Unsupported shapes

Replaying unrecorded adapter IO or assuming trace compatibility across changed protocols.

## Product

- [order-independent-results](../product/order-independent-results.md)
- [instance-id](../product/instance-id.md)
- [witness-command-type](../product/witness-command-type.md)
- [simulation-replay](../product/simulation-replay.md)
