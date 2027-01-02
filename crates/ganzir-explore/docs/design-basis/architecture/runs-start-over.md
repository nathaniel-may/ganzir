---
kind: architecture
parents: [find-a-timing-bug, actionable-failures, expressible-and-replayable]
related: [fault-exploration]
evidence:
  - claim: differences-fail
    tier: test
    at: crates/ganzir-explore/tests/faults.rs::a_program_that_does_not_repeat_fails
    asserts: "Commands in the order of a HashSet, and a real clock read into the World, each fail as not repeatable."
  - claim: no-wrong-blame
    tier: test
    at: crates/ganzir-explore/tests/faults.rs::a_failure_before_its_fault_is_not_blamed_on_a_fault
    asserts: "A run that fails before its new Fault is reported as not repeatable, and not as failing under that Fault."
---

# A run starts from the beginning

A run with one more Fault does everything again from a new World, and up to that Fault it must repeat what the earlier run did.

The state of an application is opaque: logic and adapters hold what they like, and nothing says how to copy it. To go on from a saved state, explore would have to ask every plugin for a copy, and a plugin that forgot a part of it would give a wrong result. Doing it again asks for nothing.

The repetition is also a check. A test that reads a real clock, or the order of a `HashMap`, shows that it isn't repeatable when a run differs from the one it repeats. Without that, its failures would come and go.

## Scope

How a run gets to the place of its new Fault. Which runs are left out because nothing new can follow is under [Worlds are compared in full](worlds-compared-in-full.md).

## Test

Does every run build its World and its instances anew, and is it compared with the run that it repeats? The change fails if either stops.

## Cases

- Pass — A test reads a real clock into its World, and fails as not repeatable.
- Fail — A run goes on from a copy of the World and a new application. What the first instance remembered is gone, so the run is one that can't happen.

## Rejected

Going on from a saved state. It would be faster, and only right for plugins that can be copied completely.

## Evidence

- **Differences fail** (test). Commands in the order of a HashSet, and a real clock read into the World, each fail as not repeatable. [Source](../../../../../crates/ganzir-explore/tests/faults.rs)
- **No wrong blame** (test). A run that fails before its new Fault is reported as not repeatable, and not as failing under that Fault. [Source](../../../../../crates/ganzir-explore/tests/faults.rs)
