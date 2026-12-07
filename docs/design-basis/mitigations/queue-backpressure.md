---
kind: mitigation
parents: [bounded-instance-failures]
related: [flows-served-in-turn]
evidence:
  - claim: queue-memory-bound
    tier: none
    asserts: "Sustained Outcome production can grow queue memory and the amount of intake work in one step."
---

# Queue backpressure

Fair flow rotation bounds how many deliveries a front Message waits. Under sustained overload, waiting Messages still consume memory and the work to take in an arrived Outcome batch grows with the backlog.

## Scope

Applies to waiting Messages and Outcome intake across the Hub and driver. The [flow contract](../architecture/flows-served-in-turn.md) governs delivery among eligible flows.

## Coverage

**Missing.** Backpressure needs the adapter to wait for capacity so every reported Outcome remains available to recording and replay. This requires cooperation from the Ecosystem's adapter context.

## Evidence

- **Queue memory bound** (none). Sustained Outcome production can grow queue memory and the amount of intake work in one step.
