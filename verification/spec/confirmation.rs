//! The Confirmation property (design-basis:fact-confirmation), stated
//! over `Cf`: the broadcasts sent with `send_then` that are not yet
//! confirmed, each with the `seq`s it still waits for, and the reverse index
//! from a tracked Message to its broadcast. Nothing here reads a `Driver`,
//! so `tests.rs` can build states by hand.
//!
//! A broadcast waits for its own Fact until that is delivered, and for each
//! Message the driver enqueued while taking in what that Fact's handlers
//! emitted for it, until that is delivered. Its confirmation is enqueued
//! when the last of them is delivered, and its entry is removed then, so it
//! is enqueued once.

use vstd::prelude::*;

use crate::envelope::PluginId;

verus! {

/// One broadcast waiting to be confirmed.
pub ghost struct Root<M> {
    /// The plugin that sent it, which the confirmation goes back to.
    pub to: PluginId,
    /// The confirmation it named.
    pub then: M,
    /// The `seq`s it still waits for.
    pub waiting: Set<u64>,
}

/// The tracking: the unconfirmed broadcasts by the `seq` of their Fact, and
/// each tracked answer's broadcast by the answer's `seq`.
pub ghost struct Cf<M> {
    pub roots: Map<u64, Root<M>>,
    pub answers: Map<u64, u64>,
}

/// Broadcast `b` waits for the Message `s`.
pub open spec fn waits<M>(c: Cf<M>, b: u64, s: u64) -> bool {
    c.roots.contains_key(b) && c.roots[b].waiting.contains(s)
}

/// Nothing is tracked.
pub open spec fn cleared<M>(c: Cf<M>) -> bool {
    &&& c.roots.dom() == Set::<u64>::empty()
    &&& c.answers.dom() == Set::<u64>::empty()
}

/// (C1) The tracking is coherent: a broadcast still in it waits for
/// something; a Message it waits for, other than its own Fact, is indexed
/// to it; and every indexed Message is one its broadcast waits for, so a
/// Message answers at most one broadcast.
pub open spec fn coherent<M>(c: Cf<M>) -> bool {
    &&& forall|b: u64| #[trigger]
        c.roots.contains_key(b) ==> c.roots[b].waiting != Set::<u64>::empty()
    &&& forall|b: u64, s: u64| #[trigger]
        waits(c, b, s) && s != b ==> c.answers.contains_key(s) && c.answers[s] == b
    &&& forall|s: u64| #[trigger]
        c.answers.contains_key(s) ==> c.answers[s] != s && waits(c, c.answers[s], s)
}

/// Every broadcast in `old` is in `new`, with the same sender and
/// confirmation.
pub open spec fn roots_kept<M>(old: Cf<M>, new: Cf<M>) -> bool {
    forall|b: u64| #[trigger]
        old.roots.contains_key(b) ==> new.roots.contains_key(b) && new.roots[b].to == old.roots[b].to
            && new.roots[b].then == old.roots[b].then
}

/// (C2) What taking in one plugin's emissions does to the tracking, from
/// `old` to `new`, for a delivery of `cause` to `plugin` whose Envelopes
/// got the `seq`s `added` holds for:
///
/// - Nothing tracked stops being tracked, and no broadcast changes its
///   sender or confirmation.
/// - Tracking is added only for a Message of this delivery's, to the
///   broadcast `cause`, or for a new broadcast, which waits for its own
///   Fact alone and goes back to `plugin`.
/// - When `cause` is a broadcast waiting to be confirmed, every Message
///   this delivery enqueued is tracked as its answer, unless it was
///   tracked already (only a `seq` taken again after 2^64 Envelopes is).
pub open spec fn tracked_by<M>(
    old: Cf<M>,
    new: Cf<M>,
    cause: u64,
    plugin: PluginId,
    added: spec_fn(u64) -> bool,
) -> bool {
    &&& roots_kept(old, new)
    &&& forall|b: u64, s: u64| #[trigger] waits(old, b, s) ==> waits(new, b, s)
    &&& forall|b: u64, s: u64| #[trigger]
        waits(new, b, s) && !waits(old, b, s) ==> (b == cause && old.roots.contains_key(cause)
            && added(s)) || (!old.roots.contains_key(b) && s == b)
    &&& forall|b: u64| #[trigger]
        new.roots.contains_key(b) && !old.roots.contains_key(b) ==> new.roots[b].to == plugin
            && new.roots[b].waiting == Set::<u64>::empty().insert(b)
    &&& old.roots.contains_key(cause) ==> forall|s: u64| #[trigger]
        added(s) && s != cause && !old.answers.contains_key(s) ==> waits(new, cause, s)
}

/// (C3) What delivering the Message `s` does to the tracking, from `old` to
/// `new`: `s` stops being tracked and nothing else does; a broadcast leaves
/// exactly when `s` was the last thing it waited for, and only then; and
/// no broadcast is added.
pub open spec fn settles<M>(old: Cf<M>, new: Cf<M>, s: u64) -> bool {
    &&& forall|b: u64| #[trigger]
        new.roots.contains_key(b) ==> old.roots.contains_key(b) && new.roots[b].to == old.roots[b].to
            && new.roots[b].then == old.roots[b].then && new.roots[b].waiting
            == old.roots[b].waiting.remove(s)
    &&& forall|b: u64| #[trigger]
        old.roots.contains_key(b) ==> (new.roots.contains_key(b) <==> old.roots[b].waiting.remove(s)
            != Set::<u64>::empty())
    &&& new.answers == old.answers.remove(s)
}

/// Broadcast `b` was confirmed between `old` and `new`: it left the
/// tracking.
pub open spec fn confirmed<M>(old: Cf<M>, new: Cf<M>, b: u64) -> bool {
    old.roots.contains_key(b) && !new.roots.contains_key(b)
}

/// (C4) Across a call that delivered the Message `delivered`, if any: a
/// tracked Message stops being tracked only if it is the one delivered, or
/// the call exited; no broadcast changes its sender or confirmation; and
/// an exit clears the tracking.
pub open spec fn tracking_step<M>(old: Cf<M>, new: Cf<M>, delivered: Option<u64>, exited: bool) -> bool {
    if exited {
        cleared(new)
    } else {
        &&& forall|b: u64, s: u64| #[trigger]
            waits(old, b, s) && !waits(new, b, s) ==> delivered == Some(s)
        &&& forall|b: u64| #[trigger]
            old.roots.contains_key(b) && new.roots.contains_key(b) ==> new.roots[b].to
                == old.roots[b].to && new.roots[b].then == old.roots[b].then
    }
}

} // verus!
