//! The Lifecycle-and-Holds property: what the kernel's contracts claim.
//!
//! The property is stated in `lifecycle` over `Lc`, the little part of a
//! driver it reads; the functions in this file read that part out of a
//! `Driver` and delegate. Contracts in `crates/ganzir/src/driver.rs`
//! name these; `obligations.toml` says which entry point must name which.
//! `tests.rs` shows the statements accept and reject what they should.

use alloc::collections::BTreeMap;
use vstd::prelude::*;

use super::super::{Driver, DriverSettings, Progress};
use crate::adapter::Ecosystem;
use crate::app::{Delivery, Emitted};
use crate::cancel::Cancel;
use crate::envelope::{Envelope, PluginId, Route};
use crate::lifecycle::{ExitReason, HoldKey, Miswired, Phase, ShutdownRequested};
use crate::plugin::{HoldOp, Sent};
use crate::roster::PluginLabel;

/// What the proofs assume. Each item states one assumption.
#[verus::trusted]
#[path = "assumptions.rs"]
pub(crate) mod assumptions;

/// The property, over `Lc`.
#[path = "lifecycle.rs"]
pub(crate) mod lifecycle;

/// The Confirmation property, over `Cf`.
#[path = "confirmation.rs"]
pub(crate) mod confirmation;

#[path = "entry_points.rs"]
mod entry_points;

#[path = "tests.rs"]
mod tests;

#[path = "confirmation_tests.rs"]
mod confirmation_tests;

/// Each must fail to verify (`verification/check-canary.sh`).
#[cfg(verus_canary)]
#[path = "canaries.rs"]
mod canaries;

pub(crate) use confirmation::Cf;
pub(crate) use lifecycle::{Lc, Outcome};

verus! {

/// The part of a driver the property reads.
pub open(in crate::driver) spec fn lc<E: Ecosystem, M, P>(d: &Driver<E, M, P>) -> Lc {
    Lc {
        phase: d.phase,
        holds: d.holds@,
        next_hold: d.next_hold@,
        started: d.settings is Some,
        shutdown: d.shutdown is Some,
        queue_empty: queue_empty(d),
        commands_pending: plugins_pending(&d.plugins),
        starting_bounded: starting_bounded(d),
        stopping_bounded: stopping_bounded(d),
    }
}

/// Every flow of the single queue is empty: nothing waits to be delivered.
pub open(in crate::driver) spec fn queue_empty<E: Ecosystem, M, P>(d: &Driver<E, M, P>) -> bool {
    forall|i: int| 0 <= i < d.flows@.len() ==> #[trigger] d.flows@[i]@.len() == 0
}

/// How a call ended, as the property tells exits apart.
pub(crate) open spec fn outcome<I>(r: &Progress<I>) -> Outcome {
    match r {
        Progress::Exited(ExitReason::Miswired(_)) => Outcome::Miswired,
        Progress::Exited(ExitReason::Halted) => Outcome::Halted,
        Progress::Exited(ExitReason::StartupDeadlineExceeded { .. }) => Outcome::StartupDeadline,
        Progress::Exited(ExitReason::ShutdownDeadlineExceeded { .. }) => Outcome::ShutdownDeadline,
        Progress::Exited(ExitReason::Clean) => Outcome::Clean,
        Progress::Delivered { .. } => Outcome::Delivered,
        Progress::Idle { .. } => Outcome::Idle,
    }
}

/// Starting has a deadline: its own, or the Stopping one a shutdown request
/// set (design-basis:holds-gate-phases#startup-gate).
pub open(in crate::driver) spec fn starting_bounded<E: Ecosystem, M, P>(
    d: &Driver<E, M, P>,
) -> bool {
    match d.settings {
        Some(s) => s.starting_deadline is Some || (d.shutdown is Some
            && s.stopping_deadline is Some),
        None => false,
    }
}

/// Stopping has a deadline.
pub open(in crate::driver) spec fn stopping_bounded<E: Ecosystem, M, P>(
    d: &Driver<E, M, P>,
) -> bool {
    match d.settings {
        Some(s) => s.stopping_deadline is Some,
        None => false,
    }
}

/// Whether `a >= b` for two Instants, by their own comparison
/// (`partial_cmp_spec`, which assumption C3 says `>=` follows).
pub open spec fn instant_ge<I: PartialOrd>(a: I, b: I) -> bool {
    vstd::std_specs::cmp::PartialOrdSpec::partial_cmp_spec(&a, &b) matches Some(
        core::cmp::Ordering::Greater | core::cmp::Ordering::Equal,
    )
}

/// (1) Phases only move forward (`lifecycle::phase_step`).
pub open(in crate::driver) spec fn phase_step<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    r: &Progress<E::Instant>,
) -> bool {
    lifecycle::phase_step(lc(old), lc(new), outcome(r))
}

/// A new halt requires exploration (`lifecycle::halts_only_exploring`).
pub open(in crate::driver) spec fn halts_only_exploring<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    r: &Progress<E::Instant>,
    explores: bool,
) -> bool {
    lifecycle::halts_only_exploring(old.phase, outcome(r), explores)
}

/// (2) Starting's Holds gate its end (`lifecycle::starting_gate`).
pub open(in crate::driver) spec fn starting_gate<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    r: &Progress<E::Instant>,
) -> bool {
    lifecycle::starting_gate(lc(old), lc(new), outcome(r))
}

/// (3) Stopping's Holds gate its end (`lifecycle::stopping_gate`).
pub open(in crate::driver) spec fn stopping_gate<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    r: &Progress<E::Instant>,
) -> bool {
    lifecycle::stopping_gate(lc(old), lc(new), outcome(r))
}

/// Whether a Command given by a plugin in list `p` waits for its adapter
/// (`Plugins::has_pending`). Nothing is known about it but that it is a
/// function of the list's state: assumption C5 says `has_pending` returns
/// it.
#[verus::trusted]
pub uninterp spec fn plugins_pending<P: ?Sized>(p: &P) -> bool;

/// Whether message `m` of enum `M` is a `T` (`Contains::project`). Nothing
/// is known about it but that it is a function of the message: assumption
/// C6 says `project` finds a `T` exactly when it holds.
#[verus::trusted]
pub uninterp spec fn projects<M: ?Sized, T>(m: &M) -> bool;

/// The message of enum `M` that `Contains::inject` builds from `t`. Nothing
/// is known about it but that it is a function of `t`, and C7.
#[verus::trusted]
pub uninterp spec fn injected<M, T>(t: T) -> M;

/// `m` is a ShutdownRequested.
pub open(crate) spec fn projects_shutdown<M>(m: M) -> bool {
    projects::<M, ShutdownRequested>(&m)
}

/// The deadline an Ecosystem `E` computes `d` after `at`
/// (`Ecosystem::after`). Nothing is known about it but that it is a
/// function: assumption C4 says `after` returns it. `E` keeps Ecosystems
/// apart that share Instant and Duration types.
#[verus::trusted]
pub uninterp spec fn eco_after<E: ?Sized, I, D>(at: I, d: D) -> I;

/// When the current phase began, as `step` reads it: recorded, or `now` on
/// the phase's first step. `phase_clock` makes the step record it, so a
/// later step of the same phase reads the same instant.
pub open(in crate::driver) spec fn began<E: Ecosystem, M, P>(
    d: &Driver<E, M, P>,
    now: E::Instant,
) -> E::Instant {
    match d.phase_began {
        Some(b) => b,
        None => now,
    }
}

/// The current phase's deadline as the kernel computes it, for a phase that
/// began at `began` (`lifecycle::deadline_of`).
pub open(in crate::driver) spec fn phase_deadline<E: Ecosystem, M, P>(
    d: &Driver<E, M, P>,
    began: E::Instant,
) -> Option<E::Instant> {
    match d.settings {
        Some(s) => lifecycle::deadline_of::<E>(
            d.phase,
            began,
            s.starting_deadline,
            s.stopping_deadline,
            match d.shutdown {
                Some((asked, _)) => Some(asked),
                None => None,
            },
        ),
        None => None,
    }
}

/// (5) A phase's start is kept across calls: a step that ends in the phase
/// it began in has recorded when that phase began (`began`: the instant
/// recorded, or `now` on the phase's first step), and one that enters
/// another phase clears it, so that phase's first step records its own.
/// Without it a deadline could restart from every step's `now` (design-basis:holds-gate-phases).
pub open(in crate::driver) spec fn phase_clock<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    now: E::Instant,
) -> bool {
    (old.phase != Phase::Building && old.phase != Phase::Exited) ==> {
        &&& new.phase == old.phase ==> new.phase_began == Some(began(old, now))
        &&& (new.phase != old.phase && new.phase != Phase::Exited) ==> new.phase_began is None
    }
}

/// (5) A deadline exit happens only once `now >=` the phase's deadline, as
/// the kernel computes it (`lifecycle::deadline_reached`).
pub open(in crate::driver) spec fn deadline_reached<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    now: E::Instant,
    r: &Progress<E::Instant>,
) -> bool {
    lifecycle::deadline_reached(lc(old), outcome(r), now, phase_deadline(old, began(old, now)))
}

/// The `seq` a call delivered, if it delivered one.
pub open(crate) spec fn delivered_seq<I>(r: &Progress<I>) -> Option<u64> {
    match r {
        Progress::Delivered { seq } => Some(*seq),
        _ => None,
    }
}

/// At the front of one of `d`'s flows waits a ShutdownRequested Fact, with
/// sequence number `seq`.
pub open(in crate::driver) spec fn shutdown_waiting<E: Ecosystem, M, P>(
    d: &Driver<E, M, P>,
    seq: u64,
) -> bool {
    exists|f: int|
        0 <= f < d.flows@.len() && #[trigger] d.flows@[f]@.len() > 0 && d.flows@[f]@[0].seq == seq
            && d.flows@[f]@[0].route is Fact && projects_shutdown(d.flows@[f]@[0].msg)
}

/// (6) The shutdown record changes only in a call that delivered a
/// ShutdownRequested Fact that waited at the front of a flow, and it names
/// that Fact (`lifecycle::shutdown_recorded`).
pub open(in crate::driver) spec fn shutdown_recorded<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    now: E::Instant,
    r: &Progress<E::Instant>,
) -> bool {
    lifecycle::shutdown_recorded(
        old.shutdown,
        new.shutdown,
        now,
        delivered_seq(r),
        |seq: u64| shutdown_waiting(old, seq),
    )
}

/// (4) `absorb`, the one helper with a pinned contract: "a HoldKey is never
/// issued twice" can only be stated here without a ghost output. Once what
/// plugin `p` emitted passes its checks, `p`'s Hold
/// counter ends at the count it reported, whether or not the Holds it placed
/// survive the delivery, so a key placed and released in one delivery is
/// never issued again. (A delivery that fails its checks stops the instance.)
pub open(in crate::driver) spec fn counter_kept<E: Ecosystem, M, P, T, X>(
    d: &Driver<E, M, P>,
    p: PluginId,
    hi: u64,
    r: &Result<T, X>,
) -> bool {
    r is Ok ==> counter_at(d, p, hi)
}

/// Plugin `p`'s Hold counter is `hi`.
pub open(in crate::driver) spec fn counter_at<E: Ecosystem, M, P>(
    d: &Driver<E, M, P>,
    p: PluginId,
    hi: u64,
) -> bool {
    p.0 < d.next_hold@.len() && d.next_hold@[p.0 as int] == hi
}

/// (4) Holds (`lifecycle::holds_inv`), kept in a well-formed `BTreeMap`.
pub open(in crate::driver) spec fn holds_inv<E: Ecosystem, M, P>(d: &Driver<E, M, P>) -> bool {
    &&& vstd::std_specs::btree::btree_map_inv(&d.holds)
    &&& lifecycle::holds_inv(d.phase, d.holds@, d.next_hold@)
}

/// What every public method keeps (`lifecycle::inv`), with the tracking of
/// unconfirmed broadcasts coherent (`cf_ok`) and cleared once exited, and
/// every queued Request carrying its provider (`requests_routed`).
pub open(in crate::driver) spec fn inv<E: Ecosystem, M, P>(d: &Driver<E, M, P>) -> bool {
    &&& vstd::std_specs::btree::btree_map_inv(&d.holds)
    &&& d.flows@.len() == d.decls@.len() + 1
    &&& lifecycle::inv(lc(d))
    &&& cf_ok(d)
    &&& d.phase == Phase::Exited ==> confirmation::cleared(cf(d))
    &&& requests_routed(d)
}

/// The tracking of broadcasts sent with `send_then`, as the Confirmation
/// property reads it (design-basis:fact-confirmation).
pub open(in crate::driver) spec fn cf<E: Ecosystem, M, P>(d: &Driver<E, M, P>) -> Cf<M> {
    Cf {
        roots: Map::new(
            d.broadcasts@.dom(),
            |b: u64|
                confirmation::Root {
                    to: d.broadcasts@[b].to,
                    then: d.broadcasts@[b].then,
                    waiting: d.broadcasts@[b].waiting@,
                },
        ),
        answers: d.answers@,
    }
}

/// (C1) The tracking is kept in well-formed `BTreeMap`s and `BTreeSet`s,
/// and is coherent (`confirmation::coherent`).
pub open(in crate::driver) spec fn cf_ok<E: Ecosystem, M, P>(d: &Driver<E, M, P>) -> bool {
    &&& vstd::std_specs::btree::btree_map_inv(&d.broadcasts)
    &&& vstd::std_specs::btree::btree_map_inv(&d.answers)
    &&& forall|b: u64| #[trigger]
        d.broadcasts@.contains_key(b) ==> vstd::std_specs::btree::btree_set_inv(
            &d.broadcasts@[b].waiting,
        )
    &&& confirmation::coherent(cf(d))
}

/// Each flow of `new` holds what `old`'s held, then perhaps more.
pub open(in crate::driver) spec fn flows_extended<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
) -> bool {
    &&& new.flows@.len() == old.flows@.len()
    &&& forall|i: int|
        0 <= i < old.flows@.len() ==> #[trigger] new.flows@[i]@.len() >= old.flows@[i]@.len()
            && new.flows@[i]@.subrange(0, old.flows@[i]@.len() as int) == old.flows@[i]@
}

/// `s` is the `seq` of an Envelope `new`'s flows hold past what `old`'s
/// held: one enqueued in between.
pub open(in crate::driver) spec fn appended<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    s: u64,
) -> bool {
    exists|i: int, j: int|
        0 <= i < old.flows@.len() && old.flows@[i]@.len() <= j < new.flows@[i]@.len()
            && #[trigger] new.flows@[i]@[j].seq == s
}

/// The `seq`s of the Envelopes enqueued between `old` and `new`.
pub open(in crate::driver) spec fn added<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
) -> spec_fn(u64) -> bool {
    |s: u64| appended(old, new, s)
}

/// The Fact of an outbox entry sent with `send_then`.
pub open(in crate::driver) spec fn confirmed_msg<M>(s: Sent<M>) -> M {
    match s {
        Sent::Confirmed { msg, .. } => msg,
        _ => arbitrary(),
    }
}

/// The confirmation an outbox entry sent with `send_then` named.
pub open(in crate::driver) spec fn confirmed_then<M>(s: Sent<M>) -> M {
    match s {
        Sent::Confirmed { then, .. } => *then,
        _ => arbitrary(),
    }
}

/// Envelope `j` of flow `i` in `new` was enqueued after `old`.
pub open(in crate::driver) spec fn new_at<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    i: int,
    j: int,
) -> bool {
    0 <= i < old.flows@.len() && old.flows@[i]@.len() <= j < new.flows@[i]@.len()
}

/// An entry that enqueues a Fact: a plain send or a `send_then`.
pub open spec fn fact_sent<M>() -> spec_fn(Sent<M>) -> bool {
    |x: Sent<M>| x is Fact || x is Confirmed
}

/// An Envelope carrying a Fact from `plugin`.
pub open(crate) spec fn fact_from<M>(plugin: PluginId) -> spec_fn(Envelope<M>) -> bool {
    |e: Envelope<M>| e.route == Route::Fact { from: Some(plugin) }
}

/// How many of the first `k` entries of `sent` enqueue a Fact.
pub open spec fn facts_sent<M>(sent: Seq<Sent<M>>, k: int) -> int {
    sent.subrange(0, k).filter(fact_sent()).len() as int
}

/// How many Facts from `plugin` were added to its flow since `old`, before
/// position `j`.
pub open(in crate::driver) spec fn facts_before<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    plugin: PluginId,
    j: int,
) -> int {
    new.flows@[plugin.0 as int]@.subrange(old.flows@[plugin.0 as int]@.len() as int, j).filter(
        fact_from(plugin),
    ).len() as int
}

/// The Message of an outbox entry that sends a Fact: a plain send or a
/// `send_then`.
pub open(in crate::driver) spec fn fact_msg<M>() -> spec_fn(Sent<M>) -> M {
    |x: Sent<M>|
        match x {
            Sent::Fact(m) => m,
            Sent::Confirmed { msg, .. } => msg,
            _ => arbitrary(),
        }
}

/// The Messages of the Facts among the first `k` entries of `sent`, in
/// order.
pub open(in crate::driver) spec fn facts_said<M>(sent: Seq<Sent<M>>, k: int) -> Seq<M> {
    sent.subrange(0, k).filter(fact_sent()).map_values(fact_msg())
}

/// An Envelope's Message.
pub open(crate) spec fn msg_of<M>() -> spec_fn(Envelope<M>) -> M {
    |e: Envelope<M>| e.msg
}

/// The Messages of the Facts from `plugin` added to its flow since `old`,
/// in order.
pub open(in crate::driver) spec fn facts_added<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    plugin: PluginId,
) -> Seq<M> {
    new.flows@[plugin.0 as int]@.subrange(
        old.flows@[plugin.0 as int]@.len() as int,
        new.flows@[plugin.0 as int]@.len() as int,
    ).filter(fact_from(plugin)).map_values(msg_of())
}

/// The constructor stored the table its caller supplied.
pub open(in crate::driver) spec fn routed_by<E: Ecosystem, M, P>(d: &Driver<E, M, P>, routes: crate::preflight::Routes) -> bool {
    d.routes == routes
}

/// The allocation counter advanced by one modulo its range during this call.
pub open(in crate::driver) spec fn allocated_once<E:Ecosystem,M,P>(old:&Driver<E,M,P>,new:&Driver<E,M,P>) -> bool {
    new.next_seq as int == (old.next_seq as int + 1) % 0x1_0000_0000_0000_0000
}

/// The provider on `sender`'s validated route for the Request with message
/// index `index`: `None` when `sender` did not declare that Request
/// (design-basis:request-lifecycle).
pub open(crate) spec fn route(routes: &crate::preflight::Routes, sender: PluginId, index: usize) -> Option<PluginId> {
    if (sender.0 as int) < routes.requests@.len()
        && (index as int) < routes.requests@[sender.0 as int]@.len() {
        routes.requests@[sender.0 as int]@[index as int]
    } else {
        None
    }
}

/// Delivery hands a Request Envelope `env` to the provider stored with it,
/// and to no other plugin: `targets` is exactly that provider
/// (design-basis:request-lifecycle).
pub open(crate) spec fn request_target<M>(env: &Envelope<M>, targets: Seq<PluginId>) -> bool {
    match env.provider {
        Some(p) => targets == seq![p],
        None => targets == Seq::<PluginId>::empty(),
    }
}

/// Delivery may hand Envelope `env` to `target`: a Request only to the
/// provider stored with it (design-basis:request-lifecycle). Every other
/// route says nothing here.
pub open(crate) spec fn addressed<M>(env: Envelope<M>, target: PluginId) -> bool {
    env.route is Request ==> env.provider == Some(target)
}

/// An Envelope that is a Request carries a provider.
pub open(crate) spec fn routed<M>(e: Envelope<M>) -> bool {
    e.route is Request ==> e.provider is Some
}

/// Every Request waiting on `d`'s queue carries the provider it is
/// delivered to (design-basis:request-lifecycle, design-basis:one-queue).
pub open(in crate::driver) spec fn requests_routed<E: Ecosystem, M, P>(d: &Driver<E, M, P>) -> bool {
    forall|f: int, i: int|
        0 <= f < d.flows@.len() && 0 <= i < d.flows@[f]@.len() ==> routed(#[trigger] d.flows@[f]@[i])
}

/// A call that keeps every queued Request carrying its provider.
pub open(in crate::driver) spec fn keeps_routed<E: Ecosystem, M, P>(old: &Driver<E, M, P>, new: &Driver<E, M, P>) -> bool {
    requests_routed(old) ==> requests_routed(new)
}

/// Every Request among `sent` from `sender` has a validated route: one the
/// sender declared.
pub open(in crate::driver) spec fn requests_declared<M>(
    routes: &crate::preflight::Routes, sender: PluginId, sent: Seq<Sent<M>>,
) -> bool {
    forall|j: int| 0 <= j < sent.len() ==> (#[trigger] sent[j] matches Sent::Request { index, .. }
        ==> route(routes, sender, index) is Some)
}

/// Every wait added to an already tracked cause during this call names an appended Envelope.
pub open(in crate::driver) spec fn new_waits_enqueued<E: Ecosystem, M, P>(
    old: &Driver<E,M,P>, new: &Driver<E,M,P>, cause: u64,
) -> bool {
    old.broadcasts@.contains_key(cause) ==> forall|x:u64|
        #[trigger] confirmation::waits(cf(new),cause,x) && !confirmation::waits(cf(old),cause,x)
            ==> appended(old,new,x)
}

/// An entry that sends a Request or a Cancel.
pub open spec fn ask_sent<M>() -> spec_fn(Sent<M>) -> bool {
    |x: Sent<M>| x is Request || x is Cancel
}

/// An Envelope carrying a Request or a Cancel from `plugin`.
pub open(crate) spec fn ask_from<M>(plugin: PluginId) -> spec_fn(Envelope<M>) -> bool {
    |e: Envelope<M>|
        match e.route {
            Route::Request { from, .. } => from == plugin,
            Route::Cancel { from, .. } => from == plugin,
            _ => false,
        }
}

/// The route, Message and provider of the Envelope that a Request or
/// Cancel entry of `plugin`'s outbox enqueues: the Request as sent, with the
/// provider of `plugin`'s validated route for it in `routes`, or the
/// `Cancel` of the Request it withdraws, with none.
pub open(in crate::driver) spec fn ask_of<M>(plugin: PluginId, routes: crate::preflight::Routes) -> spec_fn(Sent<M>) -> (Route, M, Option<PluginId>) {
    |x: Sent<M>|
        match x {
            Sent::Request { id, index, msg } => (Route::Request { from: plugin, id }, msg, route(&routes, plugin, index)),
            Sent::Cancel { id, index, .. } => (
                Route::Cancel { from: plugin, id },
                injected::<M, Cancel>(Cancel { request: index }),
                None,
            ),
            _ => arbitrary(),
        }
}

/// An Envelope's route, Message and provider.
pub open(crate) spec fn shape<M>() -> spec_fn(Envelope<M>) -> (Route, M, Option<PluginId>) {
    |e: Envelope<M>| (e.route, e.msg, e.provider)
}

/// The routes, Messages and providers that the Requests and Cancels among
/// the first `k` entries of `plugin`'s outbox `sent` enqueue, in order.
pub open(in crate::driver) spec fn asks_sent<M>(plugin: PluginId, routes: crate::preflight::Routes, sent: Seq<Sent<M>>, k: int) -> Seq<(Route, M, Option<PluginId>)> {
    sent.subrange(0, k).filter(ask_sent()).map_values(ask_of(plugin, routes))
}

/// The routes, Messages and providers of the Requests and Cancels from
/// `plugin` added to its flow since `old`, in order.
pub open(in crate::driver) spec fn asks_added<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    plugin: PluginId,
) -> Seq<(Route, M, Option<PluginId>)> {
    new.flows@[plugin.0 as int]@.subrange(
        old.flows@[plugin.0 as int]@.len() as int,
        new.flows@[plugin.0 as int]@.len() as int,
    ).filter(ask_from(plugin)).map_values(shape())
}

/// Every Fact, Request and Cancel among `sent` was enqueued on `plugin`'s
/// flow: the Facts from `plugin` added to it carry the Messages of the
/// Facts `sent` has, in order, plain or sent with `send_then`, and the
/// Requests and Cancels from `plugin` added to it are those `sent` has, in
/// order, each with its own route, id and Message, and each Request with
/// the provider of `plugin`'s validated route for it in `old`'s table. With
/// `tracked_by`, a delivery of a broadcast waiting to be confirmed tracks
/// each of them. Answers, and the automatic `Detached` answer to a
/// Cancel, are not covered: that they are enqueued is not proved yet
/// (`verification/mutants.md`).
pub open(in crate::driver) spec fn entries_enqueued<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    plugin: PluginId,
    sent: Seq<Sent<M>>,
) -> bool {
    (plugin.0 as int) < old.flows@.len() ==> {
        &&& facts_added(old, new, plugin) == facts_said(sent, sent.len() as int)
        &&& asks_added(old, new, plugin) == asks_sent(plugin, old.routes, sent, sent.len() as int)
    }
}

/// Every Fact `plugin` sent with `send_then` among `sent` was enqueued on
/// its flow, as a Fact from it, in its own place among the Facts the
/// entries sent (`facts_before`, `facts_sent`), and is tracked as a broadcast with the
/// confirmation that entry named, unless its `seq` was tracked already
/// (`old` tracked it, or it was `reused`); and every broadcast added since
/// `old` is one of them, going back to `plugin` with the confirmation that
/// entry named.
pub open(in crate::driver) spec fn roots_for<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    plugin: PluginId,
    sent: Seq<Sent<M>>,
) -> bool {
    &&& (plugin.0 as int) < old.flows@.len() ==> forall|k: int|
        0 <= k < sent.len() && #[trigger] sent[k] is Confirmed ==> exists|j: int|
            new_at(old, new, plugin.0 as int, j) && facts_before(old, new, plugin, j) == facts_sent(sent, k)
                && #[trigger] new.flows@[plugin.0 as int]@[j].route
                == Route::Fact { from: Some(plugin) } && new.flows@[plugin.0 as int]@[j].msg
                == confirmed_msg(sent[k]) && new.broadcasts@.contains_key(
                new.flows@[plugin.0 as int]@[j].seq,
            ) && (new.broadcasts@[new.flows@[plugin.0 as int]@[j].seq].then == confirmed_then(sent[k])
                || old.broadcasts@.contains_key(new.flows@[plugin.0 as int]@[j].seq) || reused(old, new,
                plugin.0 as int, j))
    &&& (plugin.0 as int) < old.flows@.len() ==> forall|b: u64| #[trigger]
        new.broadcasts@.contains_key(b) && !old.broadcasts@.contains_key(b) ==> exists|k: int, j: int|
            0 <= k < sent.len() && #[trigger] sent[k] is Confirmed && new_at(
                old,
                new,
                plugin.0 as int,
                j,
            ) && facts_before(old, new, plugin, j) == facts_sent(sent, k)
                && #[trigger] new.flows@[plugin.0 as int]@[j].seq == b && new.flows@[plugin.0 as int]@[j].route
                == Route::Fact { from: Some(plugin) } && new.flows@[plugin.0 as int]@[j].msg
                == confirmed_msg(sent[k]) && new.broadcasts@[b].then == confirmed_then(sent[k])
}

/// Another Envelope added to flow `i` since `old` has the `seq` of the one
/// at `j`: possible only once 2^64 Envelopes have been sent
/// (`distinct_seqs`).
pub open(in crate::driver) spec fn reused<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    i: int,
    j: int,
) -> bool {
    exists|j2: int| #[trigger] new_at(old, new, i, j2) && j2 != j && new.flows@[i]@[j2].seq == new.flows@[i]@[j].seq
}

/// The Envelopes added to one flow since `old` got distinct `seq`s, unless
/// 2^64 others came between two of them.
pub open(in crate::driver) spec fn distinct_seqs<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
) -> bool {
    forall|i: int, j: int, k: int|
        new_at(old, new, i, j) && new_at(old, new, i, k) && j < k && k - j < 0x1_0000_0000_0000_0000 ==> #[trigger] new.flows@[i]@[j].seq
            != #[trigger] new.flows@[i]@[k].seq
}

/// (C2) `absorb`: what taking in plugin `plugin`'s emissions `sent` for the
/// delivery of `cause` does: the flows only grow, with Envelopes of
/// distinct `seq`s (`distinct_seqs`), the tracking changes as
/// `confirmation::tracked_by` says for the `seq`s of the Envelopes
/// enqueued, each Fact sent with `send_then` is tracked with the
/// confirmation it named (`roots_for`), and every Fact, Request and Cancel
/// sent is enqueued (`entries_enqueued`).
pub open(in crate::driver) spec fn tracked<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    cause: u64,
    plugin: PluginId,
    sent: Seq<Sent<M>>,
) -> bool {
    &&& flows_extended(old, new)
    &&& distinct_seqs(old, new)
    &&& no_confirmations(old, new)
    &&& confirmation::tracked_by(cf(old), cf(new), cause, plugin, added(old, new))
    &&& roots_for(old, new, plugin, sent)
    &&& entries_enqueued(old, new, plugin, sent)
}

/// No Envelope added to a flow since `old` is a confirmation: only
/// settling enqueues one.
pub open(in crate::driver) spec fn no_confirmations<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
) -> bool {
    forall|i: int, j: int| #[trigger] new_at(old, new, i, j) ==> !(new.flows@[i]@[j].route is Confirmation)
}

/// `e` is the confirmation of broadcast `of`, which left the tracking
/// between `old` and `new`, on its sender's flow `i`, carrying the value
/// the sender named, and caused by the delivery of `s`.
pub open(in crate::driver) spec fn confirms<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    s: u64,
    i: int,
    e: Envelope<M>,
) -> bool {
    e.route matches Route::Confirmation { to, of } && to.0 == i && confirmation::confirmed(
        cf(old),
        cf(new),
        of,
    ) && old.broadcasts@[of].to == to && e.msg == old.broadcasts@[of].then && e.cause == Some(s)
        && e.provider is None
}

/// (C3) `settle`, after the delivery of `s`: the tracking settles
/// (`confirmation::settles`), and the flows gain, after what each held,
/// exactly one confirmation for each broadcast that left it, on its
/// sender's flow, and nothing else.
pub open(in crate::driver) spec fn settled<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    s: u64,
) -> bool {
    &&& cf_ok(new)
    &&& confirmation::settles(cf(old), cf(new), s)
    &&& new.flows@.len() == old.flows@.len()
    &&& forall|i: int|
        0 <= i < old.flows@.len() ==> #[trigger] new.flows@[i]@.len() >= old.flows@[i]@.len()
            && new.flows@[i]@.subrange(0, old.flows@[i]@.len() as int) == old.flows@[i]@
    &&& forall|i: int, j: int|
        0 <= i < old.flows@.len() && old.flows@[i]@.len() <= j < new.flows@[i]@.len() ==> confirms(
            old,
            new,
            s,
            i,
            #[trigger] new.flows@[i]@[j],
        )
    &&& forall|i: int, j: int, k: int|
        0 <= i < old.flows@.len() && old.flows@[i]@.len() <= j < k < new.flows@[i]@.len()
            ==> #[trigger] new.flows@[i]@[j].route != #[trigger] new.flows@[i]@[k].route
    &&& forall|b: u64| #[trigger]
        confirmation::confirmed(cf(old), cf(new), b) && (old.broadcasts@[b].to.0 as int)
            < old.flows@.len() ==> exists|j: int|
            old.flows@[old.broadcasts@[b].to.0 as int]@.len() <= j < new.flows@[old.broadcasts@[
                b
            ].to.0 as int]@.len() && #[trigger] new.flows@[old.broadcasts@[b].to.0 as int]@[j].route
                == Route::Confirmation { to: old.broadcasts@[b].to, of: b }
}

/// After delivering `s`, nothing waits for `s`, and each broadcast that
/// left the tracking since `old` has its confirmation on its sender's
/// flow, carrying the value the sender named and caused by `s`.
pub open(in crate::driver) spec fn confirms_delivered<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    s: u64,
) -> bool {
    &&& forall|b: u64| !#[trigger] confirmation::waits(cf(new), b, s)
    &&& forall|b: u64| #[trigger]
        confirmation::confirmed(cf(old), cf(new), b) && (old.broadcasts@[b].to.0 as int)
            < new.flows@.len() ==> exists|j: int|
            0 <= j < new.flows@[old.broadcasts@[b].to.0 as int]@.len() && #[trigger] new.flows@[old.broadcasts@[
                b
            ].to.0 as int]@[j] == (Envelope {
                seq: new.flows@[old.broadcasts@[b].to.0 as int]@[j].seq,
                cause: Some(s),
                route: Route::Confirmation { to: old.broadcasts@[b].to, of: b },
                msg: old.broadcasts@[b].then,
                provider: None,
            })
}

/// How many Envelopes from the front of flow `i` a step that took the
/// front of flow `f` removed from `old`: one from `f`, if it had any.
pub open(in crate::driver) spec fn shift<E: Ecosystem, M, P>(old: &Driver<E, M, P>, f: int, i: int) -> int {
    if i == f && old.flows@[i]@.len() > 0 {
        1
    } else {
        0
    }
}

/// A candidate flow for a reported sequence. An initially empty flow
/// qualifies for any sequence. The predicate cannot establish intake or dequeue.
pub open(in crate::driver) spec fn took_from<E: Ecosystem, M, P>(old: &Driver<E, M, P>, s: u64, f: int) -> bool {
    &&& 0 <= f < old.flows@.len()
    &&& old.flows@[f]@.len() == 0 || old.flows@[f]@[0].seq == s
}

/// What a step that took the front of flow `f` kept of `old`: every other
/// Envelope, in place at the front of its flow.
pub open(in crate::driver) spec fn kept_from<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    f: int,
) -> bool {
    &&& new.flows@.len() == old.flows@.len()
    &&& forall|i: int|
        0 <= i < old.flows@.len() ==> #[trigger] new.flows@[i]@.len() >= old.flows@[i]@.len() - shift(old, f, i)
    &&& forall|i: int, j: int|
        0 <= i < old.flows@.len() && 0 <= j < old.flows@[i]@.len() - shift(old, f, i) ==> #[trigger] new.flows@[i]@[j]
            == old.flows@[i]@[j + shift(old, f, i)]
}

/// Position `j` of flow `i` in `new` is past what `kept_from` kept of
/// `old`: an Envelope enqueued in the step.
pub open(in crate::driver) spec fn fresh<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    f: int,
    i: int,
    j: int,
) -> bool {
    &&& 0 <= i < old.flows@.len()
    &&& i < new.flows@.len()
    &&& old.flows@[i]@.len() - shift(old, f, i) <= j < new.flows@[i]@.len()
}

/// A route a handler's Message can take: not a confirmation, an adapter's
/// Outcome or a kernel Fact, which only the driver enqueues.
pub open spec fn sent_by_handler(r: Route) -> bool {
    &&& !(r is Confirmation)
    &&& !(r is Outcome)
    &&& r != Route::Fact { from: None }
}

/// After delivering `s`, when `old` tracked `s` as a broadcast: every
/// fresh position with a handler route has a sequence that `s` waits for,
/// unless it was tracked already or has `s`'s own `seq`.
pub open(in crate::driver) spec fn sends_tracked<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    s: u64,
    f: int,
) -> bool {
    old.broadcasts@.contains_key(s) ==> forall|i: int, j: int|
        #[trigger] fresh(old, new, f, i, j) && sent_by_handler(new.flows@[i]@[j].route)
            && new.flows@[i]@[j].seq != s && !old.answers@.contains_key(new.flows@[i]@[j].seq)
            ==> confirmation::waits(cf(new), s, new.flows@[i]@[j].seq)
}

/// The broadcast a confirmation route confirms.
pub open spec fn confirmation_of(r: Route) -> Option<u64> {
    match r {
        Route::Confirmation { of, .. } => Some(of),
        _ => None,
    }
}

/// `e`, on flow `i`, is the confirmation of a broadcast that left the
/// tracking between `old` and `new`, carrying the value its sender named
/// and caused by the delivery of `s`. Or, once a broadcast sent in the
/// step reused `s`'s `seq`, of `s` itself: `old` did not track `s`, `new`
/// does not, and the step enqueued a Fact from `to` with that `seq`.
pub open(in crate::driver) spec fn confirms_step<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    s: u64,
    f: int,
    i: int,
    e: Envelope<M>,
) -> bool {
    e.route matches Route::Confirmation { to, of } && to.0 == i && e.cause == Some(s) && (
    (confirmation::confirmed(cf(old), cf(new), of) && old.broadcasts@[of].to == to && e.msg
        == old.broadcasts@[of].then) || (of == s && !old.broadcasts@.contains_key(s)
        && !new.broadcasts@.contains_key(s) && exists|j: int|
        #[trigger] fresh(old, new, f, i, j) && new.flows@[i]@[j].seq == s && new.flows@[i]@[j].route
            == (Route::Fact { from: Some(to) })))
}

/// After delivering `s`: every confirmation enqueued in the step is one
/// `confirms_step` allows, and no two are for the same broadcast.
pub open(in crate::driver) spec fn confirmations_fresh<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    s: u64,
    f: int,
) -> bool {
    &&& forall|i: int, j: int|
        #[trigger] fresh(old, new, f, i, j) && new.flows@[i]@[j].route is Confirmation ==> confirms_step(
            old,
            new,
            s,
            f,
            i,
            new.flows@[i]@[j],
        )
    &&& forall|i1: int, j1: int, i2: int, j2: int|
        #![trigger fresh(old, new, f, i1, j1), fresh(old, new, f, i2, j2)]
        fresh(old, new, f, i1, j1) && fresh(old, new, f, i2, j2) && confirmation_of(new.flows@[i1]@[j1].route)
            is Some && confirmation_of(new.flows@[i1]@[j1].route) == confirmation_of(new.flows@[i2]@[j2].route)
            ==> i1 == i2 && j1 == j2
}

/// There is a candidate flow for the reported sequence that satisfies the
/// queue-prefix, wait and confirmation constraints. An initially empty
/// candidate supplies no evidence that a dequeue occurred.
pub open(in crate::driver) spec fn delivery_step<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    s: u64,
) -> bool {
    exists|f: int|
        #[trigger] took_from(old, s, f) && kept_from(old, new, f) && sends_tracked(old, new, s, f)
            && confirmations_fresh(old, new, s, f)
}

/// (C4) A whole step's effect on the tracking (`confirmation::tracking_step`),
/// and, when it delivered a Message, the confirmations that delivery
/// completed (`confirms_delivered`).
pub open(in crate::driver) spec fn tracking_step<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    r: &Progress<E::Instant>,
) -> bool {
    &&& confirmation::tracking_step(cf(old), cf(new), delivered_seq(r), r is Exited)
    &&& delivered_seq(r) matches Some(s) ==> {
        &&& confirms_delivered(old, new, s)
        &&& delivery_step(old, new, s)
    }
}

/// The tracking is as it was.
pub open(in crate::driver) spec fn same_tracking<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
) -> bool {
    &&& new.broadcasts == old.broadcasts
    &&& new.answers == old.answers
}

/// (4) Hold keys are never reissued (`lifecycle::keys_fresh`).
pub open(in crate::driver) spec fn keys_fresh<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
) -> bool {
    lifecycle::keys_fresh(old.holds@, old.next_hold@, new.holds@, new.next_hold@)
}

/// `start` (`lifecycle::start_step`).
pub open(in crate::driver) spec fn start_step<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    r: bool,
) -> bool {
    lifecycle::start_step(lc(old), lc(new), r)
}

/// (6) `request_shutdown` puts a ShutdownRequested Fact at the back of the
/// kernel's flow, unless the instance has exited, and changes no other flow
/// (design-basis:holds-gate-phases).
pub open(in crate::driver) spec fn shutdown_enqueued<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
) -> bool {
    let k = old.decls@.len() as int;
    let request = Envelope {
        seq: old.next_seq,
        cause: None,
        route: Route::Fact { from: None },
        msg: injected::<M, ShutdownRequested>(ShutdownRequested),
        provider: None,
    };
    &&& new.flows@.len() == old.flows@.len()
    &&& forall|i: int|
        0 <= i < old.flows@.len() && i != k ==> #[trigger] new.flows@[i]@ == old.flows@[i]@
    &&& 0 <= k < old.flows@.len() ==> new.flows@[k]@ == if old.phase == Phase::Exited {
        old.flows@[k]@
    } else {
        old.flows@[k]@.push(request)
    }
}

/// The plugin list's declarations, and so the number of flows, are as
/// they were. The call preserves the routing table.
pub open(in crate::driver) spec fn same_shape<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
) -> bool {
    &&& new.decls == old.decls
    &&& new.flows@.len() == old.flows@.len()
    &&& same_routes(old, new)
}

/// The routing table equals its value at call entry.
pub open(in crate::driver) spec fn same_routes<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
) -> bool {
    new.routes == old.routes
}

/// Changes nothing the property reads.
pub open(in crate::driver) spec fn same_lifecycle<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
) -> bool {
    &&& new.phase == old.phase
    &&& new.phase_began == old.phase_began
    &&& new.holds == old.holds
    &&& new.next_hold == old.next_hold
    &&& new.settings == old.settings
    &&& new.shutdown == old.shutdown
    &&& new.plugins == old.plugins
    &&& same_shape(old, new)
}

/// Starting or Stopping: the phases Holds gate (design-basis:holds-gate-phases).
pub(crate) open spec fn gated(p: Phase) -> bool {
    lifecycle::gated(p)
}

/// (4) The Hold map after `apply_holds` is the map before it with plugin
/// `p`'s operations applied in order (`lifecycle::applied_dom`).
pub open(in crate::driver) spec fn applied(
    old: &BTreeMap<(PluginId, HoldKey), (PluginLabel, &'static str)>,
    new: &BTreeMap<(PluginId, HoldKey), (PluginLabel, &'static str)>,
    p: PluginId,
    ops: Seq<HoldOp>,
) -> bool {
    new@.dom() == lifecycle::applied_dom(old@.dom(), p, ops)
}

/// A Hold placed with a key in `lo..hi`.
pub open(in crate::driver) spec fn place_ok(lo: u64, hi: u64, op: HoldOp) -> bool {
    op matches HoldOp::Place(k, _) ==> lo <= k.0 < hi
}

/// (4) `absorb` accepts a delivery only if its Holds are ones the plugin's
/// outbox could issue from the count `from` it was delivered with
/// (`lifecycle::batch_ok`), and refuses it as `HoldKeyNotIssued` only if
/// they are not.
pub open(in crate::driver) spec fn holds_checked<M, T>(
    from: u64,
    e: &Emitted<M>,
    r: &Result<T, Miswired>,
) -> bool {
    &&& r is Ok ==> lifecycle::batch_ok(from, e.next_hold, e.holds@)
    &&& r matches Err(Miswired::HoldKeyNotIssued { .. }) ==> !lifecycle::batch_ok(
        from,
        e.next_hold,
        e.holds@,
    )
}

/// A new driver begins in Building with no recorded shutdown request.
pub open(in crate::driver) spec fn built<E: Ecosystem, M, P>(d: &Driver<E, M, P>) -> bool {
    d.phase == Phase::Building && d.shutdown is None
}

/// Calling `start` preserves the shutdown record, including on a repeated call.
pub open(in crate::driver) spec fn same_record<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
) -> bool {
    new.shutdown == old.shutdown
}

/// The runtime observes an exit exactly when the driver finishes the step in Exited.
pub open(in crate::driver) spec fn reports_exit<E: Ecosystem, M, P>(
    new: &Driver<E, M, P>,
    r: &Progress<E::Instant>,
) -> bool {
    (r is Exited) <==> (new.phase == Phase::Exited)
}

/// Later steps preserve the time and sequence number of the first recorded request.
pub open(in crate::driver) spec fn keeps_shutdown<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
) -> bool {
    old.shutdown is Some ==> new.shutdown == old.shutdown
}

/// Starting with a recorded shutdown request cannot finish the step in Running.
pub open(in crate::driver) spec fn requested_start_never_runs<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
) -> bool {
    old.phase == Phase::Starting && old.shutdown is Some ==> new.phase != Phase::Running
}

/// An idle step reports the deadline it checked, and a reached deadline yields its phase's exit reason.
/// The current phase's deadline has passed by `now`, as `step` computes
/// it: the step exits for it before anything else.
pub open(in crate::driver) spec fn deadline_due<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    now: E::Instant,
) -> bool {
    phase_deadline(old, began(old, now)) matches Some(at) && instant_ge(now, at)
}

/// One flow per plugin, then the kernel's.
pub open(in crate::driver) spec fn well_shaped<E: Ecosystem, M, P>(d: &Driver<E, M, P>) -> bool {
    d.flows@.len() == d.decls@.len() + 1
}

/// Whether scheduler `S` explores (`Scheduler::EXPLORES`). Nothing is known
/// about it but that it is a constant: assumption C8 says `explores` reads
/// it.
#[verus::trusted]
pub uninterp spec fn scheduler_explores<S>() -> bool;

/// (7) A whole step that finds a gate holding ends the phase or delivers
/// what arrived with it (`lifecycle::leaves_or_delivers`).
pub open(in crate::driver) spec fn leaves_or_delivers<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    now: E::Instant,
    r: &Progress<E::Instant>,
    explores: bool,
) -> bool {
    lifecycle::leaves_or_delivers(lc(old), lc(new), outcome(r), deadline_due(old, now), explores)
}

/// Started and not yet exited: the phases in which `step` takes in and
/// delivers.
pub open(in crate::driver) spec fn live<E: Ecosystem, M, P>(d: &Driver<E, M, P>) -> bool {
    d.phase != Phase::Building && d.phase != Phase::Exited
}

/// (7) A step that finds a gate holding once what arrived is queued ends
/// the phase (`lifecycle::settles`). `old` is the driver after intake.
pub open(in crate::driver) spec fn settles<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    r: &Progress<E::Instant>,
) -> bool {
    lifecycle::settles(lc(old), lc(new), outcome(r))
}

/// Every Envelope numbered `seq` at the front of one of `d`'s flows is a
/// ShutdownRequested Fact, and there is one. (Sequence numbers wrap after
/// 2^64 Envelopes, so a number names the Fact only where no other front
/// shares it.)
pub open(in crate::driver) spec fn only_shutdown_at<E: Ecosystem, M, P>(
    d: &Driver<E, M, P>,
    seq: u64,
) -> bool {
    &&& shutdown_waiting(d, seq)
    &&& forall|f: int|
        0 <= f < d.flows@.len() && #[trigger] d.flows@[f]@.len() > 0 && d.flows@[f]@[0].seq == seq
            ==> d.flows@[f]@[0].route is Fact && projects_shutdown(d.flows@[f]@[0].msg)
}

/// (6) A Running instance that delivers a ShutdownRequested Fact enters
/// Stopping in the same call (design-basis:holds-gate-phases#stopping-drain). `old` is the driver after intake.
pub open(in crate::driver) spec fn stops_on_request<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    r: &Progress<E::Instant>,
) -> bool {
    old.phase == Phase::Running ==> (delivered_seq(r) matches Some(seq) && only_shutdown_at(old, seq)
        ==> new.phase == Phase::Stopping)
}

/// (8) A step that finds a Message waiting delivers one
/// (`lifecycle::delivers`).
pub open(in crate::driver) spec fn delivers<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    now: E::Instant,
    r: &Progress<E::Instant>,
    explores: bool,
) -> bool {
    lifecycle::delivers(lc(old), outcome(r), deadline_due(old, now), explores)
}

pub open(in crate::driver) spec fn acts_on_deadline<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    now: E::Instant,
    r: &Progress<E::Instant>,
) -> bool {
    let deadline = phase_deadline(old, began(old, now));
    &&& match *r {
        Progress::Idle { wake_at } => wake_at == deadline,
        _ => true,
    }
    &&& (deadline matches Some(at) && instant_ge(now, at)) ==> (
        (old.phase == Phase::Starting && outcome(r) == Outcome::StartupDeadline)
        || (old.phase == Phase::Stopping && outcome(r) == Outcome::ShutdownDeadline)
    )
}

/// A successful delivery applies its Hold operations in a gated phase and preserves Holds otherwise.
pub open(in crate::driver) spec fn hold_effect<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    plugin: PluginId,
    ops: Seq<HoldOp>,
) -> bool {
    if gated(old.phase) {
        applied(&old.holds, &new.holds, plugin, ops)
    } else {
        new.holds@ == old.holds@
    }
}

/// A successful start installs the supplied settings and starts a fresh phase clock.
pub open(in crate::driver) spec fn start_state<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    settings: DriverSettings<E>,
    started: bool,
) -> bool {
    if started {
        new.settings == Some(settings) && new.phase_began is None
    } else {
        new == old
    }
}

/// Steps retain the settings supplied when the driver started.
pub open(in crate::driver) spec fn same_settings<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
) -> bool {
    new.settings == old.settings
}

/// The first unambiguously identified shutdown delivery records its time and sequence number.
pub open(in crate::driver) spec fn records_first_request<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    now: E::Instant,
    r: &Progress<E::Instant>,
) -> bool {
    match delivered_seq(r) {
        Some(seq) => (old.shutdown is None && only_shutdown_at(old, seq))
            ==> new.shutdown == Some((now, seq)),
        None => true,
    }
}

} // verus!
