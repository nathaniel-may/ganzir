---
kind: story
parents: [deployment-agnostic, expressible-and-replayable]
related: []
evidence: []
---

# Run many instances

An application author runs the same application as one instance or as many across machines, and tells each instance's record apart.

## Scope

Instance identity, what each run records, and the runtime vocabulary that carries them.

## Unsupported shapes

Kernel-owned distributed state or coordination; the application supplies them through its plugins' adapters.

## Product

- [instance-id](../product/instance-id.md)
