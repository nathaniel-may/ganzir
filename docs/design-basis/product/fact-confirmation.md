---
kind: product
parents: [write-and-test-a-plugin, implement-a-distributed-protocol, compose-an-application]
related: [one-queue, request-lifecycle, kernel-verification, plugin-isolation]
evidence:
  - claim: confirmed-after-everything-sent
    tier: test
    at: crates/ganzir-sim/tests/confirmation.rs::the_confirmation_follows_every_handler_and_everything_they_sent
    asserts: "Under each tested seed the confirmation is delivered after the Fact, every handler of it, and every Message they sent, a Request counting once its provider has handled it."
  - claim: one-level
    tier: test
    at: crates/ganzir-sim/tests/confirmation.rs::only_what_the_handlers_sent_is_waited_for_not_what_it_causes
    asserts: "A Message caused by an answer is not waited for."
  - claim: only-its-sender
    tier: test
    at: crates/ganzir-sim/tests/confirmation.rs::the_confirmation_reaches_only_its_sender
    asserts: "Another plugin that handles the confirmation's type never sees it."
  - claim: unhandled-fact
    tier: test
    at: crates/ganzir-sim/tests/confirmation.rs::a_fact_nobody_handles_is_confirmed_once_it_is_delivered
    asserts: "A confirmed Fact with no handler is confirmed right after it is delivered."
  - claim: replay
    tier: test
    at: crates/ganzir-sim/tests/confirmation.rs::a_recorded_run_with_a_confirmation_replays_exactly
    asserts: "Replaying a recorded run reproduces the confirmation and its place in the trace."
  - claim: declared
    tier: test
    at: crates/ganzir-sim/tests/confirmation.rs::a_declared_confirmation_without_a_handler_fails_preflight
    asserts: "A declared confirmation with no handler fails Preflight with UnhandledConfirmation."
  - claim: undeclared
    tier: test
    at: crates/ganzir-sim/tests/confirmation.rs::an_undeclared_confirmation_stops_the_instance_the_first_time
    asserts: "Naming an undeclared confirmation exits Miswired with UndeclaredConfirmation."
  - claim: kernel-fact
    tier: test
    at: crates/ganzir-sim/tests/confirmation.rs::shutdown_requested_cannot_be_a_confirmation
    asserts: "Declaring ShutdownRequested as a confirmation fails Preflight with KernelConfirmation."
  - claim: proved
    tier: ci
    at: verification/spec/entry_points.rs::settle_from_advance
    asserts: "From coherent tracking, settlement for the supplied sequence removes it from the wait sets. For each Fact whose last wait is removed and whose sender has a flow, the call appends exactly one confirmation there with its recorded value and Fact sequence. Simulations, not Verus, exercise the path from `send_then` through actual handler delivery."
---

# A confirmed Fact tells its sender when it has been handled

## Scope

Covers a Fact a plugin sends with `Out::send_then`, and the confirmation the driver sends back. Applies inside one live instance, in every phase. What a handler's Commands do, and what the Messages its answers cause, are outside it.

## Decision

`Out::send_then(fact, confirmation)` sends `fact` as `Out::send` does and names `confirmation`, a Fact value of the sender's own. The driver delivers that value to the sender alone, on the sender's flow, as `Route::Confirmation { to, of }`, once the Fact is [delivered](../glossary.md) and every Message its handlers sent while handling it is delivered. `of` is the `seq` of the confirmed Fact, so a Witness can join the two. A Request counts as delivered when its provider has handled it. A Fact nobody handles is confirmed right after it is taken off its flow. Each `send_then` gets one confirmation, unless the instance exits first.

A logic declares each confirmation type in `wire` with `Wiring::confirmation::<C>()`. Misuse surfaces as follows. A declared confirmation the logic does not handle, and the kernel's `ShutdownRequested` declared as one, fail Preflight. Naming a confirmation the logic did not declare stops the instance with `Miswired::UndeclaredConfirmation` the first time it is sent. Preflight learns of a sent Request the same way, from its `Answer` handler.

A confirmation is an ordinary Envelope on the one queue. A Witness sees it, a recording contains it, replay reproduces it, and it keeps a gated phase from settling while it waits, like any queued Message.

## Not promised

- Where the confirmation falls relative to what the confirmed Fact's answers cause in turn. Only the answers themselves are waited for, one level deep, not the Messages their handlers send.
- Where it falls relative to a Response to a Request a handler sent. The Request is waited for; its Response may depend on an adapter and is not.
- Anything about a handler's Commands or the Outcomes they cause. A handler with work still to do says so in a Message it sends while handling the Fact.
- Which delivery's `seq` the confirmation names as its `cause`: the confirmed Fact's or its last answer's.
- A confirmation for a Fact sent after 2^64 Envelopes, whose `seq` an unconfirmed Fact still holds.

## Stability

A release may not deliver a confirmation to any plugin but its sender, deliver it before the confirmed Fact and every answer are delivered, deliver it twice, or drop `of`. Any release may change what Not promised lists.

## Cost

A plugin that waits for a confirmation also handles the case where the instance exits first, because nothing is confirmed after exit. Accepted for [actionable failures](../goals.md#actionable-failures): the alternative is a confirmation that may arrive after `Stopping` has drained.

## Rejected

- **A kernel Message type with several responders** ([downstream-control](../goals.md#downstream-control)'s Fail case). That case collects replies. Here the kernel collects nothing and requires no handler to answer. It reports deliveries that only the driver knows about: which Messages handling the Fact caused. The goal's wording stays as it is.
- **Counting replies in the sender.** Every participant would have to answer every Fact exactly once, by a convention no check enforces. A count can't tell a missing answer from a slow one, or a double answer from two participants. The prototype's counting coordinator suspended early on 4 of 64 seeds when one participant answered twice, and never suspended when one did not answer.
- **An opaque origin on every Message**, so a receiver can tell senders apart. [Sessions](../glossary.md) cover the "latest from each sender" case, and a Witness covers observing plugins.
- **`broadcast(fact).then(confirmation)`.** A builder either does nothing when `.then` is left off or sends from `Drop`. One call has neither problem.
- **Waiting for everything the Fact causes.** The chain may never end, and a handler's Commands depend on adapters.

## Test

Can a plugin observe its confirmation before the confirmed Fact and every Message its handlers sent while handling it are delivered, or more than once, or can another plugin observe it? Yes fails.

## Cases

- Pass — A coordinator sends `QuietDown` with `send_then` and learns that every participant has handled it and that every `Held` they sent has arrived, without knowing how many participants there are.
- Pass — A participant that answers twice, or not at all, can't make the coordinator act early or wait forever.
- Fail — Confirming once the Fact's own handlers have run, before the Requests they sent reach their provider.
- Fail — Delivering the confirmation to every handler of its type.

## Evidence

- **Confirmed after everything sent** (test). Under each tested seed the confirmation is delivered after the Fact, every handler of it, and every Message they sent, a Request counting once its provider has handled it. [Source](../../../crates/ganzir-sim/tests/confirmation.rs)
- **One level** (test). A Message caused by an answer is not waited for. [Source](../../../crates/ganzir-sim/tests/confirmation.rs)
- **Only its sender** (test). Another plugin that handles the confirmation's type never sees it. [Source](../../../crates/ganzir-sim/tests/confirmation.rs)
- **Unhandled Fact** (test). A confirmed Fact with no handler is confirmed right after it is delivered. [Source](../../../crates/ganzir-sim/tests/confirmation.rs)
- **Replay** (test). Replaying a recorded run reproduces the confirmation and its place in the trace. [Source](../../../crates/ganzir-sim/tests/confirmation.rs)
- **Declared** (test). A declared confirmation with no handler fails Preflight with UnhandledConfirmation. [Source](../../../crates/ganzir-sim/tests/confirmation.rs)
- **Undeclared** (test). Naming an undeclared confirmation exits Miswired with UndeclaredConfirmation. [Source](../../../crates/ganzir-sim/tests/confirmation.rs)
- **Kernel Fact** (test). Declaring ShutdownRequested as a confirmation fails Preflight with KernelConfirmation. [Source](../../../crates/ganzir-sim/tests/confirmation.rs)
- **Proved** (ci). From coherent tracking, settlement for the supplied sequence removes it from the wait sets. For each Fact whose last wait is removed and whose sender has a flow, the call appends exactly one confirmation there with its recorded value and Fact sequence. Simulations, not Verus, exercise the path from `send_then` through actual handler delivery. [Source](../../../verification/spec/entry_points.rs)
