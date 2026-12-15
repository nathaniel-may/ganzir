//! Connect Tokio adapters and runtimes through the [`Tokio`] Ecosystem.
//!
//! A replacement Tokio runtime can use the same adapters by building a
//! [`TokioHub`]. Adapters report Outcomes through [`TokioCx`], at once or from
//! spawned work. Each Outcome arrives at the Hub with the plugin that owns
//! it. When a [`Driver::step`](ganzir::Driver::step) begins, the runtime hands
//! it the Outcomes that have arrived.
//!
//! The clock is Tokio's monotonic [`Instant`](tokio::time::Instant), and the driver's
//! default settings are [`Tokio`]'s [`DriverDefaults`].
//!
//! The application Message enum must be `Send` so reporters can send wrapped
//! Outcomes from worker threads to the runtime.
//!
//! Work an adapter spawns is `Send + 'static`, because it may run on any of
//! the runtime's worker threads.
//!
//! # Examples
//!
//! Report an Outcome directly when the Command completes synchronously.
//! Move a reporter into spawned work when completion is asynchronous.
//!
//! ```
//! use std::time::Duration;
//!
//! use ganzir::Adapter;
//! use ganzir_ecosystem_tokio::{Tokio, TokioCx};
//!
//! #[derive(Debug, Clone, PartialEq, Eq)]
//! struct Finished;
//! ganzir_macros::outcome!(Finished);
//!
//! struct TokioWork;
//!
//! impl Adapter for TokioWork {
//!     type Ecosystem = Tokio;
//!     type Command = Option<Duration>;
//!     type Outcome = Finished;
//!
//!     fn execute(&mut self, delay: Self::Command, cx: &mut TokioCx<Finished>) {
//!         if let Some(delay) = delay {
//!             let reporter = cx.reporter();
//!             cx.spawn(async move {
//!                 tokio::time::sleep(delay).await;
//!                 reporter.report(Finished);
//!             });
//!         } else {
//!             cx.report(Finished);
//!         }
//!     }
//! }
//!
//! # use std::borrow::Cow;
//! # use ganzir::{App, ExitReason, Logic, LogicDefinition, Out, ShutdownRequested, Started, Wiring};
//! # use ganzir_run::NoWitness;
//! #
//! # ganzir_macros::messages! { enum Msg { Finished(Finished) } }
//! #
//! # struct Work(Option<Duration>);
//! #
//! # impl LogicDefinition for Work {
//! #     type Command = Option<Duration>;
//! #     type Outcome = Finished;
//! #     fn name() -> Cow<'static, str> { "work".into() }
//! # }
//! #
//! # impl Logic<Msg> for Work {
//! #     fn wire(w: &mut Wiring<Self, Msg>) {
//! #         w.on(Self::on_started).on(Self::on_finished);
//! #     }
//! # }
//! #
//! # impl Work {
//! #     fn on_started(&mut self, _: &Started, out: &mut Out<Msg, Self>) {
//! #         out.command(self.0);
//! #     }
//! #
//! #     fn on_finished(&mut self, _: &Finished, out: &mut Out<Msg, Self>) {
//! #         out.send(ShutdownRequested);
//! #     }
//! # }
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! #     use ganzir_run::InstanceId;
//! #     use ganzir_tokio::{MultiThread, TokioConfig};
//! #     for delay in [None, Some(Duration::from_millis(5))] {
//! #         let app = App::builder().add_plugin((Work(delay), TokioWork)).build()?;
//! #         let rt = tokio::runtime::Builder::new_multi_thread().enable_time().build()?;
//! #         let rt = MultiThread::try_from(rt)?;
//! #         let run = ganzir_tokio::run(
//! #             rt, app, TokioConfig::default(), &(), InstanceId::from_seed(0), &mut NoWitness,
//! #         );
//! #         assert_eq!(run.exit, ExitReason::Clean);
//! #     }
//! #     Ok(())
//! # }
//! ```
//!
//! # One allocation per Command
//!
//! This crate is effectful, so unlike the kernel it erases types: a [`TokioCx`]
//! holds a [`Reporter`], whose sink, an `Arc<dyn Fn(O) + Send + Sync>`, puts
//! its adapter's Outcomes into the application's message enum. A new sink is
//! allocated for every Command. This is an accepted cost: the [`Ecosystem::Cx`] an adapter
//! gets is typed only by the adapter's own Outcome `O`, never by the
//! application's enum, so that one adapter serves every application. The
//! `O -> M` injection therefore has to hide behind a type the adapter cannot
//! name.
// design-basis:adapters-keyed-on-ecosystem, design-basis:flows-served-in-turn, design-basis:instance-id
#![forbid(unsafe_code)]
#![warn(missing_docs)]

use std::future::Future;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::Duration;

use ganzir::{Adapter, Contains, Ecosystem, Executes, PluginId};
use ganzir_run::DriverDefaults;
use tokio::runtime::Handle;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tracing::{Instrument, Span, instrument::WithSubscriber};

/// The Ecosystem of adapters written for tokio.
///
/// An adapter for it gets a [`TokioCx`]; a runtime for it holds a
/// [`TokioHub`].
pub enum Tokio {}
impl Ecosystem for Tokio {
    type Cx<O> = TokioCx<O>;
    type Hub<M> = TokioHub<M>;
    type Instant = tokio::time::Instant;
    type Duration = Duration;

    /// Saturates: when `at + d` is too far off to represent, it is the
    /// latest instant that is, to the nanosecond.
    fn after(at: tokio::time::Instant, d: Duration) -> tokio::time::Instant {
        if let Some(t) = at.checked_add(d) {
            return t;
        }
        // Binary search for the longest duration that still fits: `fits`
        // always fits (zero does), and `d` never does.
        let (mut fits, mut too_long) = (Duration::ZERO, d);
        while too_long.saturating_sub(fits) > Duration::from_nanos(1) {
            let mid = fits + too_long.saturating_sub(fits) / 2;
            match at.checked_add(mid) {
                Some(_) => fits = mid,
                None => too_long = mid,
            }
        }
        at.checked_add(fits).unwrap_or(at)
    }
}

impl<M: Send + 'static> Executes<M> for Tokio {
    fn execute<A>(hub: &mut TokioHub<M>, owner: PluginId, adapter: &mut A, cmd: A::Command)
    where
        A: Adapter<Ecosystem = Self>,
        M: Contains<A::Outcome>,
    {
        let tx = hub.tx.clone();
        let mut cx = TokioCx {
            reporter: Reporter {
                // After the runtime has exited nobody is listening, and a
                // late Outcome has nowhere to go: drop it.
                sink: Arc::new(move |o| drop(tx.send((owner, M::inject(o))))),
            },
            handle: hub.handle.clone(),
            span: tracing::trace_span!(target: "ganzir::ecosystem", "adapter", plugin = owner.index() as u64),
        };
        let span = cx.span.clone();
        span.in_scope(|| adapter.execute(cmd, &mut cx));
    }
}

/// Production's defaults: a quantum of 1, no Starting deadline, and a
/// Stopping deadline of 25 s.
///
/// Starting waits as long as Holds remain, though a shutdown request still
/// bounds it by the Stopping deadline. Stopping's 25 s is below
/// Kubernetes' 30 s kill grace period, so cleanup has its chance to finish,
/// or the instance reports which Holds were outstanding, before the
/// orchestrator kills it.
// design-basis:holds-gate-phases#startup-gate
impl DriverDefaults for Tokio {
    const QUANTUM: NonZeroU32 = NonZeroU32::MIN;
    /// No deadline: Starting waits as long as Holds remain.
    const STARTING_DEADLINE_MS: Option<u64> = None;
    /// 25 s, below Kubernetes' 30 s kill grace period.
    const STOPPING_DEADLINE_MS: Option<u64> = Some(25_000);
    fn from_millis(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }
}

/// What a tokio adapter gets for one Command: a way to report its Outcomes
/// `O`, now or later, and the runtime to spawn work on.
///
/// The Command's handling is over when `execute` returns, but anything it
/// spawned keeps running and may keep reporting.
///
/// # Examples
///
/// See the [crate example](crate#examples) for reporting an Outcome from an adapter.
pub struct TokioCx<O> {
    reporter: Reporter<O>,
    handle: Handle,
    span: Span,
}
impl<O> TokioCx<O> {
    /// Reports `o` now. After the runtime has exited it is dropped.
    pub fn report(&self, o: O) {
        self.reporter.report(o);
    }
    /// A handle that reports Outcomes later, from any thread, as many times
    /// as needed: move it into spawned work.
    #[must_use]
    pub fn reporter(&self) -> Reporter<O> {
        self.reporter.clone()
    }
    /// Runs `work` on the runtime's worker threads. Report from it through a
    /// [`reporter`](Self::reporter). The task inherits the adapter span and subscriber.
    pub fn spawn<F>(&self, work: F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        if self.span.is_disabled() {
            drop(self.handle.spawn(work));
        } else {
            drop(
                self.handle
                    .spawn(work.instrument(self.span.clone()).with_current_subscriber()),
            );
        }
    }
    /// The runtime this Command runs on, for anything [`spawn`](Self::spawn)
    /// does not cover (blocking work, timers created up front).
    #[must_use]
    pub fn handle(&self) -> &Handle {
        &self.handle
    }
}

/// Reports one adapter's Outcomes `O` from spawned work. Cloneable and
/// `Send`; see [`TokioCx::reporter`].
pub struct Reporter<O> {
    sink: Arc<dyn Fn(O) + Send + Sync>,
}
impl<O> Reporter<O> {
    /// Reports `o` now. After the runtime has exited it is dropped.
    pub fn report(&self, o: O) {
        (self.sink)(o);
    }
}
impl<O> Clone for Reporter<O> {
    fn clone(&self) -> Self {
        Self {
            sink: Arc::clone(&self.sink),
        }
    }
}

/// The tokio runtime's side of the [`Tokio`] Hub.
///
/// It holds the sending half of the channel every adapter's Outcomes arrive
/// on, each already in the application's enum `M` with the plugin that owns
/// it, and the runtime adapters spawn onto.
pub struct TokioHub<M> {
    tx: UnboundedSender<(PluginId, M)>,
    handle: Handle,
}
impl<M> TokioHub<M> {
    /// A hub whose adapters spawn onto `handle`, and the receiver its
    /// Outcomes arrive on, in the order they were reported.
    #[must_use]
    pub fn new(handle: Handle) -> (Self, UnboundedReceiver<(PluginId, M)>) {
        let (tx, rx) = unbounded_channel();
        (Self { tx, handle }, rx)
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;
    use std::time::Duration;

    use ganzir::Ecosystem;
    use ganzir_run::DriverDefaults;
    use tokio::time::Instant;

    use super::Tokio;

    #[test]
    fn the_default_settings_are_unchanged() {
        let s = Tokio::default_settings();
        assert_eq!(s.quantum, NonZeroU32::MIN);
        assert_eq!(s.starting_deadline, None);
        assert_eq!(s.stopping_deadline, Some(Duration::from_secs(25)));
    }

    #[test]
    fn after_adds_a_duration_that_fits() {
        let at = Instant::now();
        assert_eq!(
            Tokio::after(at, Duration::from_millis(5)),
            at + Duration::from_millis(5)
        );
    }

    #[test]
    fn after_saturates_at_the_latest_instant() {
        let at = Instant::now();
        let latest = Tokio::after(at, Duration::MAX);
        assert!(latest > at);
        assert!(latest.checked_add(Duration::from_nanos(1)).is_none());
    }
}
