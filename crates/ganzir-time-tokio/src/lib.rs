//! Read the wall clock and run the time plugin's timers on Tokio.
//!
//! Choose [`TokioTime`] for an instance using real time. For virtual time
//! in simulation, use `ganzir-time-sim`. [`When::After`] measures a delay
//! from when the adapter runs the Command.
//!
//! # Examples
//!
//! Request a timer from a [`Started`](ganzir::Started) handler and send
//! [`ShutdownRequested`](ganzir::ShutdownRequested) when its answer arrives.
//! Enable `ganzir-run`'s `random` feature for `InstanceId::random`.
//!
//! ```
//! # use std::{borrow::Cow, convert::Infallible};
//! # use ganzir::LogicDefinition;
//! use ganzir::{Answer, App, ExitReason, Logic, Out, RequestId, ShutdownRequested, Started, Wiring};
//! use ganzir_run::{InstanceId, NoWitness};
//! use ganzir_time::{TimeIs, TimeOutcome, TimerFired, TimerRequested, When};
//! use ganzir_time_tokio::TokioTime;
//! use ganzir_tokio::{MultiThread, TokioConfig};
//!
//! ganzir_macros::messages! {
//!     enum Msg {
//!         TimeIs(TimeIs),
//!         TimerRequested(TimerRequested),
//!         TimerFired(TimerFired),
//!         TimeOutcome(TimeOutcome),
//!     }
//! }
//!
//! struct Alarm;
//! # impl LogicDefinition for Alarm {
//! #     type Command = Infallible;
//! #     type Outcome = Infallible;
//! #     fn name() -> Cow<'static, str> { "alarm".into() }
//! # }
//!
//! impl Logic<Msg> for Alarm {
//!     fn wire(w: &mut Wiring<Self, Msg>) {
//!         w.on(Self::on_started).on(Self::on_timer);
//!     }
//! }
//!
//! impl Alarm {
//!     fn on_started(&mut self, _: &Started, out: &mut Out<Msg, Self>) {
//!         let _ = out.request(TimerRequested { when: When::After(5) });
//!     }
//!
//!     fn on_timer(
//!         &mut self,
//!         answer: Answer<'_, TimerRequested>,
//!         _: RequestId<TimerRequested>,
//!         out: &mut Out<Msg, Self>,
//!     ) {
//!         assert!(matches!(answer, Answer::Response(_)));
//!         out.send(ShutdownRequested);
//!     }
//! }
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let app = App::builder()
//!     .add_plugin(ganzir_time::plugin(TokioTime::default()))
//!     .add_plugin(Alarm)
//!     .build()?;
//! let runtime = tokio::runtime::Builder::new_multi_thread().enable_time().build()?;
//! let runtime = MultiThread::try_from(runtime)?;
//! let run = ganzir_tokio::run(
//!     runtime, app, TokioConfig::default(), &(), InstanceId::random()?, &mut NoWitness,
//! );
//! assert_eq!(run.exit, ExitReason::Clean);
//! # Ok(())
//! # }
//! ```
#![forbid(unsafe_code)]
#![warn(missing_docs)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ganzir::{Adapter, Reply, RequestId};
use ganzir_ecosystem_tokio::{Tokio, TokioCx};
use ganzir_time::{Instant, TimeCommand, TimeOutcome, TimerRequested, When};
use tokio::task::AbortHandle;

/// The time plugin's tokio adapter: reads the wall clock, in milliseconds
/// since the UNIX epoch, and fires each timer from its own spawned task.
///
/// Inert to construct: it needs no runtime until a Command runs, so an
/// application using it passes Preflight in a plain `#[test]`. A timer whose
/// time has passed fires at once, and its
/// [`TimerFired::now`](ganzir_time::TimerFired::now) says when it fired.
/// A clock set before the epoch reads as 0.
///
/// It keeps a table of the timers it is running, so that
/// [`TimeCommand::Settle`] can fire the due ones and drop the rest.
///
/// # Examples
///
/// See the [crate example](crate#examples) for running a short timer on Tokio.
// design-basis:ganzir-time/time-contract
#[derive(Debug, Default)]
pub struct TokioTime {
    running: Arc<Mutex<Running>>,
}

/// The timers a [`TokioTime`] is running, by the id of the Request each
/// answers. Every method is called with the table's lock held.
#[derive(Debug, Default)]
struct Running {
    timers: BTreeMap<RequestId<TimerRequested>, Timer>,
}

/// One running timer.
#[derive(Debug)]
struct Timer {
    wake: Wake,
    reply: Reply<TimerRequested>,
    task: AbortHandle,
}

impl Running {
    /// Adds `timer`, under the id of the Request it answers.
    fn start(&mut self, timer: Timer) {
        self.timers.insert(timer.reply.id(), timer);
    }

    /// Removes the timer `id` once it has fired, returning its reply to
    /// report, or `None` if `Settle` already took it.
    fn finish(&mut self, id: RequestId<TimerRequested>) -> Option<Reply<TimerRequested>> {
        self.timers.remove(&id).map(|timer| timer.reply)
    }

    /// Empties the table, aborting every timer's task, and returns the
    /// replies of those due at `wall` and `monotonic`, in id order.
    fn settle(
        &mut self,
        wall: Instant,
        monotonic: tokio::time::Instant,
    ) -> Vec<Reply<TimerRequested>> {
        let mut due = Vec::new();
        for timer in std::mem::take(&mut self.timers).into_values() {
            timer.task.abort();
            if timer.wake.is_due(wall, monotonic) {
                due.push(timer.reply);
            }
        }
        due
    }
}

fn lock(running: &Mutex<Running>) -> MutexGuard<'_, Running> {
    // A task that panicked while holding the lock left the table whole.
    running.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now() -> Instant {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    Instant(u64::try_from(ms).unwrap_or(u64::MAX))
}

/// How long from `now` until `at`, or `None` once `at` has arrived.
fn until(at: Instant, now: Instant) -> Option<Duration> {
    (now < at).then(|| Duration::from_millis(at.0 - now.0))
}

/// When a timer fires, resolved while its Command runs.
#[derive(Debug, Clone, Copy)]
enum Wake {
    /// When the wall clock reads this instant.
    Clock(Instant),
    /// When tokio's monotonic clock reaches this instant; `None` if it is
    /// past the end of that clock.
    Monotonic(Option<tokio::time::Instant>),
}

impl Wake {
    /// Resolves `when`. Called while the Command runs: `When::After` counts
    /// from here, not from when the spawned task is first polled, which on a
    /// busy runtime can be much later.
    fn resolve(when: When) -> Self {
        match when {
            When::At(at) => Self::Clock(at),
            When::After(ms) => {
                Self::Monotonic(tokio::time::Instant::now().checked_add(Duration::from_millis(ms)))
            }
        }
    }

    /// Waits until the timer is due.
    async fn arrive(self) {
        match self {
            // Measured on the wall clock, which can be set back while
            // asleep: sleep again until it reads `at`, so the timer never
            // fires early.
            Self::Clock(at) => {
                while let Some(wait) = until(at, now()) {
                    tokio::time::sleep(wait).await;
                }
            }
            // tokio caps a single sleep (about 30 years), so sleep again
            // until the monotonic target arrives; one past the end of
            // tokio's clock never does.
            Self::Monotonic(Some(target)) => {
                while tokio::time::Instant::now() < target {
                    tokio::time::sleep_until(target).await;
                }
            }
            Self::Monotonic(None) => std::future::pending().await,
        }
    }

    /// Whether the timer is due: its instant has passed on the clock it is
    /// measured on.
    fn is_due(self, wall: Instant, monotonic: tokio::time::Instant) -> bool {
        match self {
            Self::Clock(at) => until(at, wall).is_none(),
            Self::Monotonic(Some(target)) => monotonic >= target,
            Self::Monotonic(None) => false,
        }
    }
}

impl TokioTime {
    /// Runs `Sleep`: spawns a task that reports `reply` once `when` arrives,
    /// unless `Settle` takes the timer first.
    fn sleep(&self, when: When, reply: Reply<TimerRequested>, cx: &TokioCx<TimeOutcome>) {
        let wake = Wake::resolve(when);
        let id = reply.id();
        let reporter = cx.reporter();
        let running = Arc::clone(&self.running);
        // Held from before the spawn until the entry is in the table, so a
        // task already due cannot look for its entry before it exists.
        let mut table = lock(&self.running);
        let task = cx.handle().spawn(async move {
            wake.arrive().await;
            // Reported under the lock, so `Settle` cannot report it too, nor
            // report `Settled` between taking it here and reporting it.
            let mut table = lock(&running);
            if let Some(reply) = table.finish(id) {
                reporter.report(TimeOutcome::Elapsed { now: now(), reply });
            }
        });
        table.start(Timer {
            wake,
            reply,
            task: task.abort_handle(),
        });
    }

    /// Runs `Settle`: reports every due timer `Elapsed` at one wall-clock
    /// reading, drops the rest, then reports `Settled`.
    fn settle(&self, cx: &TokioCx<TimeOutcome>) {
        // Every report below happens under the lock, so each timer is
        // reported at most once, and every due `Elapsed` comes before
        // `Settled`.
        let mut table = lock(&self.running);
        let (wall, monotonic) = (now(), tokio::time::Instant::now());
        for reply in table.settle(wall, monotonic) {
            cx.report(TimeOutcome::Elapsed { now: wall, reply });
        }
        cx.report(TimeOutcome::Settled);
        drop(table);
    }
}

impl Adapter for TokioTime {
    type Ecosystem = Tokio;
    type Command = TimeCommand;
    type Outcome = TimeOutcome;

    fn execute(&mut self, cmd: TimeCommand, cx: &mut TokioCx<TimeOutcome>) {
        match cmd {
            TimeCommand::ReadClock => cx.report(TimeOutcome::ClockRead { now: now() }),
            TimeCommand::Sleep { when, reply } => self.sleep(when, reply, cx),
            TimeCommand::Settle => self.settle(cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stopping_reports_every_due_timer_before_settled() {
        use ganzir::{
            Answer, App, ChoicePoint, Envelope, ExitReason, Logic, LogicDefinition, Out, PluginId,
            ShutdownRequested, Start, Started, Wiring, Witness,
        };
        use ganzir_run::{InstanceId, RunStart, RunWitness};
        use ganzir_time::{TimeIs, TimerFired};
        use std::{borrow::Cow, convert::Infallible, fmt::Debug};

        ganzir_macros::messages! {
            enum Msg {
                TimeIs(TimeIs),
                TimerRequested(TimerRequested),
                TimerFired(TimerFired),
                TimeOutcome(TimeOutcome),
            }
        }

        struct Alarms;
        impl LogicDefinition for Alarms {
            type Command = Infallible;
            type Outcome = Infallible;
            fn name() -> Cow<'static, str> {
                "alarms".into()
            }
        }
        impl Logic<Msg> for Alarms {
            fn wire(w: &mut Wiring<Self, Msg>) {
                w.on(|_: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
                    for at in [0, u64::MAX, 0] {
                        let _ = out.request(TimerRequested {
                            when: When::At(Instant(at)),
                        });
                    }
                    out.send(ShutdownRequested);
                })
                .on(
                    |_: &mut Self,
                     _: Answer<'_, TimerRequested>,
                     _: RequestId<TimerRequested>,
                     _: &mut Out<Msg, Self>| {},
                );
            }
        }

        #[derive(Default)]
        struct Outcomes(Vec<TimeOutcome>);
        impl Witness<Msg> for Outcomes {
            fn started(&mut self, _: &Start<'_>) {}
            fn commanded<C: Debug>(&mut self, _: PluginId, _: &C) {}
            fn chose(&mut self, _: &ChoicePoint<'_>, _: usize) {}
            fn delivered(&mut self, envelope: &Envelope<Msg>) {
                if let Msg::TimeOutcome(outcome) = &envelope.msg {
                    self.0.push(outcome.clone());
                }
            }
        }
        impl RunWitness<Msg> for Outcomes {
            fn run_started(&mut self, _: &RunStart<'_>) {}
        }

        let mut outcomes = Outcomes::default();
        // Keep timer tasks queued so only Settle can report the due timers.
        let (release_worker, worker_start) = std::sync::mpsc::channel::<()>();
        let worker_start = std::sync::Mutex::new(worker_start);
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .on_thread_start(move || {
                // Bound the wait so a panic in the run cannot hang shutdown.
                let _ = worker_start
                    .lock()
                    .expect("worker start lock")
                    .recv_timeout(Duration::from_secs(10));
            })
            .enable_time()
            .build()
            .expect("runtime");
        let Ok(rt) = ganzir_tokio::MultiThread::try_from(rt) else {
            panic!("expected a multi-thread Tokio runtime");
        };
        let app = App::builder()
            .add_plugin(ganzir_time::plugin(TokioTime::default()))
            .add_plugin(Alarms)
            .build()
            .expect("preflight");
        let run = ganzir_tokio::run(
            rt,
            app,
            ganzir_tokio::TokioConfig::default(),
            &(),
            InstanceId::from_seed(0),
            &mut outcomes,
        );
        drop(release_worker);
        assert_eq!(run.exit, ExitReason::Clean);
        let [
            TimeOutcome::ClockRead { .. },
            TimeOutcome::Elapsed {
                now: first_now,
                reply: first,
            },
            TimeOutcome::Elapsed {
                now: second_now,
                reply: second,
            },
            TimeOutcome::Settled,
        ] = outcomes.0.as_slice()
        else {
            panic!("unexpected Outcomes: {:?}", outcomes.0)
        };
        assert_eq!((first.id().as_u64(), second.id().as_u64()), (0, 2));
        assert_eq!(first_now, second_now);
    }

    #[test]
    fn a_timer_waits_until_the_clock_reads_its_instant() {
        assert_eq!(
            until(Instant(100), Instant(40)),
            Some(Duration::from_millis(60))
        );
        // The clock was set back while asleep: wait again.
        assert_eq!(
            until(Instant(100), Instant(10)),
            Some(Duration::from_millis(90))
        );
        assert_eq!(until(Instant(100), Instant(100)), None);
        assert_eq!(until(Instant(100), Instant(500)), None);
    }

    #[test]
    fn a_timer_task_waits_for_its_clock() {
        use std::future::Future;
        use std::pin::pin;
        use std::task::{Context, Waker};

        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .expect("runtime");
        let _entered = runtime.enter();
        let now = tokio::time::Instant::now();
        let later = now + Duration::from_secs(60);
        let mut cx = Context::from_waker(Waker::noop());

        for wake in [
            Wake::Clock(Instant(u64::MAX)),
            Wake::Monotonic(Some(later)),
            Wake::Monotonic(None),
        ] {
            assert!(pin!(wake.arrive()).poll(&mut cx).is_pending(), "{wake:?}");
        }
        for wake in [Wake::Clock(Instant(0)), Wake::Monotonic(Some(now))] {
            assert!(pin!(wake.arrive()).poll(&mut cx).is_ready(), "{wake:?}");
        }
    }

    #[test]
    fn a_timer_is_due_once_its_instant_has_passed_on_its_own_clock() {
        let mono = tokio::time::Instant::now();
        assert!(Wake::Clock(Instant(100)).is_due(Instant(100), mono));
        assert!(!Wake::Clock(Instant(100)).is_due(Instant(99), mono));
        assert!(Wake::Monotonic(Some(mono)).is_due(Instant(0), mono));
        let later = mono.checked_add(Duration::from_secs(60));
        assert!(!Wake::Monotonic(later).is_due(Instant(u64::MAX), mono));
        assert!(!Wake::Monotonic(None).is_due(Instant(u64::MAX), mono));
    }
}
