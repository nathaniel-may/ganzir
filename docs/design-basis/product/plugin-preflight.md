---
kind: product
parents: [compose-an-application, write-and-test-a-plugin]
related: [plugin-names, order-independence]
evidence:
  - claim: full-roster
    tier: test
    at: crates/ganzir/tests/plugin_preflight.rs::preflight_and_witness_rosters_expose_the_declared_inputs
    asserts: "The check sees the worker added after it and distinguishes it from a same-named plugin by type. The check and Witness can enumerate the same declared Message names and kinds."
  - claim: exact-logic-type
    tier: test
    at: crates/ganzir/tests/plugin_preflight.rs::logic_matching_distinguishes_same_named_types_from_sibling_blocks
    asserts: "The query distinguishes two logic types of the same name in sibling blocks."
  - claim: owned-logic
    tier: compiler
    at: crates/ganzir/src/plugin.rs::LogicDefinition
    asserts: "A logic that borrows application data fails where it implements LogicDefinition."
  - claim: every-check
    tier: test
    at: crates/ganzir/tests/plugin_preflight.rs::pure_and_adapted_findings_accompany_wiring_errors
    asserts: "The report includes a wiring error and every finding from the pure and adapted plugins, with the overridden name on the pure plugin's finding."
  - claim: order-independent
    tier: test
    at: crates/ganzir/tests/plugin_preflight.rs::the_check_finds_the_same_problem_at_every_plugin_position
    asserts: "The check reports the same problem when its plugin is added first, in the middle, and last, with the correct label on each report."
  - claim: before-delivery
    tier: test
    at: crates/ganzir/tests/plugin_preflight.rs::building_refuses_a_rejected_application_without_delivery
    asserts: "Building a rejected application gives the report instead of an App, and makes no delivery."
  - claim: only-checked-applications-run
    tier: compiler
    at: crates/ganzir-sim/src/lib.rs::run
    asserts: "Passing an AppBuilder to a runtime does not compile."
  - claim: nothing-added-after-the-check
    tier: compiler
    at: crates/ganzir/src/app.rs::App
    asserts: "Adding a plugin to an App does not compile."
---

# Plugins check the finished application at Preflight

## Scope

Composition requirements that independently written plugins can check using their configured logic and the finished application's declared wiring.

## Decision

Building an application runs Preflight, which calls every plugin's optional composition check with its own PluginId and the full Plugin roster. The check is pure and gives the same findings for the same configured plugins regardless of the order they were added. A logic can check its configuration and how it fits the other plugins. Several plugins can check one application, and each finding appears in the report alongside wiring errors with the reporting plugin's label and a description of what to change. A rejected application is never built. A runtime takes only a built one, and nothing can be added to it afterwards, so starting an instance cannot fail Preflight.

The roster exposes each plugin's label and declared Message inputs, including Lifecycle Messages, Requests, Responses registered by answer handlers, and Outcomes. A check can ask by Message type or enumerate declared inputs by name and kind, including Messages it did not know about. Every logic is `'static` so a check can identify its exact Rust type. A logic that borrows application data fails to compile where it implements the trait. It must own or share that data. Witnesses receive the same roster when the instance starts.

[Kernel admission](../principles.md#admission) **(b), expressive power.** A plugin can enforce a requirement over the full composition, even if other independently written plugins need their own checks. The best downstream implementation is a check called by the application after the last plugin is added. Each application and each assembly entry point would have to remember to call every check, and the application would have to provide a complete list of plugin identities and wiring. The kernel already assembles that information and controls how an application is built.

## Not promised

- Declared Message inputs are only the logic's wiring. An adapter can act without a Message.
- PluginId values and report line order follow composition order and may change when the application is reordered.

## Stability

Every plugin can check the full roster before delivery, even when other checks find problems. A release may change the order in which Preflight lists the findings and add metadata to the roster.

## Cost

A logic that needs data from its application must take ownership or share ownership. The `'static` bound gives the kernel a Rust type identity for every logic, including types from crates written independently.

## Rejected

- Have the application list the plugins to check. An omitted plugin makes the list incomplete without any signal.
- Check as the checking plugin is added. Only the preceding plugins are visible, so the order of additions decides success.
- Wrap the application and check every addition. Independent wrappers cannot both own the same application.
- Have the application call a check on the finished application. A caller can omit the check or forget to call another plugin's check.
- Require logic to opt in to being found. A check misses any plugin whose author omitted the opt-in, and the application cannot supply it for a logic from another crate.
- Compare type paths. Distinct Rust types can have the same path, including same-named types declared in sibling blocks of one function.

## Test

Can independently written plugins check the finished application's declared wiring before any delivery, regardless of where each plugin was added? A hidden finding, a check that sees only part of the roster, or a runtime that accepts a rejected application fails.

## Cases

- Pass. An indexer requires a catalog and reports the missing catalog whether the indexer was added first or last.
- Fail. A composition check uses a partial list, so moving an existing catalog ahead of the indexer makes the same composition pass.

## Evidence

- **Full roster and Message inputs** (test). The check and Witness can query declared Message inputs by type and enumerate their names and kinds. [Source](../../../crates/ganzir/tests/plugin_preflight.rs)
- **Exact logic type** (test). A query distinguishes two logic types of the same name declared in sibling blocks. [Source](../../../crates/ganzir/tests/plugin_preflight.rs)
- **Owned logic** (compiler). A logic that borrows application data fails where it implements the trait. [Source](../../../crates/ganzir/src/plugin.rs)
- **Every check** (test). Pure and adapted findings accompany wiring errors and use the reporting plugins' labels. [Source](../../../crates/ganzir/tests/plugin_preflight.rs)
- **Order independence** (test). The finding stays the same as its plugin moves through the application. [Source](../../../crates/ganzir/tests/plugin_preflight.rs)
- **Before delivery** (test). Building refuses a rejected application. [Source](../../../crates/ganzir/tests/plugin_preflight.rs)
- **Only checked applications run** (compiler). Passing an `AppBuilder` to a runtime does not compile. [Source](../../../crates/ganzir-sim/src/lib.rs)
- **Nothing added after the check** (compiler). Adding a plugin to an `App` does not compile. [Source](../../../crates/ganzir/src/app.rs)
