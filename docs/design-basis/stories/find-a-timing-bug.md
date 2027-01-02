---
kind: story
parents: [actionable-failures, expressible-and-replayable]
related: []
evidence: []
---

# Find a timing bug with an ordinary test

An application author writes a small deploy tool in an afternoon, with a few ordinary unit tests. They run `cargo test`, and one fails: the release was published twice. The report walks them through it. The tool publishes the release, and the machine goes down before the tool has noted that it did. When the machine is back, the tool publishes again. They hadn't thought of that, and decide to fix it before they use the tool.

“I write unit tests like I always do, and because the app is written in Ganzir, `cargo test` finds subtle timing bugs that I wouldn't know how to look for. When one fails, it's something that could really happen to me, and I can follow the report and fix it. When they pass, I can see what wasn't tried.”

Each failure has to be worth their time. If most of them were far-fetched, they would stop reading them, and miss the one that matters.

## Scope

Bugs that need something to happen at a bad moment: a crash, an answer that comes late or never, a lease that runs out, a second copy at work. Finding them from an ordinary test, explaining them to someone who has never studied them, and saying what a passing test didn't try.

## Unsupported shapes

A proof that the application is right. An outside service whose behavior the author can't describe. Timing between threads inside the code that talks to an outside service.

## Product

- [fault-exploration](../product/fault-exploration.md)
- [simulation-replay](../product/simulation-replay.md)
