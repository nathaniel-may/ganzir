---
kind: story
parents: [downstream-control, actionable-failures, deployment-agnostic]
related: []
evidence: []
---

# Replace a component

A library author supplies a replacement for a first-party plugin or library, such as time, signal, requests, the macros or the test kit. Existing dependents keep their contracts.

## Scope

Plugin protocols and library APIs, including the simulation runtime and Ecosystem boundaries. A local declaration may need a mechanical edit.

## Unsupported shapes

Depending on another component's implementation detail or using an adapter across incompatible Ecosystems.

## Product

- [simulation-replay](../product/simulation-replay.md)
- [public-api-components](../product/public-api-components.md)
- [default-plugins](../product/default-plugins.md)
