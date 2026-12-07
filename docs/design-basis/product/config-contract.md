---
kind: product
parents: [replace-a-component, record-and-replay, start-and-drain-an-instance]
related: [config-file, default-plugins, live-config-contract]
evidence:
  - claim: loaded-defaults
    tier: test
    at: crates/ganzir-config/src/typed/tests.rs::no_file_gives_every_default
    asserts: "The driver and registered sections receive their declared defaults without a file."
  - claim: effective-config
    tier: test
    at: crates/ganzir-config/src/typed/tests.rs::loading_runs_no_command_and_the_debug_shows_every_command_and_section
    asserts: "Snapshot Debug includes each section and unresolved command reference while command counts remain zero."
---

# Config provides typed bootstrap inputs

## Scope

Covers bootstrap config staging by the first-party loader and components that replace it.

## Decision

The application loads bootstrap config before Building and gives each plugin its typed startup config and initial live values through its constructor. The loader builds complete `DriverSettings` from Ecosystem defaults and supplied overrides. The application passes the effective bootstrap config to the runtime for its Witness. Load errors surface before the instance runs.

## Not promised

- A common file format or loader API across replacements.
- Live updates from a replacement that supplies only bootstrap config.

## Stability

The constructor boundary and effective bootstrap config supplied to the Witness are part of the replacement contract. Applications choose their loader and its format.

## Rejected

Bootstrap Facts would make plugin startup depend on a config provider.

## Test

Can the loader supply typed constructor inputs and the effective bootstrap config without running an application? A dependency on a running plugin fails.

## Cases

- Pass — An absent file resolves a defaulted section.
- Fail — A plugin waits for a watcher to obtain startup values.

## Evidence

- **Loaded defaults** (test). Driver and section getters return their declared defaults without a file. [Source](../../../crates/ganzir-config/src/typed/tests.rs)
- **Effective config** (test). Snapshot Debug includes every section and unresolved reference without executing commands. [Source](../../../crates/ganzir-config/src/typed/tests.rs)
