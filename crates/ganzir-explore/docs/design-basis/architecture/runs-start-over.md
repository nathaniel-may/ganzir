---
kind: architecture
parents: [simplicity-until-required]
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

That is the simple way, and it asks for nothing. To go on from a saved state, explore would need a copy of the logic, the adapters, the queued Messages and the World, so `Clone` in many places that need it for nothing else.

It costs time: the repeated part of the runs grows with the number of Faults. So going on from a saved state is open, and worth doing if real tests turn out to be too slow.

The repetition is also a check. A test that reads a real clock, or the order of a `HashMap`, shows that it isn't repeatable when a run differs from the one it repeats. Without that, its failures would come and go.

## Scope

How a run gets to the place of its new Fault. Which restarts are left out is under [fault exploration](../../../../../docs/design-basis/product/fault-exploration.md#decision).

## Test

If the proposal goes on from a saved state, does it name real tests that are too slow without that, and copy everything that the rest of the run depends on? If either is missing, the change fails.

## Cases

- Pass — Real tests are too slow, and a run goes on from a copy of the logic, the adapters, the queued Messages and the World.
- Fail — Every plugin has to be `Clone` so that runs get faster, and no real test was too slow.
- Fail — A run goes on from a copy of the World and a new application.

## Rejected

Going on from a copy of the World with a new application. What the first instance remembered is gone, so the run is one that can't happen.

## Evidence

- **Differences fail** (test). Commands in the order of a HashSet, and a real clock read into the World, each fail as not repeatable. [Source](../../../../../crates/ganzir-explore/tests/faults.rs)
- **No wrong blame** (test). A run that fails before its new Fault is reported as not repeatable, and not as failing under that Fault. [Source](../../../../../crates/ganzir-explore/tests/faults.rs)
