# Mutation baseline

Every mutant of `crates/ganzir/src/driver.rs` that Verus accepts is either rejected by a promise, or listed here against the tranche that will reject it. Update this file after each tranche's mutation pass (`python3 -I verification/mutants.py`). `verification/AGENTS.md` says how.

## Scores

| Head | Tranche | Mutants | Caught | Missed | Unviable | Caught of viable |
|---|---|---|---|---|---|---|
| `52d01b4` | 1, Lifecycle and Holds (safety only) | 188 | 63 | 96 | 29 | 40% (may be skewed: see below) |
| `d87d220` | 1, plus per-step progress | 188 | 72 | 87 | 29 | 45% |
| `285b851` | 1, after the second review | 192 | 70 | 89 | 33 | 44% |
| `d91e765` | Confirmation tracking, with the delivering step's promises: only its own mutants (`--re 'track_answer\|::emit\|settle\|::enqueue\|answer_route\|driver\.rs:1790:\|driver\.rs:1724:'`), plus `answer_route`, now specified as a Response or Late route. The one miss deletes `answer_route`'s `Detached` arm: which of the two routes an answer takes is the terminal-answer tranche's ([request-lifecycle](../docs/design-basis/product/request-lifecycle.md)) | 25 | 23 | 1 | 1 | 96% |
| `24911ba` | Whole driver: every mutant of `driver.rs`, from the independent review of the confirmation tracking. It reported viable mutants only | not reported | 87 | 91 | not reported | 49% |

The `d91e765` row and the `24911ba` row measure different things. The `d91e765` row counts only the confirmation tracking's own mutants, selected with `--re`: 96% of those are caught. It says how well the confirmation promises pin that code, not how well the spec pins the driver. The `24911ba` row is the whole-driver baseline. It counts every viable mutant of `driver.rs`, and 87 of 178, about 49%, are caught. Until the next whole-driver pass, quote 49% as the driver's coverage at `24911ba`: the driver has changed since, so it is not a score for the current code. The 91 mutants missed at `24911ba` are not yet sorted into the groups below, which are from `285b851`. Quote the subset only beside it, named as the confirmation subset.

At `285b851` two `take_in` mutants are missed that `d87d220` caught: its per-call promise moved to tranche 2, with the whole intake loop ([kernel-verification](../docs/design-basis/architecture/kernel-verification.md)). Every other group is as below, give or take a mutant as the code moved.

The `52d01b4` run reused stale worker copies when run with `--jobs` above 1, so some mutants were checked against an older `driver.rs`. `mutants.py` now refreshes its workers on every run.

## Missed at `285b851`, and where each group belongs

| Group | Missed | Mutants | Covered by |
|---|---|---|---|
| **Scheduling** | 30 | `next`'s quantum `<` → `<=` (an overrun); `flow_options`; `eligible` (8); `may_end_round` (5); `begin_round` (2); `next_explored` (6); `pick` (8); `take_at` | Tranche 2, the wait bound and FIFO ([fair-delivery](../docs/design-basis/product/fair-delivery.md), [choice-points](../docs/design-basis/architecture/choice-points.md)) |
| **Intake** | 2 | `take_in` skipped, or its declaration check reversed | Tranche 2, which proves the whole intake loop |
| **Miswired detection and routing** | 42 | `deliver` (6), `fan_out` (2), `deliver_to`, `label`, `view`, `may_end` (3), `absorb`'s Request and Reply checks (29) | Delivery reaching every target: the Witness tranche. The Request and Reply checks: the "one terminal answer" tranche ([request-lifecycle](../docs/design-basis/product/request-lifecycle.md)) |
| **Code Verus can't check** | 13 | `execute`, `execute_commands` (4), `explores` (2), `paired` (3), `message_name` (2), `answer_route`'s Detached arm | None while Verus can't name `E::Hub<M>` or read trait constants. These stay trusted and listed in `spec/obligations.toml`. |
| **Debug output** | 1 | `DriverSettings`'s `Debug` | Not a promise |
| **Progress, excused** | 1 | `next_explored` returning `Ok(None)` | Tranche 2: the progress obligations excuse an exploring scheduler until the explored path is proved |

## What generated mutants miss

cargo-mutants changes one operator or replaces one function's result. It does not try semantic edits, so each tranche also gets an adversarial review (`verification/AGENTS.md`, "Judging whether the spec has teeth"). The second and third reviews of tranche 1 found these, none of which the generated pass produces:

| Edit | Before | Now |
|---|---|---|
| `absorb` passes `apply_holds` an empty slice | verified | rejected: `hold_effect` |
| `absorb` skips `apply_holds` | verified | rejected: `hold_effect` |
| `absorb` always returns `HoldKeyNotIssued` | verified | rejected: `holds_checked` |
| `step` reads the clock without saving it | verified | rejected: `phase_clock` |
| A settled Starting returns `Delivered { seq: 0 }`, in `advance` | verified | rejected: `settles` |
| Running ignores a delivered `ShutdownRequested` | verified | rejected: `stops_on_request` |
| Starting doesn't record a delivered `ShutdownRequested` | verified | rejected: `records_first_request` |
| `start` drops the supplied Starting deadline | verified | rejected: `start_state` |
| `advance` clears the Starting deadline | verified | rejected: `same_settings` |
| A rejected `start` resets the phase's start time | verified | rejected: `start_state` |
| C3's axiom ensures `false` | 3 canaries failed | `canary_assumptions` verifies, and the check fails |
| `step` skips `take_in` for every Outcome | verified | verified: tranche 2 proves the whole intake loop |
| `step` returns a made-up `Delivered` before calling `advance` | verified | verified: tranche 2 (the intake loop) or the Witness tranche (which Envelope `Delivered` names) |

The following table records the review of PR 27 at `24911ba`. Its dispatch and ghost-record rows describe that revision. The concrete-index lookup below replaces those claims.

| Edit | Before | Now |
|---|---|---|
| `advance` settles only when `seq == 0` | verified | rejected: `confirms_delivered`, through `advanced` |
| `absorb` enqueues a `send_then`'s Fact without tracking it | verified | rejected: `roots_for` |
| `enqueue` does not advance `next_seq` | verified | rejected: `distinct_seqs` |
| `deliver_to` passes `absorb` the cause `0`, not the delivered `seq` | verified | rejected: `sends_tracked`, through `handled` |
| `advance` enqueues a second copy of a delivered confirmation | verified | rejected: `confirmations_fresh` |
| Two equal `send_then`s share one tracked Fact | allowed by the spec (found by reading it) | rejected: `roots_for`, which pairs each entry with its own place among the Facts sent |
| `advance` pushes a delivered confirmation back unchanged | allowed by the spec (found by reading it) | rejected: `confirmations_fresh`, which tells what a step enqueued by position |
| A step enqueues a confirmation of the delivered `seq` that nothing tracked | allowed by the spec (found by reading it) | rejected: `confirms_step` |
| `absorb` skips enqueuing a Request while it delivers a broadcast waiting to be confirmed | verified | rejected: `entries_enqueued`, which lists the Requests and Cancels sent against those enqueued |
| `absorb` enqueues a Request as a Cancel while it delivers a broadcast waiting to be confirmed | verified | rejected: `entries_enqueued`, which compares each one's route, id and Message, in order |
| `absorb` gives a Cancel the wrong Request index while it delivers a broadcast waiting to be confirmed | allowed by the count alone (found by reading it) | rejected: `entries_enqueued` |
| `absorb` enqueues a plain Fact with another value while it delivers a broadcast waiting to be confirmed | allowed by the count alone (found by reading it) | rejected: `entries_enqueued`, which compares each Fact's Message, in order |
| `deliver` sends a Request to no plugin while it is part of a broadcast waiting to be confirmed | allowed by the spec (found by reading it) | rejected: `dispatched`, which names a Request's provider as its only target |
| `deliver` counts a Request whose type has no provider as delivered to no plugin | verified | rejected: `dispatched`, which requires exactly one target; `deliver` stops the instance `Miswired::NoProvider` instead |
| `advance` rewires a Request's type to another plugin, or clears the routing table, just before delivering it | verified | rejected: `same_routes`, which `start`, `step` and `advance` promise, keeping the table `Driver::new` was given (`routed_by`) |
| `advance` swaps in another routing table only for the call to `deliver`, then restores it | verified | rejected: `selected`, through `delivery_step`, which checks the plugins `deliver` picked against the table the step began with |
| `advance` hands `deliver` the dequeued Request re-routed as `Late`, so it picks no plugin | verified | rejected: `selected`, which checks the pick against the Envelope as it was queued |

Still open: an `absorb` that skips enqueuing an answer (a Response, or a stop), or the automatic `Detached` answer to a Cancel, while it delivers a broadcast waiting to be confirmed verifies, since `entries_enqueued` does not list answers. An answer is enqueued only while its Request is in the right state, which `absorb`'s checks ensure, but the proof does not carry that from the checks to the enqueuing. That belongs with the terminal-answer tranche ([request-lifecycle](../docs/design-basis/product/request-lifecycle.md)).

At `24911ba`, `execute` is outside Verus (it cannot type `E::Hub`), so an `execute` that rewrites the routing table verifies; `obligations.toml` records that it is trusted to keep the table. `selected` reads the ghost record `advance` writes from what `deliver` returned; a proof block in `driver.rs` that wrote another value would verify, so that one line is trusted as written. `dispatched` says which plugins `deliver` picks for a Request, not that each one is handed it. A `deliver` that picks the provider and then skips calling it still verifies. That belongs with the proof that every target receives a delivery, the Witness tranche above.

Every Request now carries its provider from admission, and `request_provider` and `Miswired::NoProvider` are gone. Verus rejects these manual mutations of `driver.rs`: `request_target` returning a plugin other than the stored provider, `absorb` storing the sender's own id as a Request's provider, `absorb` selecting the route for another Request index, and a `deliver` whose Request arm targets no plugin or the requester, including one that calls `request_target` and discards its result. It also rejects `advance` changing the dequeued Request's provider in place before it calls `deliver`, and a `deliver` that skips the rest of its loop body for a Request. `deliver_to` requires that a Request's target is its stored provider. `deliver` keeps a ghost record of its loop's targets, pushed after each successful `deliver_to` call, and proves that the record is exactly `request_target`'s list. `advance` proves that its `env` is still the Envelope it dequeued. The spec tests `rejects_delivering_a_request_elsewhere` and `rejects_a_request_admitted_with_another_provider_or_none` pin the delivery and admission predicates; `rejects_a_queued_request_without_a_provider` separately pins that the queue invariant rejects a Request with no provider. Still open, and trusted as written like `selected`: ghost code cannot observe whether a call ran, so a `deliver` that skips `deliver_to` for a Request but still pushes its target onto the record verifies, as does a `deliver_to` that skips its call into `Plugins::deliver`, which the paragraph above records; `deliver_to` itself returns `Ok` without that call when its target has no label, the branch Verus cannot rule out. So does an `advance` that hands `deliver` a substitute Envelope while leaving `env` unchanged. Tying the record to the call needs ghost state on `Driver` or a contract on `Plugins::deliver`, and either adds to the trusted base, so this boundary is accepted: Verus proves the record, and the simulations of every Request path cover the call and detect these edits.

Before that, in the narrowed version, Verus rejected an incorrect provider or error variant returned by `request_provider` for the index supplied. It accepted using another index, discarding the returned provider, and dropping an emitted entry before `absorb`. Confirmation simulations detect these edits. Resetting the sequence allocator inside external `execute` also verifies. A successful `deliver` now ties every wait newly added for its previously tracked Fact to a sequence in an appended Envelope, and the pinned shutdown caller requires both tracking maps to be preserved.

The earlier halt review checked two manual mutations:

- Mapping `Pick::Halt` to `Pick::Index(0)` in `pick` fails
  `halting_at_a_flow_choice_keeps_the_current_round`.
- Dropping the public `step` postcondition requiring exploration for a new halt
  fails the corresponding postcondition in the pinned `step_from_runtime` caller.
