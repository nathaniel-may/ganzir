---
kind: story
parents: [expressible-and-replayable, reliable-composition]
related: []
evidence: []
---

# Schedule and test work

An application author schedules a daily report for 9 a.m., retries a failed upload after 30 seconds and gives a worker ten seconds to finish during shutdown. They want to be able to say, “I can check that work starts when it should and find out what happens if we stop while it is waiting, without sitting through the delays each time I test.”

## Scope

Work due at a set time or after a delay, including during shutdown, and repeatable tests of that timing.

## Unsupported shapes

A guarantee that work starts at the exact instant it becomes due.

## Product

- [Time contract](../product/time-contract.md)
- [Holds and Stopping drain](../../../../../docs/design-basis/product/holds-gate-phases.md#stopping-drain)
