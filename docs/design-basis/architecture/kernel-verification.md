---
kind: architecture
parents: [pure-logic, actionable-failures]
related: [holds-gate-phases, fact-confirmation]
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

The job uses `--no-cheating`. Assumptions sit in a closed trusted base recorded in `verification/spec/obligations.toml`. The manifest pins contracts, assumptions and their permitted locations. CODEOWNERS protects the spec and its CI checks from a change that quietly weakens the promise. The maintainers must review changes to those paths. The production code checks plugin mistakes that safe Rust can express, such as invalid Hold operations, instead of assuming them away. Canary, note and mutation checks exercise falsifiability.

The current assumptions cover the concrete Hold key ordering, deterministic Ecosystem instant comparison and deadline calculation, deterministic pending-Command checks, Message projection and Message index, distinct Started and ShutdownRequested injection, and the const value `EXPLORES`. A runtime or handwritten Message enum still has obligations. Verus does not assume a general order law for the Ecosystem's clock.

## Lifecycle properties

The driver moves forward along the Lifecycle edges, with direct Starting-to-Stopping after shutdown and exit from any active phase on Miswired or a scheduler halt. Settlement requires an empty Hold map, queue and pending Command set. Gates characterize successful transitions and the explicitly permitted exits. Separate obligations tie deadline exit to the configured phase and the runtime clock comparison. The deadline computation uses deterministic comparisons and addition; it assumes no general ordering law for the Ecosystem clock.

Accepted Hold operations are applied in delivery order to that plugin's entries. The contract rejects out-of-range, repeated and backward keys and pins a successful delivery's counter, including a key placed and released in the same call. Verus proves the effects of `absorb` and the gate predicates. The simulation test of uninterrupted Starting checks the connection across intervening calls.

The shutdown record is filled by the first delivery of the waiting ShutdownRequested, with its sequence number and time. It is preserved by later calls and is required by Stopping. Starting cannot enter Running with that record already set. Step results agree with the exited state, and Idle exposes the current deadline. The first step records a phase start time and later steps preserve it. A successful start installs the chosen settings and a rejected start leaves them alone.

Progress obligations apply to a single step, after intake. In the checked case an applicable gate ends the gated phase and a delivered shutdown request advances Running to Stopping. A waiting Message is delivered on the production path under the stated preconditions. The proof excludes parts of the exploring path and does not assert that all arrived Outcomes were admitted or that a reported sequence names a witnessed Envelope.

## Confirmation properties

The driver tracks each [confirmed Fact](../product/fact-confirmation.md) with the set of `seq`s it still waits for. The tracking stays coherent: every tracked Fact waits for something, and every answer it waits for is indexed to it alone. Taking in one plugin's emissions only appends to the flows, giving the new Envelopes distinct `seq`s, and enqueues every Fact, Request and Cancel they hold on the plugin's flow: its Facts in order, each with the Message it was sent with, and its Requests and Cancels in order, each with its own route, id and Message. An answer to a Request, and the automatic `Detached` answer to a Cancel, are enqueued only while the Request is in the right state, which the checks before enqueuing ensure; the proof does not yet tie the two. It tracks every Message they enqueued as an answer when the delivered Message is a tracked Fact, and adds nothing else but one new tracked Fact for each `send_then`: the Fact Envelope in that entry's own place among the Facts sent, waiting for itself and carrying the confirmation it names. It enqueues no confirmation. A tracked Message leaves the tracking only in the step that delivers it, or on exit. A tracked Fact leaves exactly when the last thing it waits for is delivered, and its confirmation, naming it and carrying the Message its sender gave, is then enqueued, once, on its sender's flow. The step that delivers a Message leaves nothing waiting for it. The step takes that Message off the front of its flow and keeps the rest of the queue in place, so what it enqueued is told apart by position. When that Message is a tracked Fact, it waits for every Message its handlers sent. Every confirmation the step enqueues is for a Fact that left the tracking in that step, with no two for the same Fact. Once a `seq` is reused, the delivered Message's own confirmation can also be enqueued, when a Fact sent in the step reused its `seq`. An exit clears the tracking. A delivery of a Request picks exactly one target, its provider in the routing table, and a Request with no provider stops the instance Miswired. A step settles a Request only after such a pick for the Envelope it took, against the table it began with: this is proved of a ghost record the step writes once, from what the delivery returned, and that one write is trusted rather than proved. The table is the one Preflight built: every verified call keeps it, and `execute`, which Verus cannot check, is trusted to; that the provider is then handed the Request belongs with the proof that every delivery reaches its targets, which is not yet proved. Once 2^64 Envelopes have been sent, a `seq` can be reused, and a Fact whose `seq` an unconfirmed one still holds is not tracked.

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
