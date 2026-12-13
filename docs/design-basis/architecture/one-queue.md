---
kind: architecture
parents: [no-domain-concepts, pure-logic]
related: [no-domain-concepts, outcomes-re-enter, message-enum-written-out, flows-served-in-turn, request-lifecycle, fact-confirmation, plugin-isolation, messages-contract]
evidence:
  - claim: request-handler-count
    tier: test
    at: crates/ganzir-sim/tests/sim.rs::preflight_reports_duplicate_request_handlers
    asserts: "Preflight reports DuplicateRequestHandler for the declared Request."
  - claim: request-handler-required
    tier: test
    at: crates/ganzir-sim/tests/sim.rs::preflight_reports_a_missing_request_handler
    asserts: "Preflight reports MissingRequestHandler for the unhandled Request."
---

# One queue for Messages

Plugins communicate through Messages. A Fact reaches every handler for its type. A Request has exactly one handler and its Response goes back to its requester. The driver also admits Outcomes to the queue. Register handlers in the logic's `wire`, the plugin's declaration of wiring. Keep handler methods private and deny dead code so an unregistered method fails to build. Tests can drive a handler with `ganzir_test::deliver` or `Seed`.

Every Message travels on one route, which a Witness sees on its Envelope:

| Route | Waits on the flow of | Reaches |
| --- | --- | --- |
| `Fact` | its sender, or the kernel's | every handler for its type |
| `Request` | its requester | the one provider its requester's route names, stored with it when it is sent |
| `Response` | its provider | its requester alone |
| `Cancel` | its requester | the provider's cancel handler, the first time only |
| `Late` | its provider | nobody: a Witness only |
| `Outcome` | the plugin whose adapter reported it | that plugin alone |
| `Confirmation` | the plugin that sent the confirmed Fact | that plugin alone, once the Fact and everything its handlers sent while handling it are [delivered](../product/fact-confirmation.md) |

Rust requires Request and Response implementations to agree with their `Message::Paired` types. The runtime obtains each value’s index, and each Request’s Response, from the application’s `Messages` implementation, which `messages!` generates. A hand-written one keeps the [Messages contract](../product/messages-contract.md), and Ganzir does not check it. A Request is routed by its type, which is known when it is sent: the driver admits it on its requester's route and delivers it to the provider stored with it, never by its run-time index.

Preflight checks handler counts, duplicate inputs, Outcome wiring and whether an App meets its plugins' declared ordering levels. [Plugin checks](../product/plugin-preflight.md) also run during Preflight. The driver reports mistakes that require delivery to detect as `ExitReason::Miswired`.

## Scope

Applies to intra-instance delivery, including driver Messages. Adapters own their IO and runtimes own how their Hub receives reports.

## Test

Trace each incoming input through the driver and inspect Preflight. Can a Message reach a handler through a second route, or can a Request type pass Preflight with zero or multiple handlers? Either answer fails.

## Cases

- Pass — Replacing a storage plugin with another handler for the same Request changes only composition.
- Fail — Giving adapters a separate callback path into logic would bypass the delivery record.

## Rejected

Separate channels split replay. Broadcast with handler-count flags obscures the distinct Fact and Request contracts.

## Evidence

- **Request handler count** (test). Preflight reports DuplicateRequestHandler for the declared Request. [Source](../../../crates/ganzir-sim/tests/sim.rs)
- **Request handler required** (test). Preflight reports MissingRequestHandler for the unhandled Request. [Source](../../../crates/ganzir-sim/tests/sim.rs)
