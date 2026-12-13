---
kind: product
parents: [start-and-drain-an-instance, compose-an-application, write-and-test-a-plugin]
related: [one-queue, flows-served-in-turn, public-api-components, holds-gate-phases, order-independent-results, fact-confirmation, messages-contract]
evidence:
  - claim: request-correlation
    tier: test
    at: crates/ganzir-sim/tests/requests.rs::overlapping_requests_are_told_apart_by_id
    asserts: "The requester receives both Responses with their issued ids and the matching payloads."
  - claim: one-terminal-answer
    tier: test
    at: crates/ganzir-sim/tests/requests.rs::an_unhandled_cancel_detaches_and_routes_the_late_response
    asserts: "The requester observes exactly one Detached answer and the Witness sees the late provider answer separately."
  - claim: duplicate-cancel
    tier: test
    at: crates/ganzir-sim/tests/requests.rs::two_cancels_then_stopped_give_one_stopped
    asserts: "Two Cancel calls produce one provider cancel callback and one Stopped answer to the requester."
  - claim: unhandled-response
    tier: test
    at: crates/ganzir-sim/tests/sim.rs::a_request_whose_response_is_unhandled_stops_the_instance
    asserts: "Sending a Request whose Response the sender does not handle exits Miswired, naming the plugin and the Request."
  - claim: foreign-cancel
    tier: test
    at: crates/ganzir-sim/tests/requests.rs::canceling_another_plugins_request_stops_the_instance
    asserts: "Canceling a Request another plugin sent exits with Miswired NotItsCancel naming the plugin."
  - claim: answer-handler-shape
    tier: test
    at: crates/ganzir-sim/tests/requests.rs::a_response_wired_as_a_plain_input_fails_preflight_naming_answer
    asserts: "A Response wired as a plain input fails Preflight with ResponseWithoutId naming the plugin."
---

# A Request has one terminal answer

## Scope

Covers the lifetime of a Request in one live instance. At exit a deadline or an unheld open Request can leave it unanswered. Providers own the protocol policy for stopping work.

## Decision

Every Request has a kernel-issued id, every Request can be canceled, and its requester gets exactly one terminal answer: the Response, or a cancellation. The kernel does not track which Requests a requester still considers pending; the requester keeps its own list, and `ganzir-requests` offers one.

Misuse surfaces as follows. A Response handler that does not take the Request's `Answer` and id, a Request someone sends with no provider or two providers, and a handler for the kernel's own `Cancel` or `Cancellation` fail Preflight. Preflight learns who sends a Request from the `Answer` handler and gives each sender a route to the Request's one provider. Sending a Request whose `Answer` handler the plugin does not wire stops the instance `Miswired` the first time it is sent, before anything that handler emitted is enqueued. A Request carries the provider its route names from then on, and is delivered to it by its type, not by its run-time index ([messages-contract](messages-contract.md)). Verus proves that admission stores that provider, that every queued Request has one, and that delivery records handing the Request to it; that the record follows the actual call into the provider is trusted, and the simulations cover it ([kernel-verification](../architecture/kernel-verification.md)). Answering a Request twice, one delivered to another plugin or with a Reply the driver did not give for it, canceling another plugin's Request, and answering Stopped or Detached where neither is valid also stop the instance `Miswired`.

## request-correlation

**Correlation.** The driver issues a typed `RequestId<R>` for each Request. It's instance-local. Store it in memory, never persist it or add a correlation key to the protocol. The provider receives a `Reply<R>` token and keeps the token for work it has yet to answer.

**Sessions.** The latest value from each sender is kept by a [Session](../glossary.md): an open Request whose `RequestId` both ends key their state by, with later Requests naming it and a Cancel ending it. Its id stays out of Facts. `ganzir-requests`' crate docs show the pattern with an example ([`crates/ganzir-requests/src/lib.rs`](../../../crates/ganzir-requests/src/lib.rs)).

## one-terminal-answer

**Terminal answers.** A requester's Response handler takes `Answer<'_, R>` and `RequestId<R>`, and handles both the Response and `Canceled`. Only the provider can wire its cancel handler and answer the Request. There is no protocol opt-in or Preflight declaration for cancelability. A Cancel travels on the requester's flow. It gets no answer of its own and repeats do nothing.

The driver's absorption order determines which result can reach the requester. If the Response was absorbed first the Cancel is inert. If Cancel came first, a wired provider may respond, report Stopped once the stop is confirmed, or report Detached when it passes cancellation through. If no handler is wired, the driver answers Detached. A provider can answer Stopped without a Cancel while Stopping. Outside Stopping, giving up on a Request the requester did not cancel is a failure reported in the protocol's own Response. Detaching is safe because a late provider answer reaches only Witnesses, on `Route::Late`.

## Not promised

- The number inside a `RequestId`. `RequestId::as_u64` exposes it for diagnostics only.
- Which of a Response and a Cancel that race wins. Absorption order decides, and the scheduler may change it.
- That a Request open when the instance exits is answered.

## Stability

In particular, a release may not give a requester two terminal answers for one Request, make any Request uncancelable, require a protocol opt-in for cancellation, or change the shape of the `Answer` handler. Any release may change how ids are numbered.

## Cost

Every Response handler handles cancellation, including a requester that never sends Cancel, because a provider may answer Stopped during Stopping. Accepted for [actionable failures](../goals.md#actionable-failures).

## Rejected

A separate Cancel acknowledgment races the original result. Suppressing work at delivery time lets the delivery schedule retroactively change the result already chosen at absorption.

- **Always let the Cancel win.** A Cancel that comes after absorption would discard the result of work the provider already finished.
- **Keep a separate held Cancel with a reusable answer.** Each Request has one terminal answer. A repeated Cancel needs neither retained state nor its own answer.
- **Put Request deadlines in the kernel.** A requester can cancel on a timer Response or budget Fact and keep deadline policy in its own code. A kernel deadline would add a time protocol and make the driver a requester.
- **Track a requester's pending Requests in the kernel.** That state belongs to the requester.

## Test

Under all absorption orders, can a live requester observe two terminal answers for one id, or can a provider confuse overlapping ids? A counterexample fails.

## Cases

- Pass — A Cancel with no handler gives one Detached and the later provider answer is witnessed on Route::Late.
- Pass — Two senders running one logic each keep their latest value in a collector through their own Session, with no name or key field in the protocol.
- Fail — Per-protocol keys can collide across two independently written requesters. An ordinary Request for Cancel requires keeping two terminal results straight.

## Evidence

- **Request correlation** (test). The requester receives both Responses with their issued ids and the matching payloads. [Source](../../../crates/ganzir-sim/tests/requests.rs)
- **One terminal answer** (test). The requester observes exactly one Detached answer and the Witness sees the late provider answer separately. [Source](../../../crates/ganzir-sim/tests/requests.rs)
- **Duplicate cancel** (test). Two Cancel calls produce one provider cancel callback and one Stopped answer to the requester. [Source](../../../crates/ganzir-sim/tests/requests.rs)
- **Unhandled response** (test). Sending a Request whose Response the sender does not handle exits Miswired, naming the plugin and the Request. [Source](../../../crates/ganzir-sim/tests/sim.rs)
- **Foreign cancel** (test). Canceling a Request another plugin sent exits with Miswired NotItsCancel naming the plugin. [Source](../../../crates/ganzir-sim/tests/requests.rs)
- **Answer handler shape** (test). A Response wired as a plain input fails Preflight with ResponseWithoutId naming the plugin. [Source](../../../crates/ganzir-sim/tests/requests.rs)
