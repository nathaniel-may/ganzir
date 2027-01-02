---
kind: architecture
parents: [find-a-timing-bug, actionable-failures, downstream-control]
related: [fault-exploration]
evidence:
  - claim: ordinary-application
    tier: test
    at: examples/release-check/tests/every_fault.rs::a_passing_check_releases_the_candidate
    asserts: "An example's own logic runs under explore as it is. Only the simulated adapter and the World are written for the test."
  - claim: wanted-without-explore
    tier: none
    asserts: "Nothing checks that authors would want what explore asks for. A review has to judge it."
---

# A pattern pays for itself

Explore asks authors only for patterns that they would want without it.

Code that only a test needs makes the application harder to read, and everyone who reads it pays for that, also those who never run the test. A pattern that is convenient by itself costs them nothing, and it may help explore as well.

Explore asks that simulated adapters are repeatable, and the determinism check asks for the same. It asks for one value that holds everything outside the application, and that value is what a test wants to look at in the end.

## Scope

The patterns that explore asks for in an application, and in how its author models the outside world. The names and traits through which a test reaches explore, such as the handle to the World, are explore's own interface. What the test itself looks like is under [new things explicit](new-things-explicit.md).

## Test

Would the author keep the pattern if they stopped using explore? If not, the change fails.

## Cases

- Pass — A World made of plain collections with derived traits, which an ordinary assert can compare.
- Fail — A type for deadlines in the World. It would tell explore when a lease ends, and tell the reader nothing that a plain time doesn't.

## Rejected

Marks in application code that tell explore where to look or what to try. Explore would find more with fewer runs, and the application would carry its test's notes.

## Evidence

- **Ordinary application** (test). An example's own logic runs under explore as it is. Only the simulated adapter and the World are written for the test. [Source](../../../../../examples/release-check/tests/every_fault.rs)
- **Wanted without explore** (gap). Nothing checks that authors would want what explore asks for. A review has to judge it.
