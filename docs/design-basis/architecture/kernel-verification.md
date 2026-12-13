---
kind: architecture
parents: [pure-logic, actionable-failures]
related: [holds-gate-phases, fact-confirmation, messages-contract]
evidence:
  - claim: production-proof
    tier: ci
    at: .github/workflows/ci.yml
    asserts: "The Verus job verifies the pinned production functions and checks canaries and the failing proof note."
  - claim: trusted-base
    tier: config
    at: verification/spec/obligations.toml
    asserts: "The manifest identifies the permitted trusted scope and records the meaning of its assumptions."
  - claim: verification-gaps
    tier: none
    asserts: "No proof ties all deliveries, intake, scheduling, Witness calls or Request answers to the resulting trace."
---

# Verus checks production kernel code

The `Verus` CI job checks the production Lifecycle and Hold code selected by gated `verus_verify` and `verus_spec` attributes. Specs name the actual driver state and public promises. Auxiliary obligations live in `verification/proof/`; promises, assumptions and the trusted-scope manifest live in `verification/spec/`. Verus and its matching `vstd` are pinned together. Gated uses, attributes and modules erase in normal builds. The normal gate still enforces the kernel's unsafe-code prohibition.

The job uses `--no-cheating`. Assumptions sit in a closed trusted base recorded in `verification/spec/obligations.toml`. The manifest pins contracts, assumptions and their permitted locations. CODEOWNERS names the reviewer for inventoried trust, the claim text and its checks. Enforcing approval on pull requests also requires the default branch’s active ruleset to require code-owner review. The production code checks plugin mistakes that safe Rust can express, such as invalid Hold operations, instead of assuming them away. Canary, note and mutation checks exercise falsifiability.

The current assumptions cover the concrete Hold key ordering, deterministic Ecosystem instant comparison and deadline calculation, deterministic pending-Command checks, Message projection, distinct Started and ShutdownRequested injection, and the const value `EXPLORES`. A runtime still has obligations. A hand-written Message enum keeps the [Messages contract](../product/messages-contract.md), which these assumptions are part of, and breaking it is a logic error. Verus does not assume a general order law for the Ecosystem's clock.

## Lifecycle properties

The driver moves forward along the Lifecycle edges, with direct Starting-to-Stopping after shutdown and exit from any active phase on Miswired or a scheduler halt. Settlement requires an empty Hold map, queue and pending Command set. Gates characterize successful transitions and the explicitly permitted exits. Separate obligations tie deadline exit to the configured phase and the runtime clock comparison. The deadline computation uses deterministic comparisons and addition; it assumes no general ordering law for the Ecosystem clock.

Accepted Hold operations are applied in delivery order to that plugin's entries. The contract rejects out-of-range, repeated and backward keys and pins a successful delivery's counter, including a key placed and released in the same call. Verus proves the effects of `absorb` and the gate predicates. The simulation test of uninterrupted Starting checks the connection across intervening calls.

The shutdown record is filled by the first delivery of the waiting ShutdownRequested, with its sequence number and time. It is preserved by later calls and is required by Stopping. Starting cannot enter Running with that record already set. Step results agree with the exited state, and Idle exposes the current deadline. The first step records a phase start time and later steps preserve it. A successful start installs the chosen settings and a rejected start leaves them alone.

Progress obligations apply to a single step, after intake. In the checked case an applicable gate ends the gated phase and a delivered shutdown request advances Running to Stopping. A waiting Message is delivered on the production path under the stated preconditions. The proof excludes parts of the exploring path and does not assert that all arrived Outcomes were admitted or that a reported sequence names a witnessed Envelope.

## Confirmation properties

Verus checks how the kernel queues emissions and settles confirmed Facts. On a successful `absorb` with a valid sender flow, the Facts in the supplied outbox match the appended Facts in order. The Requests and Cancels match their appended entries in order, including route, ID and Message. From coherent tracking, `settle(s)` removes sequence `s` from the waits. For each Fact whose final wait it removes and whose sender has a flow, it appends exactly one confirmation there with the recorded value and Fact sequence. Simulations exercise the path from `send_then` through actual handler delivery.

On successful `deliver(env, …)`, if `env.seq` was a tracked Fact at entry, every wait newly added for it names a sequence present in a flow suffix appended during that call. The match is by sequence. Construction starts with empty queues and tracking. Start preserves tracking and appends no confirmation. A shutdown request preserves tracking. Exit through `exit_with` clears it. A kernel Fact enqueue advances its counter once modulo 2⁶⁴. Cross-call freshness is outside this result.

## Request routing properties

A Request carries its provider from admission to delivery ([request-lifecycle](../product/request-lifecycle.md)). `absorb` succeeds only when every Request in the outbox has a route in the sender's row of the routing table, for the index the Request was sent with, and each Request it appends carries that route's provider. Every public entry point keeps every Request on the queue carrying a provider, so `deliver` is only handed a Request that has one, and `request_target` gives exactly that provider as the Request's one target. `deliver_to` requires that a Request's target is its stored provider, and `deliver` proves that its record of the plugins it handed the Request to is exactly what `request_target` gives. That record is ghost code, trusted to follow each `deliver_to` call: Verus does not prove that `deliver_to` is called, or that `deliver_to` makes its own call into `Plugins::deliver`, or that `advance` calls `deliver` with the Envelope it dequeued (it proves only that its own `env` is still that Envelope). Proving either would need ghost state on `Driver` or a contract on `Plugins::deliver`, a new trusted assumption, so the simulations of every Request path cover the call instead. The table is a dense row per sender, so none of this assumes anything about a map key's order, and no assumption is added. Preflight's construction of the table, the compile-time index `Out::request` records, and whether `deliver` actually makes, with the dequeued Envelope, the calls its record names remain outside these proofs. Handler invocation, Response and automatic Detached enqueue, and agreement between a reported delivery and its Witness event remain outside these proofs too. Command execution is external to Verus.

## Scope

Covers the production Lifecycle tranche, the Confirmation tracking and their trusted declarations. The verified path does not include the whole intake loop or Command execution, and single-step progress is conditional. Eventual exit, wait-bound and FIFO proofs, comprehensive Witness visibility, and terminal-answer proofs remain outside the proved tranche.

## Test

Could the proposed code or contract change allow production to violate a promised invariant while the proof still verifies? Use the manifest, canaries, mutants and affected gates. A weakening that admits such an edit fails.

## Cases

- Pass — The bad starting-gate edit is rejected with the documented proof note.
- Fail — Returning a fabricated delivery can satisfy an obligation that never ties the delivery to a visible Envelope.

## Rejected

A separate model would prove the model rather than the implementation downstream runs. Ungated Verus dependencies burden ordinary builds. A manifest scan alone cannot enforce that the trusted base is closed. An Aeneas translation would require trait and generic support it lacked at the decision. Verification blocks throughout production would put proof code in ordinary API reading paths. A separate spec repository would split a change to the driver from its contract and block access to its fields. Putting a ghost log in Driver would require Verus support in the production struct. A hash lock breaks on harmless formatting, and local edit hooks leave CI unprotected.

## Evidence

- **Production proof** (ci). The Verus job verifies the pinned production functions and checks canaries and the failing proof note. [Source](../../../.github/workflows/ci.yml)
- **Trusted base** (config). The manifest identifies the permitted trusted scope and records the meaning of its assumptions. [Source](../../../verification/spec/obligations.toml)
- **Verification gaps** (none). No proof ties all deliveries, intake, scheduling, Witness calls or Request answers to the resulting trace.
