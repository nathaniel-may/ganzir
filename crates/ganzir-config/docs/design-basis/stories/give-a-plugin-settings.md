---
kind: story
parents: [downstream-control]
related: []
evidence: []
---

# Give a library settings

A library author wants people running an application to be able to tune the behavior it gets from their library. The author wants to offer these settings without writing file handling or parsing code. They want it to keep working with sensible defaults when nobody configures it.

## Scope

Offering settings and defaults for behavior an application gets from a library.

## Unsupported shapes

Adding new configurable fields to an already built application.

## Product

- [Config file](../product/config-file.md)
- [Config contract](../product/config-contract.md)
