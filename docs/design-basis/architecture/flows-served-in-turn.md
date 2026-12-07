---
kind: architecture
parents: [admission, actionable-failures]
related: [one-queue, outcomes-re-enter, choice-points, fair-delivery, request-lifecycle, queue-backpressure]
evidence:
  - claim: deadline-under-load
    tier: test
    at: crates/ganzir/tests/flows.rs::a_passed_deadline_is_seen_while_the_queue_never_empties
    asserts: "A continuously busy queue returns ShutdownDeadlineExceeded exactly ten ticks after Stopping begins."
  - claim: idle-wake
    tier: test
    at: crates/ganzir/tests/flows.rs::idle_wakes_at_the_deadline
    asserts: "Idle progress includes the current phase deadline as its wake time."
---

# The driver serves per-plugin flows in rounds

The queue has one flow per plugin and a driver flow for Lifecycle Messages. The driver flow takes its turn in the same rotation. A plugin's emitted Messages and accepted Outcomes wait together. A round gives each eligible flow up to the quantum, in FIFO order within that flow. A flow can become eligible mid-round. A Cancel and the driver's automatic Detached answer use the requester's flow.

Each pass to `Driver::step` supplies the time and the Outcomes already reported to the Hub when the step began. Reports still arriving belong to later steps. The driver checks a configured deadline each step and admits the valid batch before ordinary delivery. A runtime honors the `wake_at` returned on idle. The runtime or Ecosystem supplies settings, including phase durations and quantum, and chooses concurrency, batching and durability policy.

## Scope

Applies to queue, intake and the runtime side of deadlines. The driver guarantees a bound in deliveries. Elapsed time still depends on the runtime. Waiting Messages can use unbounded memory under sustained overload. See the [queue backpressure gap](../mitigations/queue-backpressure.md).

## Test

Trace a step while an adapter continually reports. Can a growing batch delay delivery or deadline checks indefinitely? Either outcome fails.

## Cases

- Pass — An idle runtime waits for the next Outcome or deadline, whichever occurs first.
- Fail — A runtime drains an unbounded live stream before calling step and never reaches the deadline check.

## Rejected

A single arrival-order FIFO lets one flow impose its backlog on every other flow. Timed epochs add idle delay. Deficit counters account for varying packet sizes, while each delivery here counts as one.

- **Serve the driver flow first.** Priority could let the driver flow starve the other flows. Rotation already gives `ShutdownRequested` a turn.
- **Isolate flows only at a weaker ordering level.** The weaker serializable level gives up real-time order. Flows preserve that order by reordering only Messages that waited together.
- **Give the kernel an inbox that adapters push into.** Sharing a kernel-owned inbox across threads would require synchronization in the effect-free kernel. The Ecosystem-owned Hub and the iterator passed to the driver centralize intake and preserve the kernel’s `no_std` and unsafe-code boundaries.

## Evidence

- **Deadline under load** (test). A continuously busy queue returns ShutdownDeadlineExceeded exactly ten ticks after Stopping begins. [Source](../../../crates/ganzir/tests/flows.rs)
- **Idle wake** (test). Idle progress includes the current phase deadline as its wake time. [Source](../../../crates/ganzir/tests/flows.rs)
