---
kind: architecture
parents: [find-a-timing-bug, actionable-failures]
related: [fault-exploration]
evidence:
  - claim: reads-like-a-test
    tier: test
    at: crates/ganzir-explore/tests/attribute.rs::it_counts_at_least_once
    asserts: "Under the bare attribute, a test is one call of `run` and one ordinary assert."
  - claim: nothing-runs-unseen
    tier: test
    at: crates/ganzir-explore/tests/faults.rs::misuse_says_what_to_do
    asserts: "A body that never calls `run` fails, and the report says which call is missing."
---

# New things are explicit, familiar things implicit

A test for explore reads like an ordinary test. What is new to its reader is written out, and what every Rust test does anyway isn't.

The reader knows a test function, a value to start from and an assert, so those look as they always do. They don't know that an application is started, or on which World, so the body says it: it calls `trial.run(..)` and gets the World back. Someone who sees their first such test can follow it from top to bottom, and can put a line of their own before or after the call.

## Scope

The code of a test that an author writes and others read. How a report tells a failure is for [fault exploration](../../../../../docs/design-basis/product/fault-exploration.md).

## Test

Can someone who knows Rust's tests and not explore point to the line where the application runs? If it runs without one, the change fails.

## Cases

- Pass — The attribute stands on the test and names explore, and an ordinary `assert_eq!` looks at the World at the end.
- Fail — An attribute that takes the World and the application as arguments and starts it unseen. The body would hold only asserts, about a value that comes from nowhere.

## Rejected

An attribute that starts the application. It saves a line, and hides what a new reader has to learn.

## Evidence

- **Reads like a test** (test). Under the bare attribute, a test is one call of `run` and one ordinary assert. [Source](../../../../../crates/ganzir-explore/tests/attribute.rs)
- **Nothing runs unseen** (test). A body that never calls `run` fails, and the report says which call is missing. [Source](../../../../../crates/ganzir-explore/tests/faults.rs)
