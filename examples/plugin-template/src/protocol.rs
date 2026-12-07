//! Messages and adapter types for requesting work, tracking progress, and stopping it.
//!
//! Application authors can import these types from the crate root.
//! Keep this module dependent on the kernel and macros so another
//! implementation can share the protocol. Enable the `serde` feature to
//! let a log Witness serialize Messages and Commands.

use ganzir::{Reply, RequestId};

/// Requests `steps` steps of work.
///
/// Use the [`RequestId`] returned by `Out::request` to correlate progress and
/// the terminal Answer (design-basis:request-lifecycle#request-correlation).
/// Requests delivered during Stopping receive `Canceled::Stopped` immediately.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct WorkRequested {
    /// The number of steps to run. Zero steps complete without progress.
    pub steps: u32,
}

/// Reports that all steps of a [`WorkRequested`] Request finished.
///
/// The requester receives this Response with the corresponding [`RequestId`].
/// Work stopped before completion ends with a cancellation instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum WorkFinished {
    /// All requested steps finished.
    Succeeded,
}

/// Reports that an open Request completed a step.
///
/// Any plugin can handle this Fact. Keep its payload suitable for Witnesses
/// and other plugins to read (design-basis:plugins-are-trusted).
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct WorkProgress {
    /// Identifies the Request within this instance.
    pub work: RequestId<WorkRequested>,
    /// The number of steps completed so far.
    pub step: u32,
}

/// Tells the adapter to start or stop work for a Request.
///
/// Commands go directly to the adapter. List the adapter's [`WorkOutcome`]
/// in `messages!` so the driver can deliver its Outcomes.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum WorkCommand {
    /// Starts the work and reports progress and completion with the same Reply.
    Start {
        /// The Reply to return in each Outcome for this Request.
        work: Reply<WorkRequested>,
        /// The number of steps to run.
        steps: u32,
    },
    /// Stops open work and confirms it ended with [`WorkOutcome::Stopped`].
    ///
    /// If the work finishes first, report [`WorkOutcome::Completed`].
    Stop {
        /// The Reply that identifies which Request to stop.
        work: Reply<WorkRequested>,
    },
}

/// Reports plain values from the adapter to its own logic through the queue.
///
/// The queue makes the same Outcomes available for replay
/// (design-basis:outcomes-re-enter).
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum WorkOutcome {
    /// Reports one completed step.
    Stepped {
        /// The Reply from [`WorkCommand::Start`].
        work: Reply<WorkRequested>,
        /// The number of steps completed so far.
        step: u32,
    },
    /// Reports that all steps finished.
    Completed {
        /// The Reply from [`WorkCommand::Start`].
        work: Reply<WorkRequested>,
    },
    /// Confirms that the work stopped before it finished.
    Stopped {
        /// The Reply from [`WorkCommand::Stop`].
        work: Reply<WorkRequested>,
    },
}

ganzir_macros::request!(WorkRequested => WorkFinished);
ganzir_macros::fact!(WorkProgress);
ganzir_macros::outcome!(WorkOutcome);
