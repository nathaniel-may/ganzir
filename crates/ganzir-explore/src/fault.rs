//! The faults, and the plan of one run.

use alloc::vec::Vec;

use ganzir_ecosystem_sim::VirtualDuration;

/// The longer time the power is off, unless
/// [`Settings::back_within`](crate::Settings::back_within) lowers it: 3,652
/// days, which is ten years.
///
/// A program sees a time off only through the times it compares with, such as
/// the end of a lease or of a login. Nothing changes beyond the largest of
/// them, so one time off that is longer than all of them covers every one
/// that has run out meanwhile.
pub const TEN_YEARS: VirtualDuration = VirtualDuration(3_652 * DAY_MS);

pub(crate) const DAY_MS: u64 = 24 * 60 * 60 * 1_000;

/// The count of a late Outcome that is as late as it can be.
pub(crate) const FAR_END: u64 = u64::MAX;

/// Something that goes wrong in a run, without the application being at fault.
///
/// `#[non_exhaustive]`: a later release may add a variant, so a `match` on it
/// needs a `_` arm.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum Fault {
    /// The power goes after a Command was carried out, before its Outcome
    /// arrives, and a fresh instance starts once the power is back.
    PowerLoss {
        /// How long the power is off.
        off: VirtualDuration,
    },
    /// An Outcome that is due waits until the virtual clock has moved
    /// `clock_moves` more times and the work of that moment is done. Every
    /// later Outcome of the same adapter waits behind it.
    ///
    /// If nothing else is left to do before that, the clock moves on by
    /// [`TEN_YEARS`], and the Outcome comes through then. With
    /// [`Settings::time_does_not_matter`](crate::Settings::time_does_not_matter)
    /// it comes through without that move.
    ///
    /// If the application works on instead, the Outcome comes through once it
    /// has waited for more than a tenth of
    /// [`Settings::max_steps`](crate::Settings::max_steps). The
    /// [`Coverage`](crate::Coverage) says so.
    ///
    /// All that holds while its instance runs. If the instance ends first, the
    /// Outcome is dropped and never arrives.
    LateOutcome {
        /// How many moves of the clock it waits for, from 1.
        ///
        /// The largest count is 20, or two more than the clock moves in the run
        /// without a fault if that is more. Beyond it there is only
        /// [`u64::MAX`]: the Outcome is as late as it can be, and comes through
        /// only when nothing else is left to do, or after the tenth of the
        /// steps. In a run with another fault it waits for at most the largest
        /// count while something else is scheduled, because every such run
        /// would take that many steps again.
        clock_moves: u64,
    },
    /// The operator stops the instance, and a fresh one starts after it.
    Stop,
    /// A second instance works on the same world while this one stands still.
    SecondInstance {
        /// After how many Commands the second instance loses its power, from
        /// 1. With `None` it works to its end.
        commands: Option<u64>,
    },
}

impl Fault {
    /// How much of [`Settings::faults`](crate::Settings::faults) it uses up.
    ///
    /// One, or two for a fault with a counter above 1. So one fault for a
    /// test doesn't cost the square of the run's length. An Outcome that is as
    /// late as it can be weighs one, because that is one run and not a count.
    #[must_use]
    pub fn weight(&self) -> u32 {
        match self {
            Self::LateOutcome {
                clock_moves: FAR_END,
            } => 1,
            Self::LateOutcome { clock_moves: n } | Self::SecondInstance { commands: Some(n) }
                if *n > 1 =>
            {
                2
            }
            _ => 1,
        }
    }

    /// Its place among the kinds, in the order they are tried.
    pub(crate) fn kind(&self) -> Kind {
        match self {
            Self::PowerLoss { .. } => Kind::Power,
            Self::LateOutcome { .. } => Kind::Late,
            Self::Stop => Kind::Stop,
            Self::SecondInstance { .. } => Kind::Second,
        }
    }
}

/// The kinds of fault, in the order they are tried at one place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Kind {
    Power,
    Late,
    Stop,
    Second,
}

/// A [`Fault`] and the place in the run where it happens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PlannedFault {
    /// The place, counted from 0 over everything in the run where a fault
    /// can happen.
    ///
    /// The same number means the same place only for the same application,
    /// the same earlier faults and the same release.
    pub place: u64,
    /// What happens there.
    pub fault: Fault,
}

/// The plan of one run: everything that tells it from the test's other runs.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Plan {
    /// Which order of Ganzir's own choices the run uses, from 0: the seed
    /// for its choice points.
    pub order: u64,
    /// The faults, in the order they happen.
    pub faults: Vec<PlannedFault>,
}

impl Plan {
    /// The sum of its faults' [weights](Fault::weight).
    #[must_use]
    pub fn weight(&self) -> u32 {
        self.faults
            .iter()
            .fold(0, |sum, f| sum.saturating_add(f.fault.weight()))
    }
}
