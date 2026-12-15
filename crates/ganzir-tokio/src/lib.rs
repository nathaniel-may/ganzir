//! A multi-threaded tokio runtime: the driver delivers one Message at a
//! time on the calling thread, and adapters run their work concurrently on
//! tokio's worker threads.
//!
//! [`run`] drives an [`App`] for the [`Tokio`] Ecosystem until it exits, on
//! a tokio runtime the caller builds. Its [`TokioConfig`] holds the driver's
//! settings: how long Starting and Stopping may take, and the quantum.
//! Everything else an application needs arrives as Messages, from plugins such as
//! `ganzir-time` and `ganzir-signal` with their tokio adapters.
//!
//! An application's `main` makes the instance id, normally with
//! `InstanceId::random()?` (`ganzir-run`'s `random` feature), hands it to any plugin that wants it, and passes it
//! to [`run`] with the config it loaded. `run` gives both, with the
//! settings it resolved, to its [`RunWitness`] before the first delivery.
//!
//! # Examples
//!
//! The time and signal plugins with their tokio adapters. Ctrl+C or SIGTERM
//! stops the instance cleanly; here a plugin asks for a timer and stops it
//! instead:
//!
//! ```
//! use core::convert::Infallible;
//! use ganzir::{
//!     Answer, App, ExitReason, Logic, LogicDefinition, Out, RequestId, ShutdownRequested,
//!     Started, Wiring,
//! };
//! use ganzir_run::{InstanceId, NoWitness};
//! use ganzir_tokio::{MultiThread, TokioConfig, run};
//! use ganzir_signal::SignalOutcome;
//! use ganzir_signal_tokio::TokioSignal;
//! use ganzir_time::{TimeIs, TimeOutcome, TimerFired, TimerRequested, When};
//! use ganzir_time_tokio::TokioTime;
//!
//! ganzir_macros::messages! {
//!     pub enum Msg {
//!         TimeIs(TimeIs),
//!         TimerRequested(TimerRequested),
//!         TimerFired(TimerFired),
//!         TimeOutcome(TimeOutcome),
//!         SignalOutcome(SignalOutcome),
//!     }
//! }
//!
//! /// Stops the instance 10 ms after it starts running.
//! pub struct Brief;
//! impl LogicDefinition for Brief {
//!     type Command = Infallible;
//!     type Outcome = Infallible;
//!     fn name() -> std::borrow::Cow<'static, str> {
//!         "brief".into()
//!     }
//! }
//! impl Logic<Msg> for Brief {
//!     fn wire(w: &mut Wiring<Self, Msg>) {
//!         w.on(|_: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
//!             let _ = out.request(TimerRequested { when: When::After(10) });
//!         })
//!         .on(
//!             |_: &mut Self,
//!              _: Answer<'_, TimerRequested>,
//!              _: RequestId<TimerRequested>,
//!              out: &mut Out<Msg, Self>| {
//!                 out.send(ShutdownRequested)
//!             },
//!         );
//!     }
//! }
//!
//! fn main() -> Result<(), Box<dyn core::error::Error>> {
//!     let app = App::builder()
//!         .add_plugin(ganzir_time::plugin(TokioTime::default()))
//!         .add_plugin(ganzir_signal::plugin(TokioSignal))
//!         .add_plugin(Brief)
//!         .build()?;
//!     // `main` makes the id once, and would pass it to any plugin that
//!     // wants it too.
//!     let instance = InstanceId::random()?;
//!     let rt = MultiThread::try_from(tokio::runtime::Runtime::new()?)?;
//!     // No config loaded (`&()`), and no Witness.
//!     let result = run(rt, app, TokioConfig::default(), &(), instance, &mut NoWitness);
//!     assert_eq!(result.exit, ExitReason::Clean, "{result}");
//!     Ok(())
//! }
//! ```
//!
//! The application Message enum must be `Send`. Reporters can send any
//! Outcome wrapped in that enum from a worker thread. A Fact containing
//! `Rc<str>` causes a compile error at `App::builder()`.
//!
//! ```compile_fail,E0277
//! use std::rc::Rc;
//! use ganzir::App;
//! use ganzir_ecosystem_tokio::Tokio;
//! use ganzir_signal::SignalOutcome;
//!
//! #[derive(Debug, Clone, PartialEq, Eq)]
//! struct LocalFact(Rc<str>);
//! ganzir_macros::fact!(LocalFact);
//! ganzir_macros::messages! {
//!     enum LocalMsg {
//!         LocalFact(LocalFact),
//!         SignalOutcome(SignalOutcome),
//!     }
//! }
//!
//! let _ = App::<Tokio, LocalMsg>::builder();
//! ```
//!
//! # Copying this runtime
//!
//! This runtime is deliberately a thin shell over
//! [`Driver`](ganzir::Driver), and copying it into an application's own
//! repository to change it is a supported path. Copy `src/lib.rs`, depend
//! on `ganzir`, `ganzir-run`, `ganzir-ecosystem-tokio` and `tokio`, and change whatever
//! policy you need: how Commands are batched, how long deadlines are, what
//! is logged.
//!
//! Two things make a copy safe and keep it useful:
//!
//! - The guarantees plugins depend on (Request routing, the ordering level,
//!   Lifecycle order, Holds, fair delivery and deadlines) live in the
//!   driver, not here, so a copy cannot break them by changing this loop.
//! - A copy still runs `App<Tokio, ..>` for the
//!   [`ganzir_ecosystem_tokio::Tokio`] Ecosystem, so every tokio adapter,
//!   first-party (`ganzir-time-tokio`, `ganzir-signal-tokio`) or not,
//!   still fits it. Adapters are keyed on the Ecosystem, never on a runtime
//!   type; a copy that declared its own Ecosystem would lose
//!   them all.
//!
//! Use [`start_run`] to start the driver and report startup to the Witness.
//!
//! The loop has two duties left, and the driver's API makes both hard to
//! miss. It passes each step the current time and every Outcome that had
//! arrived when the step began, and only those. When the driver is idle,
//! it waits until the driver's `wake_at` or until an Outcome arrives,
//! whichever comes first.
// design-basis:instance-id, design-basis:admission, design-basis:flows-served-in-turn, design-basis:adapters-keyed-on-ecosystem
#![forbid(unsafe_code)]
#![warn(missing_docs)]

use std::fmt;
use std::iter;
use std::time::Duration;

use ganzir::{App, DriverSettings, ExitReason, Messages, PluginOrder, Plugins, Progress};
use ganzir_ecosystem_tokio::{Tokio, TokioHub};
use ganzir_run::{DriverDefaults, InstanceId, RunWitness, passed_deadline, start_run};
use tokio::runtime::{Runtime, RuntimeFlavor};
use tokio::time::Instant;

/// Bootstrap config for a tokio instance: the driver's settings.
///
/// [`run`] gives it to its Witness as
/// [`RunStart::runtime`](ganzir_run::RunStart::runtime), not as `main`'s
/// config.
///
/// Its default is the [`Tokio`] Ecosystem's
/// [`DriverDefaults::default_settings`]: no Starting deadline, a
/// 25 s Stopping deadline and a quantum of 1.
///
/// Exhaustive, so it is built with a struct literal that ends
/// `..TokioConfig::default()`; a field added later is a breaking change.
// design-basis:instance-id
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TokioConfig {
    /// The settings used by the driver and reported to the Witness.
    pub driver: DriverSettings<Tokio>,
}
impl Default for TokioConfig {
    fn default() -> Self {
        Self {
            driver: Tokio::default_settings(),
        }
    }
}

/// How a tokio instance ended.
///
/// Its [`Display`](fmt::Display) is the [`ExitReason`]'s sentence plus what
/// only the runtime knows: for a deadline exit, how long the deadline was.
///
/// `#[non_exhaustive]`: only a runtime builds one, so it can report more
/// without breaking callers that read it.
///
/// ```
/// use ganzir::ExitReason;
/// use ganzir_tokio::TokioRun;
///
/// /// The process exit code for how `run` ended, printing why it failed.
/// fn exit_code(run: &TokioRun) -> i32 {
///     if run.exit == ExitReason::Clean {
///         0
///     } else {
///         eprintln!("{run}"); // e.g. "Starting's deadline passed with no Hold outstanding (deadline 500 ms)"
///         1
///     }
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
#[must_use = "a TokioRun holds how the instance exited"]
pub struct TokioRun {
    /// Why the instance exited.
    pub exit: ExitReason,
    /// The length of the deadline that passed, if the run ended on one.
    /// The kernel reports which Holds were outstanding but has no clock; this
    /// runtime chose the deadline, so it reports it.
    pub deadline: Option<Duration>,
}

impl fmt::Display for TokioRun {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.exit)?;
        match self.deadline {
            Some(d) => write!(f, " (deadline {} ms)", d.as_millis()),
            None => Ok(()),
        }
    }
}

/// A Tokio runtime whose workers can run adapter tasks during Message delivery.
///
/// On a current-thread runtime, adapter tasks run only while the driver waits.
/// A long run of deliveries can delay timers and reports until the driver waits
/// again.
///
/// # Examples
///
/// ```
/// use ganzir_tokio::MultiThread;
/// use tokio::runtime::Builder;
///
/// let runtime = Builder::new_multi_thread().enable_all().build()?;
/// let runtime = MultiThread::try_from(runtime)?;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug)]
pub struct MultiThread(Runtime);

impl TryFrom<Runtime> for MultiThread {
    type Error = NotMultiThread;

    /// Checks that `runtime` uses Tokio's multi-thread runtime.
    ///
    /// # Errors
    ///
    /// Returns [`NotMultiThread`] for any other runtime flavor. Recover the
    /// runtime with [`NotMultiThread::into_runtime`].
    fn try_from(runtime: Runtime) -> Result<Self, Self::Error> {
        match runtime.handle().runtime_flavor() {
            RuntimeFlavor::MultiThread => Ok(Self(runtime)),
            _ => Err(NotMultiThread(runtime)),
        }
    }
}

/// A Tokio runtime rejected by [`MultiThread::try_from`] because of its flavor.
pub struct NotMultiThread(Runtime);

impl NotMultiThread {
    /// Returns the Tokio runtime supplied to the conversion.
    pub fn into_runtime(self) -> Runtime {
        self.0
    }
}

impl fmt::Display for NotMultiThread {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("build the Tokio runtime with Builder::new_multi_thread()")
    }
}

impl fmt::Debug for NotMultiThread {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // A main returning Result prints the error using Debug.
        fmt::Display::fmt(self, f)
    }
}

impl std::error::Error for NotMultiThread {}

/// Runs `app` on `rt` until it exits, blocking the calling thread.
///
/// The caller configures a Tokio runtime and converts it to [`MultiThread`].
/// The runtime needs tokio's time driver
/// ([`enable_time`](tokio::runtime::Builder::enable_time)), and the signal
/// adapter needs its IO driver too, so `enable_all` is simplest. The driver
/// runs on the calling thread and delivers one Message at a time; each
/// Command runs right after the delivery that gave it, and the work its
/// adapter spawns runs on `rt`.
///
/// Every step is given the time and every Outcome that had arrived when it
/// began, and the driver checks the phase's deadline before it takes them
/// in.
/// When idle, the runtime waits for whichever comes first: the next
/// Outcome, or the deadline the driver returned. While Running there is no
/// deadline, so an application runs until something sends `ShutdownRequested`
/// (the signal plugin, on Ctrl+C or SIGTERM).
///
/// `config` is what `main` loaded, or `&()`, and `instance` the id `main`
/// made, normally with `InstanceId::random()?` (`ganzir-run`'s `random`
/// feature). `witness` gets
/// the roster, then hears [`run_started`](RunWitness::run_started) once,
/// before the first delivery, with `instance`, the driver's settings in
/// `cfg.driver`, `cfg` itself as the runtime's config, and `config`. Then it
/// sees every Envelope and Command. Pass `&mut NoWitness`
/// ([`ganzir_run::NoWitness`]) for none.
///
/// Once the instance has exited, `run` shuts `rt` down without waiting:
/// async work adapters spawned is dropped at its next `.await`, so a task
/// busy without yielding may run on until it yields, and blocking work is
/// left to finish on its own thread.
///
/// Starting can't fail, since an [`App`] is already checked. Check
/// [`TokioRun::exit`] for how the run ended.
///
/// # Panics
///
/// If called from inside a tokio runtime, since it blocks on `rt`. Call it
/// from an application's synchronous `main`, or from
/// [`spawn_blocking`](tokio::task::spawn_blocking).
// design-basis:flows-served-in-turn
pub fn run<M, P, W, C>(
    rt: MultiThread,
    app: App<Tokio, M, P>,
    cfg: TokioConfig,
    config: &C,
    instance: InstanceId,
    witness: &mut W,
) -> TokioRun
where
    M: Messages + Send + 'static,
    P: Plugins<Tokio, M>,
    W: RunWitness<M>,
    C: fmt::Debug + ?Sized,
{
    let MultiThread(rt) = rt;
    let span = tracing::trace_span!(target: "ganzir::runtime", "instance", instance = %instance);
    let _entered = span.enter();
    let mut driver = start_run(app, cfg.driver, instance, &cfg, config, witness);
    let (mut hub, mut outcomes) = TokioHub::new(rt.handle().clone());

    let result = rt.block_on(async move {
        // An Outcome the idle wait received, to go first in the next step.
        let mut woke_with = None;
        loop {
            // `arrived` is everything that had arrived in the Hub when the
            // step began; the driver takes it all in before it delivers, so
            // a busy queue cannot starve adapters. Only what was there then:
            // adapters on other threads can refill the channel faster than
            // it empties, and a step that read until it was empty would never
            // return to check the deadline (design-basis:flows-served-in-turn).
            let waiting = outcomes.len();
            let arrived = woke_with
                .take()
                .into_iter()
                .chain(iter::from_fn(|| outcomes.try_recv().ok()).take(waiting));
            // Production keeps plugin order; only the sim explores other
            // valid orders (design-basis:order-independence, design-basis:choice-points).
            match driver.step(Instant::now(), arrived, witness, &mut PluginOrder) {
                Progress::Delivered { .. } => driver.execute(&mut hub, witness, &mut PluginOrder),
                Progress::Exited(exit) => {
                    let deadline = passed_deadline(&exit, &cfg.driver);
                    return TokioRun { exit, deadline };
                }
                // Nothing to deliver: wait for an Outcome or the phase's
                // deadline, whichever comes first, and step again. The
                // driver sees a passed deadline itself.
                Progress::Idle { wake_at } => {
                    let passed = async {
                        match wake_at {
                            Some(at) => tokio::time::sleep_until(at).await,
                            None => std::future::pending().await,
                        }
                    };
                    tokio::select! {
                        // The hub keeps a sender, so the channel never closes.
                        Some(arrived) = outcomes.recv() => woke_with = Some(arrived),
                        () = passed => {}
                    }
                }
            }
        }
    });
    // The instance has exited, so nothing is waiting for adapters' work:
    // drop it without waiting, so blocking work that never returns cannot
    // keep `run` from returning.
    rt.shutdown_background();
    result
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use ganzir::ExitReason;

    use tokio::runtime::{Builder, RuntimeFlavor};

    use super::{MultiThread, TokioRun};

    #[test]
    fn current_thread_runtime_is_rejected_and_recoverable() {
        let runtime = Builder::new_current_thread().build().expect("runtime");
        let task = runtime.spawn(async { 42 });

        let error = MultiThread::try_from(runtime).expect_err("reject current-thread runtime");
        let guidance = "build the Tokio runtime with Builder::new_multi_thread()";
        assert_eq!(error.to_string(), guidance);
        assert_eq!(format!("{error:?}"), guidance);

        let runtime = error.into_runtime();
        assert_eq!(
            runtime.handle().runtime_flavor(),
            RuntimeFlavor::CurrentThread
        );
        assert_eq!(
            runtime
                .block_on(task)
                .expect("task on the returned runtime"),
            42
        );
    }

    #[test]
    fn a_deadline_exit_names_the_deadline() {
        let run = TokioRun {
            exit: ExitReason::StartupDeadlineExceeded {
                outstanding: Vec::new(),
            },
            deadline: Some(Duration::from_millis(500)),
        };
        assert_eq!(
            run.to_string(),
            "Starting's deadline passed with no Hold outstanding (deadline 500 ms)"
        );
    }
}
