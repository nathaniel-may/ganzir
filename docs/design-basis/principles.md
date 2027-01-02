# Principles

## Composition and logic

These principles rank equally. The shipped cases establish their scope and give no precedence between them.

### no-domain-concepts

**No domain concepts in the kernel**

- parents — [downstream-control](goals.md#downstream-control), [deployment-agnostic](goals.md#deployment-agnostic)
- related — [one-queue](architecture/one-queue.md), [durable-plugin-state](mitigations/durable-plugin-state.md)

Tasks, workers, claims and workflows belong to plugins. Kernel state lives for one instance. Plugins reconstruct state from outside observations and own any durability or coordination they need.

**Scope** covers the kernel. Plugins may model a domain and use shared external state.

**Test** — Can replacing plugins change the domain's task and claim rules without editing the kernel? A kernel type or invariant that prevents this fails.

**Cases**

- Pass — An application adds a progression plugin that handles its own protocol.
- Fail — A kernel claim table fixes one definition of single ownership for all applications.

### pure-logic

**Pure, deterministic logic**

- parents — [actionable-failures](goals.md#actionable-failures), [expressible-and-replayable](goals.md#expressible-and-replayable)
- related — [outcomes-re-enter](architecture/outcomes-re-enter.md), [plugin-isolation](product/plugin-isolation.md), [fault-exploration](product/fault-exploration.md)

The kernel, first-party logic crates and simulation crates use `#![no_std]` with `alloc` where needed, `#![forbid(unsafe_code)]` and no std-enabling feature. Use owned plain values, `&mut`, `Vec` and `BTreeMap`, integers, generics and associated types. Avoid dynamic dispatch, type erasure, stored closures, interior mutability, async and panicking APIs. Use `Option` and `Result` and prefer `.get()` for fallible indexing. Read time from Messages. `no_std` is how this principle is enforced, not a promise to application or library authors, and could be replaced by another enforcement that serves the goals better. The [Witness bound](product/witness-command-type.md) uses `Any` solely to let a Witness learn a Command's type.

**Scope** covers production logic and the kernel. The crate attributes also apply to simulation crates. Production adapters and Witnesses may have effects. Exported assertion macros run in the caller's test crate. `ganzir-explore`, for tests only, uses `std` and one `RefCell` under a [permanent exception](product/fault-exploration.md#the-one-shared-cell) that sets no precedent. The kernel has a separate [verification contract](architecture/kernel-verification.md).

**Test** — With the target build, lint gate and determinism test as evidence, does logic compute the same output from its state and inputs? Access to a wall clock or an unchecked path that can panic fails.

**Cases**

- Pass — Time enters logic as a typed Outcome and a Fact.
- Fail — A handler reads a wall clock or starts an async task directly.

### admission

**Kernel admission**

- parents — [downstream-control](goals.md#downstream-control), [reliable-composition](goals.md#reliable-composition)
- related — [choice-points](architecture/choice-points.md)

Keep policy, convenience and defaults downstream. Evaluate a primitive, its implementation and its defaults separately. Each public kernel type, trait and generic parameter has a row in the [complexity budget](../../crates/ganzir/COMPLEXITY-BUDGET.md) recording its justification and the admission evidence.

**Scope** covers the kernel API and implementation choices that affect its contracts. [First-party crates and examples](../../AGENTS.md#where-a-change-belongs) are separate extension points.

**Test** — Can a downstream implementation still obtain the behavior it wants, and does the proposal provide (a) mechanism or (b) expressive power? It fails if downstream loses that ability or if both admissions fail.

- **(a) Mechanism.** Name the portable guarantee and a plugin that would break if two otherwise conforming runtimes implemented it differently.
- **(b) Expressive power.** Name the behavior, the best implementation without the kernel addition, and which independently maintained parts would have to change. A local rewrite in one plugin, Witness, runtime or `main` fails (b).

**Cases**

- Pass (a) — Fair delivery and deadline checks apply across runtimes. Which valid delivery comes next and the deadline lengths are policy.
- Pass (b) — `RequestId` and `Cancel` remove per-protocol correlation and cancellation conventions. Holds let a plugin delay a phase transition without a readiness protocol every plugin must follow.
- Pass (b) — The roster aligns plugin names with the driver’s identities. Uniqueness, reserved names and a common character set fail because each consumer can impose its own checks.
- Fail (a) and (b) — Plugins work when conforming runtimes use different instance id schemes. An application can choose the id in `main` and pass it to plugins that need it, and the runtime can forward it and its effective config to its Witness. Neither needs a convention across plugins or changes to the kernel.
- Fail — A `messages!` generator emits a local declaration. A first-party generator can do so without kernel changes.

### order-independence

**Plugin order never decides correctness**

- parents — [actionable-failures](goals.md#actionable-failures), [expressible-and-replayable](goals.md#expressible-and-replayable)
- related — [order-independent-results](product/order-independent-results.md), [plugin-preflight](product/plugin-preflight.md), [cases-that-change-the-result](#cases-that-change-the-result)

Any ordering allowed by the driver must preserve the protocol's invariants. Sim tests cover several seeds and assert what all allowed choices preserve.

**Scope** covers plugin correctness across allowed schedules. A plugin may declare the weakest ordering level under which it holds.

**Test** — Can changing only an allowed choice make the protocol miss a required answer or fail its invariant? A seeded test that exposes such a schedule fails.

**Cases**

- Pass — Two adapters can win the first write in different seeds and the test accepts both valid outcomes.
- Fail — The original sim shuffled recipients and kept flow order fixed, so it could never exercise a contested delivery.

### parse-once

**Parse once at each stage boundary**

- parents — [actionable-failures](goals.md#actionable-failures)

Validate a stage's inputs once and carry forward a type whose values satisfy the checks. A failure visible to a Witness carries a typed reason. A typed reason uses only schema or structural locations, such as a key or array index. Startup errors presented only to the operator can carry parser context. Work data can be text in a named value, redacted before it is emitted. Raw adapter diagnostics stay outside the queue. [Parse, don’t validate](https://lexi-lambda.github.io/blog/2019/11/05/parse-don-t-validate/)

**Scope** binds the kernel and first-party plugins when data crosses a stage boundary. Downstream applications may follow it as a convention or use their own replacement. A new boundary may establish additional properties.

**Test** — Does each stage check what it can establish and carry that result forward in its type? For plugin review identify each check and the type that records it, look for later raw data in place of that type, look for later errors an earlier stage could rule out, and check that every failure a Witness sees has a typed reason. A repeated check, avoidable error or reason recorded only as text fails.

**Cases**

- Pass — `AppBuilder::build` runs Preflight once and gives an `App` that carries the routes it checked, so a runtime takes only a checked application and builds the `Driver` without checking again. Each mistake found by Preflight is a typed `PreflightError` that names plugins by `PluginLabel`.
- Fail — A stage that passes an adapter's raw error text to a Witness leaves the Witness to guess which part of the text is a value before redacting it.

### patterns-pay-for-themselves

**A pattern pays for itself**

- parents — [downstream-control](goals.md#downstream-control), [actionable-failures](goals.md#actionable-failures)
- related — [fault-exploration](product/fault-exploration.md)

Ask authors only for patterns that they would want without the tool. Code that only a tool needs makes an application harder to read, and everyone who reads it pays for that, also those who never use the tool. A pattern that is convenient by itself costs them nothing, and it may help the tool as well.

**Scope** covers what a library or a test tool asks for in its users' own code, and in how they model the outside world. The names, types and traits through which they reach the tool are the tool's interface.

**Test** — Would the author keep the pattern if they stopped using the tool? If not, the change fails.

**Cases**

- Pass — `ganzir-explore` asks for one value that holds everything outside the application. A test wants to look at that value in the end anyway.
- Fail — A type for deadlines in that value. It would tell explore when a lease ends, and tell the reader nothing that a plain time doesn't.
- Fail — Marks in application code that tell a test tool where to look. The application would carry its test's notes.

### cases-that-change-the-result

**Choose test cases by what can change the result**

- parents — [actionable-failures](goals.md#actionable-failures), [expressible-and-replayable](goals.md#expressible-and-replayable)
- related — [order-independence](#order-independence), [fault-exploration](product/fault-exploration.md)

Choose test cases by what can change the result, not by chance and not by what is typical. Ask where the result can turn, and try a case on each side. A typical value is a guess about somebody else's system, and a random one finds a bug only when it happens to hit it. Either way a miss looks like a pass.

**Scope** covers the cases that a test or a test tool chooses. Where there are too many cases to try, or nothing to choose between them by, a draw with a fixed seed is fine, and the test's documentation or its result says that it was a draw.

**Test** — Can the proposal say what can change the result between the cases that it tries, or why it has to draw? If it only says that a value is usual, or that chance may hit the bug, the change fails.

**Cases**

- Pass — `ganzir-explore` holds an answer back until nothing else is left to do and ten years have passed. That outlasts every lease that ends within those years, so no list of lengths is needed.
- Pass — A program has more schedules than a test can try. The test draws some with fixed seeds, and its report names the seed.
- Fail — A date parser is tested with a few usual dates. None is a leap day, where the result can turn, and the test passes.

### simplicity-until-required

**Build for simplicity until additional complexity is required**

- parents — [actionable-failures](goals.md#actionable-failures)

Build the simplest thing that keeps the promises, and add complexity once something requires it. A mechanism that isn't there can't break, and nobody has to understand it to follow a failure. Slowness that was measured can require more, and so can a promise that the simple way doesn't keep.

**Scope** covers how something is built. Simple means fewer mechanisms and fewer demands on other code, not fewer lines.

**Test** — What requires the additional complexity today? If the answer is only that it may be needed or would be faster, the change fails.

**Cases**

- Pass — `ganzir-explore` does each run from the beginning. Going on from a saved state would ask every plugin for a copy of itself, and no measurement has shown that a real test needs it.
- Pass — A queue serves its senders in turn instead of in order of arrival, because one sender that floods it would otherwise hold up the rest.
- Fail — A cache is added because a lookup might be slow. Nobody has measured it.

## Non-principles

Kernel admission does not require every convenience to be a kernel API. Pure logic does not prescribe the shape of an adapter's IO pipeline. A first-party adapter can complete a linear operation in ordinary async code and report Outcomes at the stages logic actually needs to decide.
