//! How the claims in `spec/` are proved: contracts of the driver's internal
//! helpers, and loop invariants. Nothing here is assumed; Verus checks every
//! use, so these may change freely.

use alloc::collections::BTreeMap;
use vstd::prelude::*;

use super::super::{Driver, DriverSettings, Progress};
use super::spec::*;
use crate::adapter::Ecosystem;
use crate::envelope::{Envelope, PluginId, Route};
use crate::lifecycle::{ExitReason, HoldKey, Phase};
use crate::plugin::HoldOp;
use crate::roster::PluginLabel;

#[verus::trusted]
#[path = "trusted_decls.rs"]
mod trusted_decls;

#[path = "types.rs"]
mod types;

verus! {

/// A delivery's effect: (4) kept, keys fresh, and no phase change.
pub open(in crate::driver) spec fn holds_step<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
) -> bool {
    &&& holds_inv(new)
    &&& keys_fresh(old, new)
    &&& new.phase == old.phase
    &&& new.phase_began == old.phase_began
    &&& new.settings == old.settings
    &&& new.shutdown == old.shutdown
    &&& same_shape(old, new)
}

/// Leaves the counters and settings alone, with no Hold left.
pub open(in crate::driver) spec fn holds_cleared<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
) -> bool {
    &&& new.holds@.is_empty()
    &&& holds_inv(new)
    &&& new.next_hold == old.next_hold
    &&& new.settings == old.settings
    &&& same_shape(old, new)
}

/// `enter(phase)`: in `phase`, Holds cleared, shutdown request kept.
pub open(in crate::driver) spec fn entered<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    phase: Phase,
) -> bool {
    &&& new.phase == phase
    &&& new.phase_began is None
    &&& holds_cleared(old, new)
    &&& new.shutdown == old.shutdown
}

/// `exit_with(reason)`: Exited, Holds cleared, returns `reason`.
pub open(in crate::driver) spec fn exited<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    r: &Progress<E::Instant>,
    reason: ExitReason,
) -> bool {
    &&& new.phase == Phase::Exited
    &&& holds_cleared(old, new)
    &&& new.shutdown == old.shutdown
    &&& *r == Progress::<E::Instant>::Exited(reason)
}

/// `exit_past_deadline`: Exited, Holds cleared, with the deadline reason
/// for the phase it left.
pub open(in crate::driver) spec fn exited_past_deadline<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    r: &Progress<E::Instant>,
) -> bool {
    &&& new.phase == Phase::Exited
    &&& holds_cleared(old, new)
    &&& new.shutdown == old.shutdown
    &&& old.phase == Phase::Starting ==> (r matches Progress::Exited(
        ExitReason::StartupDeadlineExceeded { .. },
    ))
    &&& old.phase != Phase::Starting ==> (r matches Progress::Exited(
        ExitReason::ShutdownDeadlineExceeded { .. },
    ))
}

/// What `next` and `next_explored` return was at the front of a flow of
/// `old`, the state before the call.
pub open(in crate::driver) spec fn popped<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    r: &Option<Envelope<M>>,
) -> bool {
    r matches Some(env) ==> exists|f: int|
        0 <= f < old.flows@.len() && #[trigger] old.flows@[f]@.len() > 0 && old.flows@[f]@[0] == env
}

/// Intake: nothing the property reads has changed since the step began,
/// except that the phase's start is recorded (`phase_clock`).
pub open(in crate::driver) spec fn clock_started<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    now: E::Instant,
) -> bool {
    &&& new.phase == old.phase
    &&& new.phase_began == Some(began(old, now))
    &&& new.holds == old.holds
    &&& new.next_hold == old.next_hold
    &&& new.settings == old.settings
    &&& new.shutdown == old.shutdown
    &&& new.plugins == old.plugins
    &&& same_shape(old, new)
}

/// `advance`, the rest of a step after intake: what `step`'s contract needs
/// of it, judged from the driver after intake, `old`.
pub open(in crate::driver) spec fn advanced<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    now: E::Instant,
    deadline: Option<E::Instant>,
    r: &Progress<E::Instant>,
    explores: bool,
) -> bool {
    &&& inv(new)
    &&& same_settings(old, new)
    &&& phase_step(old, new, r)
    &&& reports_exit(new, r)
    &&& keeps_shutdown(old, new)
    &&& requested_start_never_runs(old, new)
    &&& shutdown_recorded(old, new, now, r)
    &&& keys_fresh(old, new)
    &&& lifecycle::delivers(lc(old), outcome(r), false, explores)
    &&& outcome(r) != Outcome::StartupDeadline && outcome(r) != Outcome::ShutdownDeadline
    &&& halts_only_exploring(old, r, explores)
    &&& (r matches Progress::Idle { wake_at } ==> wake_at == deadline)
    &&& new.phase == old.phase ==> new.phase_began == old.phase_began
    &&& (new.phase != old.phase && new.phase != Phase::Exited) ==> new.phase_began is None
}

/// `next` finds a waiting Message whenever there is one: with a positive
/// quantum and a non-empty queue it returns one. Plumbing for `delivers`;
/// the scheduler's own promises are tranche 2's (design-basis:kernel-verification).
pub open(in crate::driver) spec fn next_found<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    quantum: u32,
    r: &Option<Envelope<M>>,
) -> bool {
    (quantum > 0 && !queue_empty(old)) ==> r is Some
}

/// A flow that had something at its front still has it there.
pub open(in crate::driver) spec fn fronts_kept<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
) -> bool {
    &&& new.flows@.len() == old.flows@.len()
    &&& forall|i: int|
        0 <= i < old.flows@.len() && #[trigger] old.flows@[i]@.len() > 0 ==> new.flows@[i]@.len()
            > 0 && new.flows@[i]@[0] == old.flows@[i]@[0]
}

/// A flow that was empty and is not has an Envelope on a route `ok` admits at
/// its front.
pub open(in crate::driver) spec fn new_fronts<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    ok: spec_fn(Route) -> bool,
) -> bool {
    forall|i: int|
        0 <= i < old.flows@.len() && old.flows@[i]@.len() == 0 && #[trigger] new.flows@[i]@.len()
            > 0 ==> ok(new.flows@[i]@[0].route)
}

/// If `old`'s queue was empty, every message now at a flow's front is `msg`.
pub open(in crate::driver) spec fn fronts_are<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    msg: M,
) -> bool {
    queue_empty(old) ==> forall|i: int|
        0 <= i < new.flows@.len() && #[trigger] new.flows@[i]@.len() > 0 ==> new.flows@[i]@[0].msg
            == msg
}

/// Where `next`'s scan resumes with `served` at 0: the flow after the old
/// turn, or the first.
pub open(in crate::driver) spec fn scan_start<E: Ecosystem, M, P>(old: &Driver<E, M, P>) -> int {
    if old.turn + 1 < old.flows@.len() {
        old.turn + 1
    } else {
        0
    }
}

/// Whether flow `j` is in the cyclic window from `a` up to, not including,
/// `t`.
pub open spec fn in_window(a: int, t: int, j: int) -> bool {
    if t >= a {
        a <= j < t
    } else {
        a <= j || j < t
    }
}

/// Loop invariant of `next`: after its first pass, `served` is 0 and every
/// flow it has tried since is empty, one more per pass, so with something
/// waiting it cannot run out of passes.
pub open(in crate::driver) spec fn scanning<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    cur: &Driver<E, M, P>,
    quantum: u32,
    c: int,
) -> bool {
    let len = old.flows@.len() as int;
    let a = scan_start(old);
    let t = cur.turn as int;
    &&& c >= 0
    &&& c == 0 ==> cur.turn == old.turn
    &&& (quantum > 0 && !queue_empty(old) && c >= 1) ==> {
        &&& cur.served == 0
        &&& 0 <= t < len
        &&& c - 1 == (if t >= a { t - a } else { len - a + t })
        &&& forall|j: int| 0 <= j < len && in_window(a, t, j) ==> #[trigger] cur.flows@[j]@.len() == 0
    }
}

/// The flow `enqueue` puts a message from `from` on: that plugin's, or the
/// kernel's for `None`.
pub open(in crate::driver) spec fn flow_of<E: Ecosystem, M, P>(
    d: &Driver<E, M, P>,
    from: Option<PluginId>,
) -> int {
    match from {
        Some(p) => p.0 as int,
        None => d.decls@.len() as int,
    }
}

/// `env` was put at the back of flow `flow`, if there is one, and no other
/// flow changed.
pub open(in crate::driver) spec fn pushed<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    flow: int,
    env: Envelope<M>,
) -> bool {
    &&& new.flows@.len() == old.flows@.len()
    &&& forall|i: int|
        0 <= i < old.flows@.len() && i != flow ==> #[trigger] new.flows@[i]@ == old.flows@[i]@
    &&& 0 <= flow < old.flows@.len() ==> new.flows@[flow]@ == old.flows@[flow]@.push(env)
}

/// The flows hold what they held.
pub open(in crate::driver) spec fn flows_same<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
) -> bool {
    &&& new.flows@.len() == old.flows@.len()
    &&& forall|i: int|
        #![trigger new.flows@[i]]
        #![trigger old.flows@[i]]
        0 <= i < old.flows@.len() ==> new.flows@[i]@ == old.flows@[i]@
}

/// No flow got shorter, and there are as many flows: what enqueuing does.
pub open(in crate::driver) spec fn flows_grew<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
) -> bool {
    &&& new.flows@.len() == old.flows@.len()
    &&& forall|i: int|
        0 <= i < old.flows@.len() ==> #[trigger] old.flows@[i]@.len() <= new.flows@[i]@.len()
}

/// `deadline` reads the driver's own settings.
pub open(in crate::driver) spec fn own_settings<E: Ecosystem, M, P>(
    d: &Driver<E, M, P>,
    s: DriverSettings<E>,
) -> bool {
    d.settings == Some(s)
}

/// `deadline`: the phase's deadline as the spec computes it; only Starting
/// and Stopping have one, and only if configured.
pub open(in crate::driver) spec fn deadline_found<E: Ecosystem, M, P>(
    d: &Driver<E, M, P>,
    began: E::Instant,
    r: Option<E::Instant>,
) -> bool {
    &&& r == phase_deadline(d, began)
    &&& r is Some ==> gated(d.phase)
    &&& r is Some && d.phase == Phase::Starting ==> starting_bounded(d)
    &&& r is Some && d.phase == Phase::Stopping ==> stopping_bounded(d)
}

/// `absorb`: (4) holds, and plugin `p`'s counter is `from`.
pub open(in crate::driver) spec fn absorbable<E: Ecosystem, M, P>(
    d: &Driver<E, M, P>,
    p: PluginId,
    from: u64,
) -> bool {
    &&& holds_inv(d)
    &&& counter_at(d, p, from)
}

/// Loop invariant of `holds_issued`: `ops[..i]` passed the checks, with
/// `floor` the least key the next Place may have (`from`, or one above the
/// last placed key).
pub(crate) open spec fn issuing(from: u64, to: u64, ops: Seq<HoldOp>, i: int, floor: u64) -> bool {
    &&& from <= floor <= to
    &&& 0 <= i <= ops.len()
    &&& forall|j: int|
        0 <= j < i && #[trigger] ops[j] is Place ==> from <= lifecycle::hold_key(ops[j]) < floor
    &&& forall|j: int, l: int|
        0 <= j < l < i && #[trigger] ops[j] is Place && #[trigger] ops[l] is Place
            ==> lifecycle::hold_key(ops[j]) < lifecycle::hold_key(ops[l])
    &&& (floor == from || exists|j: int|
        0 <= j < i && #[trigger] ops[j] is Place && lifecycle::hold_key(ops[j]) + 1 == floor)
}


/// The Hold map is a well-formed `BTreeMap`.
pub open(in crate::driver) spec fn holds_map_ok(
    m: &BTreeMap<(PluginId, HoldKey), (PluginLabel, &'static str)>,
) -> bool {
    vstd::std_specs::btree::btree_map_inv(m)
}

/// What `apply_holds` gives `absorb`: the map stays well formed, a Hold it
/// gained is plugin `p`'s with a key some Place in `ops` named, and no
/// other plugin's Hold is lost.
pub open(in crate::driver) spec fn applied_from(
    old: &BTreeMap<(PluginId, HoldKey), (PluginLabel, &'static str)>,
    new: &BTreeMap<(PluginId, HoldKey), (PluginLabel, &'static str)>,
    p: PluginId,
    ops: Seq<HoldOp>,
) -> bool {
    applied_from_first(old, new, p, ops, ops.len() as int)
}

/// `applied_from` for the first `n` operations.
pub open(in crate::driver) spec fn applied_from_first(
    old: &BTreeMap<(PluginId, HoldKey), (PluginLabel, &'static str)>,
    new: &BTreeMap<(PluginId, HoldKey), (PluginLabel, &'static str)>,
    p: PluginId,
    ops: Seq<HoldOp>,
    n: int,
) -> bool {
    &&& holds_map_ok(new)
    &&& forall|q: PluginId, k: HoldKey| #[trigger]
        new@.contains_key((q, k)) && !old@.contains_key((q, k)) ==> q == p && exists|j: int|
            0 <= j < n && #[trigger] ops[j] is Place && lifecycle::hold_key(ops[j]) == k.0
    &&& forall|q: PluginId, k: HoldKey| #[trigger]
        old@.contains_key((q, k)) && q != p ==> new@.contains_key((q, k))
}

/// Loop invariant of `apply_holds`: `ops[..i]` applied.
pub(crate) open spec fn applying(
    old: &BTreeMap<(PluginId, HoldKey), (PluginLabel, &'static str)>,
    cur: &BTreeMap<(PluginId, HoldKey), (PluginLabel, &'static str)>,
    p: PluginId,
    ops: Seq<HoldOp>,
    i: int,
) -> bool {
    &&& 0 <= i <= ops.len()
    &&& vstd::laws_cmp::obeys_cmp::<(PluginId, HoldKey)>()
    &&& vstd::laws_cmp::obeys_cmp_concrete_eq::<(PluginId, HoldKey)>()
    &&& cur@.dom() == lifecycle::applied_first(old@.dom(), p, ops, i as nat)
    &&& applied_from_first(old, cur, p, ops, i)
}

} // verus!
