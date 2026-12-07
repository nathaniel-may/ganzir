//! Run timed work with Tokio or exercise the same Logic in seeded simulation.

#![deny(dead_code)]

extern crate alloc;

use alloc::borrow::Cow;
use std::time::Duration;

use ganzir::{
    Adapter, App, HoldKey, Logic, LogicDefinition, Out, Plugins, PreflightReport,
    ShutdownRequested, Started, Stopping, Wiring,
};
use ganzir_ecosystem_sim::{Sim, SimCx, VirtualTime};
use ganzir_ecosystem_tokio::{Tokio, TokioCx};
use ganzir_run::{InstanceId, NoWitness};
use ganzir_signal::SignalOutcome;
use ganzir_signal_sim::SimSignal;
use ganzir_signal_tokio::TokioSignal;
use ganzir_sim::{Recorder, SimConfig, SimRun};
use ganzir_tokio::{TokioConfig, TokioRun};
use tokio::sync::oneshot;

/// Instructions for the work Adapter.
#[derive(Debug)]
enum WorkCommand {
    Work,
    Finish,
}

/// Completion of timed work or confirmation that the Adapter can stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkOutcome {
    Worked,
    Finished,
}

ganzir_macros::outcome!(WorkOutcome);
ganzir_macros::messages! {
    pub enum Msg {
        WorkOutcome(WorkOutcome),
        SignalOutcome(SignalOutcome),
    }
}

struct WorkLogic {
    remaining: u8,
    working: bool,
    stopping: bool,
    hold: Option<HoldKey>,
}

impl WorkLogic {
    fn new() -> Self {
        Self {
            remaining: 3,
            working: false,
            stopping: false,
            hold: None,
        }
    }

    #[allow(
        clippy::trivially_copy_pass_by_ref,
        reason = "Fact and Outcome handlers take &mut self and borrow the Message"
    )]
    fn on_started(&mut self, _: &Started, out: &mut Out<Msg, Self>) {
        self.working = true;
        out.command(WorkCommand::Work);
    }

    #[allow(
        clippy::trivially_copy_pass_by_ref,
        reason = "Fact and Outcome handlers take &mut self and borrow the Message"
    )]
    fn on_stopping(&mut self, _: &Stopping, out: &mut Out<Msg, Self>) {
        self.stopping = true;
        if self.working {
            self.hold = out.hold("finish timed work");
            out.command(WorkCommand::Finish);
        }
    }

    #[allow(
        clippy::trivially_copy_pass_by_ref,
        reason = "Fact and Outcome handlers take &mut self and borrow the Message"
    )]
    fn on_outcome(&mut self, outcome: &WorkOutcome, out: &mut Out<Msg, Self>) {
        match outcome {
            WorkOutcome::Worked => {
                self.working = false;
                self.remaining -= 1;
                if !self.stopping {
                    if self.remaining == 0 {
                        out.send(ShutdownRequested);
                    } else {
                        self.working = true;
                        out.command(WorkCommand::Work);
                    }
                }
            }
            WorkOutcome::Finished => {
                if let Some(hold) = self.hold.take() {
                    out.release(hold);
                }
            }
        }
    }
}

impl LogicDefinition for WorkLogic {
    type Command = WorkCommand;
    type Outcome = WorkOutcome;

    fn name() -> Cow<'static, str> {
        "timed-work".into()
    }
}

impl Logic<Msg> for WorkLogic {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(Self::on_started)
            .on(Self::on_stopping)
            .on(Self::on_outcome);
    }
}

struct TokioWork {
    delay: Duration,
    active: Option<oneshot::Receiver<()>>,
}

impl Adapter for TokioWork {
    type Ecosystem = Tokio;
    type Command = WorkCommand;
    type Outcome = WorkOutcome;

    fn execute(&mut self, command: WorkCommand, cx: &mut TokioCx<WorkOutcome>) {
        let reporter = cx.reporter();
        match command {
            WorkCommand::Work => {
                let delay = self.delay;
                let (finished, active) = oneshot::channel();
                self.active = Some(active);
                cx.spawn(async move {
                    tokio::time::sleep(delay).await;
                    reporter.report(WorkOutcome::Worked);
                    let _ = finished.send(());
                });
            }
            WorkCommand::Finish => {
                if let Some(active) = self.active.take() {
                    cx.spawn(async move {
                        if active.await.is_ok() {
                            reporter.report(WorkOutcome::Finished);
                        }
                    });
                }
            }
        }
    }
}

struct SimWork {
    delay_ms: u64,
    finish_at: VirtualTime,
}

impl Adapter for SimWork {
    type Ecosystem = Sim;
    type Command = WorkCommand;
    type Outcome = WorkOutcome;

    fn execute(&mut self, command: WorkCommand, cx: &mut SimCx<WorkOutcome>) {
        match command {
            WorkCommand::Work => {
                self.finish_at = VirtualTime(cx.now().0.saturating_add(self.delay_ms));
                cx.schedule_at(self.finish_at, WorkOutcome::Worked);
            }
            WorkCommand::Finish => cx.schedule_at(self.finish_at, WorkOutcome::Finished),
        }
    }
}

/// Run the timed-work and signal plugins on Tokio using the given delay and instance id.
///
/// # Errors
///
/// Returns an error if the Tokio runtime cannot start or the App fails Preflight.
pub fn run_tokio(
    instance: InstanceId,
    delay: Duration,
) -> Result<TokioRun, Box<dyn std::error::Error>> {
    let app = App::new()
        .add_plugin((
            WorkLogic::new(),
            TokioWork {
                delay,
                active: None,
            },
        ))
        .add_plugin(ganzir_signal::plugin(TokioSignal));
    let runtime = tokio::runtime::Runtime::new()?;
    Ok(ganzir_tokio::run(
        runtime,
        app,
        TokioConfig::default(),
        &(),
        instance,
        &mut NoWitness,
    )?)
}

/// Build the sim App with a signal scheduled for virtual time 1,000 ms.
///
/// With default simulation settings, this falls during the first work item.
#[must_use]
pub fn sim_app() -> App<Sim, Msg, impl Plugins<Sim, Msg>> {
    App::new()
        .add_plugin((
            WorkLogic::new(),
            SimWork {
                delay_ms: 1_250,
                finish_at: VirtualTime(0),
            },
        ))
        .add_plugin(ganzir_signal::plugin(SimSignal::at(VirtualTime(1_000))))
}

/// Run the example in virtual time and record its deliveries and choices.
///
/// # Errors
///
/// Returns the App's Preflight report if its plugins fail Preflight.
pub fn run_sim(cfg: SimConfig, recorder: &mut Recorder<Msg>) -> Result<SimRun, PreflightReport> {
    ganzir_sim::run(sim_app(), cfg, recorder)
}
