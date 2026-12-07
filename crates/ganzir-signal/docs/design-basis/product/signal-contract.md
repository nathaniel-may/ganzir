---
kind: product
parents: [ganzir-signal/stop-an-instance-cleanly, connect-a-plugin-to-the-outside-world, start-and-drain-an-instance, restart-itself]
related: [holds-gate-phases]
evidence:
  - claim: signal-no-hold
    tier: test
    at: crates/ganzir-signal/src/lib.rs::starting_starts_listening_without_a_hold
    asserts: "Starting gives Listen and places zero Holds."
  - claim: signal-clean-exit
    tier: test
    at: crates/ganzir-sim/tests/sim.rs::a_simulated_signal_exits_cleanly
    asserts: "A simulated interrupt reaches ShutdownRequested and the run exits cleanly."
---

# The signal plugin requests shutdown on process signals

## Scope

Covers `ganzir-signal` with its simulation and Tokio adapters.

## Decision

The plugin starts listening during Starting without placing a Hold. The Tokio adapter listens for Ctrl+C and, on Unix, SIGTERM. The simulation adapter can deliver an interrupt at a chosen virtual time or run without an interrupt. When the adapter reports an interrupt, the plugin sends `ShutdownRequested` to begin normal shutdown.

The declared [plugin name](../../../../../docs/design-basis/product/plugin-names.md) is `signal`, so config keyed on it keeps working. It declares the causal ordering level and can compose into an application at any ordering level. Leaving `SignalOutcome` out of the application's enum fails to compile.

## Not promised

- The `SignalCommand` type and the contents of `SignalOutcome`. They belong to the adapter boundary.
- Successful signal handler registration. The Tokio adapter logs a registration failure.

## Stability

The declared plugin name, the ordering level, and listening without holding Starting are stable. The `SignalOutcome` type name that an application's enum lists is stable. Adding any Message an application must list in its enum is a breaking change.

## Rejected

Handling platform-specific signals in logic would tie the plugin to one Ecosystem.

## Test

Does listening begin without holding Starting, and does an interrupt received after successful registration lead to `ShutdownRequested`? A Hold for listening or a received interrupt that goes unreported fails.

## Cases

- Pass — A simulated interrupt at a chosen virtual time reaches `ShutdownRequested` and the instance exits cleanly.
- Fail — Starting waits for a signal because listening places a Hold.

## Evidence

- **Signal no hold** (test). Starting gives Listen and places zero Holds. [Source](../../../src/lib.rs)
- **Signal clean exit** (test). A simulated interrupt reaches ShutdownRequested and the run exits cleanly. [Source](../../../../ganzir-sim/tests/sim.rs)
