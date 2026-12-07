---
kind: mitigation
parents: [bounded-instance-failures]
related: [holds-gate-phases]
evidence:
  - claim: busy-queue-exit
    tier: test
    at: crates/ganzir/tests/flows.rs::a_passed_deadline_is_seen_while_the_queue_never_empties
    asserts: "A busy queue returns ShutdownDeadlineExceeded with no outstanding Holds at Stopping entry time plus ten ticks."
---

# Lifecycle deadline backstop

A stuck setup, busy queue or provider waiting forever could keep an instance from starting or stopping.

## Scope

The backstop applies to configured phase deadlines during driver steps. A runtime must keep stepping. An application can select no deadline.

## Coverage

**Present** for configured deadlines. The driver tests the deadline even under queue load and its exit names the outstanding Holds.

## Evidence

- **Busy queue exit** (test). A busy queue returns ShutdownDeadlineExceeded with no outstanding Holds at Stopping entry time plus ten ticks. [Source](../../../crates/ganzir/tests/flows.rs)
