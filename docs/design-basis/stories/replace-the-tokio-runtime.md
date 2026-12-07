---
kind: story
parents: [downstream-control, reliable-composition]
related: []
evidence: []
---

# Replace the Tokio runtime

An application author swaps the first-party Tokio runtime for one with different behavior, such as its idle policy, threading or instrumentation, and keeps every Tokio adapter and plugin.

## Scope

The Tokio runtime's documented boundary and the Tokio Ecosystem it shares with adapters. Policy inside the runtime belongs to the replacement.

## Unsupported shapes

Changing what the kernel guarantees plugins, such as delivery order, Lifecycle order or one Message at a time, or what Witnesses see.

## Product

- [fair-delivery](../product/fair-delivery.md)
- [instance-id](../product/instance-id.md)
- [tokio-runtime-boundary](../product/tokio-runtime-boundary.md)
