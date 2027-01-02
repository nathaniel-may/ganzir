---
kind: architecture
parents: [find-a-timing-bug, actionable-failures]
related: [fault-exploration]
evidence:
  - claim: outlasts-a-lease
    tier: test
    at: crates/ganzir-explore/tests/lease.rs::a_read_that_takes_longer_than_the_lease_is_found
    asserts: "A program that never looks at its lease again fails, by an Outcome that arrives ten years after nothing else is left to do."
  - claim: stated-wait
    tier: test
    at: crates/ganzir-explore/tests/programs.rs::a_program_that_gives_up_after_a_day_passes_when_the_power_is_back_within_one
    asserts: "A program that gives up after a day fails after ten years without power. It passes once the author states a shorter time for the power loss and for the freeze, and rules out late Outcomes."
  - claim: between-two-ends
    tier: none
    asserts: "No test shows that a bug which needs a wait between two ends, or a calculation with the time, stays unseen."
---

# A wait is picked by what it outlasts

Explore picks how long something waits by what comes before the wait is over. It has no idea of a typical wait, and uses a real length of time only where the author states one.

Often all that matters about a wait is which ends have passed meanwhile, such as the end of a lease or of a login. Nothing changes between two of those ends. So one wait that is longer than all of them stands for every longer one, and explore takes ten years unless the author states a shorter time, or says that time doesn't matter. Its shorter waits have no length of their own either: something happens at once, or after the next thing that the application has scheduled. Beside work that never ends, explore can't wait for the end of the work, and [a false failure before a false pass](false-failure-first.md) says what happens then. What lets a long time pass there is [the freeze](freeze.md), which moves the clock in the middle of the work.

Ten years stands for less than every wait.

- It doesn't stand for a shorter one. A bug that shows only after the lease has run out and before the login has isn't found by it.
- It doesn't stand for other long ones where the application stores the time or calculates with it, as in a bill for each day.
- It is no longer than an end that lies further ahead than ten years.

## Scope

Every wait whose length explore chooses. The phase deadlines and the times that the application or a simulated adapter asks for are theirs.

## Test

Can the proposal say which ends its wait outlasts? If the length is only what such waits usually take, the change fails.

## Cases

- Pass — The author states the longest time that the power is off, because something outside the application refuses to start it after a longer outage. Explore uses that time in place of ten years.
- Fail — A late Outcome is tried after 100 ms, one second and 30 seconds, because networks are like that. A lease of a minute outlasts them all, and the test passes.

## Rejected

A table of typical delays, and delays drawn at random from a range. Each holds a guess about somebody else's leases, and a wrong guess looks like a pass.

## Evidence

- **Outlasts a lease** (test). A program that never looks at its lease again fails, by an Outcome that arrives ten years after nothing else is left to do. [Source](../../../../../crates/ganzir-explore/tests/lease.rs)
- **Stated wait** (test). A program that gives up after a day fails after ten years without power. It passes once the author states a shorter time for the power loss and for the freeze, and rules out late Outcomes. [Source](../../../../../crates/ganzir-explore/tests/programs.rs)
- **Between two ends** (gap). No test shows that a bug which needs a wait between two ends, or a calculation with the time, stays unseen.
