---
kind: story
parents: [reliable-composition, expressible-and-replayable]
related: []
evidence: []
---

# Stop an instance cleanly

Someone running an application presses Ctrl+C while it is writing a report. During a deploy, their service manager sends SIGTERM while the old instance is still handling requests. They want to be able to say, “When I tell it to stop, I want the work in progress to have time to finish so the report is complete and people get their replies. I want to test that before the next deploy.”

## Scope

A stop requested through the terminal or by the process supervisor, including exercising that path in tests.

## Unsupported shapes

Cleanup after a forced kill.

## Product

- [Signal contract](../product/signal-contract.md)
- [Holds and Stopping drain](../../../../../docs/design-basis/product/holds-gate-phases.md#stopping-drain)
