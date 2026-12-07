---
kind: story
parents: [downstream-control, actionable-failures, reliable-composition]
related: []
evidence: []
---

# Compose an application

An application author composes plugins and chooses an Ecosystem. Incompatible wiring fails before normal work begins.

## Scope

Compile-time composition, Message declarations, naming and delivery.

## Unsupported shapes

Runtime plugin loading, real-time frame loops and data-plane queues.

## Product

- [request-lifecycle](../product/request-lifecycle.md)
- [witness-command-type](../product/witness-command-type.md)
- [plugin-names](../product/plugin-names.md)
- [fair-delivery](../product/fair-delivery.md)
- [order-independent-results](../product/order-independent-results.md)
- [public-api-components](../product/public-api-components.md)
