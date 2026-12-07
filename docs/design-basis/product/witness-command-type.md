---
kind: product
parents: [record-and-replay, compose-an-application, implement-a-distributed-protocol]
related: [instance-id, types-preserved-through-composition]
evidence:
  - claim: typed-hook
    tier: compiler
    at: crates/ganzir/src/driver.rs::Witness
    asserts: "The hook’s Any bound supports type inspection and forwarding requires keeping it."
  - claim: opt-in-serde
    tier: ci
    at: .github/workflows/ci.yml
    asserts: "CI builds the kernel with its optional serde feature on, separately from the default build without it."
  - claim: reply-token
    tier: test
    at: crates/ganzir-witness-registry-tests/tests/protocol_serde.rs::sleep_keeps_json_bytes_and_exposes_the_reply_token
    asserts: "A serialized Sleep Command carries its Reply as the REPLY_TOKEN newtype around the request number."
---

# Witnesses may learn a Command’s type

## Scope

Covers Witness inspection and opt-in serialization. It gives logic no type erasure and imposes no serde bound on other Witnesses.

## Decision

A Witness can learn each Command's type: `Witness::commanded<C: Debug + Any>` gives it the type, and Command types are `'static`. A forwarding Witness keeps the full bound; a Witness that only prints may use `C: Debug`. The kernel uses `Any` only as a bound, and a Witness owns its renderer table, `TypeId` and any downcast.

A Witness can also learn the shape of the plugin list. The type-level list `Cons<X, K, C, T>` and `Nil` is public, and `Adapted<A>` tells adapted plugins from pure ones, whose marker is `()` and whose Command is `Infallible`, so a trait outside the kernel can range over the list without its fields. A Witness can use this to require `Serialize` only of adapted Commands, and an application can supply a Witness that does not use serde.

Serialization is opt-in and encode-only. The kernel's optional `serde` feature serializes `PluginId`, `RequestId<R>`, `Reply<R>`, the four Lifecycle Messages, `Cancel`, `Cancellation` and `Canceled`, and adds no decode path. `PluginId` and `RequestId<R>` encode as numbers. A Reply encodes as its number inside the named serde newtype exposed as `REPLY_TOKEN`, so a Witness can recognize it.

Misuse is a compile error: a Command type that borrows fails where it is declared, and an application that fails a Witness's own trait over the plugin list fails to compile where the Witness is built.

## Not promised

- A decode path for anything the `serde` feature encodes.

## Stability

In particular, a release may not change the parameter order or meaning of `Cons` and `Nil`, the `REPLY_TOKEN` name or encoding, the encoding of the other listed types, or the `'static` bound on Commands.

## Cost

The Command bound and the type-level plugin list ask something of every Witness and every opaque application signature. Accepted for [downstream control](../goals.md#downstream-control) and [actionable failures](../goals.md#actionable-failures): an independent Witness can impose its own compile-time constraints. A Reply's named newtype also costs compatibility with formats that encode newtype names, traded for a stable token that a Witness can recognize.

## Rejected

Parsing Command Debug text cannot distinguish two types with identical output.

Per-Command Witness bounds would make opaque composition signatures enumerate every Command. A start-time type check cannot use the compiler to reject the composition. An adapter wrapper lacks driver provenance.

## Test

Can an independent Witness distinguish adapted Commands and preserve the declared type through wrappers without requiring serde of every Command? Kernel type erasure or a compile-time serde obligation for a non-serializing Witness fails.

## Cases

- Pass — An outside log trait constrains adapted Commands and skips pure plugins.
- Fail — A conditional Serialize bound on the kernel hook would break unrelated applications under feature unification.

## Evidence

- **Typed hook** (compiler). The hook’s Any bound supports type inspection and forwarding requires keeping it. [Source](../../../crates/ganzir/src/driver.rs)
- **Opt-in serde** (ci). CI builds the kernel with its optional serde feature on, separately from the default build without it. [Source](../../../.github/workflows/ci.yml)
- **Reply token** (test). A serialized Sleep Command carries its Reply as the REPLY_TOKEN newtype around the request number. [Source](../../../crates/ganzir-witness-registry-tests/tests/protocol_serde.rs)
