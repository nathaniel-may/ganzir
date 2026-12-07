---
kind: product
parents: [connect-a-plugin-to-the-outside-world, start-and-drain-an-instance, restart-itself, replace-a-component]
related: [holds-gate-phases, request-lifecycle, config-contract, live-config-contract]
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
  - claim: signal-no-hold
    tier: test
    at: crates/ganzir-signal/src/lib.rs::starting_starts_listening_without_a_hold
    asserts: "Starting gives Listen and places zero Holds."
  - claim: signal-clean-exit
    tier: test
    at: crates/ganzir-sim/tests/sim.rs::a_simulated_signal_exits_cleanly
    asserts: "A simulated interrupt reaches ShutdownRequested and the run exits cleanly."
---

# Time and signals arrive as Messages

## Scope

Covers the default plugins, time (`ganzir-time`) and signal (`ganzir-signal`), with their simulation and Tokio adapters, and replacements that keep their public protocols.

The optional config family follows the [bootstrap config contract](config-contract.md) and the [live config protocol](live-config-contract.md).

## Decision

Time reaches logic only as Messages. The time plugin reads its adapter's clock once during Starting, holding Starting until it has, and announces it as `TimeIs`. A `TimerRequested` gets one `TimerFired` at or after `When::At`, or after `When::After` measured from when the adapter runs the Command; a time already due fires at once. Canceling a timer detaches it.

On Stopping, the time plugin settles the timers open when Stopping arrived: due timers fire and future ones end Stopped, under one Hold labeled `settle timers`. A timer requested during Stopping is served, so a requester that holds Stopping can wait out a grace period.

Process signals become a shutdown request. The signal plugin listens from Starting without holding it, and turns Ctrl+C, and SIGTERM on Unix, into `ShutdownRequested`. In simulation the signal arrives at a chosen virtual time or never.

The plugins are named `time` and `signal`. Unlike a plugin name in general, which only labels the roster ([plugin names](plugin-names.md)), these two names are part of the plugins' contract, so config keyed on them keeps working. Both declare the causal ordering level, so they work in an application at any level. A replacement keeps the public protocol types, so its dependents keep working.

Misuse surfaces as follows. Leaving one of a plugin's Messages out of the application's enum fails to compile. A handler that reads a clock itself breaks the pure-logic rule, and a determinism check catches it under some seeds. A requester that needs a timer's answer during Stopping and places no Hold may never get it, against this documented convention.

## Not promised

- `TimeCommand` and `SignalCommand`, and the contents of `TimeOutcome` and `SignalOutcome`. They belong to each plugin's adapter boundary and may change in any release.
- An answer to a timer still open when the instance exits.
- That a signal handler registers. A Tokio adapter that cannot register one logs the failure.

## Stability

In particular, a release may not change the time plugin's protocol types (`TimeIs`, `TimerRequested`, `TimerFired` and `When`), the plugins' names or ordering level, the rule that a timer fires no earlier than its time and at most once, or make the signal plugin hold Starting. The names `TimeOutcome` and `SignalOutcome`, as an application's enum lists them, don't change; renaming or removing one, or adding an Outcome type an application must list, is a breaking change. Adding any other Message an application must list in its enum is a breaking change for these published plugins too.

## Rejected

A periodic kernel tick would force application-wide clock and timer policy. Stopping every timer on Stopping would discard an already available result. Platform-specific signal handling belongs in an adapter, where it can be replaced.

## Test

Can a timer fire early, a requester receive it twice, a timer needed by a Stopping Hold go unserved, a registered signal be lost, or listening for a signal hold Starting? A trace showing any of these fails.

## Cases

- Pass — On Stopping, an already-due timer produces TimerFired while a pending future timer produces Stopped.
- Fail — Rejecting all new timers in Stopping breaks cleanup that needs a grace period.

## Evidence

- **Clock startup** (test). A clock-read Command accompanies the Hold placed on Starting. [Source](../../../crates/ganzir-time/src/lib.rs)
- **No early timer** (test). A clock still below the target prevents the timer from finishing. [Source](../../../crates/ganzir-time-tokio/src/lib.rs)
- **Future timer stop** (test). The requester receives Stopped for its open future timer. [Source](../../../crates/ganzir-sim/tests/sim.rs)
- **New cleanup timer** (test). The requester observes TimerFired while its cleanup Hold keeps Stopping open. [Source](../../../crates/ganzir-sim/tests/sim.rs)
- **Settle open timers** (test). Settling responds to the due timer, stops both future timers, releases the Hold and retains the cleanup timer. [Source](../../../crates/ganzir-time/src/lib.rs)
- **Signal no hold** (test). Starting gives Listen and places zero Holds. [Source](../../../crates/ganzir-signal/src/lib.rs)
- **Signal clean exit** (test). A simulated interrupt reaches ShutdownRequested and the run exits cleanly. [Source](../../../crates/ganzir-sim/tests/sim.rs)
