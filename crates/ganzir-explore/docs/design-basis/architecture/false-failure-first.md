---
kind: architecture
parents: [find-a-timing-bug, actionable-failures]
related: [fault-exploration]
evidence:
  - claim: fails-at-the-end-of-time
    tier: test
    at: crates/ganzir-explore/tests/faults.rs::a_test_fails_when_virtual_time_ends
    asserts: "A run whose clock would reach the end of virtual time fails, and the report says what is too far ahead."
  - claim: says-what-it-left-out
    tier: test
    at: crates/ganzir-explore/tests/lease.rs::a_store_that_checks_the_lease_makes_the_same_programs_pass
    asserts: "Beside a heartbeat the test passes, and the coverage says that an Outcome later than 20 clock moves wasn't tried."
  - claim: sample-claims-no-more
    tier: test
    at: crates/ganzir-explore/tests/faults.rs::a_sample_claims_no_more_than_it_tried
    asserts: "The coverage of a sample names the numbers of Faults and the Faults that it didn't try."
  - claim: limit-says-what-to-do
    tier: test
    at: crates/ganzir-explore/tests/faults.rs::the_limit_fails_with_the_choices
    asserts: "A test over its limit of runs fails, and the report lists the ways on."
---

# A false failure before a false pass

Where explore can't know whether it has tried enough, or whether two runs agree, the test fails and says what to do, or it passes and its coverage shows what was tried or what wasn't. It never leaves a limit that it reached unsaid.

Somebody reads a failure. Hardly anybody reads a pass, so one that leaves something out without a word is believed. Cargo shows the coverage of a passing test only when it is asked to, so what is said there is the weaker of the two.

Two examples show the two ways. A test fails when virtual time ends, also if the application is right, because nothing can be tried beyond it. An application with a heartbeat never comes to rest, so explore can't wait for the end of it before a late Outcome arrives. The Outcome arrives after a bounded number of clock moves, the test can pass, and the coverage says that a later one wasn't tried.

## Scope

The limits of explore itself: what it tried, and what it could compare. What the World must look like at the end is for the test's asserts, so a service that waits for a signal without a Fault, and still waits with one, passes without a remark. One that was stopped, or that exits without a Fault, fails when it waits for ever. A difference that the author's types don't show can't be reported, and [fault exploration](../../../../../docs/design-basis/product/fault-exploration.md#not-promised) doesn't promise it.

## Test

When the proposal makes explore stop early, leave something out or give up a comparison, does the test fail, or does its coverage show it? If it does neither, the change fails.

## Cases

- Pass — A sample of the runs passes, and its coverage says how many it drew and from about how many.
- Fail — A test that reaches its limit of runs passes with the runs that it has done, and its coverage reads as if it had done them all.

## Rejected

Passing at a limit with a remark only in the documentation. The person who needs it is looking at a test that passed.

## Evidence

- **Fails at the end of time** (test). A run whose clock would reach the end of virtual time fails, and the report says what is too far ahead. [Source](../../../../../crates/ganzir-explore/tests/faults.rs)
- **Says what it left out** (test). Beside a heartbeat the test passes, and the coverage says that an Outcome later than 20 clock moves wasn't tried. [Source](../../../../../crates/ganzir-explore/tests/lease.rs)
- **Sample claims no more** (test). The coverage of a sample names the numbers of Faults and the Faults that it didn't try. [Source](../../../../../crates/ganzir-explore/tests/faults.rs)
- **Limit says what to do** (test). A test over its limit of runs fails, and the report lists the ways on. [Source](../../../../../crates/ganzir-explore/tests/faults.rs)
