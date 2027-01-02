---
kind: product
parents: [record-and-replay, connect-a-plugin-to-the-outside-world, replace-a-component, restart-itself, implement-a-distributed-protocol, write-and-test-a-plugin, find-a-timing-bug]
related: [choice-points, fault-exploration]
evidence:
  - claim: monotonic-clock
    tier: test
    at: crates/ganzir-ecosystem-sim/src/lib.rs::the_clock_never_moves_backwards
    asserts: "Advancing to an earlier time retains the current time."
  - claim: trace-replay
    tier: test
    at: crates/ganzir-sim/tests/liveness.rs::a_seeded_run_replayed_from_its_trace_gives_identical_records
    asserts: "A seeded run and its replay produce equal records."
  - claim: trace-divergence
    tier: test
    at: crates/ganzir-sim/tests/liveness.rs::a_changed_choice_kind_or_count_reports_divergence
    asserts: "Changing the count causes a divergence at the affected choice."
  - claim: test-failure
    tier: test
    at: crates/ganzir-test/tests/determinism.rs::an_application_that_never_exits_is_reported_as_such
    asserts: "A stuck application is reported as never exiting, rather than being counted as a passing run."
  - claim: determinism-report
    tier: test
    at: crates/ganzir-test/tests/determinism.rs::exiting_differently_across_seeds_is_an_exit_mismatch
    asserts: "The report begins with the failing seed and includes the number of scheduling choices it made."
  - claim: reproduction-command
    tier: test
    at: crates/ganzir-test/tests/determinism.rs::the_message_leads_with_how_to_recreate_it
    asserts: "The header contains the exact Cargo test command and a run snippet with the failing seed."
  - claim: recorded-driver-settings
    tier: test
    at: crates/ganzir-sim/tests/run_start.rs::the_recorded_config_replays_under_the_settings_that_ran
    asserts: "Replay uses the recorded simulation config, including its 250 ms Stopping deadline, and produces the same records."
  - claim: stop-before-effect
    tier: test
    at: crates/ganzir-sim/tests/recording.rs::replay_stops_before_an_unrecorded_choice_has_any_effect
    asserts: "Replaying an empty trace ends with a divergence, and the Witness holds exactly the records before the first choice: no choice, delivery or Command from it on."
  - claim: stop-before-command
    tier: test
    at: crates/ganzir-sim/tests/contention.rs::replay_stops_before_executing_a_diverged_command_choice
    asserts: "An unrecorded Command choice ends replay with a divergence, zero adapter calls, and only the preceding Witness records."
  - claim: runs-of-a-recording
    tier: test
    at: crates/ganzir-sim/tests/recording.rs::one_recorder_holds_two_runs_that_each_replay_exactly
    asserts: "Two runs recorded into one Recorder parse into two runs, each with its own config, and each replays to its own records."
  - claim: malformed-run-rejected
    tier: test
    at: crates/ganzir-sim/tests/recording.rs::a_run_with_two_run_started_records_is_rejected
    asserts: "A Recorder whose run holds two RunStarted records fails to parse, naming the run."
---

# Simulation reproduces a run

## Scope

Covers the simulation Ecosystem, the simulation runtime and the test kit's one-line check, and replacements used through their documented boundary. Real time and entropy stay outside the simulation timeline.

## Decision

The simulation runs an application on one thread and a virtual clock. The clock never moves backwards and does not move while a Command runs. An Outcome scheduled for a time already passed arrives now, and Outcomes due at the same time arrive in the order they were scheduled. Under one release, the same application, config and seed give the same run.

A run is reproduced from its seed or from its recorded trace. A recorder captures every choice the scheduler made and, for each run it watched, the simulation config that run started with. A recording is parsed once into its runs, or rejected with what is wrong with it, and replay takes one run: its config, including the driver settings, and its choices. A parsed run holds what a run has exactly once, its roster, its start report and its config, apart from the events that repeat, so a run with no start or two cannot be represented. Replaying a trace follows it rather than regenerating the run from the seed. When the trace and the choices the run offers stop agreeing, or the trace runs out, the replay stops at that choice, before it has any effect, and reports the divergence. A Witness of the replay sees exactly what the recording holds up to that choice and nothing from it on: no choice, delivery or Command. No remaining handler or adapter for that step runs after the divergence. Replay relies on simulated adapters having no effects. An [Exploration](fault-exploration.md) shares a World between adapters and instances without a replayed trace: each of its runs builds the World anew and carries out every Command again. A run that can make no progress ends with a report of what happened and the virtual time, rather than hanging.

A plugin's integration tests check determinism in one line, and its handlers can be driven one Message at a time without an application. A failing determinism check reports the seed, what happened and the exact command that reproduces it. Misuse surfaces as follows. Logic that is not deterministic, such as a handler that reads a wall clock, can fail the determinism check under some seeds; a check that happens to see the same values does not catch it. Replaying a trace against an application it no longer matches ends the run with a divergence at the first choice that disagrees. A simulated run that waits on a Hold nobody releases ends at its phase deadline, or as stalled when that phase has none.

## Not promised

- Replay of an application whose simulated adapters have effects outside their own state and the Outcomes they schedule. It is unsupported, and its replays can fail or be malformed.
- That a passing determinism check means the run is right. It shows the run repeats, and it can repeat a `Miswired` exit.
- That a trace replays against a changed protocol, or that adapter IO the trace did not record is replayed.
- That a seed makes the same choices under another release. A recorded trace is what reproduces a run.
- The simulation's default phase deadlines and the number of seeds a determinism check runs.

## Stability

A release must keep using the recording's simulation config for replay. In particular, a release may not let the virtual clock move backwards or during a Command, let replay continue past a divergence, let a Witness see anything from the choice that diverged, or remove the seed and reproduction command from a failing determinism report.

## Rejected

Real time and entropy belong outside the simulation timeline. Replay follows the trace rather than regenerating it solely from a seed. Exposing owned `Out` values from the test API would let a handler swap state across deliveries, so a handler driven alone returns a read-only result.

## Test

Can the same Commands, clock advances and choices give a different run, or can a trace replay against a run it no longer matches without a divergence? Either fails.

## Cases

- Pass — A modified recorded option count returns a divergence.
- Fail — Using a wall clock makes the timeline depend on real execution time.

## Evidence

- **Monotonic clock** (test). Advancing to an earlier time retains the current time. [Source](../../../crates/ganzir-ecosystem-sim/src/lib.rs)
- **Trace replay** (test). A seeded run and its replay produce equal records. [Source](../../../crates/ganzir-sim/tests/liveness.rs)
- **Trace divergence** (test). Changing the count causes a divergence at the affected choice. [Source](../../../crates/ganzir-sim/tests/liveness.rs)
- **Test failure** (test). A stuck application is reported as never exiting, rather than being counted as a passing run. [Source](../../../crates/ganzir-test/tests/determinism.rs)
- **Determinism report** (test). The report begins with the failing seed and includes the number of scheduling choices it made. [Source](../../../crates/ganzir-test/tests/determinism.rs)
- **Reproduction command** (test). The header contains the exact Cargo test command and a run snippet with the failing seed. [Source](../../../crates/ganzir-test/tests/determinism.rs)
- **Recorded driver settings** (test). Replay uses the recorded simulation config, including its 250 ms Stopping deadline, and produces the same records. [Source](../../../crates/ganzir-sim/tests/run_start.rs)
- **Stop before effect** (test). Replaying an empty trace ends with a divergence, and the Witness holds exactly the records before the first choice: no choice, delivery or Command from it on. [Source](../../../crates/ganzir-sim/tests/recording.rs)
- **Stop before a Command** (test). An unrecorded Command choice ends replay before the waiting adapters run. [Source](../../../crates/ganzir-sim/tests/contention.rs)
- **Runs of a recording** (test). Two runs recorded into one Recorder parse into two runs, each with its own config, and each replays to its own records. [Source](../../../crates/ganzir-sim/tests/recording.rs)
- **Malformed run rejected** (test). A Recorder whose run holds two RunStarted records fails to parse, naming the run. [Source](../../../crates/ganzir-sim/tests/recording.rs)
