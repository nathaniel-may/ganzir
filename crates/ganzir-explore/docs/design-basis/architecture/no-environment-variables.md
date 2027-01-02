---
kind: architecture
parents: [find-a-timing-bug, actionable-failures, expressible-and-replayable]
related: [fault-exploration]
evidence:
  - claim: settings-in-code
    tier: test
    at: crates/ganzir-explore/tests/attribute.rs::every_setting_is_accepted
    asserts: "The attribute takes its settings as arguments, in the test's own code."
  - claim: no-variable-read
    tier: none
    asserts: "No lint or test refuses a read of an environment variable in ganzir-explore."
---

# Explore reads no environment variables

Every setting of explore is in the code that calls it. An author who wants a setting to come from elsewhere reads it in their own code, under a name of their choice, and passes it on.

A reserved variable changes what a test does, and nothing in the test shows it. The same test would pass on one machine and fail on another, and its reader would look for the cause in the wrong place. Each variable is also a name that authors have to know and mustn't use for something else.

## Scope

`ganzir-explore` and its attribute. Variables that Cargo and Rust itself read are theirs, such as the one that asks for a backtrace.

## Test

Does explore or its attribute read a variable on its own? If a setting can change without the test's code passing it on, the change fails.

## Cases

- Pass — An author's nightly job tries more Faults. Their test reads a variable of their own and passes its value to `Settings`.
- Fail — A variable of explore's own that raises the limit of runs in CI.

## Rejected

A variable for each setting, as proptest and loom have. It saves an edit, and the edit is what the next reader needs to see.

## Evidence

- **Settings in code** (test). The attribute takes its settings as arguments, in the test's own code. [Source](../../../../../crates/ganzir-explore/tests/attribute.rs)
- **No variable read** (gap). No lint or test refuses a read of an environment variable in ganzir-explore.
