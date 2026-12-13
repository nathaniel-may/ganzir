---
kind: story
parents: [downstream-control, actionable-failures, reliable-composition]
related: []
evidence: []
---

# Compose an application

An application author composes plugins and chooses an Ecosystem. They want incompatible wiring and missing plugin requirements to point to an edit before any Message is delivered.

## Scope

Compile-time composition, Message declarations, naming and delivery.

## Unsupported shapes

Runtime plugin loading, real-time frame loops and data-plane queues.

## Product

- [request-lifecycle](../product/request-lifecycle.md)
- [witness-command-type](../product/witness-command-type.md)
- [plugin-preflight](../product/plugin-preflight.md)
- [plugin-names](../product/plugin-names.md)
- [fair-delivery](../product/fair-delivery.md)
- [order-independent-results](../product/order-independent-results.md)
- [public-api-components](../product/public-api-components.md)
- [fact-confirmation](../product/fact-confirmation.md)
- [plugin-isolation](../product/plugin-isolation.md)
- [messages-contract](../product/messages-contract.md)
