---
kind: product
parents: [compose-an-application, write-and-test-a-plugin]
related: [plugin-preflight]
evidence:
  - claim: declared-name
    tier: compiler
    at: crates/ganzir/src/plugin.rs::LogicDefinition
    asserts: "LogicDefinition requires a name method."
  - claim: duplicate-name
    tier: test
    at: crates/ganzir/tests/names.rs::two_plugins_with_one_name_pass_preflight_and_run
    asserts: "The application runs with two present roster entries having the same name."
---

# Plugin names label the roster

## Scope

Covers kernel labels and independent consumers. A plugin name is not a persistent identity.

## Decision

A plugin name is free-form text. Every logic declares one, and an application may supply another when it adds the plugin. The kernel accepts any name, duplicates included. A plugin's position in its application identifies it, and every kernel report names position, name and type path, so two plugins with one name are told apart. Plugins see the roster in [Preflight](plugin-preflight.md). Witnesses receive it when the instance starts.

A downstream consumer of names, such as a config loader, applies its own naming checks, and the application owns the agreement between a name it passes and that consumer. A logic without a name fails to compile. Nothing in the kernel rejects a name, so a consumer that needs unique or restricted names can enforce that policy in its own check.

## Not promised

- That names are unique or follow any character set.
- That a name stays the same across builds or instances. It is not a persistent identity.

## Stability

A name the kernel accepts is not a misuse. In particular, a release may not reject a name the kernel accepted, such as by adding a uniqueness or character-set rule, or stop telling same-named plugins apart by position.

## Rejected

A default from the Rust type path or crate name does not give a stable name per plugin. Several names per plugin would drift across logs and config.

## Test

Can two plugins with the same name still pass Preflight and be distinguished by the roster? Rejection based solely on a name, or conflating two positions, fails.

## Cases

- Pass — Two plugins of the same name pass Preflight and receive distinct ids.
- Fail — A kernel rule requiring RFC 1035 labels would reject labels a downstream consumer supports.

## Evidence

- **Declared name** (compiler). LogicDefinition requires a name method. [Source](../../../crates/ganzir/src/plugin.rs)
- **Duplicate name** (test). The application runs with two present roster entries having the same name. [Source](../../../crates/ganzir/tests/names.rs)
