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
use crate::plugin::{HoldOp, Sent};
use crate::roster::PluginLabel;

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
    &&& tracking_grew(old, new)
}

/// A delivery's effect on the tracking: still coherent, nothing tracked
/// stops being tracked, and no broadcast leaves or changes its sender or
/// confirmation.
pub open(in crate::driver) spec fn tracking_grew<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
) -> bool {
    &&& cf_ok(new)
    &&& confirmation::roots_kept(cf(old), cf(new))
    &&& forall|b: u64, s: u64| #[trigger]
        confirmation::waits(cf(old), b, s) ==> confirmation::waits(cf(new), b, s)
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
    &&& same_tracking(old, new)
    &&& flows_extended(old, new)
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
    &&& tracking_cleared(new)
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
    &&& tracking_cleared(new)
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
    &&& same_tracking(old, new)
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
    &&& tracking_step(old, new, r)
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
    &&& cf_ok(d)
}

/// No broadcast is tracked, in well-formed maps.
pub open(in crate::driver) spec fn tracking_cleared<E: Ecosystem, M, P>(d: &Driver<E, M, P>) -> bool {
    &&& cf_ok(d)
    &&& confirmation::cleared(cf(d))
}

/// `settle_one(root, by)`: the tracking is coherent except that `by`, just
/// delivered, is no longer indexed, and no broadcast but `root` (or `by`'s
/// own) waits for it.
pub open(in crate::driver) spec fn settling<E: Ecosystem, M, P>(
    d: &Driver<E, M, P>,
    root: u64,
    by: u64,
) -> bool {
    let c = cf(d);
    &&& vstd::std_specs::btree::btree_map_inv(&d.broadcasts)
    &&& vstd::std_specs::btree::btree_map_inv(&d.answers)
    &&& forall|b: u64| #[trigger]
        d.broadcasts@.contains_key(b) ==> vstd::std_specs::btree::btree_set_inv(
            &d.broadcasts@[b].waiting,
        )
    &&& !d.answers@.contains_key(by)
    &&& forall|b: u64| #[trigger]
        c.roots.contains_key(b) ==> c.roots[b].waiting != Set::<u64>::empty()
    &&& forall|b: u64, s: u64| #[trigger]
        confirmation::waits(c, b, s) && s != b && s != by ==> c.answers.contains_key(s)
            && c.answers[s] == b
    &&& forall|s: u64| #[trigger]
        c.answers.contains_key(s) ==> c.answers[s] != s && confirmation::waits(c, c.answers[s], s)
    &&& forall|b: u64| #[trigger]
        confirmation::waits(c, b, by) && b != by ==> b == root
}

/// What `settle_one(root, by)` does.
pub open(in crate::driver) spec fn settled_one<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    root: u64,
    by: u64,
) -> bool {
    &&& cf_ok(new)
    &&& new.answers == old.answers
    &&& forall|b: u64|
        b != root ==> (#[trigger] new.broadcasts@.contains_key(b) == old.broadcasts@.contains_key(b))
            && (old.broadcasts@.contains_key(b) ==> new.broadcasts@[b] == old.broadcasts@[b])
    &&& if !old.broadcasts@.contains_key(root) {
        &&& !new.broadcasts@.contains_key(root)
        &&& flows_same(old, new)
    } else if old.broadcasts@[root].waiting@.remove(by) == Set::<u64>::empty() {
        &&& !new.broadcasts@.contains_key(root)
        &&& pushed(
            old,
            new,
            old.broadcasts@[root].to.0 as int,
            Envelope {
                seq: old.next_seq,
                cause: Some(by),
                route: Route::Confirmation { to: old.broadcasts@[root].to, of: root },
                msg: old.broadcasts@[root].then,
                provider: None,
            },
        )
    } else {
        &&& new.broadcasts@.contains_key(root)
        &&& new.broadcasts@[root].to == old.broadcasts@[root].to
        &&& new.broadcasts@[root].then == old.broadcasts@[root].then
        &&& new.broadcasts@[root].waiting@ == old.broadcasts@[root].waiting@.remove(by)
        &&& flows_same(old, new)
    }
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

verus! {

/// `settle_one` keeps the tracking coherent: `by` is out of `root`'s
/// waiting set, `root` is gone if that emptied it, and nothing else moved.
pub(in crate::driver) proof fn lemma_settle_one_coherent<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    root: u64,
    by: u64,
)
    requires
        settling(old, root, by),
        new.answers == old.answers,
        forall|b: u64|
            b != root ==> (#[trigger] new.broadcasts@.contains_key(b) == old.broadcasts@.contains_key(b))
                && (old.broadcasts@.contains_key(b) ==> new.broadcasts@[b] == old.broadcasts@[b]),
        !old.broadcasts@.contains_key(root) ==> !new.broadcasts@.contains_key(root),
        old.broadcasts@.contains_key(root) && new.broadcasts@.contains_key(root) ==> {
            &&& new.broadcasts@[root].waiting@ == old.broadcasts@[root].waiting@.remove(by)
            &&& new.broadcasts@[root].waiting@ != Set::<u64>::empty()
        },
        old.broadcasts@.contains_key(root) && !new.broadcasts@.contains_key(root)
            ==> old.broadcasts@[root].waiting@.remove(by) == Set::<u64>::empty(),
    ensures
        confirmation::coherent(cf(new)),
{
    let o = cf(old);
    let n = cf(new);
    assert forall|b: u64| #[trigger] n.roots.contains_key(b) implies n.roots[b].waiting
        != Set::<u64>::empty() by {
        if b != root {
            assert(o.roots.contains_key(b));
        }
    }
    assert forall|b: u64, s: u64| #[trigger]
        confirmation::waits(n, b, s) && s != b implies n.answers.contains_key(s) && n.answers[s]
        == b by {
        if b == root {
            assert(old.broadcasts@[root].waiting@.remove(by).contains(s));
            assert(confirmation::waits(o, b, s));
        } else {
            assert(confirmation::waits(o, b, s));
        }
        if s == by {
            assert(b == root);
        }
    }
    assert forall|s: u64| #[trigger] n.answers.contains_key(s) implies n.answers[s] != s
        && confirmation::waits(n, n.answers[s], s) by {
        let b = o.answers[s];
        assert(confirmation::waits(o, b, s));
        assert(s != by);
        assert(n.answers[s] == b);
        if b == root {
            assert(old.broadcasts@[root].waiting@.remove(by).contains(s));
            assert(new.broadcasts@.contains_key(root));
            assert(new.broadcasts@[root].waiting@.contains(s));
        } else {
            assert(new.broadcasts@.contains_key(b) == old.broadcasts@.contains_key(b));
            assert(new.broadcasts@[b] == old.broadcasts@[b]);
        }
        assert(confirmation::waits(n, b, s));
    }
}

} // verus!

verus! {

/// `settle`'s two steps make `settled`: from `s0`, the answer index loses
/// `seq` (`s0p`), `settle_one` settles the broadcast `seq` answered, if any
/// (`r1`, giving `s1`), then `seq`'s own (`s2`).
pub(in crate::driver) proof fn lemma_settled<E: Ecosystem, M, P>(
    s0: &Driver<E, M, P>,
    s0p: &Driver<E, M, P>,
    s1: &Driver<E, M, P>,
    s2: &Driver<E, M, P>,
    seq: u64,
    was_answer: bool,
    r1: u64,
)
    requires
        cf_ok(s0),
        was_answer == s0.answers@.contains_key(seq),
        was_answer ==> r1 == s0.answers@[seq],
        s0p.broadcasts == s0.broadcasts,
        s0p.flows@.len() == s0.flows@.len(),
        forall|i: int| 0 <= i < s0.flows@.len() ==> #[trigger] s0p.flows@[i]@ == s0.flows@[i]@,
        s0p.answers@ == s0.answers@.remove(seq),
        was_answer ==> settled_one(s0p, s1, r1, seq),
        !was_answer ==> s1.broadcasts == s0p.broadcasts && s1.answers == s0p.answers && flows_same(s0p, s1),
        settled_one(s1, s2, seq, seq),
    ensures
        settled(s0, s2, seq),
{
    let c0 = cf(s0);
    let c2 = cf(s2);
    assert(c0.answers.contains_key(seq) == was_answer);
    if was_answer {
        assert(confirmation::waits(c0, r1, seq));
        assert(r1 != seq);
    }
    // Only `r1` and `seq` itself can wait for `seq`.
    assert forall|b: u64| #[trigger] confirmation::waits(c0, b, seq) && b != seq implies was_answer && b
        == r1 by {}
    // Every other broadcast is untouched.
    assert forall|b: u64| b != seq && !(was_answer && b == r1) && s0.broadcasts@.contains_key(b) implies {
        &&& #[trigger] s2.broadcasts@.contains_key(b)
        &&& s2.broadcasts@[b] == s0.broadcasts@[b]
        &&& s0.broadcasts@[b].waiting@.remove(seq) =~= s0.broadcasts@[b].waiting@
    } by {
        assert(!confirmation::waits(c0, b, seq));
        assert(s0p.broadcasts@.contains_key(b) && s0p.broadcasts@[b] == s0.broadcasts@[b]);
        if was_answer {
            assert(b != r1);
        }
        assert(s1.broadcasts@.contains_key(b) && s1.broadcasts@[b] == s0p.broadcasts@[b]);
        assert(settled_one(s1, s2, seq, seq));
        assert(b != seq);
        assert(s2.broadcasts@.contains_key(b) == s1.broadcasts@.contains_key(b));
        assert(s2.broadcasts@[b] == s1.broadcasts@[b]);
        assert(!s0.broadcasts@[b].waiting@.contains(seq));
    }
    assert forall|b: u64| #[trigger] s2.broadcasts@.contains_key(b) implies s0.broadcasts@.contains_key(b) by {
        if !(was_answer && b == r1) {
            assert(s1.broadcasts@.contains_key(b) == s0.broadcasts@.contains_key(b));
        }
    }
    assert(c2.answers =~= c0.answers.remove(seq));
    assert(confirmation::settles(c0, c2, seq));
    // The confirmations pushed: `r1`'s by the first `settle_one`, then
    // `seq`'s own by the second.
    let rem1 = was_answer && s0.broadcasts@[r1].waiting@.remove(seq) == Set::<u64>::empty();
    let rem2 = s1.broadcasts@.contains_key(seq) && s1.broadcasts@[seq].waiting@.remove(seq)
        == Set::<u64>::empty();
    let len = s0.flows@.len();
    if was_answer {
        assert(s0p.broadcasts@[r1] == s0.broadcasts@[r1]);
    }
    if s0.broadcasts@.contains_key(seq) {
        assert(s1.broadcasts@.contains_key(seq));
        assert(s1.broadcasts@[seq] == s0.broadcasts@[seq]);
    }
    assert(s1.broadcasts@.contains_key(seq) == s0.broadcasts@.contains_key(seq));
    let t1 = s0.broadcasts@[r1].to.0 as int;
    let t2 = s0.broadcasts@[seq].to.0 as int;
    let e1 = Envelope {
        seq: s0p.next_seq,
        cause: Some(seq),
        route: Route::Confirmation { to: s0.broadcasts@[r1].to, of: r1 },
        msg: s0.broadcasts@[r1].then,
        provider: None,
    };
    let e2 = Envelope {
        seq: s1.next_seq,
        cause: Some(seq),
        route: Route::Confirmation { to: s0.broadcasts@[seq].to, of: seq },
        msg: s0.broadcasts@[seq].then,
        provider: None,
    };
    if rem1 {
        assert(confirmation::confirmed(c0, c2, r1));
    }
    if rem2 {
        assert(confirmation::confirmed(c0, c2, seq));
    }
    assert forall|i: int| 0 <= i < len implies #[trigger] s2.flows@[i]@ =~= s0.flows@[i]@ + (if rem1
        && i == t1 {
        seq![e1]
    } else {
        Seq::<Envelope<M>>::empty()
    }) + (if rem2 && i == t2 {
        seq![e2]
    } else {
        Seq::<Envelope<M>>::empty()
    }) by {
        assert(s0p.flows@[i]@ == s0.flows@[i]@);
    }
    assert forall|i: int| 0 <= i < len implies #[trigger] s2.flows@[i]@.len() >= s0.flows@[i]@.len()
        && s2.flows@[i]@.subrange(0, s0.flows@[i]@.len() as int) =~= s0.flows@[i]@ by {}
    assert forall|i: int, j: int|
        0 <= i < len && s0.flows@[i]@.len() <= j < s2.flows@[i]@.len() implies confirms(
        s0,
        s2,
        seq,
        i,
        #[trigger] s2.flows@[i]@[j],
    ) by {}
    assert forall|i: int, j: int, k: int|
        0 <= i < len && s0.flows@[i]@.len() <= j < k < s2.flows@[i]@.len() implies #[trigger] s2.flows@[i]@[j].route
        != #[trigger] s2.flows@[i]@[k].route by {}
    assert forall|b: u64| #[trigger]
        confirmation::confirmed(c0, c2, b) && (s0.broadcasts@[b].to.0 as int) < len implies exists|j: int|
        s0.flows@[s0.broadcasts@[b].to.0 as int]@.len() <= j < s2.flows@[s0.broadcasts@[
            b
        ].to.0 as int]@.len() && #[trigger] s2.flows@[s0.broadcasts@[b].to.0 as int]@[j].route
            == Route::Confirmation { to: s0.broadcasts@[b].to, of: b } by {
        let t = s0.broadcasts@[b].to.0 as int;
        let base = s0.flows@[t]@.len() as int;
        if b == r1 && was_answer {
            assert(rem1);
            assert(s2.flows@[t]@[base].route == e1.route);
        } else {
            assert(b == seq);
            assert(rem2);
            if rem1 && t == t1 {
                assert(s2.flows@[t]@[base + 1].route == e2.route);
            } else {
                assert(s2.flows@[t]@[base].route == e2.route);
            }
        }
    }
}

} // verus!

verus! {

/// After the answer index loses `seq`, the broadcast `seq` answered, if
/// any, can be settled by it.
pub(in crate::driver) proof fn lemma_unindexed<E: Ecosystem, M, P>(
    s0: &Driver<E, M, P>,
    s0p: &Driver<E, M, P>,
    seq: u64,
    was_answer: bool,
    r1: u64,
)
    requires
        cf_ok(s0),
        was_answer == s0.answers@.contains_key(seq),
        was_answer ==> r1 == s0.answers@[seq],
        s0p.broadcasts == s0.broadcasts,
        vstd::std_specs::btree::btree_map_inv(&s0p.answers),
        s0p.answers@ == s0.answers@.remove(seq),
    ensures
        was_answer ==> settling(s0p, r1, seq),
        !was_answer ==> cf_ok(s0p),
{
    let c0 = cf(s0);
    let c = cf(s0p);
    assert forall|b: u64, s: u64| #[trigger] confirmation::waits(c, b, s) == confirmation::waits(
        c0,
        b,
        s,
    ) by {}
    assert(c.roots == c0.roots);
    assert forall|s: u64| #[trigger] c.answers.contains_key(s) implies c0.answers.contains_key(s)
        && c.answers[s] == c0.answers[s] && s != seq by {}
    assert forall|b: u64| #[trigger] c.roots.contains_key(b) implies c.roots[b].waiting
        != Set::<u64>::empty() by {
        assert(c0.roots.contains_key(b));
    }
    assert forall|s: u64| #[trigger] c.answers.contains_key(s) implies c.answers[s] != s
        && confirmation::waits(c, c.answers[s], s) by {
        assert(c0.answers.contains_key(s));
        assert(confirmation::waits(c0, c0.answers[s], s));
    }
    if !was_answer {
        assert(s0p.answers@ =~= s0.answers@);
    }
}

/// With `seq` out of the answer index and coherent tracking, `seq`'s own
/// broadcast can be settled by it.
pub(in crate::driver) proof fn lemma_settling_own<E: Ecosystem, M, P>(d: &Driver<E, M, P>, seq: u64)
    requires
        cf_ok(d),
        !d.answers@.contains_key(seq),
    ensures
        settling(d, seq, seq),
{
}

} // verus!

verus! {

/// A delivery of `seq` and its `settle` change the tracking only as
/// `confirmation::tracking_step` allows: from `old`, through the delivery
/// to `mid`, then `settle` to `post`.
pub(in crate::driver) proof fn lemma_tracking_delivered<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    mid: Driver<E, M, P>,
    post: &Driver<E, M, P>,
    seq: u64,
)
    requires
        tracking_grew(old, &mid),
        confirmation::settles(cf(&mid), cf(post), seq),
    ensures
        confirmation::tracking_step(cf(old), cf(post), Some(seq), false),
{
    let o = cf(old);
    let m = cf(&mid);
    let n = cf(post);
    assert forall|b: u64, s: u64| #[trigger]
        confirmation::waits(o, b, s) && !confirmation::waits(n, b, s) implies Some(seq) == Some(s) by {
        assert(confirmation::waits(m, b, s));
        if s != seq {
            assert(m.roots[b].waiting.remove(seq).contains(s));
            assert(m.roots[b].waiting.remove(seq) != Set::<u64>::empty());
        }
    }
    assert forall|b: u64| #[trigger] o.roots.contains_key(b) && n.roots.contains_key(b) implies n.roots[b].to
        == o.roots[b].to && n.roots[b].then == o.roots[b].then by {
        assert(m.roots.contains_key(b));
    }
}

} // verus!

verus! {

/// `roots_for` over the first `n` entries of `sent`: the loop invariant's
/// form of it, for the entries `absorb` has taken in so far.
pub open(in crate::driver) spec fn roots_upto<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    plugin: PluginId,
    sent: Seq<Sent<M>>,
    n: int,
) -> bool {
    &&& (plugin.0 as int) < old.flows@.len() ==> forall|k: int|
        0 <= k < n && #[trigger] sent[k] is Confirmed ==> exists|j: int|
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
            0 <= k < n && #[trigger] sent[k] is Confirmed && new_at(
                old,
                new,
                plugin.0 as int,
                j,
            ) && facts_before(old, new, plugin, j) == facts_sent(sent, k)
                && #[trigger] new.flows@[plugin.0 as int]@[j].seq == b && new.flows@[plugin.0 as int]@[j].route
                == Route::Fact { from: Some(plugin) } && new.flows@[plugin.0 as int]@[j].msg
                == confirmed_msg(sent[k]) && new.broadcasts@[b].then == confirmed_then(sent[k])
}

/// Only `plugin`'s flow has grown, and its new Envelopes got the `seq`s
/// from `old.next_seq` on, in order, wrapping after `u64::MAX`, up to
/// `new.next_seq`.
pub open(in crate::driver) spec fn seqs_counted<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    plugin: PluginId,
) -> bool {
    &&& forall|i: int|
        0 <= i < old.flows@.len() && i != plugin.0 as int ==> #[trigger] new.flows@[i]@
            == old.flows@[i]@
    &&& (plugin.0 as int) < old.flows@.len() ==> {
        &&& forall|j: int|
            new_at(old, new, plugin.0 as int, j) ==> #[trigger] new.flows@[plugin.0 as int]@[j].seq as int
                == (old.next_seq as int + (j - old.flows@[plugin.0 as int]@.len())) % 0x1_0000_0000_0000_0000
        &&& new.next_seq as int == (old.next_seq as int + (new.flows@[plugin.0 as int]@.len()
            - old.flows@[plugin.0 as int]@.len())) % 0x1_0000_0000_0000_0000
    }
}

/// `seqs_counted` makes the new Envelopes' `seq`s distinct.
pub(in crate::driver) proof fn lemma_distinct<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    plugin: PluginId,
)
    requires
        flows_extended(old, new),
        seqs_counted(old, new, plugin),
    ensures
        distinct_seqs(old, new),
{
    let m: int = 0x1_0000_0000_0000_0000;
    assert forall|i: int, j: int, k: int|
        new_at(old, new, i, j) && new_at(old, new, i, k) && j < k && k - j < m implies #[trigger] new.flows@[i]@[j].seq
            != #[trigger] new.flows@[i]@[k].seq by {
        if i != plugin.0 as int {
            assert(new.flows@[i]@ == old.flows@[i]@);
        } else {
            let l = old.flows@[i]@.len() as int;
            let x = old.next_seq as int + (j - l);
            let y = old.next_seq as int + (k - l);
            vstd::arithmetic::div_mod::lemma_mod_equivalence(y, x, m);
            vstd::arithmetic::div_mod::lemma_small_mod((k - j) as nat, m as nat);
            assert(y - x == k - j);
        }
    }
}

/// Loop invariant of `absorb`'s enqueuing, from `old` to `new`, with the
/// first `n` entries of `sent` taken in: what `tracked` promises at the
/// end, and every answer indexed since `old` is to `cause`.
pub open(in crate::driver) spec fn absorbing<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    cause: u64,
    plugin: PluginId,
    sent: Seq<Sent<M>>,
    n: int,
) -> bool {
    &&& cf_ok(new)
    &&& flows_extended(old, new)
    &&& confirmation::tracked_by(cf(old), cf(new), cause, plugin, added(old, new))
    &&& roots_upto(old, new, plugin, sent, n)
    &&& seqs_counted(old, new, plugin)
    &&& no_confirmations(old, new)
    &&& old.broadcasts@.contains_key(cause) ==> new.broadcasts@.contains_key(cause)
    &&& forall|s: u64| #[trigger]
        new.answers@.contains_key(s) && !old.answers@.contains_key(s) ==> new.answers@[s] == cause
}

/// What tracking `seq` as an answer to `root` does, when `tracking`: unless
/// `seq` is `root` or already indexed, `root` also waits for it and the
/// index sends it to `root`; nothing else changes. Otherwise nothing
/// changes.
pub open(in crate::driver) spec fn answer_tracked<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    root: u64,
    seq: u64,
    tracking: bool,
) -> bool {
    let fresh = tracking && seq != root && !old.answers@.contains_key(seq);
    &&& cf_ok(new)
    &&& forall|b: u64| #[trigger]
        new.broadcasts@.contains_key(b) == old.broadcasts@.contains_key(b)
    &&& forall|b: u64| #[trigger]
        old.broadcasts@.contains_key(b) ==> new.broadcasts@[b].to == old.broadcasts@[b].to
            && new.broadcasts@[b].then == old.broadcasts@[b].then
    &&& forall|b: u64, s: u64| #[trigger]
        confirmation::waits(cf(new), b, s) <==> (confirmation::waits(cf(old), b, s) || (fresh && b
            == root && s == seq))
    &&& new.answers@ == if fresh {
        old.answers@.insert(seq, root)
    } else {
        old.answers@
    }
}

/// `new` is `old` with one Envelope, with `seq` `seq`, at the back of
/// `plugin`'s flow, if it has one; no other flow changed.
pub open(in crate::driver) spec fn emitted<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    plugin: PluginId,
    seq: u64,
) -> bool {
    &&& new.flows@.len() == old.flows@.len()
    &&& forall|i: int|
        0 <= i < old.flows@.len() && i != plugin.0 as int ==> #[trigger] new.flows@[i]@
            == old.flows@[i]@
    &&& (plugin.0 as int) < old.flows@.len() ==> {
        &&& new.flows@[plugin.0 as int]@ == old.flows@[plugin.0 as int]@.push(
            new.flows@[plugin.0 as int]@.last(),
        )
        &&& new.flows@[plugin.0 as int]@.last().seq == seq
        &&& !(new.flows@[plugin.0 as int]@.last().route is Confirmation)
    }
}

/// `track_answer`'s map updates make `answer_tracked`.
pub(in crate::driver) proof fn lemma_track_answer<E: Ecosystem, M, P>(
    pre: &Driver<E, M, P>,
    post: &Driver<E, M, P>,
    root: u64,
    seq: u64,
)
    requires
        cf_ok(pre),
        pre.broadcasts@.contains_key(root),
        vstd::std_specs::btree::btree_map_inv(&post.broadcasts),
        vstd::std_specs::btree::btree_map_inv(&post.answers),
        forall|b: u64| #[trigger] post.broadcasts@.contains_key(b) == pre.broadcasts@.contains_key(b),
        forall|b: u64|
            b != root && pre.broadcasts@.contains_key(b) ==> #[trigger] post.broadcasts@[b]
                == pre.broadcasts@[b],
        post.broadcasts@[root].to == pre.broadcasts@[root].to,
        post.broadcasts@[root].then == pre.broadcasts@[root].then,
        vstd::std_specs::btree::btree_set_inv(&post.broadcasts@[root].waiting),
        if seq == root || pre.answers@.contains_key(seq) {
            &&& post.broadcasts@[root].waiting@ == pre.broadcasts@[root].waiting@
            &&& post.answers@ == pre.answers@
        } else {
            &&& post.broadcasts@[root].waiting@ == pre.broadcasts@[root].waiting@.insert(seq)
            &&& post.answers@ == pre.answers@.insert(seq, root)
        },
    ensures
        answer_tracked(pre, post, root, seq, true),
{
    let a = cf(pre);
    let n = cf(post);
    let fresh = !(seq == root || pre.answers@.contains_key(seq));
    assert forall|b: u64, s: u64| #[trigger] confirmation::waits(n, b, s) <==> (confirmation::waits(
        a,
        b,
        s,
    ) || (fresh && b == root && s == seq)) by {
        if b == root {
            assert(n.roots[b].waiting == post.broadcasts@[root].waiting@);
        } else if a.roots.contains_key(b) {
            assert(n.roots[b].waiting == a.roots[b].waiting);
        }
    }
    assert forall|b: u64| #[trigger] post.broadcasts@.contains_key(b) implies
        vstd::std_specs::btree::btree_set_inv(&post.broadcasts@[b].waiting) by {
        if b != root {
            assert(pre.broadcasts@.contains_key(b));
        }
    }
    assert forall|b: u64| #[trigger] n.roots.contains_key(b) implies n.roots[b].waiting
        != Set::<u64>::empty() by {
        if b == root && fresh {
            assert(n.roots[b].waiting.contains(seq));
        } else {
            assert(a.roots.contains_key(b));
            assert(n.roots[b].waiting == a.roots[b].waiting);
        }
    }
    assert forall|b: u64, s: u64| #[trigger] confirmation::waits(n, b, s) && s != b implies n.answers.contains_key(s)
        && n.answers[s] == b by {
        if !(fresh && b == root && s == seq) {
            assert(confirmation::waits(a, b, s));
        }
    }
    assert forall|s: u64| #[trigger] n.answers.contains_key(s) implies n.answers[s] != s
        && confirmation::waits(n, n.answers[s], s) by {
        if !(fresh && s == seq) {
            assert(a.answers.contains_key(s));
            assert(confirmation::waits(a, a.answers[s], s));
        }
    }
    assert(confirmation::coherent(n));
    assert forall|b: u64| #[trigger] pre.broadcasts@.contains_key(b) implies post.broadcasts@[b].to
        == pre.broadcasts@[b].to && post.broadcasts@[b].then == pre.broadcasts@[b].then by {
        if b != root {
            assert(post.broadcasts@[b] == pre.broadcasts@[b]);
        }
    }
}

/// Enqueuing one Envelope on `plugin`'s flow, then tracking it as `cause`'s
/// answer when `tracking`, keeps `absorb`'s loop invariant: from `pre` to
/// `post`, with `seq` the Envelope's `seq`.
pub(in crate::driver) proof fn lemma_emitted<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    pre: &Driver<E, M, P>,
    post: &Driver<E, M, P>,
    cause: u64,
    plugin: PluginId,
    tracking: bool,
    sent: Seq<Sent<M>>,
    n: int,
    seq: u64,
)
    requires
        cf_ok(old),
        absorbing(old, pre, cause, plugin, sent, n),
        tracking == ((plugin.0 as int) < old.flows@.len() && old.broadcasts@.contains_key(cause)),
        emitted(pre, post, plugin, seq),
        answer_tracked(pre, post, cause, seq, tracking),
        seq == pre.next_seq,
        post.next_seq as int == (pre.next_seq as int + 1) % 0x1_0000_0000_0000_0000,
    ensures
        absorbing(old, post, cause, plugin, sent, n),
        tracking_grew(old, post),
        counted_step(old, pre, post, plugin),
{
    let p = plugin.0 as int;
    let o = cf(old);
    let a = cf(pre);
    let c = cf(post);
    let env = post.flows@[p]@.last();
    let fresh = tracking && seq != cause && !pre.answers@.contains_key(seq);
    // The flows: `pre`'s, with `env` at the back of `plugin`'s.
    assert forall|i: int| 0 <= i < old.flows@.len() implies #[trigger] post.flows@[i]@.len()
        >= old.flows@[i]@.len() && post.flows@[i]@.subrange(0, old.flows@[i]@.len() as int)
        == old.flows@[i]@ by {
        assert(pre.flows@[i]@.subrange(0, old.flows@[i]@.len() as int) == old.flows@[i]@);
        if i == p {
            assert(post.flows@[i]@.subrange(0, old.flows@[i]@.len() as int) == pre.flows@[i]@.subrange(
                0,
                old.flows@[i]@.len() as int,
            ));
        }
    }
    assert(flows_extended(old, post));
    // An Envelope `pre` held is where it was.
    assert forall|i: int, j: int| new_at(old, pre, i, j) implies new_at(old, post, i, j)
        && #[trigger] post.flows@[i]@[j] == pre.flows@[i]@[j] by {
        if i == p {
            assert(post.flows@[i]@ == pre.flows@[i]@.push(env));
        }
    }
    // The appended `seq`s: `pre`'s, and `seq` if the flow exists.
    assert forall|s: u64| #[trigger] appended(old, pre, s) implies appended(old, post, s) by {
        let (i, j) = choose|i: int, j: int|
            0 <= i < old.flows@.len() && old.flows@[i]@.len() <= j < pre.flows@[i]@.len()
                && #[trigger] pre.flows@[i]@[j].seq == s;
        assert(new_at(old, pre, i, j));
        assert(post.flows@[i]@[j].seq == s);
    }
    // The `seq`s, counted on.
    if 0 <= p < old.flows@.len() {
        let l = old.flows@[p]@.len() as int;
        let x = old.next_seq as int + (pre.flows@[p]@.len() - l);
        vstd::arithmetic::div_mod::lemma_add_mod_noop(x, 1, 0x1_0000_0000_0000_0000);
        vstd::arithmetic::div_mod::lemma_small_mod(1, 0x1_0000_0000_0000_0000);
        assert forall|j: int| new_at(old, post, p, j) implies #[trigger] post.flows@[p]@[j].seq as int
            == (old.next_seq as int + (j - l)) % 0x1_0000_0000_0000_0000 by {
            assert(post.flows@[p]@ == pre.flows@[p]@.push(env));
            if j < pre.flows@[p]@.len() {
                assert(new_at(old, pre, p, j));
            }
        }
    }
    assert forall|i: int| 0 <= i < old.flows@.len() && i != p implies #[trigger] post.flows@[i]@
        == old.flows@[i]@ by {
        assert(pre.flows@[i]@ == old.flows@[i]@);
    }
    assert(seqs_counted(old, post, plugin));
    if 0 <= p < old.flows@.len() {
        assert(post.flows@[p]@[pre.flows@[p]@.len() as int] == env);
        assert(env.seq == seq);
        assert(new_at(old, post, p, pre.flows@[p]@.len() as int));
        assert(appended(old, post, seq));
    }
    assert forall|s: u64| #[trigger] appended(old, post, s) implies appended(old, pre, s) || (s == seq
        && 0 <= p < old.flows@.len()) by {
        let (i, j) = choose|i: int, j: int|
            0 <= i < old.flows@.len() && old.flows@[i]@.len() <= j < post.flows@[i]@.len()
                && #[trigger] post.flows@[i]@[j].seq == s;
        if i == p && j == pre.flows@[p]@.len() {
            assert(post.flows@[i]@ == pre.flows@[i]@.push(env));
        } else {
            if i == p {
                assert(post.flows@[i]@ == pre.flows@[i]@.push(env));
            }
            assert(pre.flows@[i]@[j].seq == s);
        }
    }
    // Nothing appended is a confirmation.
    assert forall|i: int, j: int| #[trigger] new_at(old, post, i, j) implies !(post.flows@[i]@[j].route is Confirmation) by {
        if i == p && j == pre.flows@[p]@.len() {
            assert(post.flows@[p]@ == pre.flows@[p]@.push(env));
        } else {
            if i == p {
                assert(post.flows@[i]@ == pre.flows@[i]@.push(env));
            }
            assert(new_at(old, pre, i, j));
            assert(post.flows@[i]@[j] == pre.flows@[i]@[j]);
        }
    }
    // The tracking.
    assert forall|b: u64| #[trigger] o.roots.contains_key(b) implies c.roots.contains_key(b)
        && c.roots[b].to == o.roots[b].to && c.roots[b].then == o.roots[b].then by {
        assert(a.roots.contains_key(b));
    }
    assert forall|b: u64, s: u64| #[trigger] confirmation::waits(c, b, s) && !confirmation::waits(o, b, s)
        implies (b == cause && o.roots.contains_key(cause) && added(old, post)(s)) || (
        !o.roots.contains_key(b) && s == b) by {
        if !(fresh && b == cause && s == seq) {
            assert(confirmation::waits(a, b, s));
            if b == cause && o.roots.contains_key(cause) && added(old, pre)(s) {
                assert(appended(old, pre, s));
            }
        } else {
            assert(appended(old, post, seq));
        }
    }
    assert forall|b: u64| #[trigger] c.roots.contains_key(b) && !o.roots.contains_key(b) implies c.roots[b].to
        == plugin && c.roots[b].waiting == Set::<u64>::empty().insert(b) by {
        assert(a.roots.contains_key(b));
        assert(b != cause || !tracking);
        assert forall|s: u64| #[trigger] c.roots[b].waiting.contains(s) <==> a.roots[b].waiting.contains(s) by {
            assert(confirmation::waits(c, b, s) <==> confirmation::waits(a, b, s));
        }
        assert(c.roots[b].waiting =~= a.roots[b].waiting);
    }
    if o.roots.contains_key(cause) {
        assert forall|s: u64| #[trigger] added(old, post)(s) && s != cause
            && !o.answers.contains_key(s) implies confirmation::waits(c, cause, s) by {
            assert(appended(old, post, s));
            if appended(old, pre, s) {
                assert(added(old, pre)(s));
                assert(confirmation::waits(a, cause, s));
            } else {
                assert(s == seq && tracking);
                if pre.answers@.contains_key(seq) {
                    assert(pre.answers@[seq] == cause);
                    assert(a.answers.contains_key(seq));
                    assert(confirmation::waits(a, a.answers[seq], seq));
                    assert(confirmation::waits(a, cause, seq));
                }
            }
        }
    }
    assert(confirmation::tracked_by(o, c, cause, plugin, added(old, post)));
    // The broadcasts sent with `send_then` so far.
    lemma_roots_pushed(old, pre, post, plugin, sent, n);
    assert forall|s: u64| #[trigger] post.answers@.contains_key(s) && !old.answers@.contains_key(s)
        implies post.answers@[s] == cause by {
        if !(fresh && s == seq) {
            assert(pre.answers@.contains_key(s));
        }
    }
    assert forall|b: u64, s: u64| #[trigger] confirmation::waits(o, b, s) implies confirmation::waits(c, b, s) by {
        assert(confirmation::waits(a, b, s));
    }
}

/// Adding the broadcast `seq`, which waits for its own Fact alone and was
/// sent as entry `n` of `sent`, when it is not tracked already, keeps
/// `absorb`'s loop invariant and takes in entry `n`: from `pre`, before
/// that Fact was enqueued, through `mid`, after, to `post`.
pub(in crate::driver) proof fn lemma_rooted<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    pre: &Driver<E, M, P>,
    mid: &Driver<E, M, P>,
    post: &Driver<E, M, P>,
    cause: u64,
    plugin: PluginId,
    sent: Seq<Sent<M>>,
    n: int,
    seq: u64,
)
    requires
        cf_ok(old),
        absorbing(old, mid, cause, plugin, sent, n),
        roots_upto(old, pre, plugin, sent, n),
        counted(old, pre, plugin, sent, n),
        forall|b: u64| #[trigger] mid.broadcasts@.contains_key(b) == pre.broadcasts@.contains_key(b),
        0 <= n < sent.len(),
        sent[n] is Confirmed,
        mid.flows@.len() == pre.flows@.len(),
        0 <= plugin.0 < pre.flows@.len() ==> mid.flows@[plugin.0 as int]@ == pre.flows@[
            plugin.0 as int
        ]@.push(
            Envelope {
                seq,
                cause: Some(cause),
                route: Route::Fact { from: Some(plugin) },
                msg: confirmed_msg(sent[n]),
                provider: None,
            },
        ),
        flows_extended(old, pre),
        post.flows == mid.flows,
        post.answers == mid.answers,
        post.next_seq == mid.next_seq,
        vstd::std_specs::btree::btree_map_inv(&post.broadcasts),
        post.broadcasts@.contains_key(seq),
        forall|b: u64|
            b != seq ==> (#[trigger] post.broadcasts@.contains_key(b) == mid.broadcasts@.contains_key(b))
                && (mid.broadcasts@.contains_key(b) ==> post.broadcasts@[b] == mid.broadcasts@[b]),
        mid.broadcasts@.contains_key(seq) ==> post.broadcasts@[seq] == mid.broadcasts@[seq],
        !mid.broadcasts@.contains_key(seq) ==> {
            &&& post.broadcasts@[seq].to == plugin
            &&& post.broadcasts@[seq].then == confirmed_then(sent[n])
            &&& post.broadcasts@[seq].waiting@ == Set::<u64>::empty().insert(seq)
            &&& vstd::std_specs::btree::btree_set_inv(&post.broadcasts@[seq].waiting)
        },
    ensures
        absorbing(old, post, cause, plugin, sent, n + 1),
        tracking_grew(old, post),
{
    let p = plugin.0 as int;
    let o = cf(old);
    let m = cf(mid);
    let c = cf(post);
    let rooted = !mid.broadcasts@.contains_key(seq);
    assert forall|b: u64| #[trigger] post.broadcasts@.contains_key(b) implies b == seq
        || mid.broadcasts@.contains_key(b) by {}
    assert forall|b: u64, s: u64| #[trigger] confirmation::waits(c, b, s) <==> (confirmation::waits(
        m,
        b,
        s,
    ) || (rooted && b == seq && s == seq)) by {
        if b != seq {
            assert(post.broadcasts@.contains_key(b) == mid.broadcasts@.contains_key(b));
        }
    }
    // Coherent.
    assert forall|b: u64| #[trigger] post.broadcasts@.contains_key(b) implies
        vstd::std_specs::btree::btree_set_inv(&post.broadcasts@[b].waiting) by {
        if b != seq || !rooted {
            assert(mid.broadcasts@.contains_key(b));
        }
    }
    assert forall|b: u64| #[trigger] c.roots.contains_key(b) implies c.roots[b].waiting
        != Set::<u64>::empty() by {
        if b == seq && rooted {
            assert(c.roots[b].waiting.contains(seq));
        } else {
            assert(m.roots.contains_key(b));
        }
    }
    assert forall|b: u64, s: u64| #[trigger] confirmation::waits(c, b, s) && s != b implies c.answers.contains_key(s)
        && c.answers[s] == b by {
        assert(confirmation::waits(m, b, s));
    }
    assert forall|s: u64| #[trigger] c.answers.contains_key(s) implies c.answers[s] != s
        && confirmation::waits(c, c.answers[s], s) by {
        assert(confirmation::waits(m, m.answers[s], s));
    }
    assert(confirmation::coherent(c));
    assert(cf_ok(post));
    // The flows and the appended `seq`s are `mid`'s.
    assert(flows_extended(old, post));
    assert forall|s: u64| #[trigger] appended(old, post, s) == appended(old, mid, s) by {}
    assert forall|i: int, j: int| #[trigger] new_at(old, post, i, j) implies !(post.flows@[i]@[j].route is Confirmation) by {
        assert(new_at(old, mid, i, j));
    }
    // Tracked as `tracked_by` says.
    assert forall|b: u64| #[trigger] o.roots.contains_key(b) implies c.roots.contains_key(b)
        && c.roots[b].to == o.roots[b].to && c.roots[b].then == o.roots[b].then by {
        assert(m.roots.contains_key(b));
        assert(mid.broadcasts@.contains_key(b));
        assert(post.broadcasts@.contains_key(b));
        assert(post.broadcasts@[b] == mid.broadcasts@[b]);
    }
    assert forall|b: u64, s: u64| #[trigger] confirmation::waits(c, b, s) && !confirmation::waits(o, b, s)
        implies (b == cause && o.roots.contains_key(cause) && added(old, post)(s)) || (
        !o.roots.contains_key(b) && s == b) by {
        if !(rooted && b == seq && s == seq) {
            assert(confirmation::waits(m, b, s));
        } else {
            assert(!m.roots.contains_key(seq));
        }
    }
    assert forall|b: u64| #[trigger] c.roots.contains_key(b) && !o.roots.contains_key(b) implies c.roots[b].to
        == plugin && c.roots[b].waiting == Set::<u64>::empty().insert(b) by {
        if !(b == seq && rooted) {
            assert(m.roots.contains_key(b));
        }
    }
    assert(o.roots.contains_key(cause) ==> forall|s: u64| #[trigger]
        added(old, post)(s) && s != cause && !o.answers.contains_key(s)
            ==> confirmation::waits(c, cause, s)) by {
        if o.roots.contains_key(cause) {
            assert forall|s: u64| #[trigger] added(old, post)(s) && s != cause
                && !o.answers.contains_key(s) implies confirmation::waits(c, cause, s) by {
                assert(added(old, mid)(s));
                assert(confirmation::waits(m, cause, s));
            }
        }
    }
    assert(confirmation::tracked_by(o, c, cause, plugin, added(old, post)));
    // Entry `n`'s Fact is at the back of `plugin`'s flow as `mid` has it.
    lemma_rooted_sends(old, pre, mid, post, cause, plugin, sent, n, seq);
    lemma_rooted_new(old, pre, mid, post, cause, plugin, sent, n, seq);
    assert forall|b: u64, s: u64| #[trigger] confirmation::waits(o, b, s) implies confirmation::waits(c, b, s) by {
        assert(confirmation::waits(m, b, s));
    }
}

/// `lemma_rooted`'s first half of `roots_upto`: every Fact sent with
/// `send_then` up to entry `n` is tracked, with its own confirmation.
/// `lemma_rooted`'s second half of `roots_upto`: every broadcast added
/// since `old` is a `send_then` entry's, in its own place.
proof fn lemma_rooted_new<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    pre: &Driver<E, M, P>,
    mid: &Driver<E, M, P>,
    post: &Driver<E, M, P>,
    cause: u64,
    plugin: PluginId,
    sent: Seq<Sent<M>>,
    n: int,
    seq: u64,
)
    requires
        roots_upto(old, mid, plugin, sent, n),
        roots_upto(old, pre, plugin, sent, n),
        counted(old, pre, plugin, sent, n),
        forall|b: u64| #[trigger] mid.broadcasts@.contains_key(b) == pre.broadcasts@.contains_key(b),
        0 <= n < sent.len(),
        sent[n] is Confirmed,
        mid.flows@.len() == pre.flows@.len(),
        0 <= plugin.0 < pre.flows@.len() ==> mid.flows@[plugin.0 as int]@ == pre.flows@[
            plugin.0 as int
        ]@.push(
            Envelope {
                seq,
                cause: Some(cause),
                route: Route::Fact { from: Some(plugin) },
                msg: confirmed_msg(sent[n]),
                provider: None,
            },
        ),
        flows_extended(old, pre),
        post.flows == mid.flows,
        post.broadcasts@.contains_key(seq),
        forall|b: u64|
            b != seq ==> (#[trigger] post.broadcasts@.contains_key(b) == mid.broadcasts@.contains_key(b))
                && (mid.broadcasts@.contains_key(b) ==> post.broadcasts@[b] == mid.broadcasts@[b]),
        mid.broadcasts@.contains_key(seq) ==> post.broadcasts@[seq] == mid.broadcasts@[seq],
        !mid.broadcasts@.contains_key(seq) ==> post.broadcasts@[seq].then == confirmed_then(sent[n]),
    ensures
        (plugin.0 as int) < old.flows@.len() ==> forall|b: u64| #[trigger]
            post.broadcasts@.contains_key(b) && !old.broadcasts@.contains_key(b) ==> exists|k: int, j: int|
                0 <= k < n + 1 && #[trigger] sent[k] is Confirmed && new_at(old, post, plugin.0 as int, j)
                    && facts_before(old, post, plugin, j) == facts_sent(sent, k)
                    && #[trigger] post.flows@[plugin.0 as int]@[j].seq == b && post.flows@[plugin.0 as int]@[j].route
                    == (Route::Fact { from: Some(plugin) }) && post.flows@[plugin.0 as int]@[j].msg == confirmed_msg(sent[k])
                    && post.broadcasts@[b].then == confirmed_then(sent[k]),
{
    let p = plugin.0 as int;
    let rooted = !mid.broadcasts@.contains_key(seq);
    if 0 <= p < old.flows@.len() {
    assert forall|b: u64| #[trigger] post.broadcasts@.contains_key(b) && !old.broadcasts@.contains_key(b)
        implies exists|k: int, j: int|
        0 <= k < n + 1 && #[trigger] sent[k] is Confirmed && new_at(old, post, p, j)
            && facts_before(old, post, plugin, j) == facts_sent(sent, k)
            && #[trigger] post.flows@[p]@[j].seq == b && post.flows@[p]@[j].route == Route::Fact {
            from: Some(plugin),
        } && post.flows@[p]@[j].msg == confirmed_msg(sent[k]) && post.broadcasts@[b].then
            == confirmed_then(sent[k]) by {
        if b == seq && rooted {
            let j0 = pre.flows@[p]@.len() as int;
            assert(mid.flows@[p]@[j0].seq == seq);
            assert(post.flows@[p]@.subrange(old.flows@[p]@.len() as int, j0) =~= pre.flows@[p]@.subrange(
                old.flows@[p]@.len() as int,
                j0,
            ));
            assert(new_at(old, post, p, j0));
            assert(post.flows@[p]@[j0].seq == b);
        } else {
            assert(mid.broadcasts@.contains_key(b));
            let (k, j) = choose|k: int, j: int|
                0 <= k < n && #[trigger] sent[k] is Confirmed && new_at(old, mid, p, j)
                    && facts_before(old, mid, plugin, j) == facts_sent(sent, k)
                    && #[trigger] mid.flows@[p]@[j].seq == b && mid.flows@[p]@[j].route == Route::Fact {
                    from: Some(plugin),
                } && mid.flows@[p]@[j].msg == confirmed_msg(sent[k]) && mid.broadcasts@[b].then
                    == confirmed_then(sent[k]);
            assert(post.flows@[p]@[j].seq == b);
        }
    }
    }
}

proof fn lemma_rooted_sends<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    pre: &Driver<E, M, P>,
    mid: &Driver<E, M, P>,
    post: &Driver<E, M, P>,
    cause: u64,
    plugin: PluginId,
    sent: Seq<Sent<M>>,
    n: int,
    seq: u64,
)
    requires
        roots_upto(old, mid, plugin, sent, n),
        roots_upto(old, pre, plugin, sent, n),
        counted(old, pre, plugin, sent, n),
        forall|b: u64| #[trigger] mid.broadcasts@.contains_key(b) == pre.broadcasts@.contains_key(b),
        0 <= n < sent.len(),
        sent[n] is Confirmed,
        mid.flows@.len() == pre.flows@.len(),
        0 <= plugin.0 < pre.flows@.len() ==> mid.flows@[plugin.0 as int]@ == pre.flows@[
            plugin.0 as int
        ]@.push(
            Envelope {
                seq,
                cause: Some(cause),
                route: Route::Fact { from: Some(plugin) },
                msg: confirmed_msg(sent[n]),
                provider: None,
            },
        ),
        flows_extended(old, pre),
        post.flows == mid.flows,
        post.broadcasts@.contains_key(seq),
        forall|b: u64|
            b != seq ==> (#[trigger] post.broadcasts@.contains_key(b) == mid.broadcasts@.contains_key(b))
                && (mid.broadcasts@.contains_key(b) ==> post.broadcasts@[b] == mid.broadcasts@[b]),
        mid.broadcasts@.contains_key(seq) ==> post.broadcasts@[seq] == mid.broadcasts@[seq],
        !mid.broadcasts@.contains_key(seq) ==> post.broadcasts@[seq].then == confirmed_then(sent[n]),
    ensures
        (plugin.0 as int) < old.flows@.len() ==> forall|k: int|
            0 <= k < n + 1 && #[trigger] sent[k] is Confirmed ==> exists|j: int|
                new_at(old, post, plugin.0 as int, j) && facts_before(old, post, plugin, j) == facts_sent(sent, k)
                    && #[trigger] post.flows@[plugin.0 as int]@[j].route
                    == (Route::Fact { from: Some(plugin) }) && post.flows@[plugin.0 as int]@[j].msg
                    == confirmed_msg(sent[k]) && post.broadcasts@.contains_key(
                    post.flows@[plugin.0 as int]@[j].seq,
                ) && (post.broadcasts@[post.flows@[plugin.0 as int]@[j].seq].then == confirmed_then(sent[k])
                    || old.broadcasts@.contains_key(post.flows@[plugin.0 as int]@[j].seq) || reused(old, post,
                    plugin.0 as int, j)),
{
    let p = plugin.0 as int;
    if 0 <= p < old.flows@.len() {
        let j0 = pre.flows@[p]@.len() as int;
        assert(mid.flows@[p]@[j0].seq == seq);
        assert(new_at(old, post, p, j0));
        assert forall|k: int| 0 <= k < n + 1 && #[trigger] sent[k] is Confirmed implies exists|j: int|
            new_at(old, post, p, j) && facts_before(old, post, plugin, j) == facts_sent(sent, k)
                && #[trigger] post.flows@[p]@[j].route == Route::Fact {
                from: Some(plugin),
            } && post.flows@[p]@[j].msg == confirmed_msg(sent[k]) && post.broadcasts@.contains_key(
                post.flows@[p]@[j].seq,
            ) && (post.broadcasts@[post.flows@[p]@[j].seq].then == confirmed_then(sent[k])
                || old.broadcasts@.contains_key(post.flows@[p]@[j].seq) || reused(old, post, p, j)) by {
            if k == n {
                assert(post.flows@[p]@[j0].route == Route::Fact { from: Some(plugin) });
                assert(post.flows@[p]@.subrange(old.flows@[p]@.len() as int, j0) =~= pre.flows@[p]@.subrange(
                    old.flows@[p]@.len() as int,
                    j0,
                ));
                if mid.broadcasts@.contains_key(seq) && !old.broadcasts@.contains_key(seq) {
                    // Rooted earlier in this absorb, under the same `seq`.
                    assert(pre.broadcasts@.contains_key(seq));
                    let (k2, j2) = choose|k2: int, j2: int|
                        0 <= k2 < n && #[trigger] sent[k2] is Confirmed && new_at(old, pre, p, j2)
                            && #[trigger] pre.flows@[p]@[j2].seq == seq && pre.flows@[p]@[j2].route == Route::Fact {
                            from: Some(plugin),
                        } && pre.flows@[p]@[j2].msg == confirmed_msg(sent[k2]) && pre.broadcasts@[seq].then
                            == confirmed_then(sent[k2]);
                    assert(j2 < j0);
                    assert(mid.flows@[p]@[j2] == pre.flows@[p]@[j2]);
                    assert(new_at(old, post, p, j2));
                    assert(reused(old, post, p, j0));
                }
            } else {
                let j = choose|j: int|
                    new_at(old, mid, p, j) && facts_before(old, mid, plugin, j) == facts_sent(sent, k)
                        && #[trigger] mid.flows@[p]@[j].route == Route::Fact {
                        from: Some(plugin),
                    } && mid.flows@[p]@[j].msg == confirmed_msg(sent[k])
                        && mid.broadcasts@.contains_key(mid.flows@[p]@[j].seq) && (
                        mid.broadcasts@[mid.flows@[p]@[j].seq].then == confirmed_then(sent[k])
                            || old.broadcasts@.contains_key(mid.flows@[p]@[j].seq) || reused(old, mid, p, j));
                assert(post.broadcasts@.contains_key(post.flows@[p]@[j].seq));
                assert(post.broadcasts@[post.flows@[p]@[j].seq] == mid.broadcasts@[mid.flows@[p]@[j].seq]);
                if reused(old, mid, p, j) {
                    let j2 = choose|j2: int| #[trigger] new_at(old, mid, p, j2) && j2 != j && mid.flows@[p]@[j2].seq == mid.flows@[p]@[j].seq;
                    assert(new_at(old, post, p, j2));
                }
            }
        }
    }
}

/// Taking in entry `n` of `sent`, which is not sent with `send_then`, after
/// its Envelopes are enqueued, keeps `absorb`'s loop invariant.
pub(in crate::driver) proof fn lemma_skipped<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    d: &Driver<E, M, P>,
    cause: u64,
    plugin: PluginId,
    sent: Seq<Sent<M>>,
    n: int,
)
    requires
        absorbing(old, d, cause, plugin, sent, n),
        0 <= n < sent.len(),
        !(sent[n] is Confirmed),
    ensures
        absorbing(old, d, cause, plugin, sent, n + 1),
{
    let p = plugin.0 as int;
    if 0 <= p < old.flows@.len() {
    assert forall|b: u64| #[trigger] d.broadcasts@.contains_key(b) && !old.broadcasts@.contains_key(b)
        implies exists|k: int, j: int|
        0 <= k < n + 1 && #[trigger] sent[k] is Confirmed && new_at(old, d, p, j)
            && facts_before(old, d, plugin, j) == facts_sent(sent, k)
            && #[trigger] d.flows@[p]@[j].seq == b && d.flows@[p]@[j].route == Route::Fact {
            from: Some(plugin),
        } && d.flows@[p]@[j].msg == confirmed_msg(sent[k]) && d.broadcasts@[b].then
            == confirmed_then(sent[k]) by {
        let (k, j) = choose|k: int, j: int|
            0 <= k < n && #[trigger] sent[k] is Confirmed && new_at(old, d, p, j)
                && facts_before(old, d, plugin, j) == facts_sent(sent, k)
                && #[trigger] d.flows@[p]@[j].seq == b && d.flows@[p]@[j].route == Route::Fact {
                from: Some(plugin),
            } && d.flows@[p]@[j].msg == confirmed_msg(sent[k]) && d.broadcasts@[b].then
                == confirmed_then(sent[k]);
    }
    }
}

/// A delivery of `s` that kept the tracking growing, to `mid`, and then
/// `settle(s)`, to `post`, confirms as `confirms_delivered` says.
pub(in crate::driver) proof fn lemma_confirms_delivered<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    mid: &Driver<E, M, P>,
    post: &Driver<E, M, P>,
    s: u64,
)
    requires
        tracking_grew(old, mid),
        settled(mid, post, s),
    ensures
        confirms_delivered(old, post, s),
{
    let o = cf(old);
    let m = cf(mid);
    let n = cf(post);
    assert forall|b: u64| !#[trigger] confirmation::waits(n, b, s) by {
        if n.roots.contains_key(b) {
            assert(n.roots[b].waiting == m.roots[b].waiting.remove(s));
        }
    }
    assert forall|b: u64| #[trigger]
        confirmation::confirmed(o, n, b) && (old.broadcasts@[b].to.0 as int) < post.flows@.len()
            implies exists|j: int|
        0 <= j < post.flows@[old.broadcasts@[b].to.0 as int]@.len()
            && #[trigger] post.flows@[old.broadcasts@[b].to.0 as int]@[j] == (Envelope {
            seq: post.flows@[old.broadcasts@[b].to.0 as int]@[j].seq,
            cause: Some(s),
            route: Route::Confirmation { to: old.broadcasts@[b].to, of: b },
            msg: old.broadcasts@[b].then,
            provider: None,
        }) by {
        assert(m.roots.contains_key(b));
        assert(confirmation::confirmed(m, n, b));
        let to = old.broadcasts@[b].to;
        let i = to.0 as int;
        assert(mid.broadcasts@[b].to == to);
        assert(mid.broadcasts@[b].then == old.broadcasts@[b].then);
        let j = choose|j: int|
            mid.flows@[i]@.len() <= j < post.flows@[i]@.len() && #[trigger] post.flows@[i]@[j].route
                == Route::Confirmation { to, of: b };
        assert(confirms(mid, post, s, i, post.flows@[i]@[j]));
    }
}

/// `confirms_delivered` holds on past a call that keeps the tracking and
/// only adds to the flows.
pub(in crate::driver) proof fn lemma_confirms_kept<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    a: &Driver<E, M, P>,
    b: &Driver<E, M, P>,
    s: u64,
)
    requires
        confirms_delivered(old, a, s),
        same_tracking(a, b),
        flows_extended(a, b) || a.flows == b.flows,
    ensures
        confirms_delivered(old, b, s),
{
    assert(cf(a) == cf(b));
    assert forall|x: u64| #[trigger]
        confirmation::confirmed(cf(old), cf(b), x) && (old.broadcasts@[x].to.0 as int) < b.flows@.len()
            implies exists|j: int|
        0 <= j < b.flows@[old.broadcasts@[x].to.0 as int]@.len()
            && #[trigger] b.flows@[old.broadcasts@[x].to.0 as int]@[j] == (Envelope {
            seq: b.flows@[old.broadcasts@[x].to.0 as int]@[j].seq,
            cause: Some(s),
            route: Route::Confirmation { to: old.broadcasts@[x].to, of: x },
            msg: old.broadcasts@[x].then,
            provider: None,
        }) by {
        let i = old.broadcasts@[x].to.0 as int;
        let j = choose|j: int|
            0 <= j < a.flows@[i]@.len() && #[trigger] a.flows@[i]@[j] == (Envelope {
                seq: a.flows@[i]@[j].seq,
                cause: Some(s),
                route: Route::Confirmation { to: old.broadcasts@[x].to, of: x },
                msg: old.broadcasts@[x].then,
                provider: None,
            });
        assert(b.flows@[i]@.subrange(0, a.flows@[i]@.len() as int) == a.flows@[i]@);
        assert(b.flows@[i]@[j] == a.flows@[i]@[j]);
    }
}

/// Before `absorb` enqueues anything, its loop invariant holds: nothing
/// is tracked or enqueued yet that `old` did not have.
pub(in crate::driver) proof fn lemma_absorbing_start<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    d: &Driver<E, M, P>,
    cause: u64,
    plugin: PluginId,
    sent: Seq<Sent<M>>,
)
    requires
        cf_ok(old),
        d.flows == old.flows,
        d.broadcasts == old.broadcasts,
        d.answers == old.answers,
        d.next_seq == old.next_seq,
    ensures
        absorbing(old, d, cause, plugin, sent, 0),
        counted(old, d, plugin, sent, 0),
        asked(old, d, plugin, sent, 0),
        told(old, d, plugin, sent, 0),
{
    assert(cf(d) == cf(old));
    assert forall|i: int| 0 <= i < old.flows@.len() implies #[trigger] d.flows@[i]@.len()
        >= old.flows@[i]@.len() && d.flows@[i]@.subrange(0, old.flows@[i]@.len() as int)
        == old.flows@[i]@ by {
        assert(d.flows@[i]@.subrange(0, old.flows@[i]@.len() as int) =~= old.flows@[i]@);
    }
    assert forall|s: u64| !#[trigger] appended(old, d, s) by {}
    vstd::arithmetic::div_mod::lemma_small_mod(old.next_seq as nat, 0x1_0000_0000_0000_0000 as nat);
    reveal(Seq::filter);
    assert(sent.subrange(0, 0) =~= Seq::<Sent<M>>::empty());
    if (plugin.0 as int) < old.flows@.len() {
        let l = old.flows@[plugin.0 as int]@.len() as int;
        assert(d.flows@[plugin.0 as int]@.subrange(l, l) =~= Seq::<Envelope<M>>::empty());
        assert(Seq::<Envelope<M>>::empty().filter(ask_from(plugin)).map_values(shape()) =~= Seq::<(Route, M, Option<PluginId>)>::empty());
        assert(Seq::<Sent<M>>::empty().filter(ask_sent()).map_values(ask_of(plugin, old.routes)) =~= Seq::<(Route, M, Option<PluginId>)>::empty());
        assert(Seq::<Envelope<M>>::empty().filter(fact_from(plugin)).map_values(msg_of()) =~= Seq::<M>::empty());
        assert(Seq::<Sent<M>>::empty().filter(fact_sent()).map_values(fact_msg()) =~= Seq::<M>::empty());
    }
}

/// `absorb`'s loop invariant holds on past a change to anything but the
/// flows and the tracking.
pub(in crate::driver) proof fn lemma_absorbing_frame<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    a: &Driver<E, M, P>,
    d: &Driver<E, M, P>,
    cause: u64,
    plugin: PluginId,
    sent: Seq<Sent<M>>,
    n: int,
)
    requires
        absorbing(old, a, cause, plugin, sent, n),
        d.flows == a.flows,
        d.broadcasts == a.broadcasts,
        d.answers == a.answers,
        d.next_seq == a.next_seq,
    ensures
        absorbing(old, d, cause, plugin, sent, n),
{
    assert(cf(d) == cf(a));
    assert(d.flows@ == a.flows@);
    assert forall|s: u64| #[trigger] appended(old, d, s) == appended(old, a, s) by {}
    assert(added(old, d) =~= added(old, a));
    assert forall|i: int, j: int| #[trigger] new_at(old, d, i, j) implies !(d.flows@[i]@[j].route is Confirmation) by {
        assert(new_at(old, a, i, j));
    }
    assert forall|i: int, j: int| #[trigger] reused(old, d, i, j) == reused(old, a, i, j) by {
        if reused(old, a, i, j) {
            let j2 = choose|j2: int| #[trigger] new_at(old, a, i, j2) && j2 != j && a.flows@[i]@[j2].seq == a.flows@[i]@[j].seq;
            assert(new_at(old, d, i, j2));
        }
        if reused(old, d, i, j) {
            let j2 = choose|j2: int| #[trigger] new_at(old, d, i, j2) && j2 != j && d.flows@[i]@[j2].seq == d.flows@[i]@[j].seq;
            assert(new_at(old, a, i, j2));
        }
    }
}

/// A call that put at most one Envelope at the back of each flow only
/// added to the flows.
pub(in crate::driver) proof fn lemma_grew_by_one<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    flow: int,
)
    requires
        pushed(old, new, flow, new.flows@[flow]@.last()),
    ensures
        flows_extended(old, new),
{
    assert forall|i: int| 0 <= i < old.flows@.len() implies #[trigger] new.flows@[i]@.len()
        >= old.flows@[i]@.len() && new.flows@[i]@.subrange(0, old.flows@[i]@.len() as int)
        == old.flows@[i]@ by {
        if i == flow {
            assert(new.flows@[i]@.subrange(0, old.flows@[i]@.len() as int) =~= old.flows@[i]@);
        } else {
            assert(new.flows@[i]@.subrange(0, old.flows@[i]@.len() as int) =~= old.flows@[i]@);
        }
    }
}

/// Everything added to the flows since `old` is a kernel Fact.
pub open(in crate::driver) spec fn kernel_facts<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
) -> bool {
    forall|i: int, j: int| #[trigger] new_at(old, new, i, j) ==> new.flows@[i]@[j].route == Route::Fact { from: None }
}

/// What delivering `s` to its handlers did, from `old` to `new`: the flows
/// only grew, with no confirmation; anything newly waited for is waited for
/// by `s` or is a new broadcast waiting for itself; and when `s` is a
/// broadcast, it waits for every Message added that was not tracked.
pub open(in crate::driver) spec fn handled<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    s: u64,
) -> bool {
    &&& new_waits_enqueued(old, new, s)
    &&& flows_extended(old, new)
    &&& no_confirmations(old, new)
    &&& forall|b: u64, x: u64| #[trigger]
        confirmation::waits(cf(new), b, x) && !confirmation::waits(cf(old), b, x) ==> b == s || (
        !cf(old).roots.contains_key(b) && x == b)
    &&& forall|b: u64| #[trigger]
        cf(new).roots.contains_key(b) && !cf(old).roots.contains_key(b) ==> confirmation::waits(cf(new), b, b)
    &&& forall|b: u64| #[trigger]
        cf(new).roots.contains_key(b) && !cf(old).roots.contains_key(b) && (cf(new).roots[b].to.0 as int)
            < old.flows@.len() ==> exists|j: int|
            new_at(old, new, cf(new).roots[b].to.0 as int, j) && #[trigger] new.flows@[cf(
                new,
            ).roots[b].to.0 as int]@[j].seq == b && new.flows@[cf(new).roots[b].to.0 as int]@[j].route
                == (Route::Fact { from: Some(cf(new).roots[b].to) })
    &&& old.broadcasts@.contains_key(s) ==> forall|i: int, j: int|
        #[trigger] new_at(old, new, i, j) && new.flows@[i]@[j].seq != s && !old.answers@.contains_key(
            new.flows@[i]@[j].seq,
        ) ==> confirmation::waits(cf(new), s, new.flows@[i]@[j].seq)
}

/// Nothing delivered yet: `handled` from a state to one with the same flows
/// and tracking.
pub(in crate::driver) proof fn lemma_handled_none<E: Ecosystem, M, P>(
    a: &Driver<E, M, P>,
    b: &Driver<E, M, P>,
    s: u64,
)
    requires
        a.flows == b.flows,
        a.broadcasts == b.broadcasts,
        a.answers == b.answers,
    ensures
        handled(a, b, s),
{
    assert(cf(a) == cf(b));
    assert forall|i: int| 0 <= i < a.flows@.len() implies #[trigger] b.flows@[i]@.len() >= a.flows@[i]@.len()
        && b.flows@[i]@.subrange(0, a.flows@[i]@.len() as int) == a.flows@[i]@ by {
        assert(b.flows@[i]@.subrange(0, a.flows@[i]@.len() as int) =~= a.flows@[i]@);
    }
}

/// `handled` reads only the flows and the tracking.
pub(in crate::driver) proof fn lemma_handled_frame<E: Ecosystem, M, P>(
    a: &Driver<E, M, P>,
    b: &Driver<E, M, P>,
    a2: &Driver<E, M, P>,
    b2: &Driver<E, M, P>,
    s: u64,
)
    requires
        handled(a, b, s),
        a.flows == a2.flows,
        a.broadcasts == a2.broadcasts,
        a.answers == a2.answers,
        b.flows == b2.flows,
        b.broadcasts == b2.broadcasts,
        b.answers == b2.answers,
    ensures
        handled(a2, b2, s),
{
    assert(cf(a) == cf(a2));
    assert(cf(b) == cf(b2));
    assert forall|i: int, j: int| #[trigger] new_at(a2, b2, i, j) == new_at(a, b, i, j) by {}
}

/// One handler's `absorb` of the delivery of `s` is `handled`.
pub(in crate::driver) proof fn lemma_handled_absorb<E: Ecosystem, M, P>(
    a: &Driver<E, M, P>,
    b: &Driver<E, M, P>,
    s: u64,
    plugin: PluginId,
    sent: Seq<Sent<M>>,
)
    requires
        tracked(a, b, s, plugin, sent),
    ensures
        handled(a, b, s),
{
    let o = cf(a);
    let n = cf(b);
    assert forall|b2: u64| #[trigger] n.roots.contains_key(b2) && !o.roots.contains_key(b2) implies confirmation::waits(
        n,
        b2,
        b2,
    ) by {
        assert(n.roots[b2].waiting == Set::<u64>::empty().insert(b2));
    }
    if a.broadcasts@.contains_key(s) {
        assert forall|i: int, j: int| #[trigger] new_at(a, b, i, j) && b.flows@[i]@[j].seq != s
            && !a.answers@.contains_key(b.flows@[i]@[j].seq) implies confirmation::waits(n, s, b.flows@[i]@[j].seq) by {
            assert(appended(a, b, b.flows@[i]@[j].seq));
            assert(added(a, b)(b.flows@[i]@[j].seq));
        }
    }
}

/// Two handlers' deliveries of `s`, one after the other, are `handled`.
pub(in crate::driver) proof fn lemma_handled_trans<E: Ecosystem, M, P>(
    a: &Driver<E, M, P>,
    b: &Driver<E, M, P>,
    c: &Driver<E, M, P>,
    s: u64,
)
    requires
        cf_ok(a),
        handled(a, b, s),
        handled(b, c, s),
        tracking_grew(a, b),
        tracking_grew(b, c),
    ensures
        handled(a, c, s),
{
    let o = cf(a);
    let m = cf(b);
    let n = cf(c);
    assert forall|i: int| 0 <= i < a.flows@.len() implies #[trigger] c.flows@[i]@.len() >= a.flows@[i]@.len()
        && c.flows@[i]@.subrange(0, a.flows@[i]@.len() as int) == a.flows@[i]@ by {
        assert(b.flows@[i]@.subrange(0, a.flows@[i]@.len() as int) == a.flows@[i]@);
        assert(c.flows@[i]@.subrange(0, b.flows@[i]@.len() as int) == b.flows@[i]@);
        assert(c.flows@[i]@.subrange(0, a.flows@[i]@.len() as int) =~= b.flows@[i]@.subrange(
            0,
            a.flows@[i]@.len() as int,
        ));
    }
    if a.broadcasts@.contains_key(s) {
        assert(o.roots.contains_key(s));
        assert(m.roots.contains_key(s));
        assert(b.broadcasts@.contains_key(s));
        assert forall|x:u64| #[trigger] confirmation::waits(n,s,x) && !confirmation::waits(o,s,x) implies appended(a,c,x) by {
            if confirmation::waits(m,s,x) {
                assert(appended(a,b,x));
                let (i,j) = choose|i:int,j:int| 0 <= i < a.flows@.len() && a.flows@[i]@.len() <= j < b.flows@[i]@.len() && #[trigger] b.flows@[i]@[j].seq == x;
                assert(c.flows@[i]@.subrange(0,b.flows@[i]@.len() as int) == b.flows@[i]@);
                assert(c.flows@[i]@.subrange(0,b.flows@[i]@.len() as int)[j] == c.flows@[i]@[j]);
                assert(new_at(a,c,i,j));
            } else {
                assert(appended(b,c,x));
                let (i,j) = choose|i:int,j:int| 0 <= i < b.flows@.len() && b.flows@[i]@.len() <= j < c.flows@[i]@.len() && #[trigger] c.flows@[i]@[j].seq == x;
                assert(new_at(a,c,i,j));
            }
        }
    }
    // An Envelope added since `a` was added before `b` or since.
    assert forall|i: int, j: int| #[trigger] new_at(a, c, i, j) implies (new_at(a, b, i, j) && c.flows@[i]@[j]
        == b.flows@[i]@[j]) || new_at(b, c, i, j) by {
        assert(c.flows@[i]@.subrange(0, b.flows@[i]@.len() as int) == b.flows@[i]@);
        if j < b.flows@[i]@.len() {
            assert(c.flows@[i]@.subrange(0, b.flows@[i]@.len() as int)[j] == c.flows@[i]@[j]);
        }
    }
    assert forall|i: int, j: int| #[trigger] new_at(a, c, i, j) implies !(c.flows@[i]@[j].route is Confirmation) by {
        if new_at(b, c, i, j) {
        } else {
            assert(new_at(a, b, i, j));
        }
    }
    assert forall|r: u64, x: u64| #[trigger] confirmation::waits(n, r, x) && !confirmation::waits(o, r, x) implies r
        == s || (!o.roots.contains_key(r) && x == r) by {
        if confirmation::waits(m, r, x) {
        } else {
            if !m.roots.contains_key(r) {
                assert(!o.roots.contains_key(r));
            }
        }
    }
    assert forall|r: u64| #[trigger] n.roots.contains_key(r) && !o.roots.contains_key(r) implies confirmation::waits(
        n,
        r,
        r,
    ) by {
        if m.roots.contains_key(r) {
            assert(confirmation::waits(m, r, r));
        }
    }
    assert forall|r: u64| #[trigger] n.roots.contains_key(r) && !o.roots.contains_key(r) && (n.roots[r].to.0 as int)
        < a.flows@.len() implies exists|j: int|
        new_at(a, c, n.roots[r].to.0 as int, j) && #[trigger] c.flows@[n.roots[r].to.0 as int]@[j].seq == r
            && c.flows@[n.roots[r].to.0 as int]@[j].route == (Route::Fact { from: Some(n.roots[r].to) }) by {
        let i = n.roots[r].to.0 as int;
        if m.roots.contains_key(r) {
            assert(m.roots[r].to == n.roots[r].to);
            let j = choose|j: int|
                new_at(a, b, i, j) && #[trigger] b.flows@[i]@[j].seq == r && b.flows@[i]@[j].route == (Route::Fact {
                    from: Some(m.roots[r].to),
                });
            assert(c.flows@[i]@.subrange(0, b.flows@[i]@.len() as int) == b.flows@[i]@);
            assert(c.flows@[i]@.subrange(0, b.flows@[i]@.len() as int)[j] == c.flows@[i]@[j]);
            assert(new_at(a, c, i, j));
        } else {
            let j = choose|j: int|
                new_at(b, c, i, j) && #[trigger] c.flows@[i]@[j].seq == r && c.flows@[i]@[j].route == (Route::Fact {
                    from: Some(n.roots[r].to),
                });
            assert(new_at(a, c, i, j));
        }
    }
    if a.broadcasts@.contains_key(s) {
        assert(o.roots.contains_key(s));
        assert(m.roots.contains_key(s));
        assert forall|i: int, j: int| #[trigger] new_at(a, c, i, j) && c.flows@[i]@[j].seq != s
            && !a.answers@.contains_key(c.flows@[i]@[j].seq) implies confirmation::waits(n, s, c.flows@[i]@[j].seq) by {
            let x = c.flows@[i]@[j].seq;
            if new_at(a, b, i, j) && c.flows@[i]@[j] == b.flows@[i]@[j] {
                assert(confirmation::waits(m, s, x));
            } else {
                assert(new_at(b, c, i, j));
                if b.answers@.contains_key(x) {
                    // Tracked since `a`, so by `s`.
                    let r = m.answers[x];
                    assert(confirmation::waits(m, r, x) && r != x);
                    if confirmation::waits(o, r, x) {
                        assert(o.answers.contains_key(x));
                    }
                    assert(r == s);
                    assert(confirmation::waits(m, s, x));
                }
            }
        }
    }
}

/// `new` is `old` with the front of flow `f` taken off.
pub open(in crate::driver) spec fn popped_at<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    f: int,
) -> bool {
    &&& new.flows@.len() == old.flows@.len()
    &&& 0 <= f < old.flows@.len()
    &&& old.flows@[f]@.len() > 0
    &&& new.flows@[f]@ == old.flows@[f]@.subrange(1, old.flows@[f]@.len() as int)
    &&& forall|i: int| 0 <= i < old.flows@.len() && i != f ==> #[trigger] new.flows@[i]@ == old.flows@[i]@
}

/// The flows only grew, with Outcomes: what intake does.
pub open(in crate::driver) spec fn outcomes_added<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
) -> bool {
    &&& flows_extended(old, new)
    &&& forall|i: int, j: int| #[trigger] new_at(old, new, i, j) ==> new.flows@[i]@[j].route is Outcome
}

/// An `enqueue` of an Outcome, or nothing, leaves `outcomes_added`.
pub(in crate::driver) proof fn lemma_outcome_pushed<E: Ecosystem, M, P>(
    a: &Driver<E, M, P>,
    b: &Driver<E, M, P>,
    flow: int,
    env: Envelope<M>,
    pushed_it: bool,
)
    requires
        pushed_it ==> pushed(a, b, flow, env),
        pushed_it ==> env.route is Outcome,
        !pushed_it ==> a.flows == b.flows,
    ensures
        outcomes_added(a, b),
{
    assert forall|i: int| 0 <= i < a.flows@.len() implies #[trigger] b.flows@[i]@.len() >= a.flows@[i]@.len()
        && b.flows@[i]@.subrange(0, a.flows@[i]@.len() as int) == a.flows@[i]@ by {
        assert(b.flows@[i]@.subrange(0, a.flows@[i]@.len() as int) =~= a.flows@[i]@);
    }
    assert forall|i: int, j: int| #[trigger] new_at(a, b, i, j) implies b.flows@[i]@[j].route is Outcome by {
        if pushed_it && i == flow {
            assert(b.flows@[i]@ == a.flows@[i]@.push(env));
        } else if pushed_it {
            assert(b.flows@[i]@ == a.flows@[i]@);
        }
    }
}

/// A prefix of a prefix is a prefix.
pub(in crate::driver) proof fn lemma_prefix_trans<T>(x: Seq<T>, y: Seq<T>, z: Seq<T>)
    requires
        y.len() >= x.len(),
        y.subrange(0, x.len() as int) == x,
        z.len() >= y.len(),
        z.subrange(0, y.len() as int) == y,
    ensures
        z.len() >= x.len(),
        z.subrange(0, x.len() as int) == x,
{
    assert forall|k: int| 0 <= k < x.len() implies #[trigger] z.subrange(0, x.len() as int)[k] == x[k] by {
        assert(z.subrange(0, y.len() as int)[k] == z[k]);
        assert(y.subrange(0, x.len() as int)[k] == y[k]);
    }
    assert(z.subrange(0, x.len() as int) =~= x);
}

/// `flows_extended`, read at one flow.
pub(in crate::driver) proof fn lemma_extended_at<E: Ecosystem, M, P>(
    a: &Driver<E, M, P>,
    b: &Driver<E, M, P>,
    i: int,
)
    requires
        flows_extended(a, b),
        0 <= i < a.flows@.len(),
    ensures
        b.flows@.len() == a.flows@.len(),
        b.flows@[i]@.len() >= a.flows@[i]@.len(),
        b.flows@[i]@.subrange(0, a.flows@[i]@.len() as int) == a.flows@[i]@,
{
}

/// `outcomes_added` composes.
pub(in crate::driver) proof fn lemma_outcomes_trans<E: Ecosystem, M, P>(
    a: &Driver<E, M, P>,
    b: &Driver<E, M, P>,
    c: &Driver<E, M, P>,
)
    requires
        outcomes_added(a, b),
        outcomes_added(b, c),
    ensures
        outcomes_added(a, c),
{
    // Each step names the instance it uses, so the proof does not depend
    // on which quantifier instances the solver happens to try.
    assert forall|i: int| 0 <= i < a.flows@.len() implies #[trigger] c.flows@[i]@.len() >= a.flows@[i]@.len()
        && c.flows@[i]@.subrange(0, a.flows@[i]@.len() as int) == a.flows@[i]@ by {
        lemma_extended_at(a, b, i);
        lemma_extended_at(b, c, i);
        lemma_prefix_trans(a.flows@[i]@, b.flows@[i]@, c.flows@[i]@);
    }
    assert(flows_extended(a, c));
    assert forall|i: int, j: int| #[trigger] new_at(a, c, i, j) implies c.flows@[i]@[j].route is Outcome by {
        lemma_extended_at(a, b, i);
        lemma_extended_at(b, c, i);
        let sb = b.flows@[i]@;
        let sc = c.flows@[i]@;
        if j < sb.len() {
            assert(new_at(a, b, i, j));
            assert(sb[j].route is Outcome);
            assert(sc.subrange(0, sb.len() as int)[j] == sc[j]);
            assert(sc[j] == sb[j]);
        } else {
            assert(new_at(b, c, i, j));
            assert(sc[j].route is Outcome);
        }
    }
}

/// `outcomes_added` from a driver to one with its flows.
pub(in crate::driver) proof fn lemma_outcomes_none<E: Ecosystem, M, P>(a: &Driver<E, M, P>, b: &Driver<E, M, P>)
    requires
        a.flows == b.flows,
    ensures
        outcomes_added(a, b),
{
    lemma_outcome_pushed(a, b, 0, arbitrary(), false);
}

/// Where an Envelope enqueued in a delivering step came from, from `old`
/// through kernel Facts (`q`), taking the front of flow `f` (`p1`),
/// delivering it (`mid`), settling it (`st`) and perhaps entering a phase
/// (`fin`): a kernel Fact, a handler's, or a confirmation `settle` made.
pub(in crate::driver) proof fn lemma_step_where<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    q: &Driver<E, M, P>,
    p1: &Driver<E, M, P>,
    mid: &Driver<E, M, P>,
    st: &Driver<E, M, P>,
    fin: &Driver<E, M, P>,
    s: u64,
    f: int,
)
    requires
        (kernel_facts(old, q) && flows_extended(old, q)) || old.flows == q.flows,
        popped_at(q, p1, f),
        flows_extended(p1, mid),
        settled(mid, st, s),
        flows_extended(st, fin) || st.flows == fin.flows,
        kernel_facts(st, fin) || st.flows == fin.flows,
    ensures
        kept_from(old, fin, f),
        forall|i: int, j: int| #[trigger] fresh(old, fin, f, i, j) ==> {
            ||| fin.flows@[i]@[j].route == (Route::Fact { from: None })
            ||| (p1.flows@[i]@.len() <= j < mid.flows@[i]@.len() && fin.flows@[i]@[j] == mid.flows@[i]@[j])
            ||| (mid.flows@[i]@.len() <= j < st.flows@[i]@.len() && fin.flows@[i]@[j] == st.flows@[i]@[j])
        },
        forall|i: int| 0 <= i < old.flows@.len() ==> #[trigger] p1.flows@[i]@.len() >= old.flows@[i]@.len() - shift(old, f, i),
{
    // `fin` keeps `p1`, which is `q` past the front of `f`.
    assert forall|i: int, j: int| 0 <= i < p1.flows@.len() && 0 <= j < p1.flows@[i]@.len() implies j < fin.flows@[i]@.len()
        && #[trigger] fin.flows@[i]@[j] == p1.flows@[i]@[j] by {
        assert(mid.flows@[i]@.subrange(0, p1.flows@[i]@.len() as int) == p1.flows@[i]@);
        assert(mid.flows@[i]@.subrange(0, p1.flows@[i]@.len() as int)[j] == mid.flows@[i]@[j]);
        assert(st.flows@[i]@.subrange(0, mid.flows@[i]@.len() as int) == mid.flows@[i]@);
        assert(st.flows@[i]@.subrange(0, mid.flows@[i]@.len() as int)[j] == st.flows@[i]@[j]);
        if st.flows != fin.flows {
            assert(fin.flows@[i]@.subrange(0, st.flows@[i]@.len() as int) == st.flows@[i]@);
            assert(fin.flows@[i]@.subrange(0, st.flows@[i]@.len() as int)[j] == fin.flows@[i]@[j]);
        }
    }
    assert forall|i: int, k: int| 0 <= i < q.flows@.len() && 0 <= k < q.flows@[i]@.len() implies (k < old.flows@[i]@.len()
        && #[trigger] q.flows@[i]@[k] == old.flows@[i]@[k]) || (k >= old.flows@[i]@.len() && q.flows@[i]@[k].route
        == (Route::Fact { from: None })) by {
        if old.flows != q.flows {
            assert(q.flows@[i]@.subrange(0, old.flows@[i]@.len() as int) == old.flows@[i]@);
            if k < old.flows@[i]@.len() {
                assert(q.flows@[i]@.subrange(0, old.flows@[i]@.len() as int)[k] == q.flows@[i]@[k]);
            } else {
                assert(new_at(old, q, i, k));
            }
        }
    }
    assert forall|i: int| 0 <= i < old.flows@.len() implies #[trigger] p1.flows@[i]@.len() >= old.flows@[i]@.len() - shift(old, f, i) by {
        if old.flows != q.flows {
            assert(q.flows@[i]@.len() >= old.flows@[i]@.len());
        }
        if i != f {
            assert(p1.flows@[i]@ == q.flows@[i]@);
        }
    }
    assert forall|i: int, j: int| 0 <= i < old.flows@.len() && 0 <= j < old.flows@[i]@.len() - shift(old, f, i) implies j
        < fin.flows@[i]@.len() && #[trigger] fin.flows@[i]@[j] == old.flows@[i]@[j + shift(old, f, i)] by {
        if i == f {
            assert(p1.flows@[i]@[j] == q.flows@[i]@[j + 1]);
            assert(q.flows@[i]@[j + 1] == old.flows@[i]@[j + 1]);
        } else {
            assert(p1.flows@[i]@ == q.flows@[i]@);
            assert(q.flows@[i]@[j] == old.flows@[i]@[j]);
        }
        assert(fin.flows@[i]@[j] == p1.flows@[i]@[j]);
    }
    assert forall|i: int, j: int| #[trigger] fresh(old, fin, f, i, j) implies {
        ||| fin.flows@[i]@[j].route == (Route::Fact { from: None })
        ||| (p1.flows@[i]@.len() <= j < mid.flows@[i]@.len() && fin.flows@[i]@[j] == mid.flows@[i]@[j])
        ||| (mid.flows@[i]@.len() <= j < st.flows@[i]@.len() && fin.flows@[i]@[j] == st.flows@[i]@[j])
    } by {
        if j < p1.flows@[i]@.len() {
            assert(fin.flows@[i]@[j] == p1.flows@[i]@[j]);
            if i == f {
                assert(p1.flows@[i]@[j] == q.flows@[i]@[j + 1]);
            } else {
                assert(p1.flows@[i]@ == q.flows@[i]@);
            }
        } else if j < mid.flows@[i]@.len() {
            assert(st.flows@[i]@.subrange(0, mid.flows@[i]@.len() as int) == mid.flows@[i]@);
            assert(st.flows@[i]@.subrange(0, mid.flows@[i]@.len() as int)[j] == st.flows@[i]@[j]);
            if st.flows != fin.flows {
                assert(fin.flows@[i]@.subrange(0, st.flows@[i]@.len() as int) == st.flows@[i]@);
                assert(fin.flows@[i]@.subrange(0, st.flows@[i]@.len() as int)[j] == fin.flows@[i]@[j]);
            }
        } else if j < st.flows@[i]@.len() {
            if st.flows != fin.flows {
                assert(fin.flows@[i]@.subrange(0, st.flows@[i]@.len() as int) == st.flows@[i]@);
                assert(fin.flows@[i]@.subrange(0, st.flows@[i]@.len() as int)[j] == fin.flows@[i]@[j]);
            }
        } else {
            assert(new_at(st, fin, i, j));
        }
    }
}

/// A delivering step's freshly enqueued Envelopes, as `lemma_step_where`
/// finds them: the handlers' sends are tracked, and the confirmations are
/// the settled ones, once each.
pub(in crate::driver) proof fn lemma_step_sends<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    q: &Driver<E, M, P>,
    p1: &Driver<E, M, P>,
    mid: &Driver<E, M, P>,
    st: &Driver<E, M, P>,
    fin: &Driver<E, M, P>,
    s: u64,
    f: int,
)
    requires
        (kernel_facts(old, q) && flows_extended(old, q)) || old.flows == q.flows,
        same_tracking(old, q),
        popped_at(q, p1, f),
        q.flows@[f]@[0].seq == s,
        same_tracking(q, p1),
        handled(p1, mid, s),
        tracking_grew(p1, mid),
        settled(mid, st, s),
        same_tracking(st, fin),
        flows_extended(st, fin) || st.flows == fin.flows,
        kernel_facts(st, fin) || st.flows == fin.flows,
    ensures
        delivery_step(old, fin, s),
{
    lemma_step_where(old, q, p1, mid, st, fin, s, f);
    let m = cf(mid);
    let t = cf(st);
    assert(cf(st) == cf(fin));
    assert(cf(old) == cf(p1));
    if old.flows@[f]@.len() > 0 {
        if old.flows != q.flows {
            assert(q.flows@[f]@.subrange(0, old.flows@[f]@.len() as int) == old.flows@[f]@);
            assert(q.flows@[f]@.subrange(0, old.flows@[f]@.len() as int)[0] == q.flows@[f]@[0]);
        }
    }
    assert(took_from(old, s, f));
    if old.broadcasts@.contains_key(s) {
        assert forall|i: int, j: int| #[trigger] fresh(old, fin, f, i, j) && sent_by_handler(fin.flows@[i]@[j].route)
            && fin.flows@[i]@[j].seq != s && !old.answers@.contains_key(fin.flows@[i]@[j].seq)
            implies confirmation::waits(cf(fin), s, fin.flows@[i]@[j].seq) by {
            let x = fin.flows@[i]@[j].seq;
            if mid.flows@[i]@.len() <= j < st.flows@[i]@.len() && fin.flows@[i]@[j] == st.flows@[i]@[j] {
                assert(confirms(mid, st, s, i, st.flows@[i]@[j]));
            }
            assert(new_at(p1, mid, i, j));
            assert(confirmation::waits(m, s, x));
            assert(m.roots[s].waiting.remove(s).contains(x));
            assert(t.roots.contains_key(s));
        }
    }
    // A fresh confirmation is one `settle` made.
    assert forall|i: int, j: int| #[trigger] fresh(old, fin, f, i, j) && fin.flows@[i]@[j].route is Confirmation implies mid.flows@[i]@.len()
        <= j < st.flows@[i]@.len() && fin.flows@[i]@[j] == st.flows@[i]@[j] && confirms(mid, st, s, i, fin.flows@[i]@[j]) by {
        if p1.flows@[i]@.len() <= j < mid.flows@[i]@.len() && fin.flows@[i]@[j] == mid.flows@[i]@[j] {
            assert(new_at(p1, mid, i, j));
        }
    }
    assert forall|i: int, j: int| #[trigger] fresh(old, fin, f, i, j) && fin.flows@[i]@[j].route is Confirmation implies confirms_step(
        old,
        fin,
        s,
        f,
        i,
        fin.flows@[i]@[j],
    ) by {
        let e = fin.flows@[i]@[j];
        assert(confirms(mid, st, s, i, e));
        if let Route::Confirmation { to, of } = e.route {
            if !cf(old).roots.contains_key(of) {
                assert(confirmation::waits(m, of, of));
                if of != s {
                    assert(m.roots[of].waiting.remove(s).contains(of));
                }
                assert(m.roots[of].to == to);
                let j2 = choose|j2: int|
                    new_at(p1, mid, to.0 as int, j2) && #[trigger] mid.flows@[to.0 as int]@[j2].seq == of
                        && mid.flows@[to.0 as int]@[j2].route == (Route::Fact { from: Some(to) });
                assert(fin.flows@[i]@[j2] == p1.flows@[i]@[j2] || j2 >= p1.flows@[i]@.len());
                assert(st.flows@[i]@.subrange(0, mid.flows@[i]@.len() as int) == mid.flows@[i]@);
                assert(st.flows@[i]@.subrange(0, mid.flows@[i]@.len() as int)[j2] == st.flows@[i]@[j2]);
                if st.flows != fin.flows {
                    assert(fin.flows@[i]@.subrange(0, st.flows@[i]@.len() as int) == st.flows@[i]@);
                    assert(fin.flows@[i]@.subrange(0, st.flows@[i]@.len() as int)[j2] == fin.flows@[i]@[j2]);
                }
                assert(fresh(old, fin, f, i, j2));
            }
        }
    }
    assert forall|i1: int, j1: int, i2: int, j2: int|
        fresh(old, fin, f, i1, j1) && fresh(old, fin, f, i2, j2) && confirmation_of(fin.flows@[i1]@[j1].route) is Some
            && confirmation_of(fin.flows@[i1]@[j1].route) == confirmation_of(fin.flows@[i2]@[j2].route)
        implies i1 == i2 && j1 == j2 by {
        let e1 = fin.flows@[i1]@[j1];
        let e2 = fin.flows@[i2]@[j2];
        assert(e1.route is Confirmation);
        assert(e2.route is Confirmation);
        assert(confirms(mid, st, s, i1, e1));
        assert(confirms(mid, st, s, i2, e2));
        assert(e1.route == e2.route);
        if j1 != j2 && i1 == i2 {
            if j1 < j2 {
                assert(st.flows@[i1]@[j1].route != st.flows@[i1]@[j2].route);
            } else {
                assert(st.flows@[i1]@[j2].route != st.flows@[i1]@[j1].route);
            }
        }
    }
    assert(sends_tracked(old, fin, s, f));
    assert(confirmations_fresh(old, fin, s, f));
}

/// Intake before `advance`: what `advance` promises of the step from
/// `p0` holds of the step from `old`.
pub(in crate::driver) proof fn lemma_intake_sends<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    p0: &Driver<E, M, P>,
    fin: &Driver<E, M, P>,
    s: u64,
)
    requires
        outcomes_added(old, p0),
        same_tracking(old, p0),
        delivery_step(p0, fin, s),
    ensures
        delivery_step(old, fin, s),
{
    assert(cf(old) == cf(p0));
    let f = choose|f: int|
        #[trigger] took_from(p0, s, f) && kept_from(p0, fin, f) && sends_tracked(p0, fin, s, f)
            && confirmations_fresh(p0, fin, s, f);
    assert(kept_from(p0, fin, f));
    // `p0` is `old` with Outcomes after each flow.
    assert forall|i: int, k: int| 0 <= i < p0.flows@.len() && 0 <= k < p0.flows@[i]@.len() implies (k < old.flows@[i]@.len()
        && #[trigger] p0.flows@[i]@[k] == old.flows@[i]@[k]) || (k >= old.flows@[i]@.len() && p0.flows@[i]@[k].route is Outcome) by {
        assert(p0.flows@[i]@.subrange(0, old.flows@[i]@.len() as int) == old.flows@[i]@);
        if k < old.flows@[i]@.len() {
            assert(p0.flows@[i]@.subrange(0, old.flows@[i]@.len() as int)[k] == p0.flows@[i]@[k]);
        } else {
            assert(new_at(old, p0, i, k));
        }
    }
    assert forall|i: int| 0 <= i < old.flows@.len() implies #[trigger] shift(old, f, i) <= shift(p0, f, i)
        && p0.flows@[i]@.len() - shift(p0, f, i) >= old.flows@[i]@.len() - shift(old, f, i) by {
        assert(p0.flows@[i]@.subrange(0, old.flows@[i]@.len() as int) == old.flows@[i]@);
    }
    assert(took_from(old, s, f));
    assert forall|i: int, j: int| 0 <= i < old.flows@.len() && 0 <= j < old.flows@[i]@.len() - shift(old, f, i) implies j
        < fin.flows@[i]@.len() && #[trigger] fin.flows@[i]@[j] == old.flows@[i]@[j + shift(old, f, i)] by {
        assert(shift(old, f, i) == shift(p0, f, i));
        assert(p0.flows@[i]@.subrange(0, old.flows@[i]@.len() as int) == old.flows@[i]@);
        assert(p0.flows@[i]@.len() >= old.flows@[i]@.len());
        assert(j < p0.flows@[i]@.len() - shift(p0, f, i));
        lemma_kept_at(p0, fin, f, i, j);
        assert(p0.flows@[i]@[j + shift(old, f, i)] == old.flows@[i]@[j + shift(old, f, i)]);
    }
    assert forall|i: int| 0 <= i < old.flows@.len() implies #[trigger] fin.flows@[i]@.len() >= old.flows@[i]@.len()
        - shift(old, f, i) by {
        assert(fin.flows@[i]@.len() >= p0.flows@[i]@.len() - shift(p0, f, i));
    }
    assert(kept_from(old, fin, f));
    // A fresh Envelope from `old` is fresh from `p0`, unless it is an Outcome.
    assert forall|i: int, j: int| #[trigger] fresh(old, fin, f, i, j) && !(fin.flows@[i]@[j].route is Outcome) implies fresh(
        p0,
        fin,
        f,
        i,
        j,
    ) by {
        if j < p0.flows@[i]@.len() - shift(p0, f, i) {
            assert(fin.flows@[i]@[j] == p0.flows@[i]@[j + shift(p0, f, i)]);
        }
    }
    assert forall|i: int, j: int| #[trigger] fresh(p0, fin, f, i, j) implies fresh(old, fin, f, i, j) by {}
    if old.broadcasts@.contains_key(s) {
        assert forall|i: int, j: int| #[trigger] fresh(old, fin, f, i, j) && sent_by_handler(fin.flows@[i]@[j].route)
            && fin.flows@[i]@[j].seq != s && !old.answers@.contains_key(fin.flows@[i]@[j].seq)
            implies confirmation::waits(cf(fin), s, fin.flows@[i]@[j].seq) by {
            assert(fresh(p0, fin, f, i, j));
        }
    }
    assert forall|i: int, j: int| #[trigger] fresh(old, fin, f, i, j) && fin.flows@[i]@[j].route is Confirmation implies confirms_step(
        old,
        fin,
        s,
        f,
        i,
        fin.flows@[i]@[j],
    ) by {
        assert(fresh(p0, fin, f, i, j));
        assert(confirms_step(p0, fin, s, f, i, fin.flows@[i]@[j]));
        if let Route::Confirmation { to, of } = fin.flows@[i]@[j].route {
            if !confirmation::confirmed(cf(p0), cf(fin), of) {
                let j2 = choose|j2: int|
                    #[trigger] fresh(p0, fin, f, i, j2) && fin.flows@[i]@[j2].seq == s && fin.flows@[i]@[j2].route
                        == (Route::Fact { from: Some(to) });
                assert(fresh(old, fin, f, i, j2));
            }
        }
    }
    assert forall|i1: int, j1: int, i2: int, j2: int|
        fresh(old, fin, f, i1, j1) && fresh(old, fin, f, i2, j2) && confirmation_of(fin.flows@[i1]@[j1].route) is Some
            && confirmation_of(fin.flows@[i1]@[j1].route) == confirmation_of(fin.flows@[i2]@[j2].route)
        implies i1 == i2 && j1 == j2 by {
        assert(fresh(p0, fin, f, i1, j1));
        assert(fresh(p0, fin, f, i2, j2));
    }
    assert(sends_tracked(old, fin, s, f));
    assert(confirmations_fresh(old, fin, s, f));
}

/// Putting a kernel Fact at the back of flow `flow` leaves `kernel_facts`.
pub(in crate::driver) proof fn lemma_kernel_pushed<E: Ecosystem, M, P>(
    a: &Driver<E, M, P>,
    pre: &Driver<E, M, P>,
    b: &Driver<E, M, P>,
    flow: int,
)
    requires
        a.flows == pre.flows,
        b.flows@.len() == pre.flows@.len(),
        forall|i: int| 0 <= i < pre.flows@.len() && i != flow ==> #[trigger] b.flows@[i]@ == pre.flows@[i]@,
        0 <= flow < pre.flows@.len() ==> b.flows@[flow]@ == pre.flows@[flow]@.push(b.flows@[flow]@.last())
            && b.flows@[flow]@.last().route == (Route::Fact { from: None }),
    ensures
        kernel_facts(a, b),
{
    assert forall|i: int, j: int| #[trigger] new_at(a, b, i, j) implies b.flows@[i]@[j].route == Route::Fact {
        from: None,
    } by {
        if i != flow {
            assert(b.flows@[i]@ == pre.flows@[i]@);
        }
    }
}

/// `kernel_facts` and `flows_extended` read only the flows.
pub(in crate::driver) proof fn lemma_kernel_frame<E: Ecosystem, M, P>(
    a: &Driver<E, M, P>,
    a2: &Driver<E, M, P>,
    b: &Driver<E, M, P>,
)
    requires
        a.flows == a2.flows,
        kernel_facts(a2, b),
        flows_extended(a2, b),
    ensures
        kernel_facts(a, b),
        flows_extended(a, b),
{
    assert forall|i: int, j: int| #[trigger] new_at(a, b, i, j) implies new_at(a2, b, i, j) by {}
}

/// Putting one Envelope at the back of `plugin`'s flow, with the tracked
/// broadcasts and their confirmations unchanged, keeps `roots_upto`, and
/// counts one more Fact from `plugin` if it is one.
pub(in crate::driver) proof fn lemma_roots_pushed<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    pre: &Driver<E, M, P>,
    post: &Driver<E, M, P>,
    plugin: PluginId,
    sent: Seq<Sent<M>>,
    n: int,
)
    requires
        roots_upto(old, pre, plugin, sent, n),
        flows_extended(old, pre),
        emitted(pre, post, plugin, post.flows@[plugin.0 as int]@.last().seq),
        forall|b: u64| #[trigger] post.broadcasts@.contains_key(b) == pre.broadcasts@.contains_key(b),
        forall|b: u64| #[trigger] pre.broadcasts@.contains_key(b) ==> post.broadcasts@[b].then == pre.broadcasts@[b].then,
    ensures
        roots_upto(old, post, plugin, sent, n),
        (plugin.0 as int) < old.flows@.len() ==> facts_before(old, post, plugin, post.flows@[plugin.0 as int]@.len() as int)
            == facts_before(old, pre, plugin, pre.flows@[plugin.0 as int]@.len() as int) + (if fact_from(plugin)(
            post.flows@[plugin.0 as int]@.last(),
        ) {
            1int
        } else {
            0int
        }),
{
    let p = plugin.0 as int;
    if 0 <= p < old.flows@.len() {
        let l = old.flows@[p]@.len() as int;
        let env = post.flows@[p]@.last();
        assert(post.flows@[p]@ == pre.flows@[p]@.push(env));
        // Positions `pre` had count the same.
        assert forall|j: int| l <= j <= pre.flows@[p]@.len() implies #[trigger] facts_before(old, post, plugin, j)
            == facts_before(old, pre, plugin, j) by {
            assert(post.flows@[p]@.subrange(l, j) =~= pre.flows@[p]@.subrange(l, j));
        }
        assert(post.flows@[p]@.subrange(l, post.flows@[p]@.len() as int) =~= pre.flows@[p]@.subrange(
            l,
            pre.flows@[p]@.len() as int,
        ).push(env));
        pre.flows@[p]@.subrange(l, pre.flows@[p]@.len() as int).lemma_filter_len_push(fact_from(plugin), env);
        assert(pre.flows@[p]@.len() >= l);
        assert forall|j: int| new_at(old, pre, p, j) implies new_at(old, post, p, j) && #[trigger] post.flows@[p]@[j]
            == pre.flows@[p]@[j] by {}
        assert forall|k: int| 0 <= k < n && #[trigger] sent[k] is Confirmed implies exists|j: int|
            new_at(old, post, p, j) && facts_before(old, post, plugin, j) == facts_sent(sent, k)
                && #[trigger] post.flows@[p]@[j].route == (Route::Fact { from: Some(plugin) })
                && post.flows@[p]@[j].msg == confirmed_msg(sent[k]) && post.broadcasts@.contains_key(
                post.flows@[p]@[j].seq,
            ) && (post.broadcasts@[post.flows@[p]@[j].seq].then == confirmed_then(sent[k])
                || old.broadcasts@.contains_key(post.flows@[p]@[j].seq) || reused(old, post, p, j)) by {
            let j = choose|j: int|
                new_at(old, pre, p, j) && facts_before(old, pre, plugin, j) == facts_sent(sent, k)
                    && #[trigger] pre.flows@[p]@[j].route == (Route::Fact { from: Some(plugin) })
                    && pre.flows@[p]@[j].msg == confirmed_msg(sent[k]) && pre.broadcasts@.contains_key(
                    pre.flows@[p]@[j].seq,
                ) && (pre.broadcasts@[pre.flows@[p]@[j].seq].then == confirmed_then(sent[k])
                    || old.broadcasts@.contains_key(pre.flows@[p]@[j].seq) || reused(old, pre, p, j));
            assert(facts_before(old, post, plugin, j) == facts_before(old, pre, plugin, j));
            assert(post.flows@[p]@[j] == pre.flows@[p]@[j]);
            assert(new_at(old, post, p, j));
            if reused(old, pre, p, j) {
                let j2 = choose|j2: int| #[trigger] new_at(old, pre, p, j2) && j2 != j && pre.flows@[p]@[j2].seq == pre.flows@[p]@[j].seq;
                assert(new_at(old, post, p, j2));
                assert(post.flows@[p]@[j2] == pre.flows@[p]@[j2]);
            }
        }
        assert forall|b: u64| #[trigger] post.broadcasts@.contains_key(b) && !old.broadcasts@.contains_key(b)
            implies exists|k: int, j: int|
            0 <= k < n && #[trigger] sent[k] is Confirmed && new_at(old, post, p, j)
                && facts_before(old, post, plugin, j) == facts_sent(sent, k)
                && #[trigger] post.flows@[p]@[j].seq == b && post.flows@[p]@[j].route == (Route::Fact {
                from: Some(plugin),
            }) && post.flows@[p]@[j].msg == confirmed_msg(sent[k]) && post.broadcasts@[b].then
                == confirmed_then(sent[k]) by {
            assert(pre.broadcasts@.contains_key(b));
            let (k, j) = choose|k: int, j: int|
                0 <= k < n && #[trigger] sent[k] is Confirmed && new_at(old, pre, p, j)
                    && facts_before(old, pre, plugin, j) == facts_sent(sent, k)
                    && #[trigger] pre.flows@[p]@[j].seq == b && pre.flows@[p]@[j].route == (Route::Fact {
                    from: Some(plugin),
                }) && pre.flows@[p]@[j].msg == confirmed_msg(sent[k]) && pre.broadcasts@[b].then
                    == confirmed_then(sent[k]);
            assert(facts_before(old, post, plugin, j) == facts_before(old, pre, plugin, j));
            assert(post.flows@[p]@[j] == pre.flows@[p]@[j]);
            assert(new_at(old, post, p, j));
        }
    }
}

/// `absorb`'s count of the Facts it has enqueued: as many as the first `n`
/// entries of `sent` send.
pub open(in crate::driver) spec fn counted<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    plugin: PluginId,
    sent: Seq<Sent<M>>,
    n: int,
) -> bool {
    (plugin.0 as int) < old.flows@.len() ==> facts_before(old, new, plugin, new.flows@[plugin.0 as int]@.len() as int)
        == facts_sent(sent, n)
}

/// One Envelope put at the back of `plugin`'s flow, from `pre` to `post`,
/// counts one more Fact from `plugin` if it is one.
pub open(in crate::driver) spec fn counted_step<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    pre: &Driver<E, M, P>,
    post: &Driver<E, M, P>,
    plugin: PluginId,
) -> bool {
    (plugin.0 as int) < old.flows@.len() ==> facts_before(old, post, plugin, post.flows@[plugin.0 as int]@.len() as int)
        == facts_before(old, pre, plugin, pre.flows@[plugin.0 as int]@.len() as int) + (if fact_from(plugin)(
        post.flows@[plugin.0 as int]@.last(),
    ) {
        1int
    } else {
        0int
    })
}

/// `absorb`'s record of the Requests and Cancels it has enqueued: those
/// the first `n` entries of `sent` send, in order.
pub open(in crate::driver) spec fn asked<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    plugin: PluginId,
    sent: Seq<Sent<M>>,
    n: int,
) -> bool {
    (plugin.0 as int) < old.flows@.len() ==> asks_added(old, new, plugin) == asks_sent(plugin, old.routes, sent, n)
}

/// `absorb`'s record of the Facts it has enqueued: those the first `n`
/// entries of `sent` send, with their Messages, in order.
pub open(in crate::driver) spec fn told<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    plugin: PluginId,
    sent: Seq<Sent<M>>,
    n: int,
) -> bool {
    (plugin.0 as int) < old.flows@.len() ==> facts_added(old, new, plugin) == facts_said(sent, n)
}

/// A filter of a sequence with one more element at its back.
pub(in crate::driver) proof fn lemma_filter_push<A>(s: Seq<A>, x: A, pred: spec_fn(A) -> bool)
    ensures
        s.push(x).filter(pred) == if pred(x) {
            s.filter(pred).push(x)
        } else {
            s.filter(pred)
        },
{
    reveal(Seq::filter);
    assert(s.push(x).drop_last() =~= s);
}

/// Entry `n` adds its route, Message and provider to `asks_sent` if it sends a
/// Request or a Cancel.
pub(in crate::driver) proof fn lemma_asks_sent_step<M>(plugin: PluginId, routes: crate::preflight::Routes, sent: Seq<Sent<M>>, n: int)
    requires
        0 <= n < sent.len(),
    ensures
        asks_sent(plugin, routes, sent, n + 1) == if ask_sent()(sent[n]) {
            asks_sent(plugin, routes, sent, n).push(ask_of(plugin, routes)(sent[n]))
        } else {
            asks_sent(plugin, routes, sent, n)
        },
        asks_sent(plugin, routes, sent, 0) == Seq::<(Route, M, Option<PluginId>)>::empty(),
        sent.subrange(0, sent.len() as int) == sent,
{
    assert(sent.subrange(0, n + 1) =~= sent.subrange(0, n).push(sent[n]));
    lemma_filter_push(sent.subrange(0, n), sent[n], ask_sent());
    let f = sent.subrange(0, n).filter(ask_sent());
    assert(f.push(sent[n]).map_values(ask_of(plugin, routes)) =~= f.map_values(ask_of(plugin, routes)).push(ask_of(plugin, routes)(sent[n])));
    assert(sent.subrange(0, 0) =~= Seq::<Sent<M>>::empty());
    assert(sent.subrange(0, sent.len() as int) =~= sent);
    reveal(Seq::filter);
    assert(Seq::<Sent<M>>::empty().filter(ask_sent()).map_values(ask_of(plugin, routes)) =~= Seq::<(Route, M, Option<PluginId>)>::empty());
}

/// One Envelope put at the back of `plugin`'s flow, from `pre` to `post`,
/// adds its route, Message and provider to `asks_added` if it is a Request or Cancel
/// from `plugin`, and its Message to `facts_added` if it is a Fact from
/// `plugin`.
pub(in crate::driver) proof fn lemma_entries_pushed<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    pre: &Driver<E, M, P>,
    post: &Driver<E, M, P>,
    plugin: PluginId,
    env: Envelope<M>,
)
    requires
        flows_extended(old, pre),
        (plugin.0 as int) < pre.flows@.len() ==> post.flows@[plugin.0 as int]@ == pre.flows@[plugin.0 as int]@.push(env),
    ensures
        (plugin.0 as int) < old.flows@.len() ==> asks_added(old, post, plugin) == if ask_from(plugin)(env) {
            asks_added(old, pre, plugin).push(shape()(env))
        } else {
            asks_added(old, pre, plugin)
        },
        (plugin.0 as int) < old.flows@.len() ==> facts_added(old, post, plugin) == if fact_from(plugin)(env) {
            facts_added(old, pre, plugin).push(env.msg)
        } else {
            facts_added(old, pre, plugin)
        },
{
    let p = plugin.0 as int;
    if 0 <= p < old.flows@.len() {
        let l = old.flows@[p]@.len() as int;
        assert(pre.flows@[p]@.len() >= l);
        let a = pre.flows@[p]@.subrange(l, pre.flows@[p]@.len() as int);
        assert(post.flows@[p]@.subrange(l, post.flows@[p]@.len() as int) =~= a.push(env));
        lemma_filter_push(a, env, ask_from(plugin));
        let f = a.filter(ask_from(plugin));
        assert(f.push(env).map_values(shape()) =~= f.map_values(shape()).push(shape()(env)));
        lemma_filter_push(a, env, fact_from(plugin));
        let g = a.filter(fact_from(plugin));
        assert(g.push(env).map_values(msg_of()) =~= g.map_values(msg_of()).push(env.msg));
    }
}

/// Entry `n` counts toward `facts_sent`, and adds its Message to
/// `facts_said`, if it sends a Fact.
pub(in crate::driver) proof fn lemma_facts_sent_step<M>(sent: Seq<Sent<M>>, n: int)
    requires
        0 <= n < sent.len(),
    ensures
        facts_sent(sent, n + 1) == facts_sent(sent, n) + (if fact_sent()(sent[n]) {
            1int
        } else {
            0int
        }),
        facts_sent(sent, 0) == 0,
        facts_said(sent, n + 1) == if fact_sent()(sent[n]) {
            facts_said(sent, n).push(fact_msg()(sent[n]))
        } else {
            facts_said(sent, n)
        },
        facts_said(sent, 0) == Seq::<M>::empty(),
{
    assert(sent.subrange(0, n + 1) =~= sent.subrange(0, n).push(sent[n]));
    sent.subrange(0, n).lemma_filter_len_push(fact_sent(), sent[n]);
    lemma_filter_push(sent.subrange(0, n), sent[n], fact_sent());
    let f = sent.subrange(0, n).filter(fact_sent());
    assert(f.push(sent[n]).map_values(fact_msg()) =~= f.map_values(fact_msg()).push(fact_msg()(sent[n])));
    assert(sent.subrange(0, 0) =~= Seq::<Sent<M>>::empty());
    reveal(Seq::filter);
    assert(Seq::<Sent<M>>::empty().filter(fact_sent()).map_values(fact_msg()) =~= Seq::<M>::empty());
}

/// One instance of `kept_from`.
pub(in crate::driver) proof fn lemma_kept_at<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    f: int,
    i: int,
    j: int,
)
    requires
        kept_from(old, new, f),
        0 <= i < old.flows@.len(),
        0 <= j < old.flows@[i]@.len() - shift(old, f, i),
    ensures
        j < new.flows@[i]@.len(),
        new.flows@[i]@[j] == old.flows@[i]@[j + shift(old, f, i)],
{
    assert(new.flows@[i]@[j] == old.flows@[i]@[j + shift(old, f, i)]);
}

/// Putting an Envelope that carries its provider, if it is a Request, at
/// the back of a flow keeps every queued Request carrying one.
pub(in crate::driver) proof fn lemma_routed_pushed<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    flow: int,
    env: Envelope<M>,
)
    requires
        pushed(old, new, flow, env),
        routed(env),
    ensures
        keeps_routed(old, new),
{
    if requests_routed(old) {
        assert forall|f: int, i: int|
            0 <= f < new.flows@.len() && 0 <= i < new.flows@[f]@.len() implies routed(#[trigger] new.flows@[f]@[i]) by {
            if f != flow {
                assert(new.flows@[f]@ == old.flows@[f]@);
            } else if i < old.flows@[f]@.len() {
                assert(new.flows@[f]@[i] == old.flows@[f]@[i]);
            }
        }
    }
}

/// Taking the front of flow `f` keeps every queued Request carrying its
/// provider, and the Envelope taken carries one too.
pub(in crate::driver) proof fn lemma_routed_popped<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
    f: int,
)
    requires
        popped_at(old, new, f),
    ensures
        keeps_routed(old, new),
        requests_routed(old) ==> routed(old.flows@[f]@[0]),
{
    if requests_routed(old) {
        assert(routed(old.flows@[f]@[0]));
        assert forall|g: int, i: int|
            0 <= g < new.flows@.len() && 0 <= i < new.flows@[g]@.len() implies routed(#[trigger] new.flows@[g]@[i]) by {
            if g != f {
                assert(new.flows@[g]@ == old.flows@[g]@);
            } else {
                assert(new.flows@[g]@[i] == old.flows@[g]@[i + 1]);
            }
        }
    }
}

/// Flows that hold what they held keep every queued Request carrying its
/// provider.
pub(in crate::driver) proof fn lemma_routed_same<E: Ecosystem, M, P>(
    old: &Driver<E, M, P>,
    new: &Driver<E, M, P>,
)
    requires
        flows_same(old, new),
    ensures
        keeps_routed(old, new),
{
    if requests_routed(old) {
        assert forall|g: int, i: int|
            0 <= g < new.flows@.len() && 0 <= i < new.flows@[g]@.len() implies routed(#[trigger] new.flows@[g]@[i]) by {
            assert(new.flows@[g]@ == old.flows@[g]@);
        }
    }
}

} // verus!
