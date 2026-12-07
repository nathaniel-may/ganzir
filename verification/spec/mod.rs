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
use crate::envelope::{Envelope, PluginId, Route};
use crate::lifecycle::{ExitReason, HoldKey, Miswired, Phase, ShutdownRequested};
use crate::plugin::HoldOp;
use crate::roster::PluginLabel;

/// What the proofs assume. Each item states one assumption.
#[verus::trusted]
#[path = "assumptions.rs"]
pub(crate) mod assumptions;

/// The property, over `Lc`.
#[path = "lifecycle.rs"]
pub(crate) mod lifecycle;

#[path = "entry_points.rs"]
mod entry_points;

#[path = "tests.rs"]
mod tests;

/// Each must fail to verify (`verification/check-canary.sh`).
#[cfg(verus_canary)]
#[path = "canaries.rs"]
mod canaries;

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

/// What every public method keeps (`lifecycle::inv`).
pub open(in crate::driver) spec fn inv<E: Ecosystem, M, P>(d: &Driver<E, M, P>) -> bool {
    &&& vstd::std_specs::btree::btree_map_inv(&d.holds)
    &&& d.flows@.len() == d.decls@.len() + 1
    &&& lifecycle::inv(lc(d))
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
/// they were.
pub open(in crate::driver) spec fn same_shape<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
) -> bool {
    &&& new.decls == old.decls
    &&& new.flows@.len() == old.flows@.len()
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
