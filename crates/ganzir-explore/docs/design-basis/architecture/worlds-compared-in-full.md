---
kind: architecture
parents: [find-a-timing-bug, actionable-failures]
related: [fault-exploration]
evidence:
  - claim: hidden-change-is-tried
    tier: test
    at: crates/ganzir-explore/tests/faults.rs::a_world_whose_hash_hides_a_change_is_not_skipped
    asserts: "A restart on a World that differs only in its Debug text is explored, and the bug behind it is found."
  - claim: bytes-are-kept-apart
    tier: test
    at: crates/ganzir-explore/src/world.rs::writes_never_run_into_each_other
    asserts: "Two values that hash the same bytes, split in different places, are told apart."
  - claim: nothing-lost
    tier: test
    at: crates/ganzir-explore/tests/programs.rs::skipping_loses_no_final_world
    asserts: "Each tested program ends in the same set of Worlds with and without skipping."
---

# Worlds are compared in full

Two Worlds are the same only if everything that they show is the same. Explore keeps all of what a World's `Hash` and `Debug` give, and compares that.

The result decides what is tried. A restart is left out, with everything that would have followed it, only when a fresh instance would find all that matters to the test as it was in an earlier one, the World always included. If a digest took two Worlds for one, a restart that was never explored would be left out, and the test would pass. Nothing would show it.

Full copies take more memory than digests. That is the price.

## Scope

Each comparison of Worlds that decides whether something is tried or whether a run repeats an earlier one. What a World doesn't show, neither in its `Hash` nor in its `Debug`, can't be compared.

## Test

Can two Worlds that show a difference be taken for the same? If they can, however rarely, the change fails.

## Cases

- Pass — Two Worlds give the same `Hash` and differ in their `Debug` text. Both are explored.
- Fail — Only a 64-bit digest of each World is kept, to save memory. Two Worlds that share one are taken for the same.

## Rejected

Digests where the result decides what is tried. A digest that only speeds up a full comparison rules nothing out, so it isn't meant here.

## Evidence

- **Hidden change is tried** (test). A restart on a World that differs only in its Debug text is explored, and the bug behind it is found. [Source](../../../../../crates/ganzir-explore/tests/faults.rs)
- **Bytes are kept apart** (test). Two values that hash the same bytes, split in different places, are told apart. [Source](../../../../../crates/ganzir-explore/src/world.rs)
- **Nothing lost** (test). Each tested program ends in the same set of Worlds with and without skipping. [Source](../../../../../crates/ganzir-explore/tests/programs.rs)
