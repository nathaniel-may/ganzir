---
kind: story
parents: [actionable-failures, reliable-composition]
related: []
evidence: []
---

# Write and test a plugin

A plugin author works on a plugin for their own application or for other applications to import. They write its logic against the kernel's promises alone and test it without a running application: Preflight and determinism in one line each, and single handlers driven directly.

## Scope

Message declarations, Request and cancel handlers, Holds, plugin names, and the test kit.

## Unsupported shapes

A handler that reads a clock, starts a task or performs IO itself; a plugin that is correct only next to particular plugins or in a particular position.

## Product

- [request-lifecycle](../product/request-lifecycle.md)
- [holds-gate-phases](../product/holds-gate-phases.md)
- [plugin-names](../product/plugin-names.md)
- [order-independent-results](../product/order-independent-results.md)
- [simulation-replay](../product/simulation-replay.md)
- [public-api-components](../product/public-api-components.md)
