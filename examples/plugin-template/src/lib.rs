//! Runs stepwise work through a plugin that reports progress and supports cancellation.
//!
//! The [protocol] defines the Messages an application lists in `messages!`.
//! [WorkMessages] lets the same logic join any application with those types.
//! [WorkLogic] declares its Command and Outcome in [LogicDefinition] and
//! registers its private handlers in [Logic::wire].
//!
//! A Cancel asks the adapter to stop the work. The requester receives
//! `Canceled::Stopped` when the adapter confirms the stop, or a Response if
//! the work finished first (design-basis:request-lifecycle). During Stopping,
//! the plugin also stops open work under a Hold, rejects new work with
//! `Canceled::Stopped`, and releases its Hold once every open Request has
//! been answered (design-basis:holds-gate-phases#stopping-drain).
//!
//! # Examples
//!
//! Add the [simulation adapter](sim) to an application and check its wiring.
//! The integration tests show requester logic and run the application.
//!
//! ```
//! use ganzir::App;
//! use ganzir_ecosystem_sim::Sim;
//! use ganzir_plugin_template::{WorkFinished, WorkOutcome, WorkProgress, WorkRequested, plugin};
//! use ganzir_plugin_template::sim::SimWork;
//!
//! ganzir_macros::messages! {
//!     enum Msg {
//!         WorkRequested(WorkRequested),
//!         WorkFinished(WorkFinished),
//!         WorkProgress(WorkProgress),
//!         WorkOutcome(WorkOutcome),
//!     }
//! }
//!
//! let app = App::<Sim, Msg, _>::new().add_plugin(plugin(SimWork { step_ms: 10 }));
//! assert!(app.preflight().is_ok());
//! ```

#![no_std]
#![forbid(unsafe_code)]
#![warn(missing_docs)]
#![deny(dead_code)]

extern crate alloc;

pub mod protocol;
pub mod sim;

use alloc::{borrow::Cow, vec::Vec};

use ganzir::{AdapterFor, HoldKey, Logic, LogicDefinition, Out, Reply, Stopping, Wiring};
use ganzir_requests::OpenRequests;

pub use protocol::{WorkCommand, WorkFinished, WorkOutcome, WorkProgress, WorkRequested};

ganzir_macros::uses!(
    /// Requires the Message types an application needs to add this plugin.
    pub trait WorkMessages:
        WorkRequested,
        WorkFinished,
        WorkProgress,
        WorkOutcome
);

/// Pairs fresh work logic with an adapter for the application's Ecosystem.
///
/// The adapter takes [`WorkCommand`] and reports [`WorkOutcome`].
/// Construction performs no I/O. See the [crate example](crate#examples).
pub fn plugin<A: AdapterFor<WorkLogic>>(adapter: A) -> (WorkLogic, A) {
    (WorkLogic::default(), adapter)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WorkState {
    stopping: bool,
}

/// Tracks open work until it finishes or the adapter confirms it has stopped.
///
/// Add it to an application with [`plugin`] and an adapter that implements
/// the [protocol]'s Command and Outcome. The logic performs no I/O
/// (design-basis:pure-logic).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkLogic {
    // Answer tracked Requests through this table so each is removed as it ends.
    open: OpenRequests<WorkRequested, WorkState>,
    stopping: bool,
    cleanup: Option<HoldKey>,
}

impl LogicDefinition for WorkLogic {
    type Command = WorkCommand;
    type Outcome = WorkOutcome;

    fn name() -> Cow<'static, str> {
        "stepwise-work".into()
    }
}

impl<M: WorkMessages> Logic<M> for WorkLogic {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(Self::on_work)
            .on(Self::on_cancel)
            .on(Self::on_outcome)
            .on(Self::on_stopping);
    }
}

impl WorkLogic {
    fn on_work<M: WorkMessages>(
        &mut self,
        request: &WorkRequested,
        reply: Reply<WorkRequested>,
        out: &mut Out<M, Self>,
    ) {
        // Requests already queued can reach this handler during Stopping.
        // Answer immediately, before inserting a Request in the table.
        if self.stopping {
            out.stopped(reply);
            return;
        }

        self.open.insert(reply, WorkState { stopping: false });
        out.command(WorkCommand::Start {
            work: reply,
            steps: request.steps,
        });
    }

    // Wiring this signature lets the provider stop work when the requester
    // sends a Cancel. Without it the kernel answers Detached immediately.
    fn on_cancel<M: WorkMessages>(&mut self, reply: Reply<WorkRequested>, out: &mut Out<M, Self>) {
        self.stop_work(reply, out);
    }

    fn stop_work<M: WorkMessages>(&mut self, reply: Reply<WorkRequested>, out: &mut Out<M, Self>) {
        if let Some((reply, work)) = self.open.get_mut(reply.id())
            && !work.stopping
        {
            work.stopping = true;
            out.command(WorkCommand::Stop { work: reply });
        }
    }

    fn on_outcome<M: WorkMessages>(&mut self, outcome: &WorkOutcome, out: &mut Out<M, Self>) {
        match *outcome {
            WorkOutcome::Stepped { work, step } => {
                if self
                    .open
                    .get(work.id())
                    .is_some_and(|(_, state)| !state.stopping)
                {
                    out.send(WorkProgress {
                        work: work.id(),
                        step,
                    });
                }
            }
            WorkOutcome::Completed { work } => {
                // An adapter can finish before it handles a Stop Command.
                self.open.respond(out, work.id(), WorkFinished::Succeeded);
            }
            WorkOutcome::Stopped { work } => {
                self.open.stopped(out, work.id());
            }
        }

        if self.open.is_empty()
            && let Some(key) = self.cleanup.take()
        {
            out.release(key);
        }
    }

    fn on_stopping<M: WorkMessages>(&mut self, _: &Stopping, out: &mut Out<M, Self>) {
        self.stopping = true;
        if self.open.is_empty() {
            return;
        }

        // A Command only waits for adapter dispatch. The Hold waits for the
        // Outcomes so each requester can hear its own Answer before exit.
        self.cleanup = out.hold("stop open work");
        let replies: Vec<_> = self.open.iter().map(|(reply, _)| reply).collect();
        for reply in replies {
            self.stop_work(reply, out);
        }
    }
}

// Drive handlers through their wiring with the test kit's Seed.
#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic, reason = "tests")]
mod tests {
    use alloc::vec::Vec;

    use ganzir::Canceled;
    use ganzir_test::Seed;

    use super::*;

    ganzir_macros::messages! {
        enum Msg {
            WorkRequested(WorkRequested),
            WorkFinished(WorkFinished),
            WorkProgress(WorkProgress),
            WorkOutcome(WorkOutcome),
        }
    }

    fn start(seed: &mut Seed<Msg>, logic: &mut WorkLogic) -> Reply<WorkRequested> {
        let out = seed
            .deliver(logic, Msg::WorkRequested(WorkRequested { steps: 2 }))
            .expect("wired");
        match *out.commands() {
            [WorkCommand::Start { work, steps: 2 }] => work,
            ref other => panic!("{other:?}"),
        }
    }

    #[test]
    fn work_reports_progress_and_completes() {
        let mut seed = Seed::new();
        let mut logic = WorkLogic::default();
        let work = start(&mut seed, &mut logic);
        let out = seed
            .deliver(
                &mut logic,
                Msg::WorkOutcome(WorkOutcome::Stepped { work, step: 1 }),
            )
            .expect("wired");
        assert_eq!(
            out.sent().collect::<Vec<_>>(),
            [&Msg::WorkProgress(WorkProgress {
                work: work.id(),
                step: 1
            })]
        );
        let out = seed
            .deliver(
                &mut logic,
                Msg::WorkOutcome(WorkOutcome::Completed { work }),
            )
            .expect("wired");
        assert_eq!(
            out.sent().collect::<Vec<_>>(),
            [&Msg::WorkFinished(WorkFinished::Succeeded)]
        );
    }

    #[test]
    fn cancel_stops_open_work_through_the_adapter() {
        let mut seed = Seed::new();
        let mut logic = WorkLogic::default();
        let work = start(&mut seed, &mut logic);
        let out = seed.cancel(&mut logic, work).expect("wired");
        assert_eq!(out.commands(), [WorkCommand::Stop { work }]);
        let out = seed
            .deliver(&mut logic, Msg::WorkOutcome(WorkOutcome::Stopped { work }))
            .expect("wired");
        assert_eq!(
            out.stops::<WorkRequested>().collect::<Vec<_>>(),
            [(work, Canceled::Stopped)]
        );
        assert_eq!(out.sent().count(), 0);
    }

    #[test]
    fn stopping_stops_open_work_items_under_one_hold() {
        let mut seed = Seed::new();
        let mut logic = WorkLogic::default();
        let a = start(&mut seed, &mut logic);
        let b = start(&mut seed, &mut logic);
        let out = seed
            .deliver(&mut logic, Msg::Stopping(Stopping))
            .expect("wired");
        let [(key, _)] = *out.placed().collect::<Vec<_>>().as_slice() else {
            panic!("one Hold");
        };
        assert_eq!(
            out.commands(),
            [WorkCommand::Stop { work: a }, WorkCommand::Stop { work: b }]
        );
        assert_eq!(out.sent().count(), 0);
        // Each Work is reported stopped as its own stop is confirmed, and
        // the Hold goes with the last.
        seed.gated(true);
        let out = seed
            .deliver(
                &mut logic,
                Msg::WorkOutcome(WorkOutcome::Stopped { work: b }),
            )
            .expect("wired");
        assert_eq!(
            out.stops::<WorkRequested>().collect::<Vec<_>>(),
            [(b, Canceled::Stopped)]
        );
        assert_eq!(out.released().count(), 0);
        let out = seed
            .deliver(
                &mut logic,
                Msg::WorkOutcome(WorkOutcome::Stopped { work: a }),
            )
            .expect("wired");
        assert_eq!(
            out.stops::<WorkRequested>().collect::<Vec<_>>(),
            [(a, Canceled::Stopped)]
        );
        assert_eq!(out.released().collect::<Vec<_>>(), [key]);
    }

    #[test]
    fn stopping_without_open_work_skips_the_hold() {
        let mut seed = Seed::new();
        let mut logic = WorkLogic::default();
        let out = seed
            .deliver(&mut logic, Msg::Stopping(Stopping))
            .expect("wired");
        assert_eq!(out.placed().count(), 0);
        assert!(out.commands().is_empty());
    }

    #[test]
    fn a_request_delivered_during_stopping_is_answered_immediately() {
        let mut seed = Seed::new();
        let mut logic = WorkLogic::default();
        seed.deliver(&mut logic, Msg::Stopping(Stopping))
            .expect("wired");
        let out = seed
            .deliver(&mut logic, Msg::WorkRequested(WorkRequested { steps: 2 }))
            .expect("wired");
        assert!(out.commands().is_empty());
        assert_eq!(out.sent().count(), 0);
        let stops: Vec<_> = out.stops::<WorkRequested>().collect();
        assert!(
            matches!(stops.as_slice(), [(_, Canceled::Stopped)]),
            "{stops:?}"
        );
    }
}
