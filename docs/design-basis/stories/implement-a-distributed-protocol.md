---
kind: story
parents: [deployment-agnostic, expressible-and-replayable]
related: []
evidence: []
---

# Implement a distributed protocol

An application author implements a protocol across machines, such as Raft or Calvin, as plugins. Each node is an instance, messages between nodes go through adapters, and each node's decisions replay from its own record.

## Scope

Protocol logic as plugins with no knowledge of the network, the network as an adapter, deterministic per-node tests, and per-node records that a reader can line up by instance id.

## Unsupported shapes

Kernel-provided membership, networking or consensus; simulating a whole cluster in one seeded run and replaying interleavings across nodes, which needs a multi-instance simulation runtime that does not ship yet.

## Product

- [instance-id](../product/instance-id.md)
- [order-independent-results](../product/order-independent-results.md)
- [witness-command-type](../product/witness-command-type.md)
- [simulation-replay](../product/simulation-replay.md)
- [fact-confirmation](../product/fact-confirmation.md)
