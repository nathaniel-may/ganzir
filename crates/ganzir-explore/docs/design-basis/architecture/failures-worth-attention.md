---
kind: architecture
parents: [find-a-timing-bug, actionable-failures]
related: [fault-exploration]
evidence:
  - claim: real-bugs-by-default
    tier: test
    at: crates/ganzir-explore/tests/programs.rs::every_planted_bug_is_found_with_the_default_settings
    asserts: "Programs with a planted bug, such as a payment that is repeated after a restart, fail under the default settings, by one Fault."
  - claim: right-programs-pass
    tier: test
    at: crates/ganzir-explore/tests/programs.rs::correct_programs_pass_with_one_and_with_two_faults
    asserts: "The correct programs in the test pass, so they ask nobody for a decision."
  - claim: plausible-by-default
    tier: none
    asserts: "Nothing measures how plausible the failures of the default settings are in production. A review has to judge it."
---

# A failure is worth a person's time

By default, explore tries what a program will plausibly meet in production. It tries the rest only when a test asks for it.

Someone has to decide what to do about every failure. If most of them are far-fetched, the tool is a chore, and the failure that matters is dismissed with the others. So finding more isn't a gain by itself.

What counts is the bug and not the value that shows it. An extreme value is fine by default where it stands for ordinary ones. Ten years without power is far-fetched, but it finds the same bug as an hour does when the lease lasts a minute.

This doesn't outweigh [a false failure before a false pass](false-failure-first.md). That one is about what explore can't know, and this one about what it chooses to try.

## Scope

What a test tries when its author has set nothing, and each change that makes explore report more.

## Test

Does the proposal say why a person would want to fix the failures that it adds? If it only says that there are more, the change fails.

## Cases

- Pass — Several Faults in one run are tried only when the test asks for them.
- Fail — A new kind of Fault is on by default because it is easy to cause. Its failures all need a machine that no one runs, and the proposal doesn't say so.

## Rejected

Trying everything that can be simulated, and leaving it to the author to rule out what is silly. Every author would do the same work.

## Evidence

- **Real bugs by default** (test). Programs with a planted bug, such as a payment that is repeated after a restart, fail under the default settings, by one Fault. [Source](../../../../../crates/ganzir-explore/tests/programs.rs)
- **Right programs pass** (test). The correct programs in the test pass, so they ask nobody for a decision. [Source](../../../../../crates/ganzir-explore/tests/programs.rs)
- **Plausible by default** (gap). Nothing measures how plausible the failures of the default settings are in production. A review has to judge it.
