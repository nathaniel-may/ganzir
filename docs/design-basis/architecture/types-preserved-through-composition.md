---
kind: architecture
parents: [actionable-failures]
related: [adapters-keyed-on-ecosystem, witness-command-type]
evidence:
  - claim: ecosystem-mismatch
    tier: compiler
    at: crates/ganzir/src/app.rs::Plugin
    asserts: "The mismatched-Ecosystem doctest rejects adding HereAdapter to an AppBuilder<There, Msg>."
  - claim: inferred-plugin-list
    tier: test
    at: crates/ganzir-witness-registry-tests/tests/registry.rs::c_a_pure_plugin_passes_the_trait
    asserts: "The inferred Quiet, Sleep, Quiet composition satisfies AllCommandsSerialize and records only the middle plugin's Sleep with one renderer."
  - claim: opaque-return-bound
    tier: compiler
    at: crates/ganzir-witness-registry-tests/src/lib.rs
    asserts: "The opaque helper without AllCommandsSerialize fails at log(&base().build()?) with E0277, while the helper exposing that bound compiles."
  - claim: nonserializable-command
    tier: compiler
    at: crates/ganzir-witness-registry-tests/src/lib.rs
    asserts: "The registry-bound log call rejects the composition containing a non-serializable Opaque Command."
  - claim: witness-bound-is-local
    tier: test
    at: crates/ganzir-witness-registry-tests/tests/registry.rs::e_a_witness_without_the_trait_records_the_placeholder
    asserts: "The application runs without AllCommandsSerialize and records a placeholder for Opaque and a serialized record for Sleep."
---

# Concrete types are preserved through composition

## Decision

Ganzir keeps each plugin's concrete type, marker, and Command type in the `AppBuilder` type as composition proceeds, and the `App` it builds has the same plugin list. This trades longer inferred types and extra bounds in application signatures for compile-time composition checks. At `add_plugin`, the `Plugin<E, M, K>` bound lets rustc check that the concrete adapter's Ecosystem matches the application's [Ecosystem](adapters-keyed-on-ecosystem.md). After composition, the retained plugin list lets a downstream Witness check its own bounds on the Command types. The [Witness product leaf](../product/witness-command-type.md) defines the contract for application and library authors.

## Scope

Applies to `AppBuilder`, `App` and the Rust signatures through which composition helpers and downstream consumers pass them. The trade concerns compile-time composition and the bounds available at those boundaries.

## Example

The [registry test with two pure plugins](../../../crates/ganzir-witness-registry-tests/tests/registry.rs) adds `Quiet`, then `gives(vec![Sleep { ms: 1 }])`, then another `Quiet`. The compiler infers this type:

```rust
AppBuilder<
    Sim,
    Msg,
    Cons<
        Quiet, (), Infallible,
        Cons<
            (Gives<Sleep>, Sink<Sleep>), Adapted<Sink<Sleep>>, Sleep,
            Cons<Quiet, (), Infallible, Nil>,
        >,
    >,
>
```

Each `add_plugin` prepends a `Cons` containing the concrete plugin type, the pure (`()`) or adapted marker, the Command type, and the previous list. The registry Witness's `AllCommandsSerialize` trait walks the list, skips the pure plugins, and requires `Serialize` for `Sleep`. A Witness that does not serialize Commands can use the same composition without that bound.

The [opaque-return doctest](../../../crates/ganzir-witness-registry-tests/src/lib.rs) shows what an agent must state in a signature. `Sleep` already implements `Serialize`, but `base()` returns `AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>>`. At `log(&base().build()?)`, rustc must prove `AllCommandsSerialize` from the exposed bounds. Adding `+ AllCommandsSerialize` to the opaque return type supplies that proof while leaving the nested type inferred. The registry test's diagnostic note names this edit.

## Test

If a type is erased at a composition boundary, which invalid composition would rustc stop rejecting, and where would the author first learn how to fix it? Use the [actionable-failures ranking](../goals.md#actionable-failures). A clear Preflight error ranks above an opaque compile error. Fail a change that gives up a higher-ranked check that is still available, or that delays the lost check until run time or drops it entirely.

## Cases

- Pass — `add_plugin` rejects `HereAdapter` on an `AppBuilder<There, Msg>` at the composition call.
- Pass — The registry Witness accepts the `Quiet`, `Sleep`, `Quiet` composition and renders the middle plugin's Command.
- Fail — Where every Command must be serialized, bypassing the registry bound admits the composition with `Opaque`. The missing renderer first appears as a placeholder at run time. The registry-bound doctest rejects a composition containing `Opaque` at compile time.

## Rejected

A composition interface based on `dyn` plugin lists would hide the Command types that a downstream Witness checks. Keeping that check at compile time would require carrying equivalent evidence across the boundary. Deferring it gives up its compile-time diagnostic and must be judged by where and how the failure surfaces. The Ecosystem check can still happen at `add_plugin` if the builder checks the concrete adapter before erasing its type.

## Evidence

- **Ecosystem mismatch** (compiler). The doctest headed “An adapter from another Ecosystem” rejects adding `HereAdapter` to an `AppBuilder<There, Msg>`. [Plugin doctests](../../../crates/ganzir/src/app.rs)
- **Inferred plugin list** (test). `c_a_pure_plugin_passes_the_trait` supplies the three calls expanded above. Its `record` call requires `AllCommandsSerialize` and the assertions check one renderer and the serialized `Sleep` record from plugin 1. [Registry test](../../../crates/ganzir-witness-registry-tests/tests/registry.rs)
- **Opaque return bound** (compiler). The `compile_fail,E0277` doctest headed “An opaque application missing the bound fails with the trait's message” rejects `log(&base().build()?)`. The passing doctest calls `log(&base().build()?)` with the additional bound exposed. [Registry doctests](../../../crates/ganzir-witness-registry-tests/src/lib.rs)
- **Non-serializable Command** (compiler). The doctest headed “An adapted plugin whose Command isn't `Serialize` fails the trait” rejects `log(&app)` for a composition with the `Opaque` Command. [Registry doctests](../../../crates/ganzir-witness-registry-tests/src/lib.rs)
- **Witness bound is local** (test). `e_a_witness_without_the_trait_records_the_placeholder` runs a composition containing `Opaque` without the trait bound and checks the placeholder for `Opaque` alongside the `Sleep` record. [Registry test](../../../crates/ganzir-witness-registry-tests/tests/registry.rs)
