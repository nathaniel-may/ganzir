//! Turn Ctrl+C and, on Unix, SIGTERM into shutdown requests on Tokio.
//!
//! Choose [`TokioSignal`] for an instance that listens for operating system
//! signals on Unix or Windows. For a signal at a chosen virtual time, use
//! `ganzir-signal-sim`.
//!
//! # Examples
//!
//! The example compiles without running because it waits for a real signal.
//! Run it as a program and press Ctrl+C to stop the instance.
//! Enable `ganzir-run`'s `random` feature for `InstanceId::random`.
//!
//! ```no_run
//! use ganzir::{App, ExitReason};
//! use ganzir_run::{InstanceId, NoWitness};
//! use ganzir_signal::SignalOutcome;
//! use ganzir_signal_tokio::TokioSignal;
//! use ganzir_tokio::{MultiThread, TokioConfig};
//!
//! ganzir_macros::messages! { enum Msg { SignalOutcome(SignalOutcome) } }
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let app = App::<_, Msg>::builder().add_plugin(ganzir_signal::plugin(TokioSignal)).build()?;
//! let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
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

use std::future::Future;
use std::io;

use ganzir::Adapter;
use ganzir_ecosystem_tokio::{Tokio, TokioCx};
use ganzir_signal::{SignalCommand, SignalOutcome};

/// The signal plugin's tokio adapter: reports
/// [`Interrupted`](SignalOutcome::Interrupted) each time the process gets
/// Ctrl+C or, on unix, SIGINT or SIGTERM.
///
/// Inert to construct. Every handler is registered while
/// [`Listen`](SignalCommand::Listen) runs, so a signal that arrives once it
/// has run is never missed. Once registered, tokio keeps handling those
/// signals for the rest of the process, so they no longer stop it by
/// default. A handler that cannot be registered is logged through `tracing`
/// and that signal is not listened for.
///
/// # Examples
///
/// See the [crate example](crate#examples) for listening for process signals.
// design-basis:ganzir-signal/signal-contract
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct TokioSignal;

impl Adapter for TokioSignal {
    type Ecosystem = Tokio;
    type Command = SignalCommand;
    type Outcome = SignalOutcome;

    fn execute(&mut self, cmd: SignalCommand, cx: &mut TokioCx<SignalOutcome>) {
        match cmd {
            SignalCommand::Listen => listen(cx),
        }
    }
}

/// A platform's listener for one kind of interrupt.
trait Interrupts: Send + 'static {
    /// Resolves once per signal received, and to `None` once no more can be.
    fn recv(&mut self) -> impl Future<Output = Option<()>> + Send;
}

#[cfg(unix)]
impl Interrupts for tokio::signal::unix::Signal {
    fn recv(&mut self) -> impl Future<Output = Option<()>> + Send {
        tokio::signal::unix::Signal::recv(self)
    }
}

#[cfg(windows)]
impl Interrupts for tokio::signal::windows::CtrlC {
    fn recv(&mut self) -> impl Future<Output = Option<()>> + Send {
        tokio::signal::windows::CtrlC::recv(self)
    }
}

/// Reports [`Interrupted`](SignalOutcome::Interrupted) for each signal
/// `listener` receives, from a spawned task, or logs that `name` could not
/// be listened for.
fn forward<S: Interrupts>(cx: &TokioCx<SignalOutcome>, name: &str, listener: io::Result<S>) {
    match listener {
        Ok(mut stream) => {
            let reporter = cx.reporter();
            cx.spawn(async move {
                while stream.recv().await.is_some() {
                    reporter.report(SignalOutcome::Interrupted);
                }
            });
        }
        Err(error) => tracing::error!(%error, "could not listen for {name}"),
    }
}

#[cfg(unix)]
fn listen(cx: &TokioCx<SignalOutcome>) {
    use tokio::signal::unix::{SignalKind, signal};

    // `signal` registers with the runtime's driver, so it must be called
    // inside that runtime.
    let _entered = cx.handle().enter();
    for (kind, name) in [
        (SignalKind::interrupt(), "SIGINT"),
        (SignalKind::terminate(), "SIGTERM"),
    ] {
        forward(cx, name, signal(kind));
    }
}

#[cfg(windows)]
fn listen(cx: &TokioCx<SignalOutcome>) {
    // Created here, not in the task, so the handler is installed before
    // `Listen` returns; one listener for the whole run, so no Ctrl+C falls
    // between two.
    let _entered = cx.handle().enter();
    forward(cx, "Ctrl+C", tokio::signal::windows::ctrl_c());
}
