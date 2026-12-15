# Risk budget

Tiers are ordered from least to most tolerance for missing coverage.

## avoid-at-all-costs

**Avoid at all costs**

- parents — [actionable-failures](goals.md#actionable-failures)

Avoid accidental persistence of resolved secrets through supported interfaces. A missing mitigation for a first-party path in this scope blocks. `ganzir-config` is the first-party crate that resolves secret references, as described in “Config holds command references” in its [design basis](../../crates/ganzir-config/docs/design-basis/product/). A Message is a plain recorded value and must never hold one ([plugins-are-trusted](#plugins-are-trusted)).

**Scope** covers accidental disclosure from ordinary loading, reporting, logging and recording. It depends on the [trusted-plugin assumption](#plugins-are-trusted).

## bounded-instance-failures

**Bounded instance failures**

- parents — [expressible-and-replayable](goals.md#expressible-and-replayable), [reliable-composition](goals.md#reliable-composition)

A failing provider may lose uncompleted work at exit. The [queue backpressure gap](mitigations/queue-backpressure.md) records memory and intake costs that remain possible under sustained overload. The [deadline backstop](mitigations/lifecycle-deadlines.md) lets an instance leave a gated phase with a typed reason. Missing deadline coverage is acceptable where the application chooses an unbounded phase or owns the runtime that decides when to step. The memory and intake gap applies even with configured deadlines and a conforming runtime.

**Scope** covers liveness of one instance with a conforming runtime. It assumes the runtime supplies its clock and continues to step.

## application-owned-risks

**Application-owned risks**

- parents — [downstream-control](goals.md#downstream-control), [deployment-agnostic](goals.md#deployment-agnostic)

Missing mitigation is allowed for application-owned domain policy, including [durable plugin state](mitigations/durable-plugin-state.md) and coordination among instances. An application can supply those capabilities through plugins.

**Scope** covers effects and persistence beyond one instance. It assumes trusted code chooses the state it needs to recover.

## Assumptions

### plugins-are-trusted

**Plugins are trusted code**

A plugin runs with the application process's authority. Outcome and Response routing encapsulates exchanges and makes replay possible. Witnesses see the whole record. A plugin, its adapter, and any tracing subscriber must therefore treat secrets as values outside the record. Isolating untrusted plugins or supplying confidentiality between them is outside the supported process model. An application can put an untrusted integration behind an adapter across a boundary of its own.

## Unsupported assumptions

An instance-local Request id cannot identify work across restarts. Nor can a tolerated missing mitigation for application-owned state justify exposing secret values on a supported first-party path.
