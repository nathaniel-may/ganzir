//! Release a revision only when a check passed for that exact revision.
//!
//! The rule lives in the release gate's Logic, [`decide`], and its sim
//! Adapter stands in for a check service. A Witness sees every Command, so
//! a test reads the decision from a [`Recorder`]'s records instead of
//! reaching into the plugin.

#![deny(dead_code)]

extern crate alloc;

use alloc::borrow::Cow;

use ganzir::{
    Adapter, App, AppBuilder, Logic, LogicDefinition, Out, Plugins, PreflightReport,
    ShutdownRequested, Started, Wiring,
};
use ganzir_ecosystem_sim::{Sim, SimCx};
use ganzir_sim::{Recorder, SimConfig, SimRun};

/// A source revision, such as a commit id.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Revision(pub &'static str);

/// What the check service reported, and for which revision.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum CheckReport {
    /// The check passed for this revision.
    Passed(Revision),
    /// The check failed for this revision.
    Failed(Revision),
}

/// Why the gate refused to release the candidate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The check passed, but for another revision.
    Stale {
        /// The revision the check ran on.
        checked: Revision,
    },
    /// The check failed.
    Failed,
}

/// Instructions the release gate's Logic gives its Adapter. A Witness sees
/// each one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReleaseCommand {
    /// Read the latest check report.
    ReadCheck,
    /// Release this revision.
    Release(Revision),
    /// Do not release the candidate.
    Refuse(Refusal),
}

/// What the release gate's Adapter reports back to its Logic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReleaseOutcome {
    /// The latest check report.
    CheckRead(CheckReport),
    /// The release or refusal was carried out.
    Done,
}

ganzir_macros::outcome!(ReleaseOutcome);
ganzir_macros::messages! {
    pub enum Msg {
        ReleaseOutcome(ReleaseOutcome),
    }
}

/// The rule: release the candidate only on a passing check for that exact
/// revision.
#[must_use]
pub fn decide(candidate: &Revision, report: &CheckReport) -> ReleaseCommand {
    match report {
        CheckReport::Passed(checked) if checked == candidate => {
            ReleaseCommand::Release(candidate.clone())
        }
        CheckReport::Passed(checked) => ReleaseCommand::Refuse(Refusal::Stale {
            checked: checked.clone(),
        }),
        CheckReport::Failed(_) => ReleaseCommand::Refuse(Refusal::Failed),
    }
}

/// The release gate's Logic, to compose with an Adapter of your own.
pub struct ReleaseGate {
    candidate: Revision,
}

impl ReleaseGate {
    /// A gate that decides on `candidate`.
    #[must_use]
    pub fn new(candidate: Revision) -> Self {
        Self { candidate }
    }

    #[allow(
        clippy::trivially_copy_pass_by_ref,
        reason = "Fact and Outcome handlers take &mut self and borrow the Message"
    )]
    fn on_started(&mut self, _: &Started, out: &mut Out<Msg, Self>) {
        out.command(ReleaseCommand::ReadCheck);
    }

    fn on_outcome(&mut self, outcome: &ReleaseOutcome, out: &mut Out<Msg, Self>) {
        match outcome {
            ReleaseOutcome::CheckRead(report) => out.command(decide(&self.candidate, report)),
            ReleaseOutcome::Done => out.send(ShutdownRequested),
        }
    }
}

impl LogicDefinition for ReleaseGate {
    type Command = ReleaseCommand;
    type Outcome = ReleaseOutcome;

    fn name() -> Cow<'static, str> {
        "release-gate".into()
    }
}

impl Logic<Msg> for ReleaseGate {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(Self::on_started).on(Self::on_outcome);
    }
}

/// A simulated check service that always reports the same check.
struct SimCheckService {
    report: CheckReport,
}

impl Adapter for SimCheckService {
    type Ecosystem = Sim;
    type Command = ReleaseCommand;
    type Outcome = ReleaseOutcome;

    fn execute(&mut self, command: ReleaseCommand, cx: &mut SimCx<ReleaseOutcome>) {
        match command {
            ReleaseCommand::ReadCheck => {
                cx.submit_now(ReleaseOutcome::CheckRead(self.report.clone()));
            }
            ReleaseCommand::Release(_) | ReleaseCommand::Refuse(_) => {
                cx.submit_now(ReleaseOutcome::Done);
            }
        }
    }
}

/// Compose the simulated application that decides on `candidate` from `report`.
pub fn sim_app(
    candidate: Revision,
    report: CheckReport,
) -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>> {
    App::builder().add_plugin((ReleaseGate::new(candidate), SimCheckService { report }))
}

/// Run the release gate in virtual time and record what it did.
///
/// # Errors
///
/// Returns the Preflight report if the plugins don't fit together.
pub fn run_sim(
    candidate: Revision,
    report: CheckReport,
    cfg: SimConfig,
    recorder: &mut Recorder<Msg>,
) -> Result<SimRun, PreflightReport> {
    let app = sim_app(candidate, report).build()?;
    Ok(ganzir_sim::run(app, cfg, recorder))
}
