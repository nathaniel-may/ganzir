//! The scheduling choice point: the kernel lists the next steps
//! valid under the ordering level and fair flows, and a [`Scheduler`] picks
//! one or halts the instance.
// design-basis:choice-points
// Vocabulary the trusted declarations in verification/ name (`--no-cheating`).
#![cfg_attr(verus_only, verus::trusted)]

use crate::envelope::PluginId;
#[cfg(verus_only)]
use vstd::prelude::*;

/// One place where more than one valid next step exists, with the options
/// the kernel offers. Option 0 is always what plugin order does.
///
/// The kernel builds one only for a [`Scheduler`] whose
/// [`EXPLORES`](Scheduler::EXPLORES) is `true`, and only with at least two
/// options. A [`Witness`](crate::Witness) hears each option selected through
/// [`chose`](crate::Witness::chose), so a recorded run replays from its choices.
///
/// Exhaustive: a new kind of choice is a breaking change, so a scheduler
/// that matches on it fails to compile rather than mishandle the new kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChoicePoint<'a> {
    /// Which flow delivers the next Message.
    ///
    /// Each option but the last is a flow index: a plugin's flow is its
    /// [`PluginId`]'s index, and the kernel's flow comes after them all.
    /// Each has something waiting and has delivered fewer than the quantum
    /// this round. They are listed in rotation order from the flow whose
    /// turn it is.
    // design-basis:flows-served-in-turn
    Flow {
        /// The current round, counted from 0 at start.
        round: u64,
        /// The flows that may deliver next.
        eligible: &'a [usize],
        /// Whether the round may end here, because every flow owed a turn
        /// in it has had one. Then option `eligible.len()`, the last, begins
        /// the next round instead of delivering. (A round also ends by
        /// itself, with no choice, when no flow from the turn to the last
        /// is eligible and it may end, as plugin order's does.)
        new_round: bool,
    },
    /// Which of a Fact's handlers that have not yet seen it sees it next.
    Recipient {
        /// The Fact's [`seq`](crate::Envelope::seq).
        seq: u64,
        /// The handlers still to see it, in plugin order while every pick
        /// so far for this Fact was option 0.
        remaining: &'a [PluginId],
    },
    /// Which plugin's adapter takes its oldest waiting Command next. Each
    /// plugin's Commands keep the order its logic gave them.
    Command {
        /// The plugins with a Command waiting, in plugin order while every
        /// pick so far in this [`execute`](crate::Driver::execute) was
        /// option 0.
        pending: &'a [PluginId],
    },
}

// Checked in full: verified code, not vocabulary.
#[cfg_attr(verus_only, verus::untrusted)]
impl ChoicePoint<'_> {
    /// How many options this choice point has.
    #[cfg_attr(verus_only, verus_verify)]
    #[must_use]
    pub fn len(&self) -> usize {
        match self {
            Self::Flow {
                eligible,
                new_round,
                ..
            } => eligible.len().saturating_add(usize::from(*new_round)),
            Self::Recipient { remaining, .. } => remaining.len(),
            Self::Command { pending } => pending.len(),
        }
    }

    /// Whether it has no options. Never true of a point the kernel offers.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// What a [`Scheduler`] does at a [`ChoicePoint`].
///
/// Exhaustive. A new variant must be handled by the kernel and is a breaking
/// change for code that matches every variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    /// The option at this index. An out-of-range index selects option zero.
    Index(usize),
    /// Stop the instance before this choice has any effect.
    Halt,
}

/// Picks an option or halts at each [`ChoicePoint`], a generic parameter of
/// [`Driver::step`](crate::Driver::step) and
/// [`Driver::execute`](crate::Driver::execute).
///
/// Every offered option preserves sender order and fair delivery.
/// When a round may end, selecting the
/// last option starts the next round instead of delivering a Message.
/// The kernel asks only when at least two options are available. Returning
/// [`Pick::Halt`] at any choice point exits with [`ExitReason::Halted`](crate::ExitReason::Halted)
/// without reporting that choice to the Witness.
// design-basis:choice-points, design-basis:fair-delivery
pub trait Scheduler {
    /// Whether this scheduler ever picks anything but option 0, or halts.
    ///
    /// When `false`, the driver uses plugin order and skips choice points.
    /// It never calls [`choose`](Self::choose) or
    /// [`Witness::chose`](crate::Witness::chose), so this scheduler cannot halt.
    const EXPLORES: bool = true;

    /// Selects an option at `point` or halts the instance.
    fn choose(&mut self, point: &ChoicePoint<'_>) -> Pick;
}

/// The scheduler that always picks option 0, plugin order: production's
/// scheduler, which explores nothing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PluginOrder;

impl Scheduler for PluginOrder {
    const EXPLORES: bool = false;

    fn choose(&mut self, _: &ChoicePoint<'_>) -> Pick {
        Pick::Index(0)
    }
}

impl<S: Scheduler + ?Sized> Scheduler for &mut S {
    const EXPLORES: bool = S::EXPLORES;

    fn choose(&mut self, point: &ChoicePoint<'_>) -> Pick {
        (**self).choose(point)
    }
}
