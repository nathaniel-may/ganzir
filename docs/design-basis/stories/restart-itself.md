---
kind: story
parents: [expressible-and-replayable, reliable-composition]
related: []
evidence: []
---

# Restart itself

An application author builds an application that changes its own code, checks the change by replaying recorded runs, then stops itself and starts again on the new build. Each start is a new instance.

## Scope

A plugin requesting shutdown, draining work under Holds, each instance's id and record, and replaying a recorded run against the changed code before it is deployed.

## Unsupported shapes

Reloading plugins inside a running instance; carrying in-memory state across a restart (state that must survive goes through an adapter to storage); the build, supervision and deployment mechanism, which belongs to the application.

## Product

- [holds-gate-phases](../product/holds-gate-phases.md)
- [instance-id](../product/instance-id.md)
- [simulation-replay](../product/simulation-replay.md)
- [default-plugins](../product/default-plugins.md)
