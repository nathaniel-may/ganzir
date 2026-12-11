//! Turn process signals such as Ctrl+C and SIGTERM into [`ShutdownRequested`].
//!
//! It starts listening while Starting, without holding Starting. This crate
//! is the logic half (pure, `no_std`) and the types its adapters use;
//! adapters live in sibling crates (`ganzir-signal-sim`,
//! `ganzir-signal-tokio`), and any crate can
//! write another: any [`Adapter`](ganzir::Adapter) taking
//! [`SignalCommand`] and reporting [`SignalOutcome`] is an
//! [`AdapterFor<SignalLogic>`](ganzir::AdapterFor).
//!
//! Add it with [`plugin`], and list [`SignalOutcome`] in the application's
//! [`messages!`](ganzir_macros::messages).
//!
//! # Examples
//!
//! A simulated Ctrl+C becomes a [`ShutdownRequested`] Fact.
//!
//! ```
//! use ganzir::{App, ExitReason};
//! use ganzir_ecosystem_sim::VirtualTime;
//! use ganzir_signal::SignalOutcome;
//! use ganzir_signal_sim::SimSignal;
//!
//! use ganzir_sim::{Recorder, SimConfig, SimExit};
//!
//! ganzir_macros::messages! { enum Msg { SignalOutcome(SignalOutcome) } }
//!
//! # fn main() -> Result<(), ganzir::PreflightReport> {
//! let signal = SimSignal::at(VirtualTime(50));
//! let app = App::builder().add_plugin(ganzir_signal::plugin(signal)).build()?;
//! let mut trace = Recorder::new();
//! let run = ganzir_sim::run(app, SimConfig::default(), &mut trace);
//!
//! assert!(trace.delivered().any(|e| matches!(e.msg, Msg::ShutdownRequested(_))));
//! assert_eq!(run.exit, SimExit::Exited(ExitReason::Clean));
//! # Ok(())
//! # }
//! ```
//!
//! # Features
//!
//! The optional `serde` feature adds encode-only `serde::Serialize`
//! for the protocol's Messages and Commands.
#![no_std]
#![forbid(unsafe_code)]
#![warn(missing_docs)]
#![deny(dead_code)]

extern crate alloc;

use alloc::borrow::Cow;
use ganzir::{
    AdapterFor, Logic, LogicDefinition, OrderingLevel, Out, ShutdownRequested, Starting, Wiring,
};

/// What the signal logic asks its adapter to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum SignalCommand {
    /// Start listening for the process being told to stop. Given once, while
    /// Starting.
    Listen,
}

/// What the signal adapter reports back. Listed in [`messages!`](ganzir_macros::messages)
/// and delivered only to this plugin.
// design-basis:ganzir-signal/signal-contract
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum SignalOutcome {
    /// The process was told to stop (Ctrl+C, SIGTERM).
    Interrupted,
}

ganzir_macros::outcome!(SignalOutcome);
ganzir_macros::uses!(
    /// Every message enum the signal plugin can join: one that lists
    /// [`SignalOutcome`].
    pub trait SignalMessages: SignalOutcome
);

/// Pairs the signal logic with `adapter` for [`AppBuilder::add_plugin`](ganzir::AppBuilder::add_plugin).
///
/// # Examples
///
/// See the [crate example](crate#examples) for composing and running the plugin.
pub fn plugin<A: AdapterFor<SignalLogic>>(adapter: A) -> (SignalLogic, A) {
    (SignalLogic, adapter)
}

/// The signal plugin's logic. Build the plugin with [`plugin`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SignalLogic;

impl LogicDefinition for SignalLogic {
    type Command = SignalCommand;
    type Outcome = SignalOutcome;
    fn name() -> Cow<'static, str> {
        "signal".into()
    }
    /// A signal is one Fact with no ordering relation to anything else.
    const ORDERING: OrderingLevel = OrderingLevel::Causal;
}

impl<M: SignalMessages> Logic<M> for SignalLogic {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(Self::on_starting).on(Self::on_outcome);
    }
}

impl SignalLogic {
    /// Listening is not setup the application must wait for, so no Hold.
    #[allow(
        clippy::unused_self,
        clippy::trivially_copy_pass_by_ref,
        reason = "Fact and Outcome handlers take &mut self and borrow the Message"
    )]
    fn on_starting<M: SignalMessages>(&mut self, _: &Starting, out: &mut Out<M, Self>) {
        out.command(SignalCommand::Listen);
    }

    #[allow(
        clippy::unused_self,
        clippy::trivially_copy_pass_by_ref,
        reason = "Fact and Outcome handlers take &mut self and borrow the Message"
    )]
    fn on_outcome<M: SignalMessages>(&mut self, o: &SignalOutcome, out: &mut Out<M, Self>) {
        match *o {
            SignalOutcome::Interrupted => out.send(ShutdownRequested),
        }
    }
}

/// Unit tests: one handler at a time, through the wiring, with no application,
/// runtime or adapter.
#[cfg(test)]
#[allow(clippy::expect_used, reason = "tests")]
mod tests {
    use alloc::vec::Vec;

    use ganzir_test::deliver;

    use super::*;

    ganzir_macros::messages! {
        enum Msg { SignalOutcome(SignalOutcome) }
    }

    #[test]
    fn starting_starts_listening_without_a_hold() {
        let out = deliver(&mut SignalLogic, Msg::Starting(Starting)).expect("wired");
        assert_eq!(out.commands(), [SignalCommand::Listen]);
        assert_eq!(out.placed().count(), 0);
        assert_eq!(out.sent().count(), 0);
    }

    #[test]
    fn an_interrupt_requests_shutdown() {
        let out = deliver(
            &mut SignalLogic,
            Msg::SignalOutcome(SignalOutcome::Interrupted),
        )
        .expect("wired");
        assert_eq!(
            out.sent().collect::<Vec<_>>(),
            [&Msg::ShutdownRequested(ShutdownRequested)]
        );
        assert_eq!(out.commands(), []);
    }

    #[test]
    fn nothing_else_is_wired() {
        assert!(deliver(&mut SignalLogic, Msg::Stopping(ganzir::Stopping)).is_none());
    }
}
