---
kind: story
parents: [reliable-composition, expressible-and-replayable]
related: []
evidence: []
---

# Start and drain an instance

An application author starts and stops an instance while a library author's plugin finishes setup and drains cleanup.

## Scope

Lifecycle transitions, Holds, adapter work and terminal answers.

## Unsupported shapes

An unconditional teardown hook after incomplete setup, or waiting beyond a configured deadline.

## Product

- [fair-delivery](../product/fair-delivery.md)
- [holds-gate-phases](../product/holds-gate-phases.md)
- [request-lifecycle](../product/request-lifecycle.md)
- [default-plugins](../product/default-plugins.md)
