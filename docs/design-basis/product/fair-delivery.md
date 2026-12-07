---
kind: product
parents: [compose-an-application, start-and-drain-an-instance, add-a-runtime, replace-the-tokio-runtime]
related: [flows-served-in-turn, choice-points, holds-gate-phases]
evidence:
  - claim: bounded-front-message-wait
    tier: test
    at: crates/ganzir-sim/tests/liveness.rs::adversarial_schedulers_keep_the_wait_bound_and_each_senders_order
    asserts: "An adversarial choice schedule preserves the bound for front Messages."
  - claim: sender-fifo
    tier: test
    at: crates/ganzir-sim/tests/liveness.rs::adversarial_schedulers_keep_the_wait_bound_and_each_senders_order
    asserts: "Each sender’s sequence matches its emission order under the explored scheduler."
  - claim: ordering-level
    tier: test
    at: crates/ganzir-sim/tests/sim.rs::preflight_checks_ordering_levels
    asserts: "Preflight rejects a level weaker than the plugin requires."
---

# Fair delivery bounds each front Message’s wait

## Scope

Covers delivery count and order for the admitted queue. It does not bound delay before an adapter reports, task execution or wall-clock latency.

## Decision

A Message at the front of its flow waits fewer than twice the flow count times the quantum deliveries, under any scheduler. A Fact's fan-out is one delivery. Backlog ahead of a Message in its own flow can add rounds, so a plugin that floods its own flow delays only itself.

Each sender's Messages are delivered in the order it sent them. An application has one ordering level: strict serializable by default, or serializable or causal when it weakens it. Strict serializable keeps a global order every handler sees, real-time order between Messages that did not wait together, and each sender's order. It does not keep arrival order across senders: a Message may be delivered before another sender's earlier-arrived Message that was also waiting. Each plugin declares the weakest level it works under.

An application level weaker than one of its plugins requires fails Preflight, which names the plugin and both levels. A plugin that declares a weaker level than it needs is not caught: it works only as long as the driver delivers that level strictly, which is not promised, and otherwise shows up as wrong behavior against the plugin's own declaration.

## Not promised

- That serializable or causal deliver anything weaker than strict serializable. The driver currently uses the strict schedule at all three levels.
- A bound on queue memory or on the work of taking in Outcomes under sustained overload. Waiting Messages still consume memory, and [queue backpressure](../mitigations/queue-backpressure.md) is missing.
- Which eligible flow is served next within the bound. That is the scheduler's choice ([order-independent results](order-independent-results.md)).

## Stability

In particular, a release may not loosen the wait bound, break a sender's order, make a level other than strict serializable the default, or let Preflight accept an application level weaker than a plugin requires. Any release may start delivering a weaker order at serializable or causal, and may change which eligible flow goes next.

## Rejected

Ordering simultaneous arrivals globally creates stronger ordering than strict serializability needs and loses the isolation of per-flow backlog.

## Test

Can an otherwise valid scheduler starve a front Message, break FIFO or violate the declared ordering level? A failing schedule rejects the change.

## Cases

- Pass — A busy flow cannot defer an Outcome already at the front of another flow beyond the bound.
- Fail — Global arrival-order FIFO lets the size of another flow’s backlog determine the wait.

## Evidence

- **Bounded front message wait** (test). An adversarial choice schedule preserves the bound for front Messages. [Source](../../../crates/ganzir-sim/tests/liveness.rs)
- **Sender fifo** (test). Each sender’s sequence matches its emission order under the explored scheduler. [Source](../../../crates/ganzir-sim/tests/liveness.rs)
- **Ordering level** (test). Preflight rejects a level weaker than the plugin requires. [Source](../../../crates/ganzir-sim/tests/sim.rs)
