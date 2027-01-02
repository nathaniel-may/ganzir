---
kind: architecture
parents: [find-a-timing-bug, actionable-failures]
related: [fault-exploration]
evidence:
  - claim: found-without-naming
    tier: test
    at: crates/ganzir-explore/tests/programs.rs::every_planted_bug_is_found_with_the_default_settings
    asserts: "Programs with a planted bug fail under the default settings, which name no Fault."
  - claim: ruled-out-in-words
    tier: test
    at: crates/ganzir-explore/tests/faults.rs::each_statement_rules_its_fault_out
    asserts: "With a Statement against each kind of Fault, one run is left, and the coverage names each Statement."
---

# Faults are ruled out, not listed

A test doesn't list the Faults to try. An author who says nothing gets every Fault that is on by default, in every place where it can happen. They take one away with a Statement, such as that it can't happen.

A bug hides where the author didn't look. A list of what to try would hold only what the author had already thought of, and a short list would look just like a complete one. A Statement that rules a Fault out is written in the test, so a reader can ask whether it is true.

## Scope

The Faults that are on by default. A Fault can also be one that a test has to ask for, because [its failures wouldn't be worth a person's time](failures-worth-attention.md) otherwise, or until a breaking release can turn it on. Asking for it adds it to the others. How many of them happen in one run is a setting, and so is what to do when there are too many runs.

## Test

Does a test still meet every Fault that is on by default if its author names none, or asks for one more? If naming one turns another off, the change fails.

## Cases

- Pass — `assume(OneInstance)` says something about production: no second instance ever works on the same World while another one lives, not even while that one stands still. The coverage repeats it.
- Fail — A setting that names the Faults to try. A test that names one would go without the others, and nothing would say that they can happen.

## Rejected

A list of Faults for each test, and a test that is handed the Plan of its own run. Both try what the author expected to go wrong.

## Evidence

- **Found without naming** (test). Programs with a planted bug fail under the default settings, which name no Fault. [Source](../../../../../crates/ganzir-explore/tests/programs.rs)
- **Ruled out in words** (test). With a Statement against each kind of Fault, one run is left, and the coverage names each Statement. [Source](../../../../../crates/ganzir-explore/tests/faults.rs)
