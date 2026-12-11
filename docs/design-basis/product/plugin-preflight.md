---
kind: product
parents: [compose-an-application, write-and-test-a-plugin]
related: [plugin-names, order-independence]
evidence:
  - claim: full-roster
    tier: test
    at: crates/ganzir/tests/plugin_preflight.rs::preflight_and_witness_rosters_expose_the_declared_inputs
    asserts: "The check sees the worker added after it and distinguishes it from a same-named plugin by type. The Witness sees the same declared Message inputs."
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
    at: crates/ganzir/tests/plugin_preflight.rs::driver_construction_refuses_a_rejected_application_without_delivery
    asserts: "A rejected application produces the same report on either entry point, builds no driver, and makes no delivery."
---

# Plugins check the finished application at Preflight

## Scope

Composition requirements that independently written plugins can check using their configured logic and the finished application's declared wiring.

## Decision

Before the first delivery, Preflight calls every plugin's optional composition check with its own PluginId and the full Plugin roster. The check is pure and gives the same findings for the same configured plugins regardless of the order they were added. A logic can check its configuration and how it fits the other plugins. Several plugins can check one application, and each finding appears in the report alongside wiring errors with the reporting plugin's label and a description of what to change. A runtime cannot build a driver for a rejected application.

The roster exposes each plugin's label and declared Message inputs, including Lifecycle Messages, Requests, Responses registered by answer handlers, and Outcomes. Checks ask by Rust type. A logic type that is `'static` can opt in to type matching. Witnesses receive the same roster when the instance starts.

[Kernel admission](../principles.md#admission) **(b), expressive power.** A plugin can enforce a requirement over the full composition, even if other independently written plugins need their own checks. The best downstream implementation is a check called by the application after the last plugin is added. Each application and each assembly entry point would have to remember to call every check, and the application would have to provide a complete list of plugin identities and wiring. The kernel already assembles that information and controls driver construction.

## Not promised

- Declared Message inputs are only the logic's wiring. An adapter can act without a Message.
- Logic type matching needs an opt-in. Every plugin is visible by label and declared inputs.
- PluginId values and report line order follow composition order and may change when the application is reordered.

## Stability

Every plugin can check the full roster before delivery, even when other checks find problems. A release may change the order in which Preflight lists the findings and add metadata to the roster.

## Rejected

- Have the application list the plugins to check. An omitted plugin makes the list incomplete without any signal.
- Check as the checking plugin is added. Only the preceding plugins are visible, so the order of additions decides success.
- Wrap the application and check every addition. Independent wrappers cannot both own the same application.
- Have the application call a check on the finished application. A caller can omit the check or forget to call another plugin's check.

## Test

Can independently written plugins check the finished application's declared wiring before any delivery, regardless of where each plugin was added? A hidden finding, a check that sees only part of the roster, or a driver built after rejection fails.

## Cases

- Pass. An indexer requires a catalog and reports the missing catalog whether the indexer was added first or last.
- Fail. A composition check uses a partial list, so moving an existing catalog ahead of the indexer makes the same composition pass.

## Evidence

- **Full roster and Message inputs** (test). The check and Witness can ask by type for declared Message inputs and distinguish same-named plugins by their registered types. [Source](../../../crates/ganzir/tests/plugin_preflight.rs)
- **Every check** (test). Pure and adapted findings accompany wiring errors and use the reporting plugins' labels. [Source](../../../crates/ganzir/tests/plugin_preflight.rs)
- **Order independence** (test). The finding stays the same as its plugin moves through the application. [Source](../../../crates/ganzir/tests/plugin_preflight.rs)
- **Before delivery** (test). Driver construction refuses a rejected application. [Source](../../../crates/ganzir/tests/plugin_preflight.rs)
