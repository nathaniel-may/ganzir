//! Run timed work with cancelable Requests on Tokio or in seeded simulation.
//!
//! The batch requests one item at a time. The timed-work provider publishes
//! each completed item as a Fact and holds Stopping while its Adapter drains.

#![deny(dead_code)]
#![allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "Fact, Request and Outcome handlers borrow the Message"
)]

use std::{borrow::Cow, convert::Infallible, time::Duration};

use ganzir::{
    Adapter, Answer, App, HoldKey, Logic, LogicDefinition, Out, Plugins, PreflightReport, Reply,
    RequestId, ShutdownRequested, Started, Stopping, Wiring,
};
use ganzir_ecosystem_sim::{Sim, SimCx, VirtualTime};
use ganzir_ecosystem_tokio::{Tokio, TokioCx};
use ganzir_requests::OpenRequests;
use ganzir_run::{InstanceId, NoWitness};
use ganzir_signal::SignalOutcome;
use ganzir_signal_sim::SimSignal;
use ganzir_signal_tokio::TokioSignal;
use ganzir_sim::{Recorder, SimConfig, SimRun};
use ganzir_tokio::{TokioConfig, TokioRun};

/// Publish a numbered item after a delay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Work {
    item: u8,
}

/// The requested item completed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkDone;

/// A numbered item completed and is visible to the rest of the application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress {
    /// The item that completed.
    pub item: u8,
}

/// The Adapter finished waiting for this item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ready(pub RequestId<Work>);

ganzir_macros::request!(Work => WorkDone);
ganzir_macros::fact!(Progress);
ganzir_macros::outcome!(Ready);
ganzir_macros::messages! {
    pub enum Msg {
        Work(Work),
        WorkDone(WorkDone),
        Progress(Progress),
        Ready(Ready),
        SignalOutcome(SignalOutcome),
    }
}

struct Batch {
    next_item: u8,
    stopping: bool,
}

impl LogicDefinition for Batch {
    type Command = Infallible;
    type Outcome = Infallible;

    fn name() -> Cow<'static, str> {
        "work-batch".into()
    }
}

impl Logic<Msg> for Batch {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(Self::on_started)
            .on(Self::on_answer)
            .on(Self::on_stopping);
    }
}

impl Batch {
    fn on_started(&mut self, _: &Started, out: &mut Out<Msg, Self>) {
        let trial = out.request(Work { item: 0 });
        out.cancel(trial);
    }

    fn on_answer(
        &mut self,
        answer: Answer<'_, Work>,
        _: RequestId<Work>,
        out: &mut Out<Msg, Self>,
    ) {
        if self.stopping {
            return;
        }

        // The trial may already have completed when the provider sees its Cancel.
        if self.next_item > 3 || (self.next_item != 1 && matches!(answer, Answer::Canceled(_))) {
            out.send(ShutdownRequested);
        } else {
            let _ = out.request(Work {
                item: self.next_item,
            });
            self.next_item += 1;
        }
    }

    fn on_stopping(&mut self, _: &Stopping, _: &mut Out<Msg, Self>) {
        self.stopping = true;
    }
}

#[derive(Default)]
struct TimedWork {
    // A canceled item stays open until the Adapter reports Ready. None withdraws publication.
    open: OpenRequests<Work, Option<u8>>,
    stopping: bool,
    hold: Option<HoldKey>,
}

impl LogicDefinition for TimedWork {
    type Command = RequestId<Work>;
    type Outcome = Ready;

    fn name() -> Cow<'static, str> {
        "timed-work".into()
    }
}

impl Logic<Msg> for TimedWork {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(Self::on_work)
            .on(Self::on_cancel)
            .on(Self::on_ready)
            .on(Self::on_stopping);
    }
}

impl TimedWork {
    fn on_work(&mut self, work: &Work, reply: Reply<Work>, out: &mut Out<Msg, Self>) {
        self.open.insert(reply, Some(work.item));
        if self.stopping {
            self.open.stopped(out, reply.id());
        } else {
            out.command(reply.id());
        }
    }

    fn on_cancel(&mut self, reply: Reply<Work>, _: &mut Out<Msg, Self>) {
        if let Some((_, item)) = self.open.get_mut(reply.id()) {
            *item = None;
        }
    }

    fn on_ready(&mut self, ready: &Ready, out: &mut Out<Msg, Self>) {
        let id = ready.0;
        let Some((_, &item)) = self.open.get(id) else {
            return;
        };

        match item {
            Some(item) if !self.stopping => {
                self.open.respond(out, id, WorkDone);
                out.send(Progress { item });
            }
            _ => {
                self.open.stopped(out, id);
            }
        }

        if self.open.is_empty()
            && let Some(hold) = self.hold.take()
        {
            out.release(hold);
        }
    }

    fn on_stopping(&mut self, _: &Stopping, out: &mut Out<Msg, Self>) {
        self.stopping = true;
        if !self.open.is_empty() {
            self.hold = out.hold("drain timed work");
        }
    }
}

struct TokioWork(Duration);

impl Adapter for TokioWork {
    type Ecosystem = Tokio;
    type Command = RequestId<Work>;
    type Outcome = Ready;

    fn execute(&mut self, id: RequestId<Work>, cx: &mut TokioCx<Ready>) {
        let delay = self.0;
        let reporter = cx.reporter();
        cx.spawn(async move {
            tokio::time::sleep(delay).await;
            reporter.report(Ready(id));
        });
    }
}

struct SimWork;

impl Adapter for SimWork {
    type Ecosystem = Sim;
    type Command = RequestId<Work>;
    type Outcome = Ready;

    fn execute(&mut self, id: RequestId<Work>, cx: &mut SimCx<Ready>) {
        cx.schedule_at(VirtualTime(cx.now().0.saturating_add(1_250)), Ready(id));
    }
}

fn batch() -> Batch {
    Batch {
        next_item: 1,
        stopping: false,
    }
}

/// Run the timed-work batch on Tokio, with Ctrl+C initiating Stopping.
///
/// # Errors
///
/// Returns an error if Tokio cannot start or the App fails Preflight.
///
/// # Panics
///
/// Panics when called from inside an async Tokio runtime because this call
/// blocks on the run.
pub fn run_tokio(
    instance: InstanceId,
    delay: Duration,
) -> Result<TokioRun, Box<dyn std::error::Error>> {
    let app = App::new()
        .add_plugin(batch())
        .add_plugin((TimedWork::default(), TokioWork(delay)))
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

/// Build the simulation App with a signal during the second regular item.
#[must_use]
pub fn sim_app() -> App<Sim, Msg, impl Plugins<Sim, Msg>> {
    App::new()
        .add_plugin(batch())
        .add_plugin((TimedWork::default(), SimWork))
        .add_plugin(ganzir_signal::plugin(SimSignal::at(VirtualTime(2_750))))
}

/// Run the example in virtual time and record its deliveries and choices.
///
/// # Errors
///
/// Returns the App's Preflight report if its plugins fail Preflight.
pub fn run_sim(cfg: SimConfig, recorder: &mut Recorder<Msg>) -> Result<SimRun, PreflightReport> {
    ganzir_sim::run(sim_app(), cfg, recorder)
}

#[cfg(test)]
mod tokio_test;
