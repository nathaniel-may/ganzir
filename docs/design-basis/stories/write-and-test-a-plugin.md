---
kind: story
parents: [actionable-failures, reliable-composition]
related: []
evidence: []
---

# Write and test a plugin

A plugin author works on a plugin for their own application or for other applications to import. They write its logic against the kernel's promises alone and test it without deploying an application: building one checks that its plugins fit together, one line checks determinism, and single handlers are driven directly. When their plugin needs other plugins to be present or wired in a particular way, they want the first test to point to the missing composition requirement.

## Scope

Message declarations, Request and cancel handlers, Holds, plugin names, composition checks and the test kit.

## Unsupported shapes

A handler that reads a clock, starts a task or performs IO itself. A plugin with an unchecked dependency on another plugin or on its place in the application.

## Product

- [request-lifecycle](../product/request-lifecycle.md)
- [holds-gate-phases](../product/holds-gate-phases.md)
- [plugin-preflight](../product/plugin-preflight.md)
- [plugin-names](../product/plugin-names.md)
- [order-independent-results](../product/order-independent-results.md)
- [simulation-replay](../product/simulation-replay.md)
- [fault-exploration](../product/fault-exploration.md)
- [public-api-components](../product/public-api-components.md)
- [fact-confirmation](../product/fact-confirmation.md)
- [plugin-isolation](../product/plugin-isolation.md)
- [messages-contract](../product/messages-contract.md)
