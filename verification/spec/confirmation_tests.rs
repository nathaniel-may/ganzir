//! Spec tests for `confirmation.rs`: proofs that its statements reject each
//! bad behavior and admit each intended one, in pairs. They read only the
//! spec, never kernel code.

use vstd::prelude::*;

use super::confirmation::*;
use crate::envelope::PluginId;

verus! {

/// Broadcast 1, from plugin 0, waiting for `waiting`, and nothing indexed.
spec fn one_root(waiting: Set<u64>) -> Cf<u8> {
    Cf {
        roots: Map::empty().insert(1u64, Root { to: PluginId(0), then: 7u8, waiting }),
        answers: Map::empty(),
    }
}

/// Broadcast 1 waiting for its own Fact and for its answer 2.
spec fn answered() -> Cf<u8> {
    Cf {
        roots: Map::empty().insert(
            1u64,
            Root { to: PluginId(0), then: 7u8, waiting: set![1u64, 2u64] },
        ),
        answers: Map::empty().insert(2u64, 1u64),
    }
}

/// Nothing tracked.
spec fn nothing() -> Cf<u8> {
    Cf { roots: Map::empty(), answers: Map::empty() }
}

// ---- (C1) coherent ----------------------------------------------------------

/// A broadcast that waits for nothing would never be confirmed; the
/// tracking rejects it (design-basis:fact-confirmation).
proof fn rejects_a_broadcast_waiting_for_nothing()
    ensures
        !coherent(one_root(Set::empty())),
{
    assert(one_root(Set::empty()).roots.contains_key(1u64));
}

/// A broadcast waiting for its own Fact, and one with an indexed answer.
proof fn admits_a_broadcast_waiting_for_its_fact_and_answers()
    ensures
        coherent(one_root(set![1u64])),
        coherent(answered()),
{
    assert(answered().roots[1].waiting.contains(1u64));
    assert(one_root(set![1u64]).roots[1].waiting.contains(1u64));
    assert forall|b: u64, s: u64| #[trigger] waits(answered(), b, s) && s != b implies answered().answers.contains_key(s)
        && answered().answers[s] == b by {
        assert(b == 1 && s == 2);
    }
}

/// An answer the index does not name would never be settled by its
/// delivery (design-basis:fact-confirmation).
proof fn rejects_an_answer_missing_from_the_index()
    ensures
        !coherent(one_root(set![1u64, 2u64])),
{
    assert(waits(one_root(set![1u64, 2u64]), 1, 2));
}

// ---- (C2) tracked_by ---------------------------------------------------------

/// A delivery of broadcast 1 that enqueued seq 2 tracks it.
proof fn admits_tracking_what_the_delivery_enqueued()
    ensures
        tracked_by(one_root(set![1u64]), answered(), 1, PluginId(3), |s: u64| s == 2u64),
{
    let old = one_root(set![1u64]);
    let new = answered();
    assert forall|b: u64, s: u64| #[trigger] waits(new, b, s) && !waits(old, b, s) implies (b == 1u64
        && old.roots.contains_key(1u64) && s == 2u64) || (!old.roots.contains_key(b) && s
        == b) by {
        assert(b == 1 && s == 2);
    }
    assert forall|s: u64| s == 2u64 && s != 1 && !old.answers.contains_key(s) implies #[trigger] waits(
        new,
        1,
        s,
    ) by {
        assert(s == 2);
    }
}

/// A delivery of broadcast 1 that enqueued seq 2 and left it untracked:
/// the confirmation would not wait for it (design-basis:fact-confirmation).
proof fn rejects_leaving_a_delivered_message_untracked()
    ensures
        !tracked_by(one_root(set![1u64]), one_root(set![1u64]), 1, PluginId(3), |s: u64| s == 2u64),
{
    let added = |s: u64| s == 2u64;
    assert(added(2u64));
    assert(!waits(one_root(set![1u64]), 1, 2));
}

/// Tracking a Message this delivery did not enqueue (seq 5, when it enqueued 2)
/// would make the confirmation wait for something unrelated.
proof fn rejects_tracking_a_message_from_elsewhere()
    ensures
        !tracked_by(
            one_root(set![1u64]),
            Cf {
                roots: Map::empty().insert(
                    1u64,
                    Root { to: PluginId(0), then: 7u8, waiting: set![1u64, 5u64] },
                ),
                answers: Map::empty().insert(5u64, 1u64),
            },
            1,
            PluginId(3),
            |s: u64| s == 2u64,
        ),
{
    let new = Cf {
        roots: Map::empty().insert(
            1u64,
            Root { to: PluginId(0), then: 7u8, waiting: set![1u64, 5u64] },
        ),
        answers: Map::empty().insert(5u64, 1u64),
    };
    assert(waits(new, 1, 5));
}

// ---- (C3) settles -----------------------------------------------------------

/// Delivering the last thing broadcast 1 waits for removes it, which is
/// when its confirmation is enqueued.
proof fn admits_confirming_when_the_last_message_is_delivered()
    ensures
        settles(one_root(set![1u64]), nothing(), 1),
        confirmed(one_root(set![1u64]), nothing(), 1),
{
    assert(set![1u64].remove(1) =~= Set::<u64>::empty());
    assert(one_root(set![1u64]).answers.remove(1) =~= Map::<u64, u64>::empty());
}

/// Removing broadcast 1 while its answer 2 is still undelivered would
/// confirm it early (design-basis:fact-confirmation).
proof fn rejects_confirming_before_every_message_is_delivered()
    ensures
        !settles(answered(), Cf { roots: Map::empty(), answers: Map::empty() }, 1),
{
    assert(answered().roots.contains_key(1u64));
    assert(answered().roots[1].waiting.remove(1).contains(2));
    assert(answered().roots[1].waiting.remove(1) != Set::<u64>::empty());
}

/// Keeping broadcast 1 after its last Message is delivered would never
/// confirm it (design-basis:fact-confirmation).
proof fn rejects_keeping_a_broadcast_with_nothing_left()
    ensures
        !settles(one_root(set![1u64]), one_root(Set::empty()), 1),
{
    assert(set![1u64].remove(1) =~= Set::<u64>::empty());
    assert(one_root(Set::empty()).roots.contains_key(1u64));
}

/// Delivering answer 2 leaves broadcast 1 waiting for its own Fact.
proof fn admits_settling_one_answer()
    ensures
        settles(answered(), one_root(set![1u64]), 2),
{
    assert(set![1u64, 2u64].remove(2) =~= set![1u64]);
    assert(answered().answers.remove(2) =~= Map::<u64, u64>::empty());
}

// ---- (C4) tracking_step -----------------------------------------------------

/// A step that delivered seq 3 cannot untrack answer 2
/// (design-basis:fact-confirmation).
proof fn rejects_untracking_an_undelivered_message()
    ensures
        !tracking_step(answered(), one_root(set![1u64]), Some(3), false),
{
    assert(waits(answered(), 1, 2));
}

/// A step that delivered answer 2 untracks it.
proof fn admits_untracking_the_delivered_message()
    ensures
        tracking_step(answered(), one_root(set![1u64]), Some(2), false),
{
}

/// An exit that kept the tracking would leave a broadcast to confirm in an
/// instance that has stopped (design-basis:fact-confirmation).
proof fn rejects_keeping_the_tracking_on_exit()
    ensures
        !tracking_step(answered(), answered(), None, true),
{
    assert(answered().roots.dom().contains(1u64));
}

/// An exit clears the tracking.
proof fn admits_clearing_the_tracking_on_exit()
    ensures
        tracking_step(answered(), nothing(), None, true),
{
    assert(nothing().roots.dom() =~= Set::<u64>::empty());
    assert(nothing().answers.dom() =~= Set::<u64>::empty());
}

} // verus!
