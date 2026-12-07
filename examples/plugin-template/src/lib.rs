//! Responds to an echo Request through a simulated Adapter.
//!
//! Copy this crate to start a plugin whose Logic waits for an Adapter Outcome
//! before answering a Request. The Adapter echoes a value in virtual time.
//!
//! # Examples
//!
//! Compose the plugin with the application's Message enum.
//!
//! ```
//! use ganzir::{App, PreflightReport};
//! use ganzir_plugin_template::{Echo, Echoed, EchoLogic, EchoOutcome, SimEcho};
//!
//! ganzir_macros::messages! {
//!     enum Msg {
//!         Echo(Echo),
//!         Echoed(Echoed),
//!         EchoOutcome(EchoOutcome),
//!     }
//! }
//!
//! let app = App::<_, Msg>::new().add_plugin((EchoLogic::default(), SimEcho));
//! app.preflight()?;
//! # Ok::<(), PreflightReport>(())
//! ```

#![deny(dead_code)]
#![deny(missing_docs)]

use std::borrow::Cow;

use ganzir::{Adapter, Logic, LogicDefinition, Out, Reply, Stopping, Wiring};
use ganzir_ecosystem_sim::{Sim, SimCx};
use ganzir_requests::OpenRequests;

/// Asks the Adapter to echo the supplied value.
///
/// During [`Stopping`], the plugin reports its open Requests as
/// [`Canceled::Stopped`](ganzir::Canceled::Stopped). If the driver absorbs
/// a Cancel before an answer, the requester receives
/// [`Canceled::Detached`](ganzir::Canceled::Detached) and only Witnesses
/// see any later answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Echo(pub u32);

/// Returns the value echoed by the Adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Echoed(pub u32);

/// Carries the Request's reply token and value to the Adapter.
#[derive(Debug)]
pub struct EchoCommand {
    /// The token the Adapter returns with the Outcome.
    pub reply: Reply<Echo>,
    /// The value the Adapter echoes.
    pub value: u32,
}

/// Reports the value the Adapter echoed for a Request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EchoOutcome {
    /// The reply token received in the Command.
    pub reply: Reply<Echo>,
    /// The echoed value.
    pub value: u32,
}

ganzir_macros::request!(Echo => Echoed);
ganzir_macros::outcome!(EchoOutcome);
ganzir_macros::uses!(
    /// Covers the Request, Response, and Outcome an App lists for the echo plugin.
    pub trait EchoMessages: Echo, Echoed, EchoOutcome
);

/// Tracks open echo Requests and answers them when their Outcomes arrive.
#[derive(Default)]
pub struct EchoLogic {
    open: OpenRequests<Echo>,
}

impl LogicDefinition for EchoLogic {
    type Command = EchoCommand;
    type Outcome = EchoOutcome;

    fn name() -> Cow<'static, str> {
        "echo".into()
    }
}

impl<M: EchoMessages> Logic<M> for EchoLogic {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(Self::on_echo)
            .on(Self::on_outcome)
            .on(Self::on_stopping);
    }
}

impl EchoLogic {
    fn on_echo<M: EchoMessages>(
        &mut self,
        echo: &Echo,
        reply: Reply<Echo>,
        out: &mut Out<M, Self>,
    ) {
        self.open.insert(reply, ());
        out.command(EchoCommand {
            reply,
            value: echo.0,
        });
    }

    fn on_outcome<M: EchoMessages>(&mut self, outcome: &EchoOutcome, out: &mut Out<M, Self>) {
        self.open
            .respond(out, outcome.reply.id(), Echoed(outcome.value));
    }

    fn on_stopping<M: EchoMessages>(&mut self, _: &Stopping, out: &mut Out<M, Self>) {
        // A later Outcome finds no open entry for a Request already stopped.
        self.open.stopped_all(out);
    }
}

/// Echoes the Command's value at the current simulated time.
pub struct SimEcho;

impl Adapter for SimEcho {
    type Ecosystem = Sim;
    type Command = EchoCommand;
    type Outcome = EchoOutcome;

    fn execute(&mut self, command: EchoCommand, cx: &mut SimCx<EchoOutcome>) {
        cx.submit_now(EchoOutcome {
            reply: command.reply,
            value: command.value,
        });
    }
}
