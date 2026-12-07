---
kind: product
parents: [ganzir-time/schedule-and-test-work, connect-a-plugin-to-the-outside-world, start-and-drain-an-instance, restart-itself]
related: [holds-gate-phases, request-lifecycle]
evidence:
  - claim: clock-startup
    tier: test
    at: crates/ganzir-time/src/lib.rs::starting_holds_until_the_clock_is_read
    asserts: "A clock-read Command accompanies the Hold placed on Starting."
  - claim: no-early-timer
    tier: test
    at: crates/ganzir-time-tokio/src/lib.rs::a_timer_waits_until_the_clock_reads_its_instant
    asserts: "A clock still below the target prevents the timer from finishing."
  - claim: future-timer-stop
    tier: test
    at: crates/ganzir-sim/tests/sim.rs::an_open_timer_is_stopped_when_the_application_stops
    asserts: "The requester receives Stopped for its open future timer."
  - claim: new-cleanup-timer
    tier: test
    at: crates/ganzir-sim/tests/sim.rs::a_timer_requested_on_stopping_fires_while_a_hold_waits_for_it
    asserts: "The requester observes TimerFired while its cleanup Hold keeps Stopping open."
  - claim: settle-open-timers
    tier: test
    at: crates/ganzir-time/src/lib.rs::stopping_settles_open_timers_firing_the_due_and_stopping_the_rest
    asserts: "Settling responds to the due timer, stops both future timers, releases the Hold and retains the cleanup timer."
---

# The time plugin supplies clock readings and timers

## Scope

Covers `ganzir-time` with its simulation and Tokio adapters.

## Decision

The time plugin reads its adapter's clock once during Starting, holds Starting until the read completes and announces the reading as `TimeIs`. A `TimerRequested` gets one `TimerFired` at or after `When::At`, or after `When::After` measured from when the adapter runs the Command. An already-due timer fires at once. Canceling a timer detaches it.

On Stopping, the plugin settles the timers open when Stopping arrived. Due timers fire and future timers end with `Canceled::Stopped` under one Hold labeled `settle timers`. The plugin serves timers requested during Stopping, so a requester holding Stopping can wait out a grace period.

The declared [plugin name](../../../../../docs/design-basis/product/plugin-names.md) is `time`, so config keyed on it keeps working. It declares the causal ordering level and can compose into an application at any ordering level.

Leaving a required time Message out of the application's enum fails to compile. A requester that needs a timer's answer during Stopping can lose that answer if it places no Hold.

## Not promised

- The `TimeCommand` type and the contents of `TimeOutcome`. They belong to the adapter boundary.
- An answer to a timer still open when the instance exits.

## Stability

The protocol types `TimeIs`, `TimerRequested`, `TimerFired` and `When`, the declared plugin name, and the ordering level are stable. A timer fires no earlier than its due time and at most once. The `TimeOutcome` type name that an application's enum lists is stable. Adding any Message an application must list in its enum is a breaking change.

## Rejected

A periodic kernel tick would force application-wide clock and timer policy. Stopping every timer on Stopping would discard an already available result.

## Test

Does a timer wait until it is due, fire at most once, and remain available to a requester holding Stopping for cleanup? An early or duplicate answer, or a timer left unserved because cleanup asked for it during Stopping, fails.

## Cases

- Pass — On Stopping, an already-due timer produces `TimerFired` and a pending future timer ends with `Canceled::Stopped`.
- Fail — Rejecting all timers requested during Stopping breaks cleanup that needs a grace period.

## Evidence

- **Clock startup** (test). A clock-read Command accompanies the Hold placed on Starting. [Source](../../../src/lib.rs)
- **No early timer** (test). A clock still below the target prevents the timer from finishing. [Source](../../../../ganzir-time-tokio/src/lib.rs)
- **Future timer stop** (test). The requester receives Stopped for its open future timer. [Source](../../../../ganzir-sim/tests/sim.rs)
- **New cleanup timer** (test). The requester observes TimerFired while its cleanup Hold keeps Stopping open. [Source](../../../../ganzir-sim/tests/sim.rs)
- **Settle open timers** (test). Settling responds to the due timer, stops both future timers, releases the Hold and retains the cleanup timer. [Source](../../../src/lib.rs)
