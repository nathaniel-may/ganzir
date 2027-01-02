---
kind: story
parents: [actionable-failures, expressible-and-replayable]
related: []
evidence: []
---

# Find a timing bug without a harness

An application author builds a deploy tool that two machines may run at once. It takes a lease, builds for a while, and then publishes. Its tests pass, and yet they worry: “What if the build takes longer than the lease, and the other machine publishes too? What if the power goes after the upload, and before we've written down that it's done? What if the answer to my first try comes in after I've sent the second?” They have read about bugs like these, or been woken by one, and they can't say which of them their own code has.

They know how to write a test that says what should be true at the end: the release is published once. They don't know how to build a machine that makes every one of these things happen at every bad moment, and they shouldn't have to learn. “I want to write the test I'd have written anyway, and be told when bad timing breaks it. Show me what happened, step by step, so that I can follow it and fix it. And when it passes, tell me what you didn't try.”

## Scope

Bugs that need something to happen at a bad moment: a crash, an answer that comes late or never, a lease that runs out, a second copy at work. Finding them from an ordinary test, explaining them to someone who has never studied them, and saying what a passing test didn't try.

## Unsupported shapes

A proof that the application is right. An outside service whose behavior the author can't describe. Timing between threads inside the code that talks to an outside service.

## Product

- [fault-exploration](../product/fault-exploration.md)
- [simulation-replay](../product/simulation-replay.md)
