---
kind: architecture
parents: [fault-exploration]
related: []
evidence:
  - claim: beside-a-heartbeat
    tier: test
    at: crates/ganzir-explore/tests/freeze.rs::a_freeze_alone_finds_the_bug_in_the_five_programs
    asserts: "A lease that runs out unseen is found by one freeze in a finite program, in one that writes the time every second, in one that renews the lease every second, in one that polls every second, and in one that works out the length of its lease. It lasts 40 seconds in the last one and 30 in the others."
  - claim: an-outcome-that-comes-last
    tier: test
    at: crates/ganzir-explore/tests/freeze.rs::an_outcome_that_must_come_last_is_still_found_by_a_late_one
    asserts: "A program that goes wrong only if one Outcome comes last, after its lease has run out, fails by a late Outcome and passes under up to two freezes."
  - claim: the-length-that-is-named
    tier: test
    at: crates/ganzir-explore/tests/freeze.rs::a_freeze_shorter_than_the_lease_passes_and_a_longer_one_fails
    asserts: "A lease of 30 seconds passes under a freeze of 10 seconds and fails under one of 60, and the coverage says that a shorter one wasn't tried."
---

# A freeze moves the clock on while an instance stands still

An application can stand still while time passes, in a garbage collection, in a virtual machine that is moved, or on a laptop that sleeps. It can do so between its last look at a lease and its write, so no check in the application prevents a write that comes too late. The store has to refuse it, by looking at its own clock whether the lease has run out. A fencing token promises less: by it the store refuses an old holder's write only once it has seen a newer holder's token. Martin Kleppmann describes such a pause and the token in [How to do distributed locking](https://martin.kleppmann.com/2016/02/08/how-to-do-distributed-locking.html).

`Fault::Freeze` is that event. Right after a Command is carried out, the clock moves on by ten years, and the same instance goes on. A late Outcome finds the same bug only in an application that runs out of things to do. Beside a heartbeat or a poll, the Outcome comes after 20 clock moves, or after two more than the run without a Fault has if that is more, and a lease that lasts longer than they do hides the bug. A freeze needs no end of the work, so it finds it there as well.

The ten-year wait of a late Outcome stays beside it. After a freeze, everything that came due meanwhile is due at once. One adapter's Outcomes arrive in the order in which they were due. Between adapters fair delivery decides, so a later one can go first. Only a late Outcome is sure to come last, and only in an application that runs out of other things to do. It waits there until everything else is done, and only the later Outcomes of its own adapter come after it.

A freeze has one length, the longest, so it costs one run for each Command. An author names another length with `assume(ThawsWithin(..))`, or rules freezes out with a length of 0 or with `assume(TimeDoesNotMatter)`.

## Scope

Covers how `ganzir-explore` lets time pass for an instance that doesn't work meanwhile. What the exploration promises is under [fault exploration](../../../../../docs/design-basis/product/fault-exploration.md). A first instance that stands still while a second one works belongs to the second instance's Fault, and its length is that instance's work.

## Test

Can a lease run out in an instance without a test trying it, although the coverage doesn't say so? That fails.

## Cases

- Pass — A program renews its lease every second. One freeze ends the lease, and the store takes the write, so the test fails.
- Pass — A program takes a lease and writes in one batch. The freeze falls between the two Commands.
- Fail — A freeze is tried only after a whole batch, so the program above passes.

## Rejected

- A statement that says "never frozen". Nearly no machine can promise that, so the statement would be false wherever it is used. `ThawsWithin` asks for the longest time instead, which a watchdog can enforce.
- A wait as long as the longest lease for a late Outcome beside a heartbeat. The exploration doesn't know how long a lease lasts, because a program can work it out while it runs. Reaching the end of one beat by beat also takes as many steps as there are beats.
- Several lengths for each freeze. Each one costs a run for every Command, and with two Faults one for every pair.

## Evidence

- **Beside a heartbeat** (test). A lease that runs out unseen is found by one freeze in a finite program, in one that writes the time every second, in one that renews the lease every second, in one that polls every second, and in one that works out the length of its lease. It lasts 40 seconds in the last one and 30 in the others. [Source](../../../tests/freeze.rs)
- **An Outcome that comes last** (test). A program that goes wrong only if one Outcome comes last, after its lease has run out, fails by a late Outcome and passes under up to two freezes. [Source](../../../tests/freeze.rs)
- **The length that is named** (test). A lease of 30 seconds passes under a freeze of 10 seconds and fails under one of 60, and the coverage says that a shorter one wasn't tried. [Source](../../../tests/freeze.rs)
