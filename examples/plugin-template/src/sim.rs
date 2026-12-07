//! Runs the work protocol on the virtual clock without I/O or credentials.
//!
//! To add a production adapter, implement [`Adapter`] for its Ecosystem and
//! report the same Outcomes. Give the adapter what it needs at construction.
//! See the [crate example](crate#examples) for adding this adapter.

use ganzir::Adapter;
use ganzir_ecosystem_sim::{Sim, SimCx, VirtualTime};

use crate::{WorkCommand, WorkOutcome};

/// Schedules one progress Outcome per step and a completion at the final step.
///
/// For zero steps it reports completion immediately. A Stop Command reports
/// a stop immediately. The simulation timeline retains any queued Outcomes for
/// that work, which the logic ignores after answering the Request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SimWork {
    /// The interval between steps in virtual milliseconds.
    pub step_ms: u64,
}

impl Adapter for SimWork {
    type Ecosystem = Sim;
    type Command = WorkCommand;
    type Outcome = WorkOutcome;

    fn execute(&mut self, cmd: WorkCommand, cx: &mut SimCx<WorkOutcome>) {
        match cmd {
            WorkCommand::Start { work, steps } => {
                let start = cx.now().0;
                let mut at = start;
                for step in 1..=steps {
                    at = start.saturating_add(self.step_ms.saturating_mul(u64::from(step)));
                    cx.schedule_at(VirtualTime(at), WorkOutcome::Stepped { work, step });
                }
                cx.schedule_at(VirtualTime(at), WorkOutcome::Completed { work });
            }
            WorkCommand::Stop { work } => cx.submit_now(WorkOutcome::Stopped { work }),
        }
    }
}
