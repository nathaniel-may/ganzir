//! Use virtual time to deliver a simulated signal to the signal plugin.
//!
//! Choose [`SimSignal`] to exercise shutdown at a repeatable instant in
//! simulation. For Ctrl+C or SIGTERM from the operating system, use
//! `ganzir-signal-tokio`.
//!
//! # Examples
//!
//! Schedule a signal for 250 milliseconds on the virtual clock.
//!
//! ```
//! use ganzir::{App, ExitReason};
//! use ganzir_ecosystem_sim::VirtualTime;
//! use ganzir_signal::SignalOutcome;
//! use ganzir_signal_sim::SimSignal;
//!
//! use ganzir_run::NoWitness;
//! use ganzir_sim::{SimConfig, SimExit};
//!
//! ganzir_macros::messages! { enum Msg { SignalOutcome(SignalOutcome) } }
//!
//! # fn main() -> Result<(), ganzir::PreflightReport> {
//! let at = VirtualTime(250);
//! let app = App::<_, Msg>::builder().add_plugin(ganzir_signal::plugin(SimSignal::at(at))).build()?;
//! let run = ganzir_sim::run(app, SimConfig::default(), &mut NoWitness);
//!
//! assert_eq!(run.now, at);
//! assert_eq!(run.exit, SimExit::Exited(ExitReason::Clean));
//! # Ok(())
//! # }
//! ```
#![no_std]
#![forbid(unsafe_code)]
#![warn(missing_docs)]

use ganzir::Adapter;
use ganzir_ecosystem_sim::{Sim, SimCx, VirtualTime};
use ganzir_signal::{SignalCommand, SignalOutcome};

/// The signal plugin's simulation adapter: a simulated Ctrl+C or SIGTERM
/// at a chosen virtual time, or never.
///
/// Inert to construct; the default is [`never`](Self::never).
///
/// # Examples
///
/// See the [crate example](crate#examples) for scheduling a simulated signal.
// design-basis:ganzir-signal/signal-contract
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SimSignal {
    /// When the signal arrives, or `None` for never. A time that has
    /// passed when listening starts delivers it at once.
    pub at: Option<VirtualTime>,
}

impl SimSignal {
    /// No signal ever arrives.
    #[must_use]
    pub fn never() -> Self {
        Self { at: None }
    }
    /// The signal arrives at `at`, or as soon as listening starts if that has
    /// passed.
    #[must_use]
    pub fn at(at: VirtualTime) -> Self {
        Self { at: Some(at) }
    }
}

impl Adapter for SimSignal {
    type Ecosystem = Sim;
    type Command = SignalCommand;
    type Outcome = SignalOutcome;

    fn execute(&mut self, cmd: SignalCommand, cx: &mut SimCx<SignalOutcome>) {
        match cmd {
            SignalCommand::Listen => {
                if let Some(at) = self.at {
                    cx.schedule_at(at, SignalOutcome::Interrupted);
                }
            }
        }
    }
}
