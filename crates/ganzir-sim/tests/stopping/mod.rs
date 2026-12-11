//! The `Stopping` example from the order-independence principle, shared by the integration tests that need
//! an application whose exit depends on plugin order (`plugin_order.rs` here).
//!
//! Also included by `crates/ganzir-test/tests/determinism.rs` via
//! `#[path]`; keep it self-contained (only `ganzir`,
//! `ganzir_macros`, `ganzir_ecosystem_sim` and the sim's public API).
//!
//! The order the two plugins hear `Stopping` in decides which valid answer
//! the client gets, `Stopped` or `Detached`, and so how the application exits.
// design-basis:order-independence, design-basis:request-lifecycle
#![allow(dead_code, reason = "each test crate uses only part of it")]

use alloc::collections::BTreeMap;
use core::convert::Infallible;

use ganzir::{
    Answer, App, AppBuilder, Canceled, ExitReason, HoldKey, Logic, LogicDefinition, Out, Plugins,
    Reply, RequestId, Started, Stopping, Wiring,
};
use ganzir_ecosystem_sim::{Sim, VirtualTime};
use ganzir_sim::SimConfig;

/// Request: a piece of work the worker holds open until it stops.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job;
/// Response to [`Job`]. Never sent: the worker only ever stops a Job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobDone;
ganzir_macros::request!(Job => JobDone);

ganzir_macros::messages! {
    /// The order-dependent example's Messages: a [`Job`] the client asks
    /// for, and its Response.
    pub enum Msg {
        Job(Job),
        JobDone(JobDone),
    }
}

/// Holds every Job open, with no cancel handler. On `Stopping` it reports
/// each one `stopped`, which is valid during Stopping without a Cancel.
///
/// It keeps its own table of the Jobs it has not yet answered, a plain
/// `BTreeMap`, so this fixture needs nothing beyond the kernel, and removes
/// each Job from it as it answers it, so none is answered twice.
#[derive(Default)]
pub struct Worker {
    jobs: BTreeMap<RequestId<Job>, Reply<Job>>,
}
impl LogicDefinition for Worker {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> alloc::borrow::Cow<'static, str> {
        "worker".into()
    }
}
impl Logic<Msg> for Worker {
    fn wire(w: &mut Wiring<Self, Msg>) {
        // No cancel handler: a Cancel absorbed before the stop detaches the
        // Job, and the stop then goes to `Route::Late`.
        w.on(Self::on_job).on(Self::on_stopping);
    }
}
impl Worker {
    fn on_job(&mut self, _: &Job, reply: Reply<Job>, _: &mut Out<Msg, Self>) {
        self.jobs.insert(reply.id(), reply);
    }
    fn on_stopping(&mut self, _: &Stopping, out: &mut Out<Msg, Self>) {
        for job in core::mem::take(&mut self.jobs).into_values() {
            out.stopped(job);
        }
    }
}

/// Asks for one Job once Started. On `Stopping` it holds Stopping and
/// cancels the Job in the same delivery, so whichever of the two plugins
/// hears `Stopping` first decides the Job's one answer.
///
/// It releases its Hold only when it hears the Job `Stopped`, which says
/// the work ended. `Detached` says the work may run on, so it keeps the
/// Hold, and the two answers give two different exits.
pub struct Client {
    job: Option<RequestId<Job>>,
    hold: Option<HoldKey>,
}
impl LogicDefinition for Client {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> alloc::borrow::Cow<'static, str> {
        "client".into()
    }
}
impl Logic<Msg> for Client {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(Self::on_started)
            .on(Self::on_stopping)
            .on(Self::on_done);
    }
}
impl Client {
    /// The label of the Hold the client keeps unless it hears the Job
    /// stopped.
    pub const HOLD: &'static str = "waiting to hear the job stopped";

    fn on_started(&mut self, _: &Started, out: &mut Out<Msg, Self>) {
        self.job = Some(out.request(Job));
    }
    fn on_stopping(&mut self, _: &Stopping, out: &mut Out<Msg, Self>) {
        self.hold = out.hold(Self::HOLD);
        // The race is decided when each emission is absorbed, so it is the
        // handler order of this one Stopping that decides it: cancel here,
        // in the same delivery as the worker's stop.
        if let Some(id) = self.job {
            out.cancel(id);
        }
    }
    fn on_done(&mut self, a: Answer<'_, Job>, _: RequestId<Job>, out: &mut Out<Msg, Self>) {
        self.job = None;
        if let Answer::Canceled(Canceled::Stopped) = a
            && let Some(k) = self.hold.take()
        {
            out.release(k);
        }
    }
}

/// The order-dependent example from the order-independence principle, reused wherever a test needs an
/// application whose exit depends on plugin order: a [`Worker`] then a
/// [`Client`].
///
/// If the worker hears `Stopping` first, its `stopped` is absorbed first,
/// the client hears `Stopped`, and the application exits
/// [`ExitReason::Clean`]. If the client hears it first, its Cancel is
/// absorbed first, the worker has no cancel handler, so the client hears
/// `Detached` and the worker's `stopped` goes to `Route::Late`; the client
/// keeps its Hold, and the application exits
/// [`ExitReason::ShutdownDeadlineExceeded`]. Both answers are valid.
// design-basis:order-independence
pub fn application() -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>> {
    App::builder()
        .add_plugin(Worker::default())
        .add_plugin(Client {
            job: None,
            hold: None,
        })
}

/// The config every run of the example uses: shut down at one second, once
/// the Job is open.
pub fn config(seed: u64) -> SimConfig {
    SimConfig {
        seed,
        shutdown_at: Some(VirtualTime(1_000)),
        ..SimConfig::default()
    }
}

/// Whether `exit` is the exit seen when the client hears `Detached`:
/// Stopping's deadline, with only the client's Hold outstanding.
pub fn detached(exit: &ExitReason) -> bool {
    matches!(exit, ExitReason::ShutdownDeadlineExceeded { outstanding }
        if outstanding
            .iter()
            .map(|h| (h.plugin.name.as_ref(), h.label))
            .eq([("client", Client::HOLD)]))
}
