---
kind: story
parents: [downstream-control, actionable-failures]
related: []
evidence: []
---

# Configure without rebuilding

Someone running an application wants to change how it behaves by editing a file without recompiling. They might change which repository it watches, how often it polls, or where it writes logs. If they mistype a setting, they want to find out right away, before the application misbehaves.

## Scope

Editing an application's settings file before starting it and finding mistakes at startup.

## Unsupported shapes

Fetching settings from a remote service.

## Product

- [Config file](../product/config-file.md)
- [Config contract](../product/config-contract.md)
