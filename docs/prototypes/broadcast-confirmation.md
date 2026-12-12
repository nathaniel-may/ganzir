# Prototype: a broadcast whose sender is told when everyone has handled it

This branch (`prototype/delivery`) is an experiment and is not meant to be merged into `main`. It adds a confirmed broadcast to the kernel and writes a suspend-like example plugin twice, once with the confirmation and once without any kernel change, so the two can be compared. This report is what the maintainers decide from.

- Kernel change: `crates/ganzir/src/{plugin,driver,envelope,lifecycle,preflight}.rs`.
- Kernel behavior tests: `crates/ganzir-sim/tests/confirmation.rs`.
- Example plugins: `crates/ganzir-sim/tests/suspend_example/mod.rs`. Their tests are in `crates/ganzir-sim/tests/suspend.rs`.
- Cost measurement: `crates/ganzir-sim/examples/broadcast_cost.rs`.

## The API

```rust
impl<M: SuspendMessages> Logic<M> for Confirmed {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(Self::on_started)
            .on(Self::on_confirmed)          // the confirmation arrives here, like any Fact
            .on(Self::on_held)
            .on(Self::on_released)
            .confirmation::<QuietConfirmed>(); // declares it, so Preflight can check it
    }
}

fn on_started<M: SuspendMessages>(&mut self, _: &Started, out: &mut Out<M, Self>) {
    out.send_then(QuietDown, QuietConfirmed);
}
```

- **`Out::send_then(fact, confirmation)`** sends `fact` the way `Out::send` does. It also names `confirmation`, a Fact value of the sender's own. The driver later delivers that exact value to the sender and to no other plugin. `Out::send` is unchanged, so a broadcast without a confirmation is a plain Fact, as it is today.
- **`Wiring::confirmation::<C>()`** declares in `wire` that the logic names `C` as a confirmation. If the logic declares `C` and wires no `&C` handler, Preflight reports `PreflightError::UnhandledConfirmation` (Q149). If the logic names a `C` it did not declare, the instance stops with `Miswired::UndeclaredConfirmation` the first time it sends it. Preflight learns that a plugin sends a Request from its `Answer` handler, and catches a Request sent without one only at run time; the confirmation follows the same pattern.
- **`Route::Confirmation { to, of }`** is the route the confirmation's Envelope travels on. It is an ordinary Envelope on the sender's flow (Q145: one pathway), delivered only to `to`. `of` is the `seq` of the broadcast Fact, so a Witness can join the two.
- **The confirmation is any Fact type the sender handles, except `ShutdownRequested`.** `C: Fact` is a compile-time bound. That excludes Requests and Responses, which can't be plain inputs, `Starting`, `Started`, `Stopping`, `Cancel` and `Cancellation`, which don't implement `Fact`, and Outcomes. A logic that minted its own Outcome would put a forged adapter report into the record that replay trusts. `ShutdownRequested` is a `Fact` any plugin may send. As a confirmation it would reach only its sender and never ask the instance to stop, so Preflight reports `PreflightError::KernelConfirmation` for a logic that declares it (`confirmation.rs::shutdown_requested_cannot_be_a_confirmation`). A sender that wants to stop on its confirmation sends `ShutdownRequested` with `send` from that handler.
- **A Fact used as a confirmation stops being delivered to every handler of its type.** The `Fact` trait, `Kind::Fact` and the glossary's Fact entry say a Fact reaches every handler for its type. On `Route::Confirmation` it reaches only its sender. The rustdoc for `Fact` and `Kind::Fact` now states that exception, and the glossary would need the same before merging.
- A sender that keeps several broadcasts open tells their confirmations apart by the value it names, such as `QuietConfirmed { round }`. The kernel never needs to say which broadcast a confirmation answers, and a Witness can still read it from `of`.

The ticket suggested `out.broadcast(fact).then(message)`. A builder like that either does nothing when `.then` is left off, or sends the Fact from `Drop`. One call has neither problem.

## What "delivered" means

As I would write it in the glossary:

> **Delivered**: Of a Message: taken off its flow by the driver and passed to every handler it reaches, each of which has returned. A Fact nobody handles, and an answer on `Route::Late`, is delivered when it is taken off its flow, with no handler run.
> _Avoid_: received, processed, handled (when meaning all of a Message's handlers)
>
> **Confirmation**: A Fact value a plugin names when it sends a broadcast with `send_then`. The driver delivers it to that plugin alone once the broadcast is delivered and every Message its handlers sent while handling it is delivered.
> _Avoid_: acknowledgment, ack, callback, barrier

What the promise (Q150) covers:

| Case | What the confirmation waits for |
| --- | --- |
| A handler that sends nothing | Nothing beyond its handler returning. |
| A handler that sends Facts | Each Fact is delivered, meaning every handler of that Fact has run. |
| A Cancel a handler sent, for a Request whose provider has no cancel handler | The Cancel and the driver's automatic `Detached` answer, both enqueued while the driver took in the handler's emissions (`an_automatic_detached_answer_to_a_handlers_cancel_is_waited_for`). The boundary is everything enqueued while taking in what the handlers emitted for the broadcast. |
| A Request a handler sent | The Request is delivered: its provider's handler has run. The Response is **not** waited for, because it may depend on an adapter and arrive at any time (`confirmation.rs::the_confirmation_follows_every_handler_and_everything_they_sent`). |
| What those Messages cause in turn | Not waited for. Only one level is tracked (`only_what_the_handlers_sent_is_waited_for_not_what_it_causes`). |
| A Command and its Outcome | Not waited for. A Command is not a Message. A handler that still has work to do says so in a Message it sends while handling the broadcast, which is what the example's `Held` does. |
| A plugin that is stopping | Nothing special. Handlers run in Stopping as in any phase, and a confirmation waiting in a flow keeps the queue, and so the phase, from settling. A kernel Hold released by the confirmation drains Stopping (`a_hold_released_by_the_confirmation_drains_stopping`). If the instance exits first, on a deadline, `Miswired` or a halt, the confirmation is never delivered. |
| A broadcast nobody handles | Confirmed right after the Fact itself is delivered (`a_broadcast_nobody_handles_is_confirmed_once_it_is_delivered`). |
| Another plugin that handles `C` | It never sees the confirmation (`the_confirmation_reaches_only_its_sender`). |

## What it costs the driver

**State per broadcast.** The driver keeps one `BTreeMap` entry for each unconfirmed broadcast, keyed by the Fact's `seq`. The entry holds the sender's `PluginId`, the confirmation value (one `M`) and a `u64` count of tracked Messages not yet delivered. It also keeps one `u64 -> u64` entry for each Message a handler sent while handling a broadcast, until that Message is delivered. The broadcast's entry is removed when the confirmation is enqueued, and each answer's entry when the answer is delivered.

**Growth.** For a broadcast with `H` handlers that each send `A` Messages while handling it, the driver tracks at most `1 + H x A` entries at once. Deeper chains don't add any, because tracking is one level deep. Every delivery, with or without confirmed broadcasts, pays two lookups in maps that are usually empty. An `absorb` whose cause is a tracked broadcast pays one insert per Message it enqueued.

**Outbox memory for every application.** Each item a handler emits is a `Sent<M>`. The new `Sent::Confirmed` variant holds the Fact inline and boxes the confirmation, so it adds one pointer beside an `M` and doesn't grow `Sent<M>` for a large `M`. An earlier draft stored both values inline: with a 1 KiB Fact payload, each `Sent<Msg>` grew from 1,064 to 2,064 bytes in every application, whether or not it called `send_then`. The box costs one allocation per `send_then`.

**Measurement.** `cargo run --release -p ganzir-sim --example broadcast_cost`. A sender runs 2,000 broadcasts one after another, each starting when the previous one has been handled. The plain variant learns that by counting a `Done` from every handler. That is one counting protocol, not the cheapest: a sender that knows how many `Echo`s each handler sends could count those and save one Message per handler, and that protocol was not timed. The run fails unless all 2,000 rounds complete: every confirmation, or every round's last `Done`, is delivered. Each row is the fastest of five runs. The numbers are from a Linux aarch64 sandbox with 16 cores, on the sim Ecosystem with its seeded scheduler and the pinned toolchain 1.100.0, in a release build, on 2026-12-12.

| handlers | answers each | plain: Messages per round | plain: ns per round | confirmed: Messages per round | confirmed: ns per round | confirmed: entries tracked at most |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | 0 | 2 | 91 | 2 | 113 | 1 |
| 1 | 1 | 3 | 148 | 3 | 201 | 2 |
| 4 | 0 | 5 | 349 | 2 | 173 | 1 |
| 4 | 1 | 9 | 845 | 6 | 784 | 5 |
| 4 | 4 | 21 | 2301 | 18 | 2609 | 17 |
| 16 | 0 | 17 | 2293 | 2 | 464 | 1 |
| 16 | 1 | 33 | 9593 | 18 | 8149 | 17 |
| 16 | 4 | 81 | 30383 | 66 | 31630 | 65 |

These are end-to-end costs per round for two different protocols, both running on the patched kernel. They do not isolate the tracking. Even in rows with the same Message count, the plain round delivers a `Done` to the sender where the confirmed round delivers a confirmation and does the bookkeeping, so the difference mixes both. What the table does show is that a round with the confirmation costs about as much as a round of the measured `Done` protocol, and less when handlers have little to say, because one confirmation replaces `H` `Done`s. Isolating the tracking would take the base commit and the patched kernel running the same plain-`send` workload, plus a micro-benchmark of `send_then` with no handlers. Neither was done here. The numbers come from one machine and show proportions, not a promise.

## The two example plugins

Both coordinators broadcast `QuietDown`. Each participant answers `Held { label }` or `NotHeld`, and a holder later sends `Released { label }`. Both coordinators count open holds per label, so two participants may share a label. The participants are the same for both versions. Every case runs over 64 seeds (`suspend.rs`) and is checked against one rule, judged at the coordinator's decision, which is the delivery whose handler sent `Suspended`. `Suspended` is sent once, after every hold placed in answer has arrived, and while no hold delivered so far is open. A hold that reaches the coordinator after it decided is too late for that suspend, even if `Suspended` has not been delivered yet. Both versions have this limit, because the protocol can't take back an announcement. A real suspend protocol would need a way to refuse or revoke a late hold, such as making `Held` carry a round, or adding a "suspend aborted" Fact.

| | With the confirmation (`Confirmed`) | Counting, no Ganzir change (`Counting`) |
| --- | --- | --- |
| Lines (coordinator only, no blanks or comments) | 44 | 69 |
| Configuration | None. | The number of participants, which its Preflight `check` compares with the roster's handlers of `QuietDown`. |
| A participant with work and one without | Correct on 64/64 seeds. | Correct on 64/64 seeds. |
| A participant that answers no hold twice | Correct on 64/64 seeds. A second `NotHeld` changes nothing. | **Wrong on 4/64 seeds**: the extra answer completes the count before the holder's `Held` arrives, and it suspends while the holder still works. |
| A participant that never answers | Correct on 64/64 seeds. | **Never suspends** on 64/64 seeds, and can't say who is missing. |
| Two participants of the same logic type and label | Correct on 64/64 seeds. | Correct on 64/64 seeds. |
| A participant that joins in the middle of a suspend (idle when asked, holds from 5 ms to 35 ms) | Correct on 64/64 seeds: a `Held` that reaches the coordinator before it decides is waited for. | Correct on 64/64 seeds, because the late hold arrived while another hold was still open. A late `Held` counts as one more answer, so in a run where the other answers were still arriving it would act like a double answer. |
| A participant whose work arrives at 20 ms, just as the last hold is released | Correct on 64/64 seeds. Under some seeds the late `Held` reaches the coordinator after it decided on the cache's `Released`, and the application suspends with that late hold open. That is the limit described above, not something the confirmation can fix. | Same as the confirmed version. |
| Plugin bugs it can't express | A duplicate no-hold answer, a participant that answers nothing, and a wrong participant count can't make it suspend early or hang. An unbalanced `Held`/`Released` still makes it hang, or suspend early if a participant releases a hold it never placed. | It can't tell a missing answer from a slow one, or a double answer from two participants. Its participant count is a separate fact that can disagree with the wiring. Preflight catches that disagreement only because a plugin that handles `QuietDown` is assumed to be a participant. |
| A participant that sends `Held` twice for one piece of work and releases once | **Never suspends** on 64/64 seeds: one hold stays open. | **Never suspends** on 64/64 seeds. |
| What it needs from participants | Send `Held` while handling `QuietDown` if it will hold, and exactly one `Released` with the same label for each `Held`. Saying nothing means no hold. | Exactly one answer each, `Held` or `NotHeld`, always, including from a participant with nothing to do. |
| What a library author must depend on to take part | The protocol's Fact types (`QuietDown`, `Held`, `Released`). | The same types, plus the convention of exactly one answer per `QuietDown`, which no check enforces. |
| Kernel dependency | `send_then`, `Wiring::confirmation`. | None. |

**Did either version need to tell one sender's Messages apart (deficit 2, the opaque origin)?** The counting version needed it twice. Without an origin it can't de-duplicate a double answer (the 4 wrong seeds), and it can't say which participant never answered. The confirmed version needed none for answers, because it doesn't count them. Both versions still needed an origin for releases. A hold is matched to its release only by a label the participant chooses. A participant that sends a `Released` for a label it never held, or releases twice, closes another participant's hold, and neither coordinator can detect that. The multiset per label keeps two honest participants that share a label correct, but it can't defend against a dishonest one. That is the one place where an origin would still help the confirmed version.

## Determinism, recording, replay and Witnesses

- **Determinism.** When the confirmation is enqueued depends only on the deliveries, which the scheduler's recorded choices already fix. It adds no choice point and doesn't read the clock. The promise holds under every allowed schedule (64 seeds per test). The confirmation's position in the trace varies with the schedule, as every delivery's position does ([order-independence](../design-basis/principles.md#order-independence)).
- **Recording and replay.** The confirmation is an ordinary Envelope that the Witness sees through `delivered`, so a recording contains it, and replaying the recorded choices reproduces it exactly (`a_recorded_run_with_a_confirmation_replays_exactly`). The tracking state isn't recorded. Replay rebuilds it from the same deliveries.
- **What a Witness sees.** A Witness sees the broadcast on `Route::Fact`, then the answers, then the confirmation. Each answer's `cause` is the broadcast's `seq`, except an automatic `Detached` answer to a Cancel a handler sent, which names that Cancel. The driver still tracks it, because it was enqueued while that handler ran. The confirmation arrives on `Route::Confirmation { to, of }`, and its `cause` is the delivery that settled the count: the last answer to be delivered, or the broadcast itself. A Witness that matches on `Route` must handle the new variant. In this repository that was only `ganzir-log`, which logs the confirmation as a Fact of its sender for now.

## What the design basis says about putting this in the kernel

- [downstream-control](../design-basis/goals.md#downstream-control). The Test asks whether a plugin would break if two runtimes did it differently, or whether supplying the feature downstream would need a convention that every plugin carries. The counting version shows the second condition: every participating library has to answer exactly once, always. The first doesn't apply, because the driver gives the same answer on every runtime. The goal lists this Fail case: "A kernel Message type with several responders. An application can send a Fact and collect replies in a plugin." That case **argues against** this change to the extent that the confirmation is a way of collecting replies. It differs in that no reply is required and nothing counts replies. The kernel reports a fact only the driver knows: which deliveries a broadcast caused. Even so, the maintainers should weigh this case directly, because it is the closest precedent.
- [admission](../design-basis/principles.md#admission) (b), expressive power. The behavior is a sender learning that everyone who handles its Fact has handled it. The best implementation without the kernel addition is the counting protocol. What has to change is every independently written participant library, which must answer every broadcast, and every coordinator, which must be told the participant count. That is more than a local rewrite, so it passes (b). (a) fails: no plugin breaks when two runtimes differ, because the driver decides this.
- [no-domain-concepts](../design-basis/principles.md#no-domain-concepts). The Test asks whether replacing plugins can change the domain's rules without editing the kernel. Suspend, holds and labels all stay in the plugin. The kernel learns only "delivered", so this passes.
- [one-queue](../design-basis/architecture/one-queue.md). The Test asks whether a Message can reach a handler by a second route. The confirmation is on the queue and visible to Witnesses, and Fact and Request routing is unchanged, so this passes. The leaf rejects "Broadcast with handler-count flags obscures the distinct Fact and Request contracts". This change adds no handler count to a Fact, but a reviewer may read the confirmation as an implicit one.
- [flows-served-in-turn](../design-basis/architecture/flows-served-in-turn.md). The confirmation waits in the sender's flow, so a sender that floods confirmations delays only itself. The tracked state grows with what is queued, and is unbounded only in the way the queue already is ([queue-backpressure](../design-basis/mitigations/queue-backpressure.md)).
- [holds-gate-phases](../design-basis/product/holds-gate-phases.md). The gates are unchanged. A confirmation in a flow is a queued Message, so it keeps a phase from settling. Kernel Holds exist only while Starting and Stopping, so the example's holds are its own protocol.
- [kernel-verification](../design-basis/architecture/kernel-verification.md). The Test asks whether the change could let production violate a promised invariant while the proof still verifies. **This change has not been checked by Verus**: the job can't run in this sandbox. It touches `absorb`, `advance`, `deliver` and `exit_with`, which are verified, and it adds unannotated helpers (`track_answers`, `settle`, `settle_one`) that Verus can't see. The Verus job is expected to fail until those helpers get contracts.

## What I'd change before merging this for real

1. **Verus.** Give the tracking helpers contracts. Then add a promise in `verification/spec/`: a confirmation is enqueued exactly once, only after its broadcast and every tracked answer are delivered, and the tracking maps are cleared on exit. Write it in both directions, as `verification/AGENTS.md` asks. This needs the maintainers' approval of the spec.
2. **A product leaf** (for example `product/broadcast-confirmation.md`) with the Decision, Not promised and Stability sections. Not promised would cover the confirmation's position relative to second-level Messages and to Responses. Also add a `Confirmation` row to `one-queue`, and the glossary entries above.
3. **Decide on the closest precedent**: the downstream-control Fail case quoted above.
4. **`ganzir-log`**: a `Kind` and a glyph for confirmations, and the `of` link in the JSON line.
5. **Test kit**: `ganzir-test`'s `deliver` and `Seed` show `send_then` through `Out::confirmations`. Check whether `determinism_test!` needs anything more.
6. **Release attribution.** If the opaque origin (deficit 2) lands, the example's `Released` should be matched by origin and not by a label a participant chooses.
7. **Public API.** `Route` is exhaustive, so the new variant is a breaking change for every Witness that matches on it, as the budget row for `Route` intends. The snapshot in `public-api/ganzir.txt` was edited by hand here, because the pinned nightly was not available. Regenerate it with the CI job's command.
