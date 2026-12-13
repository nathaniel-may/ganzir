//! Spec tests: proofs that the statements in `lifecycle.rs` reject each
//! bad behavior and admit each intended one. They read only the spec, never
//! kernel code, so they change only when the spec does. A statement that
//! admitted everything (or nothing) would fail one of them.

use vstd::prelude::*;

use super::lifecycle::*;
use crate::adapter::Ecosystem;
use crate::envelope::PluginId;
use crate::lifecycle::{HoldKey, Phase, Started};
use crate::plugin::HoldOp;
use crate::roster::PluginLabel;

verus! {

type Holds = Map<(PluginId, HoldKey), (PluginLabel, &'static str)>;

/// No Holds.
spec fn none() -> Holds {
    Map::empty()
}

/// One Hold: plugin 0's key `k`.
spec fn one(k: u64) -> Holds {
    Map::empty().insert((PluginId(0), HoldKey(k)), arbitrary())
}

/// A state in `phase`, started, with plugin 0's counter at 1.
spec fn state(phase: Phase, holds: Holds, shutdown: bool) -> Lc {
    Lc {
        phase,
        holds,
        next_hold: seq![1u64],
        started: phase != Phase::Building,
        shutdown,
        queue_empty: true,
        commands_pending: false,
        starting_bounded: false,
        stopping_bounded: false,
    }
}

// ---- Rejected -------------------------------------------------------------

/// (1) A running instance never goes back to Starting (design-basis:holds-gate-phases).
proof fn rejects_running_back_to_starting(old: Lc, new: Lc, o: Outcome)
    requires
        old.phase == Phase::Running,
        new.phase == Phase::Starting,
    ensures
        !phase_step(old, new, o),
{
}

/// (1) Nothing leaves Exited (design-basis:holds-gate-phases).
proof fn rejects_leaving_exited(old: Lc, new: Lc, o: Outcome)
    requires
        old.phase == Phase::Exited,
        new.phase != Phase::Exited,
    ensures
        !phase_step(old, new, o),
{
}

/// (1), (2) Starting does not go to Stopping without a shutdown request,
/// even with its Holds released (design-basis:holds-gate-phases#startup-gate).
proof fn rejects_stopping_without_a_request(old: Lc, new: Lc, o: Outcome)
    requires
        old.phase == Phase::Starting,
        new.phase == Phase::Stopping,
        !new.shutdown,
    ensures
        !phase_step(old, new, o),
{
}

/// `phase_inv`: Stopping without a recorded shutdown request is never a
/// reachable state (design-basis:holds-gate-phases).
proof fn rejects_a_stopping_state_without_a_request()
    ensures
        !phase_inv(state(Phase::Stopping, none(), false)),
{
}

/// (1) Running cannot exit cleanly or by a deadline it does not have (design-basis:holds-gate-phases).
proof fn rejects_a_clean_or_deadline_exit_from_running()
    ensures
        !phase_step(state(Phase::Running, none(), false), state(Phase::Exited, none(), false), Outcome::Clean),
        !phase_step(
            state(Phase::Running, none(), false),
            state(Phase::Exited, none(), false),
            Outcome::StartupDeadline,
        ),
{
}

/// (2) Starting does not go to Running while a Hold is placed (design-basis:holds-gate-phases#startup-gate).
proof fn rejects_running_while_starting_holds(o: Outcome)
    ensures
        !starting_gate(state(Phase::Starting, one(0), false), state(Phase::Running, none(), false), o),
{
    assert(one(0).contains_key((PluginId(0), HoldKey(0))));
}

/// (2) A ShutdownRequested does not cut a Starting Hold short: Starting
/// does not go to Stopping while a Hold is placed (design-basis:holds-gate-phases#startup-gate).
proof fn rejects_a_shutdown_cutting_a_starting_hold_short(o: Outcome)
    ensures
        !starting_gate(state(Phase::Starting, one(0), true), state(Phase::Stopping, none(), true), o),
{
    assert(one(0).contains_key((PluginId(0), HoldKey(0))));
}

/// (2) Starting cannot exit by a deadline it does not have (design-basis:holds-gate-phases#startup-gate).
proof fn rejects_a_startup_deadline_exit_without_a_deadline()
    ensures
        !starting_gate(
            state(Phase::Starting, none(), false),
            state(Phase::Exited, none(), false),
            Outcome::StartupDeadline,
        ),
        !starting_gate(
            state(Phase::Starting, none(), false),
            state(Phase::Exited, none(), false),
            Outcome::Clean,
        ),
{
}

/// (3) Stopping does not exit while a Hold is placed and no deadline
/// passed (design-basis:holds-gate-phases#stopping-drain).
proof fn rejects_a_stopping_exit_while_holds()
    ensures
        !stopping_gate(
            state(Phase::Stopping, one(0), true),
            state(Phase::Exited, none(), true),
            Outcome::Clean,
        ),
        // A deadline exit needs Stopping to have a deadline.
        !stopping_gate(
            state(Phase::Stopping, one(0), true),
            state(Phase::Exited, none(), true),
            Outcome::ShutdownDeadline,
        ),
{
    assert(one(0).contains_key((PluginId(0), HoldKey(0))));
}

/// (2) Starting does not end for Running or Stopping while something waits
/// on the queue, even with no Hold placed (design-basis:holds-gate-phases#startup-gate).
proof fn rejects_starting_ending_while_queued(o: Outcome)
    ensures
        !starting_gate(
            Lc { queue_empty: false, ..state(Phase::Starting, none(), false) },
            state(Phase::Running, none(), false),
            o,
        ),
        !starting_gate(
            Lc { queue_empty: false, ..state(Phase::Starting, none(), true) },
            state(Phase::Stopping, none(), true),
            o,
        ),
{
}

/// (2), (3) Neither gated phase ends early while a Command waits for its
/// adapter, even with no Hold and an empty queue (design-basis:holds-gate-phases).
proof fn rejects_gates_ending_while_commands_wait(o: Outcome)
    ensures
        !starting_gate(
            Lc { commands_pending: true, ..state(Phase::Starting, none(), false) },
            state(Phase::Running, none(), false),
            o,
        ),
        !stopping_gate(
            Lc { commands_pending: true, ..state(Phase::Stopping, none(), true) },
            state(Phase::Exited, none(), true),
            Outcome::Clean,
        ),
{
}

/// (3) Stopping does not exit cleanly while something waits on the queue,
/// even with no Hold placed (design-basis:holds-gate-phases#stopping-drain).
proof fn rejects_a_stopping_exit_while_queued()
    ensures
        !stopping_gate(
            Lc { queue_empty: false, ..state(Phase::Stopping, none(), true) },
            state(Phase::Exited, none(), true),
            Outcome::Clean,
        ),
{
}

/// (4) A key below its plugin's counter is never placed again.
proof fn rejects_a_reissued_key()
    ensures
        !keys_fresh(none(), seq![1u64], one(0), seq![1u64]),
{
    assert(one(0).contains_key((PluginId(0), HoldKey(0))));
}

/// (4) Counters never go down.
proof fn rejects_a_counter_going_down()
    ensures
        !keys_fresh(none(), seq![2u64], none(), seq![1u64]),
{
    assert(seq![2u64][0] > seq![1u64][0]);
}

/// (4) Holds exist only in Starting and Stopping.
proof fn rejects_holds_outside_gated_phases()
    ensures
        !holds_inv(Phase::Running, one(0), seq![1u64]),
        !holds_inv(Phase::Building, one(0), seq![1u64]),
{
    assert(one(0).contains_key((PluginId(0), HoldKey(0))));
}

/// (4) A held key is below its plugin's counter.
proof fn rejects_a_held_key_at_its_counter()
    ensures
        !holds_inv(Phase::Starting, one(1), seq![1u64]),
{
    assert(one(1).contains_key((PluginId(0), HoldKey(1))));
}

/// (5) No deadline exit before `now` reaches the phase's deadline, nor in a
/// phase without one (design-basis:holds-gate-phases).
proof fn rejects_a_deadline_exit_before_the_deadline<I: PartialOrd>(now: I, at: I)
    requires
        !super::instant_ge(now, at),
    ensures
        !deadline_reached(state(Phase::Starting, none(), false), Outcome::StartupDeadline, now, Some(at)),
        !deadline_reached(state(Phase::Stopping, none(), true), Outcome::ShutdownDeadline, now, Some(at)),
        !deadline_reached(state(Phase::Stopping, none(), true), Outcome::ShutdownDeadline, now, None),
{
}

/// (5) Running and Building have no deadline; Starting and Stopping have
/// none unless configured (design-basis:holds-gate-phases).
proof fn rejects_a_deadline_where_none_is_configured<E: Ecosystem>(
    began: E::Instant,
    asked: E::Instant,
    d: E::Duration,
)
    ensures
        deadline_of::<E>(Phase::Running, began, Some(d), Some(d), Some(asked)) is None,
        deadline_of::<E>(Phase::Building, began, Some(d), Some(d), Some(asked)) is None,
        deadline_of::<E>(Phase::Starting, began, None, None, Some(asked)) is None,
        deadline_of::<E>(Phase::Starting, began, None, Some(d), None) is None,
        deadline_of::<E>(Phase::Stopping, began, Some(d), None, Some(asked)) is None,
{
}

// ---- Admitted -------------------------------------------------------------

/// (1) Every edge design-basis:holds-gate-phases names is admitted.
/// Admission only: paired with `rejects_running_back_to_starting`.
proof fn admits_the_lifecycle_edges(o: Outcome)
    ensures
        phase_step(state(Phase::Building, none(), false), state(Phase::Starting, none(), false), o),
        phase_step(state(Phase::Starting, none(), false), state(Phase::Running, none(), false), o),
        phase_step(state(Phase::Running, none(), false), state(Phase::Stopping, none(), true), o),
        phase_step(state(Phase::Stopping, none(), true), state(Phase::Exited, none(), true), o),
{
}

/// (1), (2) Starting→Stopping after a shutdown request, once its Holds are
/// released; also in one call through Running (design-basis:holds-gate-phases#startup-gate).
/// Admission only: paired with `rejects_stopping_without_a_request`.
proof fn admits_stopping_after_a_request_once_holds_are_released(o: Outcome)
    ensures
        phase_step(state(Phase::Starting, none(), true), state(Phase::Stopping, none(), true), o),
        starting_gate(state(Phase::Starting, none(), true), state(Phase::Stopping, none(), true), o),
        phase_step(state(Phase::Starting, none(), false), state(Phase::Stopping, none(), true), o),
        phase_inv(state(Phase::Stopping, none(), true)),
{
}

/// (1), (2), (3) A Miswired plugin stops the instance from any phase but
/// Exited, Holds or not.
/// Admission only: paired with `rejects_a_clean_or_deadline_exit_from_running`.
proof fn admits_miswired_exits_from_any_phase()
    ensures
        phase_step(state(Phase::Building, none(), false), state(Phase::Exited, none(), false), Outcome::Miswired),
        phase_step(state(Phase::Starting, one(0), false), state(Phase::Exited, none(), false), Outcome::Miswired),
        starting_gate(state(Phase::Starting, one(0), false), state(Phase::Exited, none(), false), Outcome::Miswired),
        phase_step(state(Phase::Running, none(), false), state(Phase::Exited, none(), false), Outcome::Miswired),
        phase_step(state(Phase::Stopping, one(0), true), state(Phase::Exited, none(), true), Outcome::Miswired),
        stopping_gate(state(Phase::Stopping, one(0), true), state(Phase::Exited, none(), true), Outcome::Miswired),
{
}

/// (2), (3) Past a configured deadline, Starting and Stopping exit with
/// Holds still placed (design-basis:holds-gate-phases).
/// Admission only: paired with `rejects_a_startup_deadline_exit_without_a_deadline`.
proof fn admits_deadline_exits_with_holds_placed()
    ensures
        ({
            let old = Lc { starting_bounded: true, ..state(Phase::Starting, one(0), false) };
            let new = state(Phase::Exited, none(), false);
            phase_step(old, new, Outcome::StartupDeadline) && starting_gate(old, new, Outcome::StartupDeadline)
        }),
        ({
            let old = Lc { stopping_bounded: true, ..state(Phase::Stopping, one(0), true) };
            let new = state(Phase::Exited, none(), true);
            phase_step(old, new, Outcome::ShutdownDeadline) && stopping_gate(old, new, Outcome::ShutdownDeadline)
        }),
{
}

/// (2), (3) A queue that is not empty does not hold back a Miswired or
/// deadline exit.
/// Admission only: paired with `rejects_a_stopping_exit_while_queued`.
proof fn admits_forced_exits_with_a_queue()
    ensures
        stopping_gate(
            Lc { queue_empty: false, ..state(Phase::Stopping, one(0), true) },
            state(Phase::Exited, none(), true),
            Outcome::Miswired,
        ),
        stopping_gate(
            Lc { queue_empty: false, stopping_bounded: true, ..state(Phase::Stopping, none(), true) },
            state(Phase::Exited, none(), true),
            Outcome::ShutdownDeadline,
        ),
        starting_gate(
            Lc { queue_empty: false, starting_bounded: true, ..state(Phase::Starting, none(), false) },
            state(Phase::Exited, none(), false),
            Outcome::StartupDeadline,
        ),
{
}

/// (3) Stopping exits cleanly once its Holds are released and the queue is
/// empty.
/// Admission only: paired with `rejects_a_stopping_exit_while_holds`.
proof fn admits_a_stopping_exit_once_settled()
    ensures
        stopping_gate(state(Phase::Stopping, none(), true), state(Phase::Exited, none(), true), Outcome::Clean),
{
}

/// (2) Starting goes to Running once its Holds are released.
/// Admission only: paired with `rejects_running_while_starting_holds`.
proof fn admits_running_once_starting_settles()
    ensures
        starting_gate(state(Phase::Starting, none(), false), state(Phase::Running, none(), false), Outcome::Idle),
{
}

/// (4) A fresh key at or above the counter is admitted, and held in a gated
/// phase below the new counter.
/// Admission only: paired with `rejects_a_reissued_key`.
proof fn admits_a_fresh_key()
    ensures
        keys_fresh(none(), seq![1u64], one(1), seq![2u64]),
        holds_inv(Phase::Starting, one(1), seq![2u64]),
        holds_inv(Phase::Stopping, one(1), seq![2u64]),
{
    assert forall|p: PluginId, k: HoldKey| #[trigger] one(1).contains_key((p, k)) implies p == PluginId(0) && k == HoldKey(1) by {
        assert(one(1).dom() == set![(PluginId(0), HoldKey(1))]);
    }
}

/// (5) A deadline exit is admitted once `now >=` the phase's deadline.
/// Admission only: paired with `rejects_a_deadline_exit_before_the_deadline`.
proof fn admits_a_deadline_exit_once_reached<I: PartialOrd>(now: I, at: I)
    requires
        super::instant_ge(now, at),
    ensures
        deadline_reached(state(Phase::Starting, none(), false), Outcome::StartupDeadline, now, Some(at)),
        deadline_reached(state(Phase::Stopping, none(), true), Outcome::ShutdownDeadline, now, Some(at)),
{
}

/// (5) Which deadline each phase has (design-basis:holds-gate-phases#startup-gate): Starting's own, counted
/// from when Starting began; without one, Stopping's, counted from the
/// shutdown request; Stopping's, counted from when Stopping began.
/// Admission only: paired with `rejects_a_deadline_where_none_is_configured`.
proof fn admits_the_phases_own_deadline<E: Ecosystem>(
    began: E::Instant,
    asked: E::Instant,
    own: E::Duration,
    stop: E::Duration,
)
    ensures
        deadline_of::<E>(Phase::Starting, began, Some(own), Some(stop), Some(asked)) == Some(
            super::eco_after::<E, E::Instant, E::Duration>(began, own),
        ),
        deadline_of::<E>(Phase::Starting, began, None, Some(stop), Some(asked)) == Some(
            super::eco_after::<E, E::Instant, E::Duration>(asked, stop),
        ),
        deadline_of::<E>(Phase::Stopping, began, Some(own), Some(stop), Some(asked)) == Some(
            super::eco_after::<E, E::Instant, E::Duration>(began, stop),
        ),
{
}

/// (6) The shutdown record does not change without delivering a waiting
/// ShutdownRequested: not when nothing was delivered, not for a Fact that
/// was not one, and not at another `seq` or time than the delivered one
/// (design-basis:holds-gate-phases).
proof fn rejects_a_shutdown_record_without_a_request<I>(now: I, other: I)
    requires
        now != other,
    ensures
        !shutdown_recorded(None, Some((now, 7u64)), now, None, |s: u64| true),
        !shutdown_recorded(None, Some((now, 7u64)), now, Some(7u64), |s: u64| false),
        !shutdown_recorded(None, Some((now, 8u64)), now, Some(7u64), |s: u64| true),
        !shutdown_recorded(None, Some((other, 7u64)), now, Some(7u64), |s: u64| true),
        !shutdown_recorded(Some((other, 3u64)), None, now, Some(7u64), |s: u64| true),
{
}

/// (6) Delivering a waiting ShutdownRequested records it, at the step's
/// `now`, and a record that does not change needs no delivery (design-basis:holds-gate-phases).
/// Admission only: paired with `rejects_a_shutdown_record_without_a_request`.
proof fn admits_a_delivered_request_recorded<I>(now: I, earlier: I)
    ensures
        shutdown_recorded(None, Some((now, 7u64)), now, Some(7u64), |s: u64| s == 7),
        shutdown_recorded(Some((earlier, 3u64)), Some((earlier, 3u64)), now, None, |s: u64| false),
{
}

/// (6), C7: the Started the kernel injects on entering Running never reads
/// as a ShutdownRequested, so delivering it cannot record a request
/// (design-basis:holds-gate-phases#startup-gate). This is all C7 says: nothing about other messages.
proof fn rejects_started_as_a_shutdown_request<M>()
    ensures
        !super::projects_shutdown(super::injected::<M, Started>(Started)),
{
    super::assumptions::axiom_started_is_not_shutdown::<M>();
}

/// (4) `absorb` rejects a batch whose count goes back, whose placed key is
/// outside the keys issued in the delivery, or that places a key twice
/// (design-basis:holds-gate-phases).
proof fn rejects_holds_the_outbox_did_not_issue()
    ensures
        !batch_ok(5, 4, seq![]),
        !batch_ok(5, 7, seq![HoldOp::Place(HoldKey(4), "early")]),
        !batch_ok(5, 7, seq![HoldOp::Place(HoldKey(7), "late")]),
        !batch_ok(5, 7, seq![HoldOp::Place(HoldKey(5), "a"), HoldOp::Place(HoldKey(5), "a again")]),
        !batch_ok(5, 7, seq![HoldOp::Place(HoldKey(6), "b"), HoldOp::Place(HoldKey(5), "a")]),
{
    let back = seq![HoldOp::Place(HoldKey(6), "b"), HoldOp::Place(HoldKey(5), "a")];
    assert(back[0] is Place && back[1] is Place);
    let twice = seq![HoldOp::Place(HoldKey(5), "a"), HoldOp::Place(HoldKey(5), "a again")];
    assert(twice[0] is Place && twice[1] is Place);
    assert(seq![HoldOp::Place(HoldKey(4), "early")][0] is Place);
    assert(seq![HoldOp::Place(HoldKey(7), "late")][0] is Place);
}

/// (4) `absorb` admits the batch an outbox issues: keys from its count up,
/// in order, released or not, and a count that stays put with no Hold.
/// Admission only: paired with `rejects_holds_the_outbox_did_not_issue`.
proof fn admits_holds_the_outbox_issued()
    ensures
        batch_ok(5, 5, seq![]),
        batch_ok(5, 5, seq![HoldOp::Release(HoldKey(2))]),
        batch_ok(
            5,
            7,
            seq![HoldOp::Place(HoldKey(5), "a"), HoldOp::Release(HoldKey(5)), HoldOp::Place(HoldKey(6), "b")],
        ),
{
}

/// (4) Why `absorb` needs no check against the map: with `holds_inv`,
/// every key a plugin holds is below its count, and an accepted batch
/// places keys at or above it, so no placed key is already held.
proof fn an_accepted_batch_never_collides_with_a_held_key(
    phase: Phase,
    holds: Map<(PluginId, HoldKey), (PluginLabel, &'static str)>,
    next_hold: Seq<u64>,
    p: PluginId,
    to: u64,
    ops: Seq<HoldOp>,
    i: int,
)
    requires
        holds_inv(phase, holds, next_hold),
        p.0 < next_hold.len(),
        batch_ok(next_hold[p.0 as int], to, ops),
        0 <= i < ops.len(),
        ops[i] is Place,
    ensures
        !holds.contains_key((p, HoldKey(hold_key(ops[i])))),
{
}

/// (4) Applying a plugin's operations in order: a Place adds its key, a
/// Release takes it away, and the last operation on a key wins.
/// Admission only: paired with `rejects_lost_holds`.
proof fn admits_holds_applied_in_order()
    ensures
        applied_dom(Set::empty(), PluginId(0), seq![HoldOp::Place(HoldKey(1), "a")]).contains(
            (PluginId(0), HoldKey(1)),
        ),
        !applied_dom(
            Set::empty(),
            PluginId(0),
            seq![HoldOp::Place(HoldKey(1), "a"), HoldOp::Release(HoldKey(1))],
        ).contains((PluginId(0), HoldKey(1))),
{
    reveal_with_fuel(applied_first, 3);
}

/// (4) A placed Hold is never dropped, and releasing one plugin's key
/// keeps another plugin's Hold with the same key (design-basis:holds-gate-phases).
proof fn rejects_lost_holds()
    ensures
        applied_dom(Set::empty(), PluginId(0), seq![HoldOp::Place(HoldKey(1), "a")]) != Set::<
            (PluginId, HoldKey),
        >::empty(),
        applied_dom(
            set![(PluginId(1), HoldKey(1))],
            PluginId(0),
            seq![HoldOp::Release(HoldKey(1))],
        ).contains((PluginId(1), HoldKey(1))),
{
    reveal_with_fuel(applied_first, 3);
    assert(applied_dom(Set::empty(), PluginId(0), seq![HoldOp::Place(HoldKey(1), "a")]).contains(
        (PluginId(0), HoldKey(1)),
    ));    assert((PluginId(1), HoldKey(1)) != (PluginId(0), HoldKey(1)));
    assert(set![(PluginId(1), HoldKey(1))].contains((PluginId(1), HoldKey(1))));
}

/// `start` leaves Building for Starting, and only from Building.
proof fn start_only_from_building()
    ensures
        start_step(state(Phase::Building, none(), false), state(Phase::Starting, none(), false), true),
        !start_step(state(Phase::Running, none(), false), state(Phase::Starting, none(), false), true),
{
}

// ---- Progress (7), (8) ----------------------------------------------------

/// A state in `phase` with one Message queued.
spec fn queued(phase: Phase) -> Lc {
    Lc { queue_empty: false, ..state(phase, none(), phase == Phase::Stopping) }
}

/// (7) A step that finds Starting settled once what arrived is queued does
/// not stay in Starting, idling or claiming a delivery (design-basis:holds-gate-phases#startup-gate).
proof fn rejects_staying_in_a_settled_starting()
    ensures
        !settles(state(Phase::Starting, none(), false), state(Phase::Starting, none(), false), Outcome::Idle),
        !settles(state(Phase::Starting, none(), false), state(Phase::Starting, none(), false), Outcome::Delivered),
{
}

/// (7) Nor does it run after a shutdown request, or stop without one.
proof fn rejects_leaving_a_settled_starting_for_the_wrong_phase()
    ensures
        !settles(state(Phase::Starting, none(), true), state(Phase::Running, none(), true), Outcome::Delivered),
        !settles(state(Phase::Starting, none(), false), state(Phase::Stopping, none(), false), Outcome::Delivered),
{
}

/// (7) A step that finds Stopping settled exits Clean, not by idling
/// (design-basis:holds-gate-phases#stopping-drain).
proof fn rejects_idling_in_a_settled_stopping()
    ensures
        !settles(state(Phase::Stopping, none(), true), state(Phase::Stopping, none(), true), Outcome::Idle),
{
}

/// (7) Nor does it end Stopping with some other exit than Clean.
proof fn rejects_a_settled_stopping_exit_that_is_not_clean()
    ensures
        !settles(state(Phase::Stopping, none(), true), state(Phase::Exited, none(), true), Outcome::ShutdownDeadline),
{
}

/// (7) Starting that still holds, a queued Message, or an ungated phase:
/// each is free to stay (design-basis:holds-gate-phases).
proof fn admits_staying_when_the_gate_does_not_hold(o: Outcome)
    ensures
        settles(state(Phase::Starting, one(1), false), state(Phase::Starting, one(1), false), o),
        settles(queued(Phase::Starting), queued(Phase::Starting), o),
        settles(queued(Phase::Stopping), queued(Phase::Stopping), o),
        settles(state(Phase::Running, none(), false), state(Phase::Running, none(), false), Outcome::Idle),
{
}

/// (7) Leaving a settled Starting for Running, or for Stopping after a
/// request, then delivering what entering enqueued; ending Miswired while
/// delivering it; and a Clean exit from a settled Stopping.
proof fn admits_ending_a_settled_phase(o: Outcome)
    ensures
        settles(state(Phase::Starting, none(), false), state(Phase::Running, none(), false), o),
        settles(state(Phase::Starting, none(), true), state(Phase::Stopping, none(), true), o),
        settles(state(Phase::Starting, none(), false), state(Phase::Exited, none(), false), Outcome::Miswired),
        settles(state(Phase::Stopping, none(), true), state(Phase::Exited, none(), true), Outcome::Clean),
{
}

/// (7) A whole step that finds the gate holding, with no deadline due, does
/// not idle in it under the plugin-order scheduler, nor exit Stopping but
/// Clean (design-basis:holds-gate-phases#stopping-drain).
proof fn rejects_a_whole_step_idling_at_a_settled_gate()
    ensures
        !leaves_or_delivers(state(Phase::Starting, none(), false), state(Phase::Starting, none(), false), Outcome::Idle, false, false),
        !leaves_or_delivers(state(Phase::Stopping, none(), true), state(Phase::Stopping, none(), true), Outcome::Idle, false, false),
        !leaves_or_delivers(state(Phase::Stopping, none(), true), state(Phase::Exited, none(), true), Outcome::ShutdownDeadline, false, false),
{
}

/// (7) It may deliver what arrived, idle under an exploring scheduler, or
/// do anything with a deadline due.
proof fn admits_a_whole_step_delivering_at_a_settled_gate(o: Outcome)
    ensures
        leaves_or_delivers(state(Phase::Starting, none(), false), state(Phase::Starting, none(), false), Outcome::Delivered, false, false),
        leaves_or_delivers(state(Phase::Starting, none(), false), state(Phase::Starting, none(), false), Outcome::Idle, false, true),
        leaves_or_delivers(state(Phase::Starting, none(), false), state(Phase::Starting, none(), false), o, true, false),
        leaves_or_delivers(state(Phase::Starting, none(), false), state(Phase::Running, none(), false), o, false, false),
{
}

/// (8) A step that finds a Message waiting does not idle, in any phase that
/// delivers (design-basis:holds-gate-phases, design-basis:flows-served-in-turn).
proof fn rejects_idling_with_a_message_waiting()
    ensures
        !delivers(queued(Phase::Starting), Outcome::Idle, false, false),
        !delivers(queued(Phase::Running), Outcome::Idle, false, false),
        !delivers(queued(Phase::Stopping), Outcome::Idle, false, false),
        !delivers(queued(Phase::Running), Outcome::Clean, false, false),
{
}

/// (8) Delivering, or ending Miswired while delivering; idling with nothing
/// queued, with a deadline due, in Building, or under an exploring scheduler.
proof fn admits_delivering_or_an_excused_idle()
    ensures
        delivers(queued(Phase::Running), Outcome::Delivered, false, false),
        delivers(queued(Phase::Running), Outcome::Miswired, false, false),
        delivers(state(Phase::Running, none(), false), Outcome::Idle, false, false),
        delivers(queued(Phase::Running), Outcome::StartupDeadline, true, false),
        delivers(queued(Phase::Building), Outcome::Idle, false, false),
        delivers(queued(Phase::Running), Outcome::Idle, false, true),
{
}


/// A scheduler cannot halt an instance before it starts.
proof fn rejects_halt_before_start()
    ensures
        !phase_step(state(Phase::Building, none(), false), state(Phase::Exited, none(), false), Outcome::Halted),
{
}

/// The progress obligations reject halts from a non-exploring scheduler
/// when Running has work queued or Stopping is settled.
proof fn rejects_halted_progress_without_exploration()
    ensures
        !delivers(queued(Phase::Running), Outcome::Halted, false, false),
        !leaves_or_delivers(state(Phase::Stopping, none(), true), state(Phase::Exited, none(), true), Outcome::Halted, false, false),
{
}

/// An empty queue leaves the delivery obligation vacuous. The halt
/// obligation still rules out a new Halted exit without exploration.
proof fn rejects_halt_with_an_empty_queue_without_exploration()
    ensures ({
        let old = state(Phase::Running, none(), false);
        let new = state(Phase::Exited, none(), false);
        let outcome = Outcome::Halted;
        phase_step(old, new, outcome)
            && delivers(old, outcome, false, false)
            && !halts_only_exploring(old.phase, outcome, false)
    }),
{
}

/// A later call can report an existing halt with a non-exploring scheduler.
proof fn admits_reporting_an_existing_halt_without_exploration()
    ensures
        halts_only_exploring(Phase::Exited, Outcome::Halted, false),
{
}

/// A scheduler may halt in an active phase even while work remains.
proof fn admits_a_scheduler_halt_with_work_waiting()
    ensures
        halts_only_exploring(Phase::Running, Outcome::Halted, true),
        phase_step(state(Phase::Running, none(), false), state(Phase::Exited, none(), false), Outcome::Halted),
        starting_gate(state(Phase::Starting, one(0), false), state(Phase::Exited, none(), false), Outcome::Halted),
        stopping_gate(state(Phase::Stopping, one(0), true), state(Phase::Exited, none(), true), Outcome::Halted),
        leaves_or_delivers(state(Phase::Stopping, none(), true), state(Phase::Exited, none(), true), Outcome::Halted, false, true),
{
}

// ---- (C2) entries_enqueued ----------------------------------------------------

/// A Request (of message index 7) and a Cancel from plugin 0, one Fact,
/// and one Response.
spec fn outbox() -> Seq<crate::plugin::Sent<u8>> {
    seq![
        crate::plugin::Sent::Request { id: 1, index: 7, msg: 9u8 },
        crate::plugin::Sent::Fact(0u8),
        crate::plugin::Sent::Cancel { id: 1, from: PluginId(0), index: 3, request: "" },
        crate::plugin::Sent::Response { id: 2, from: PluginId(1), request: "", msg: 0u8 },
    ]
}

/// A routing table in which plugin 0's route for the Request of message
/// index 7 leads to plugin 2.
spec fn routes_to_2(routes: crate::preflight::Routes) -> bool {
    super::route(&routes, PluginId(0), 7) == Some(PluginId(2))
}

/// The Request's Envelope, with plugin 0's route's provider, then the
/// Cancel's, with none: what the outbox's Requests and Cancels enqueue, in
/// order.
spec fn asks() -> Seq<(crate::envelope::Route, u8, Option<PluginId>)> {
    seq![
        (crate::envelope::Route::Request { from: PluginId(0), id: 1 }, 9u8, Some(PluginId(2))),
        (
            crate::envelope::Route::Cancel { from: PluginId(0), id: 1 },
            super::injected::<u8, crate::cancel::Cancel>(crate::cancel::Cancel { request: 3 }),
            None,
        ),
    ]
}

/// An outbox's Requests and Cancels are listed in order, each with its own
/// route, id and Message, and the Request with the provider of its sender's
/// route; its Facts are counted apart from them
/// (design-basis:fact-confirmation, design-basis:request-lifecycle).
proof fn admits_each_request_and_cancel_in_order(routes: crate::preflight::Routes)
    requires
        routes_to_2(routes),
    ensures
        super::asks_sent(PluginId(0), routes, outbox(), 4) == asks(),
        super::facts_sent(outbox(), 4) == 1,
{
    reveal_with_fuel(Seq::filter, 5);
    let s = outbox();
    assert(s.subrange(0, 4) =~= s);
    assert(s.drop_last() =~= seq![s[0], s[1], s[2]]);
    assert(seq![s[0], s[1], s[2]].drop_last() =~= seq![s[0], s[1]]);
    assert(seq![s[0], s[1]].drop_last() =~= seq![s[0]]);
    assert(seq![s[0]].drop_last() =~= Seq::<crate::plugin::Sent<u8>>::empty());
    assert(s.filter(super::ask_sent()) =~= seq![s[0], s[2]]);
    assert(s.filter(super::fact_sent()) =~= seq![s[1]]);
    assert(s.filter(super::ask_sent()).map_values(super::ask_of(PluginId(0), routes)) =~= asks());
}

/// A flow that enqueued the Request as a Cancel, or dropped it, does not
/// match the outbox.
proof fn rejects_a_request_enqueued_as_a_cancel_or_dropped(routes: crate::preflight::Routes)
    requires
        routes_to_2(routes),
    ensures
        seq![
            (crate::envelope::Route::Cancel { from: PluginId(0), id: 1 }, 9u8, Some(PluginId(2))),
            (
                crate::envelope::Route::Cancel { from: PluginId(0), id: 1 },
                super::injected::<u8, crate::cancel::Cancel>(crate::cancel::Cancel { request: 3 }),
                None,
            ),
        ] != super::asks_sent(PluginId(0), routes, outbox(), 4),
        seq![
            (
                crate::envelope::Route::Cancel { from: PluginId(0), id: 1 },
                super::injected::<u8, crate::cancel::Cancel>(crate::cancel::Cancel { request: 3 }),
                None,
            ),
        ] != super::asks_sent(PluginId(0), routes, outbox(), 4),
{
    admits_each_request_and_cancel_in_order(routes);
    assert(asks()[0].0 is Request);
    assert(asks().len() == 2);
}

/// Admission that stores another provider with the Request than its
/// sender's route names, or none, does not match the outbox
/// (design-basis:request-lifecycle).
proof fn rejects_a_request_admitted_with_another_provider_or_none(routes: crate::preflight::Routes)
    requires
        routes_to_2(routes),
    ensures
        seq![
            (crate::envelope::Route::Request { from: PluginId(0), id: 1 }, 9u8, Some(PluginId(1))),
            (
                crate::envelope::Route::Cancel { from: PluginId(0), id: 1 },
                super::injected::<u8, crate::cancel::Cancel>(crate::cancel::Cancel { request: 3 }),
                None,
            ),
        ] != super::asks_sent(PluginId(0), routes, outbox(), 4),
        seq![
            (crate::envelope::Route::Request { from: PluginId(0), id: 1 }, 9u8, None),
            (
                crate::envelope::Route::Cancel { from: PluginId(0), id: 1 },
                super::injected::<u8, crate::cancel::Cancel>(crate::cancel::Cancel { request: 3 }),
                None,
            ),
        ] != super::asks_sent(PluginId(0), routes, outbox(), 4),
{
    admits_each_request_and_cancel_in_order(routes);
    assert(asks()[0].2 == Some(PluginId(2)));
}

/// A Request Envelope is delivered to exactly the provider stored with it
/// (design-basis:request-lifecycle).
proof fn admits_delivering_a_request_to_its_stored_provider()
    ensures
        super::request_target(&request_to(Some(PluginId(2))), seq![PluginId(2)]),
{
}

/// Delivering it to another plugin, to its provider and another, or to
/// nobody is rejected.
proof fn rejects_delivering_a_request_elsewhere()
    ensures
        !super::request_target(&request_to(Some(PluginId(2))), seq![PluginId(1)]),
        !super::request_target(&request_to(Some(PluginId(2))), seq![PluginId(2), PluginId(1)]),
        !super::request_target(&request_to(Some(PluginId(2))), Seq::<PluginId>::empty()),
{
    assert(seq![PluginId(2)].len() != seq![PluginId(2), PluginId(1)].len());
    assert(seq![PluginId(2)].len() != Seq::<PluginId>::empty().len());
    assert(seq![PluginId(2)][0] != seq![PluginId(1)][0]);
}

/// A Request may be handed only to the provider stored with it: not to its
/// requester, another plugin, or anyone when it has no provider
/// (design-basis:request-lifecycle).
proof fn rejects_handing_a_request_to_another_plugin()
    ensures
        super::addressed(request_to(Some(PluginId(2))), PluginId(2)),
        !super::addressed(request_to(Some(PluginId(2))), PluginId(0)),
        !super::addressed(request_to(Some(PluginId(2))), PluginId(1)),
        !super::addressed(request_to(None), PluginId(2)),
{
}

/// A Request from plugin 0 carrying `provider`.
spec fn request_to(provider: Option<PluginId>) -> crate::envelope::Envelope<u8> {
    crate::envelope::Envelope {
        seq: 5,
        cause: Some(4),
        route: crate::envelope::Route::Request { from: PluginId(0), id: 1 },
        msg: 9u8,
        provider,
    }
}

/// A queue holding a Request with no provider is rejected by the queue
/// invariant; one whose Request has one is admitted
/// (design-basis:request-lifecycle).
proof fn rejects_a_queued_request_without_a_provider()
    ensures
        !super::routed(request_to(None)),
        super::routed(request_to(Some(PluginId(2)))),
{
}

/// Another plugin's Request, or a Response routed back, is not counted as
/// one this plugin sent.
proof fn rejects_counting_another_plugins_request_or_an_answer()
    ensures
        !super::ask_from(PluginId(0))(crate::envelope::Envelope {
            seq: 5,
            cause: Some(4),
            route: crate::envelope::Route::Request { from: PluginId(1), id: 1 },
            msg: 0u8,
            provider: None,
        }),
        !super::ask_from(PluginId(0))(crate::envelope::Envelope {
            seq: 5,
            cause: Some(4),
            route: crate::envelope::Route::Response { to: PluginId(0), id: 1 },
            msg: 0u8,
            provider: None,
        }),
{
}

/// The plugin's own Request and Cancel are counted.
proof fn admits_counting_its_own_request_and_cancel()
    ensures
        super::ask_from(PluginId(0))(crate::envelope::Envelope {
            seq: 5,
            cause: Some(4),
            route: crate::envelope::Route::Request { from: PluginId(0), id: 1 },
            msg: 0u8,
            provider: None,
        }),
        super::ask_from(PluginId(0))(crate::envelope::Envelope {
            seq: 6,
            cause: Some(4),
            route: crate::envelope::Route::Cancel { from: PluginId(0), id: 1 },
            msg: 0u8,
            provider: None,
        }),
{
}

/// The outbox's Facts are listed by their Messages, in order, plain or sent
/// with `send_then`.
proof fn admits_each_fact_with_its_message()
    ensures
        super::facts_said(outbox(), 4) == seq![0u8],
        super::facts_said(said(), 3) == seq![4u8, 5u8],
{
    reveal_with_fuel(Seq::filter, 5);
    let s = outbox();
    assert(s.subrange(0, 4) =~= s);
    assert(s.drop_last() =~= seq![s[0], s[1], s[2]]);
    assert(seq![s[0], s[1], s[2]].drop_last() =~= seq![s[0], s[1]]);
    assert(seq![s[0], s[1]].drop_last() =~= seq![s[0]]);
    assert(seq![s[0]].drop_last() =~= Seq::<crate::plugin::Sent<u8>>::empty());
    assert(s.filter(super::fact_sent()) =~= seq![s[1]]);
    assert(s.filter(super::fact_sent()).map_values(super::fact_msg()) =~= seq![0u8]);
    let t = said();
    assert(t.subrange(0, 3) =~= t);
    assert(t.drop_last() =~= seq![t[0], t[1]]);
    assert(seq![t[0], t[1]].drop_last() =~= seq![t[0]]);
    assert(seq![t[0]].drop_last() =~= Seq::<crate::plugin::Sent<u8>>::empty());
    assert(t.filter(super::fact_sent()) =~= seq![t[0], t[2]]);
    assert(t.filter(super::fact_sent()).map_values(super::fact_msg()) =~= seq![4u8, 5u8]);
}

/// A plain Fact, a Request, then a Fact sent with `send_then`.
spec fn said() -> Seq<crate::plugin::Sent<u8>> {
    seq![
        crate::plugin::Sent::Fact(4u8),
        crate::plugin::Sent::Request { id: 1, index: 7, msg: 9u8 },
        crate::plugin::Sent::Confirmed { msg: 5u8, then: alloc::boxed::Box::new(6u8) },
    ]
}

/// A flow that enqueued the plain Fact with another value, or dropped it,
/// does not match the outbox, though it holds as many Facts or keeps the
/// `send_then` one (design-basis:fact-confirmation).
proof fn rejects_a_plain_fact_with_another_value_or_dropped()
    ensures
        seq![7u8, 5u8] != super::facts_said(said(), 3),
        seq![5u8] != super::facts_said(said(), 3),
        seq![7u8] != super::facts_said(outbox(), 4),
{
    admits_each_fact_with_its_message();
    assert(seq![7u8, 5u8][0] != seq![4u8, 5u8][0]);
    assert(seq![7u8][0] != seq![0u8][0]);
}

/// A routing table changed since the driver was built is not kept, nor
/// the same shape (design-basis:fact-confirmation).
proof fn rejects_a_changed_routing_table<E: Ecosystem, M, P>(
    old: &crate::driver::Driver<E, M, P>,
    new: &crate::driver::Driver<E, M, P>,
)
    requires
        old.routes.requests@ != new.routes.requests@,
    ensures
        !super::same_routes(old, new),
        !super::same_shape(old, new),
{
}

/// An unchanged one is kept, and with the same declarations and flows it
/// is the same shape.
proof fn admits_an_unchanged_routing_table<E: Ecosystem, M, P>(
    old: &crate::driver::Driver<E, M, P>,
    new: &crate::driver::Driver<E, M, P>,
)
    requires
        old.decls == new.decls,
        old.flows@.len() == new.flows@.len(),
        old.routes == new.routes,
    ensures
        super::same_routes(old, new),
        super::same_shape(old, new),
{
}

} // verus!
