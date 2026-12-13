---
kind: product
parents: [compose-an-application, write-and-test-a-plugin]
related: [message-enum-written-out, one-queue, request-lifecycle, kernel-verification]
evidence:
  - claim: macro-keeps-contract
    tier: compiler
    at: crates/ganzir-macros/src/lib.rs::messages
    asserts: "messages! writes NAMES, KINDS and PAIRED for the four Lifecycle Messages and Cancel and Cancellation, copies each listed variant's entries from its Message impl, so PAIRED is reciprocal when those impls name their pairs, numbers index() and every Contains<T>::INDEX from one list of variants, and generates inject and project from the same variant."
  - claim: pairing-bounds
    tier: compiler
    at: crates/ganzir/src/message.rs::Request
    asserts: "A Request whose Message::Paired is not its Response, or a Response whose Message::Paired is not its Request, does not compile."
---

# A hand-written Messages implementation keeps the contract

## Scope

Covers the application's Message enum: its `Messages` implementation and its `Contains<T>` implementations. Outside it: a hand-written `Message` impl for one Message type, as the kernel's own Messages use. The compile-time pairing bounds on `Request` and `Response` keep that one honest when the type implements `Request` or `Response`, as `request!` writes it. `messages!` copies each listed type's `Message::Paired` into `PAIRED` as written, so a `Message` impl that declares `Kind::Request` or `Kind::Response` without implementing `Request` or `Response` must still name its pair, or the generated table breaks the contract.

## Decision

An application declares its Messages with `ganzir_macros::messages!`. A hand-written `Messages` and `Contains` implementation, such as a code generator's, is supported, but it must keep the contract the macro keeps:

- Each Message type has its own variant and its own index, and a value injected as one type projects only as that type.
- `NAMES`, `KINDS` and `PAIRED` describe its variants consistently, one entry per variant, in index order.
- Each Request is paired with its Response, and that Response with it.
- `index()` is a function of the value, and agrees with `Contains<T>::INDEX` for the variant holding a `T`.
- `inject(t)` depends only on `t`, and `inject` and `project` agree: `project` finds a `T` in exactly the values `inject` builds from one.

Breaking the contract is a logic error, as it is for a `HashMap` key whose hash changes while it is in the map. Ganzir may misroute a Message or stop the instance, but it never causes undefined behaviour, and it adds no checks for a broken implementation.

Precedent: `std::collections::HashMap` calls such a key "a logic error" whose behavior "is not specified" but does "not result in undefined behavior", and serde trusts a hand-written `Serialize` to describe its type.

## Not promised

- Any diagnosis of a broken hand-written implementation, at Preflight or while running. A `Miswired` exit it happens to cause names what the driver saw, not the broken table.

## Stability

A release may not add a property to the contract, even one `messages!` already guarantees, such as `Starting` at index 0: requiring a new property of an implementation that keeps today's contract is a breaking change. Any release may change what Not promised lists.

## Rejected

- **Checking hand-written tables at Preflight, or through a pair record on every handler.** It adds machinery to every application for a mistake `messages!` can't make from `Message` impls that name their pairs.
- **An `unsafe trait`.** Rust keeps `unsafe` for undefined behaviour, and a broken table is a logic error.
- **Sealing the trait.** It would shut out code generators.

## Test

Does Ganzir promise to behave correctly, or to say what's wrong, for a `Messages` or `Contains` implementation that breaks the contract? Yes fails.

## Cases

- Pass — An application declares its Messages with `messages!`.
- Pass — A code generator writes the `Messages` and `Contains` impls `messages!` would.
- Pass — A hand-written table swaps two Requests' Responses; a Request then stops the instance `Miswired`, and nothing says the table was wrong.
- Fail — Preflight checks every application's table against the handlers' types to catch a hand-written mistake.
- Fail — A broken table causes undefined behaviour.

## Evidence

- **Macro keeps contract** (compiler). messages! writes NAMES, KINDS and PAIRED for the four Lifecycle Messages and Cancel and Cancellation, copies each listed variant's entries from its Message impl, so PAIRED is reciprocal when those impls name their pairs, numbers index() and every Contains<T>::INDEX from one list of variants, and generates inject and project from the same variant. [Source](../../../crates/ganzir-macros/src/lib.rs)
- **Pairing bounds** (compiler). A Request whose Message::Paired is not its Response, or a Response whose Message::Paired is not its Request, does not compile. [Source](../../../crates/ganzir/src/message.rs)
