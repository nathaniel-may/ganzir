---
kind: story
parents: [reliable-composition, downstream-control]
related: []
evidence: []
---

# Add a runtime

A library author writes a runtime for a new Ecosystem, or a second runtime for an existing one. Plugins written for that Ecosystem then run on it unchanged, with the kernel's guarantees.

## Scope

Driving the kernel's driver: each step's time and Outcomes, honoring the idle `wake_at`, executing Commands, and giving every Witness the roster and RunStart before delivery.

## Unsupported shapes

Reordering Messages outside the choices the driver offers, delivering to logic concurrently, or dropping or reordering Outcomes from the Hub.

## Product

- [instance-id](../product/instance-id.md)
- [fair-delivery](../product/fair-delivery.md)
- [holds-gate-phases](../product/holds-gate-phases.md)
- [tokio-runtime-boundary](../product/tokio-runtime-boundary.md)
