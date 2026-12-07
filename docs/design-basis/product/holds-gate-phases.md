---
kind: product
parents: [start-and-drain-an-instance, write-and-test-a-plugin, add-a-runtime, restart-itself]
related: [lifecycle-deadlines, kernel-verification, request-lifecycle, default-plugins, fair-delivery]
evidence:
  - claim: startup-gate
    tier: ci
    at: verification/spec/lifecycle.rs::starting_gate
    asserts: "The Starting transition is gated on settlement or exit. The job rejects deleting the pending-Command check."
  - claim: stopping-drain
    tier: ci
    at: verification/spec/lifecycle.rs::stopping_gate
    asserts: "Stopping exits only on settlement, a Stopping deadline exit, Miswired, or a scheduler halt. The deadline comparison has its own obligation."
  - claim: uninterrupted-starting
    tier: test
    at: crates/ganzir-sim/tests/sim.rs::shutdown_during_starting_lets_setup_finish_then_stops
    asserts: "The setup Outcome is delivered before Stopping and Started is absent."
  - claim: cleanup-demand
    tier: test
    at: crates/ganzir-sim/tests/sim.rs::a_timer_requested_on_stopping_fires_while_a_hold_waits_for_it
    asserts: "The timer requester emits its completion Fact and the run exits cleanly."
  - claim: hold-operations
    tier: ci
    at: crates/ganzir/src/driver.rs::absorb
    asserts: "Accepted gated delivery applies exactly the ordered Hold operations emitted by that delivery; invalid keys are rejected and keys cannot repeat."
  - claim: shutdown-provenance
    tier: ci
    at: crates/ganzir/src/driver.rs::step
    asserts: "A first delivered ShutdownRequested fills the shutdown record, later steps preserve it, and Stopping requires it."
  - claim: stable-phase-deadline
    tier: ci
    at: crates/ganzir/src/driver.rs::step
    asserts: "A phase clock starts once, configured deadlines stay fixed, and expiry requires the recorded phase deadline to have been reached."
  - claim: conditional-phase-progress
    tier: ci
    at: crates/ganzir/src/driver.rs::advance
    asserts: "After arrived Outcomes are queued, an applicable gate with no deadline due ends its phase, subject to the documented progress exclusions on the exploring path."
---

# Holds gate Starting and Stopping

## Scope

Covers gated phases, work draining and deadline exits. Providers classify their Requests and the runtime chooses durations. The Lifecycle has no `Stopped` Fact, periodic tick, `Restarted`, `Crashed`, pause and resume, or config reload: the runtime receives the exit reason, time comes from a plugin, a restart enters Starting like any other instance, a new Starting is where plugins recover after a crash, plugins can coordinate a pause, and config changes arrive as Facts.

## Decision

Starting and Stopping end only when every Hold is released, the queue is empty and no Command waits for its adapter, when the phase's deadline passes, on a `Miswired` delivery, or when an exploring scheduler [halts the instance](../architecture/choice-points.md). A plugin that needs several round trips places a Hold, which the instance issues and the plugin labels, and releases the key it received. A deadline exit reports each Hold still outstanding with its plugin and label. `ExitReason` is returned to the runtime.

Only the driver emits `Starting`, `Started` and `Stopping`: they are not `Fact`s, so a plugin that sends one fails to compile. Any plugin may emit `ShutdownRequested`, any number of times.

Misuse surfaces as follows. A Hold that is never released holds its phase until the deadline, and the exit names the Hold; with no deadline for that phase, the instance waits forever, which the simulation reports as stalled. A Hold key the instance did not issue to that delivery is `Miswired`. A Command alone only waits to execute, so a plugin that needs its Outcome processed before the phase ends and places no Hold sees the instance move on without it, against this documented convention.

## startup-gate

**Starting.** A delivered shutdown request leaves setup in progress. Once it completes, an instance with a shutdown request skips Running and enters Stopping. The Starting deadline still applies. When that setting is `none`, the Stopping limit, measured from the shutdown request, bounds the remaining wait. If both are `none`, that wait is unbounded. A Starting deadline exit skips Stopping.

## stopping-drain

**Stopping.** Providers stop bringing in outside work and declare how each Request behaves while draining.

1. Finish work that fits the remaining budget or costs nothing to finish. Respond with the protocol's Response when the result exists.
2. Stop work that will not finish in time. Once its adapter confirms the stop, close each such Request with `out.stopped(reply)`, under a Hold that lasts until the last confirmation.
3. Refuse new work that belongs to the stopping instance. Send a terminal answer without starting the work.
4. Continue serving cleanup Requests. A grace timer requested during Stopping under a Hold must fire so the requester can finish cleanup.

A requester releases any waiting Hold from its `Answer` handler, including the `Canceled` arm.

## Not promised

- That queued work is delivered after a deadline exit. Deadline exit can leave queued work undelivered.
- That a Request open when the instance exits is answered.
- The default phase deadlines. The Tokio Ecosystem has no Starting deadline and 25 s for Stopping, and the simulation has ten virtual seconds for each, but they are each Ecosystem's policy and any release may change them.

## Stability

In particular, before its deadline a phase may end with a Hold, queued Message or pending Command only on Miswired or a scheduler halt. A release may not let a plugin emit `Starting`, `Started` or `Stopping`, let a shutdown request interrupt Starting, or deliver `Stopping` after a Starting deadline exit. Any release may change the default deadlines and what is left undelivered or unanswered at a deadline exit.

## Cost

An exit on the Starting deadline skips Stopping, and cleanup for an exit that skips Stopping is not supported. Accepted because entering Stopping after a missed Starting deadline would give that deadline two meanings and force every Stopping handler to cope with incomplete setup.

## Rejected

An empty queue alone can end a phase before an adapter reports. Interrupting Starting would make each Stopping handler cope with incomplete setup. Entering Stopping after the Starting bound expires, even when shutdown was requested, would give a missed Starting deadline two meanings and force every Stopping handler to cope with incomplete setup. A second teardown hook or cancellation token would duplicate behavior the current Lifecycle and shutdown Fact already express for completed setup.

## Test

Can the proposed change let a phase end with a waiting Hold, Message or Command for any reason other than a deadline, Miswired exit or scheduler halt, or prevent a cleanup Request from completing its gate? Either fails.

## Cases

- Pass — A shutdown requested during Starting lets setup finish and reaches Stopping without Started. An already due timer is answered normally.
- Fail — Refusing a grace timer during Stopping once left a child process that ignored SIGTERM running and a Hold unreleased.

## Evidence

- **Startup gate** (ci). The Starting transition is gated on settlement or exit. The job rejects deleting the pending-Command check. [Source](../../../verification/spec/lifecycle.rs)
- **Stopping drain** (ci). Stopping exits only on settlement, a Stopping deadline exit, Miswired, or a scheduler halt. The deadline comparison has its own obligation. [Source](../../../verification/spec/lifecycle.rs)
- **Uninterrupted starting** (test). The setup Outcome is delivered before Stopping and Started is absent. [Source](../../../crates/ganzir-sim/tests/sim.rs)
- **Cleanup demand** (test). The timer requester emits its completion Fact and the run exits cleanly. [Source](../../../crates/ganzir-sim/tests/sim.rs)
- **Hold operations** (ci). Accepted gated delivery applies exactly the ordered Hold operations emitted by that delivery; invalid keys are rejected and keys cannot repeat. [Source](../../../crates/ganzir/src/driver.rs)
- **Shutdown provenance** (ci). A first delivered ShutdownRequested fills the shutdown record, later steps preserve it, and Stopping requires it. [Source](../../../crates/ganzir/src/driver.rs)
- **Stable phase deadline** (ci). A phase clock starts once, configured deadlines stay fixed, and expiry requires the recorded phase deadline to have been reached. [Source](../../../crates/ganzir/src/driver.rs)
- **Conditional phase progress** (ci). After arrived Outcomes are queued, an applicable gate with no deadline due ends its phase, subject to the documented progress exclusions on the exploring path. [Source](../../../crates/ganzir/src/driver.rs)
