//! The Lifecycle-and-Holds property (design-basis:holds-gate-phases), stated over `Lc`: the phase,
//! the placed Holds, the Hold-key counters, and whether settings, a
//! shutdown request and each gated phase's deadline exist. `Outcome` is how
//! a call ended. Nothing here reads a `Driver`, so `tests.rs` can build states by hand.

use vstd::prelude::*;

use crate::adapter::Ecosystem;
use crate::envelope::PluginId;
use crate::lifecycle::{HoldKey, Phase};
use crate::plugin::HoldOp;
use crate::roster::PluginLabel;

verus! {

/// The part of a driver the property reads.
pub ghost struct Lc {
    pub phase: Phase,
    /// The placed Holds, by owner and key, with their labels.
    pub holds: Map<(PluginId, HoldKey), (PluginLabel, &'static str)>,
    /// Each plugin's next Hold key, by plugin index.
    pub next_hold: Seq<u64>,
    /// `start` has given the settings.
    pub started: bool,
    /// A shutdown has been requested.
    pub shutdown: bool,
    /// Nothing waits on the single queue.
    pub queue_empty: bool,
    /// A Command waits for its adapter.
    pub commands_pending: bool,
    /// Starting has a deadline: its own, or the Stopping one a shutdown
    /// request set.
    pub starting_bounded: bool,
    /// Stopping has a deadline.
    pub stopping_bounded: bool,
}

/// How a call ended.
pub ghost enum Outcome {
    /// A Message was delivered.
    Delivered,
    /// Nothing was delivered: Building, or nothing to do.
    Idle,
    Clean,
    Miswired,
    Halted,
    StartupDeadline,
    ShutdownDeadline,
}

/// Starting or Stopping: the phases Holds gate.
pub(crate) open spec fn gated(p: Phase) -> bool {
    p == Phase::Starting || p == Phase::Stopping
}

/// One Lifecycle edge `a`→`b`, judged on the states before (`old`) and
/// after (`new`) the call that takes it, which ended with `o`.
pub(crate) open spec fn edge(old: Lc, new: Lc, a: Phase, b: Phase, o: Outcome) -> bool {
    ||| (a == Phase::Building && b == Phase::Starting)
    ||| (a == Phase::Starting && b == Phase::Running && old.holds.is_empty())
    ||| (a == Phase::Starting && b == Phase::Stopping && old.holds.is_empty() && new.shutdown)
    ||| (a == Phase::Starting && b == Phase::Exited && o == Outcome::StartupDeadline
        && old.starting_bounded)
    ||| (a == Phase::Running && b == Phase::Stopping && new.shutdown)
    ||| (a == Phase::Stopping && b == Phase::Exited)
    ||| (a != Phase::Exited && b == Phase::Exited && o == Outcome::Miswired)
    ||| (a != Phase::Building && a != Phase::Exited && b == Phase::Exited && o == Outcome::Halted)
}

/// (1) Phases only move forward, along `edge`: Building→Starting→Running→
/// Stopping→Exited; Starting→Stopping once a shutdown was requested and
/// Starting's Holds are gone; Starting→Exited past Starting's deadline; any
/// phase but Exited→Exited when Miswired, or an active phase→Exited on a
/// scheduler halt. A call that goes Starting→Running
/// and on to Stopping or Exited in one step (entering Running enqueues
/// Started, and the same call delivers it) ends on a direct edge too, so
/// none needs its own case.
pub(crate) open spec fn phase_step(old: Lc, new: Lc, o: Outcome) -> bool {
    ||| new.phase == old.phase
    ||| edge(old, new, old.phase, new.phase, o)
}

/// Only an exploring scheduler can cause a new halt. An exited instance
/// can still report its stored halt reason on a later call.
pub(crate) open spec fn halts_only_exploring(phase: Phase, o: Outcome, explores: bool) -> bool {
    phase != Phase::Exited && o == Outcome::Halted ==> explores
}

/// (2) Starting ends for Running or Stopping only once no Hold remains, the
/// queue is empty and no Command waits for its adapter, so a ShutdownRequested never cuts a Starting Hold
/// short. Early exits are Miswired, a scheduler halt, or a deadline exit.
pub(crate) open spec fn starting_gate(old: Lc, new: Lc, o: Outcome) -> bool {
    old.phase == Phase::Starting ==> {
        &&& (new.phase == Phase::Running || new.phase == Phase::Stopping) ==> (old.holds.is_empty()
            && old.queue_empty && !old.commands_pending)
        &&& new.phase == Phase::Exited ==> (o == Outcome::Miswired || o == Outcome::Halted
            || (o == Outcome::StartupDeadline && old.starting_bounded))
    }
}

/// (3) Stopping ends only once no Hold remains, the queue is empty and no
/// Command waits for its adapter, or on Miswired, a scheduler halt, or its
/// configured deadline.
pub(crate) open spec fn stopping_gate(old: Lc, new: Lc, o: Outcome) -> bool {
    (old.phase == Phase::Stopping && new.phase == Phase::Exited) ==> {
        ||| (old.holds.is_empty() && old.queue_empty && !old.commands_pending)
        ||| o == Outcome::Miswired
        ||| o == Outcome::Halted
        ||| (o == Outcome::ShutdownDeadline && old.stopping_bounded)
    }
}

/// The deadline of a phase that began at `began`, as the kernel computes it
/// (design-basis:holds-gate-phases#startup-gate): in Starting, Starting's own deadline from `began`, or else,
/// once a shutdown was requested at `asked`, Stopping's deadline from
/// `asked`; in Stopping, Stopping's deadline from `began`; otherwise none.
pub(crate) open spec fn deadline_of<E: Ecosystem>(
    phase: Phase,
    began: E::Instant,
    starting: Option<E::Duration>,
    stopping: Option<E::Duration>,
    asked: Option<E::Instant>,
) -> Option<E::Instant> {
    match phase {
        Phase::Starting => match (starting, asked, stopping) {
            (Some(d), _, _) => Some(super::eco_after::<E, E::Instant, E::Duration>(began, d)),
            (None, Some(a), Some(d)) => Some(super::eco_after::<E, E::Instant, E::Duration>(a, d)),
            _ => None,
        },
        Phase::Stopping => match stopping {
            Some(d) => Some(super::eco_after::<E, E::Instant, E::Duration>(began, d)),
            None => None,
        },
        _ => None,
    }
}

/// (5) A call that leaves a running instance past a deadline does so only
/// when the phase has a `deadline` and `now >=` it.
pub(crate) open spec fn deadline_reached<I: PartialOrd>(
    old: Lc,
    o: Outcome,
    now: I,
    deadline: Option<I>,
) -> bool {
    (old.phase != Phase::Exited && (o == Outcome::StartupDeadline || o
        == Outcome::ShutdownDeadline)) ==> (deadline matches Some(at) && super::instant_ge(now, at))
}

/// Starting's or Stopping's gate holds: no Hold, nothing queued, and no
/// Command waiting for its adapter (design-basis:holds-gate-phases).
pub(crate) open spec fn settled(l: Lc) -> bool {
    l.holds.is_empty() && l.queue_empty && !l.commands_pending
}

/// (7) Progress, decided once the Outcomes that arrived with a step are
/// queued (`old` is that state, past the deadline check): if Starting's or
/// Stopping's gate holds, the step ends the phase. Starting enters Running,
/// or Stopping after a shutdown request; the same step then delivers the
/// Lifecycle Fact that entering enqueues, which can end it Miswired or on
/// a scheduler halt.
/// Stopping exits Clean (design-basis:holds-gate-phases#stopping-drain).
pub(crate) open spec fn settles(old: Lc, new: Lc, o: Outcome) -> bool {
    (gated(old.phase) && settled(old)) ==> {
        &&& old.phase == Phase::Starting ==> (o == Outcome::Miswired || o == Outcome::Halted
            || new.phase == if old.shutdown { Phase::Stopping } else { Phase::Running })
        &&& old.phase == Phase::Stopping ==> o == Outcome::Clean
    }
}

/// (7) Progress, judged on the whole step (`old` before intake): a step
/// that finds Starting's or Stopping's gate holding, with no deadline
/// `due`, either ends the phase or delivers an Outcome that arrived with it
/// (which may end Miswired or, under a scheduler that `explores`, halt or
/// find no flow offered and idle). `settles` says exactly which, once what arrived
/// is queued (design-basis:holds-gate-phases, design-basis:flows-served-in-turn).
pub(crate) open spec fn leaves_or_delivers(
    old: Lc,
    new: Lc,
    o: Outcome,
    due: bool,
    explores: bool,
) -> bool {
    (gated(old.phase) && settled(old) && !due) ==> {
        ||| o == Outcome::Delivered
        ||| o == Outcome::Miswired
        ||| (old.phase == Phase::Starting && new.phase != Phase::Starting)
        ||| (old.phase == Phase::Stopping && o == Outcome::Clean)
        ||| (explores && (o == Outcome::Idle || o == Outcome::Halted))
    }
}

/// (8) Progress: a step that finds a Message waiting, in a phase that
/// delivers, with no deadline `due`, delivers one (or stops Miswired while
/// delivering it), unless its scheduler `explores` (design-basis:holds-gate-phases, design-basis:flows-served-in-turn).
pub(crate) open spec fn delivers(old: Lc, o: Outcome, due: bool, explores: bool) -> bool {
    (old.phase != Phase::Building && old.phase != Phase::Exited && !old.queue_empty && !due
        && !explores) ==> (o == Outcome::Delivered || o == Outcome::Miswired)
}

/// (4) Holds exist only in Starting and Stopping, and each plugin's
/// counter is above every key it holds. (Over fields, not `Lc`, so the
/// solver matches its quantifier against the driver's own map.)
pub(crate) open spec fn holds_inv(
    phase: Phase,
    holds: Map<(PluginId, HoldKey), (PluginLabel, &'static str)>,
    next_hold: Seq<u64>,
) -> bool {
    &&& (!holds.is_empty() ==> gated(phase))
    &&& forall|p: PluginId, k: HoldKey| #[trigger]
        holds.contains_key((p, k)) ==> p.0 < next_hold.len() && (k.0 as int) < next_hold[p.0 as int]
}

/// Building exactly until `start`, and Stopping only ever after a shutdown
/// request (design-basis:holds-gate-phases).
pub(crate) open spec fn phase_inv(l: Lc) -> bool {
    &&& (l.phase == Phase::Building <==> !l.started)
    &&& (l.phase == Phase::Stopping ==> l.shutdown)
}

/// What every public method keeps: (4) and `phase_inv`.
pub(crate) open spec fn inv(l: Lc) -> bool {
    &&& holds_inv(l.phase, l.holds, l.next_hold)
    &&& phase_inv(l)
}

/// (4) The counters only go up, and a Hold placed in a call has a key at or
/// above its plugin's counter before the call: never one issued before.
/// (Over fields, like `holds_inv`.)
pub(crate) open spec fn keys_fresh(
    old_holds: Map<(PluginId, HoldKey), (PluginLabel, &'static str)>,
    old_next: Seq<u64>,
    new_holds: Map<(PluginId, HoldKey), (PluginLabel, &'static str)>,
    new_next: Seq<u64>,
) -> bool {
    &&& new_next.len() == old_next.len()
    &&& forall|i: int| 0 <= i < old_next.len() ==> old_next[i] <= #[trigger] new_next[i]
    &&& forall|p: PluginId, k: HoldKey| #[trigger]
        new_holds.contains_key((p, k)) && !old_holds.contains_key((p, k)) ==> (k.0 as int)
            >= old_next[p.0 as int]
}

/// (6) The shutdown record (`old_rec` before the call, `new_rec` after)
/// changes only when the call delivered a Fact, `delivered`, that was a
/// ShutdownRequested waiting before the call (`waiting`), and then it
/// records that Fact at `now`.
pub(crate) open spec fn shutdown_recorded<I>(
    old_rec: Option<(I, u64)>,
    new_rec: Option<(I, u64)>,
    now: I,
    delivered: Option<u64>,
    waiting: spec_fn(u64) -> bool,
) -> bool {
    new_rec != old_rec ==> (delivered matches Some(seq) && new_rec == Some((now, seq)) && waiting(
        seq,
    ))
}

/// The key a Hold operation names.
pub(crate) open spec fn hold_key(op: HoldOp) -> u64 {
    match op {
        HoldOp::Place(k, _) => k.0,
        HoldOp::Release(k) => k.0,
    }
}

/// (4) The Holds an outbox whose count was `from` can issue, ending at
/// `to`: the count does not go back, every placed key is in `from..to`, and
/// placed keys go up, so none is placed twice.
pub(crate) open spec fn batch_ok(from: u64, to: u64, ops: Seq<HoldOp>) -> bool {
    &&& from <= to
    &&& forall|i: int|
        0 <= i < ops.len() && #[trigger] ops[i] is Place ==> from <= hold_key(ops[i]) < to
    &&& forall|i: int, j: int|
        0 <= i < j < ops.len() && #[trigger] ops[i] is Place && #[trigger] ops[j] is Place
            ==> hold_key(ops[i]) < hold_key(ops[j])
}

/// (4) The Holds `held` after plugin `p` places and releases its keys in
/// the order of `ops`: a Place adds `(p, key)`, a Release removes it, and no
/// other plugin's Hold changes.
pub(crate) open spec fn applied_dom(
    held: Set<(PluginId, HoldKey)>,
    p: PluginId,
    ops: Seq<HoldOp>,
) -> Set<(PluginId, HoldKey)> {
    applied_first(held, p, ops, ops.len() as nat)
}

/// `applied_dom` of the first `n` operations.
pub(crate) open spec fn applied_first(
    held: Set<(PluginId, HoldKey)>,
    p: PluginId,
    ops: Seq<HoldOp>,
    n: nat,
) -> Set<(PluginId, HoldKey)>
    decreases n,
{
    if n == 0 {
        held
    } else {
        let before = applied_first(held, p, ops, (n - 1) as nat);
        match ops[n - 1] {
            HoldOp::Place(k, _) => before.insert((p, k)),
            HoldOp::Release(k) => before.remove((p, k)),
        }
    }
}

/// `start` leaves Building for Starting, and only from Building (`r` says
/// whether it did).
pub(crate) open spec fn start_step(old: Lc, new: Lc, r: bool) -> bool {
    &&& r == (old.phase == Phase::Building)
    &&& r ==> new.phase == Phase::Starting
    &&& !r ==> new.phase == old.phase
}

} // verus!
