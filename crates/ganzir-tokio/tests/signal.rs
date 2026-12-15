//! A real SIGTERM stops a tokio application cleanly through the signal plugin.
//!
//! In its own test binary because signals are process-wide.
#![cfg(unix)]
#![allow(clippy::expect_used, reason = "tests")]

use ganzir::{Adapter, App, ExitReason, Logic, LogicDefinition, Out, Started, Wiring};
use ganzir_ecosystem_tokio::{Tokio, TokioCx};
use ganzir_run::{InstanceId, NoWitness};
use ganzir_signal::SignalOutcome;
use ganzir_signal_tokio::TokioSignal;
use ganzir_tokio::{MultiThread, TokioConfig, run};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sent;
ganzir_macros::outcome!(Sent);

ganzir_macros::messages! {
    pub enum Msg {
        SignalOutcome(SignalOutcome),
        Sent(Sent),
    }
}

/// Once Running, has its adapter send SIGTERM to this process. The signal
/// plugin started listening while Starting, so it is listening by now.
struct Terminator;
impl LogicDefinition for Terminator {
    type Command = ();
    type Outcome = Sent;
    fn name() -> std::borrow::Cow<'static, str> {
        "terminator".into()
    }
}
impl Logic<Msg> for Terminator {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Started, out: &mut Out<Msg, Self>| out.command(()))
            .on(|_: &mut Self, _: &Sent, _: &mut Out<Msg, Self>| {});
    }
}

/// Runs `kill -TERM` on this process.
struct Kill;
impl Adapter for Kill {
    type Ecosystem = Tokio;
    type Command = ();
    type Outcome = Sent;
    fn execute(&mut self, (): (), cx: &mut TokioCx<Sent>) {
        let status = std::process::Command::new("kill")
            .args(["-TERM", &std::process::id().to_string()])
            .status()
            .expect("run kill");
        assert!(status.success(), "{status}");
        cx.report(Sent);
    }
}

#[test]
fn sigterm_stops_the_application_cleanly() {
    let app = App::<Tokio, Msg>::builder()
        .add_plugin(ganzir_signal::plugin(TokioSignal))
        .add_plugin((Terminator, Kill))
        .build()
        .expect("preflight");
    let rt = tokio::runtime::Runtime::new().expect("build the tokio runtime");
    let Ok(rt) = MultiThread::try_from(rt) else {
        panic!("expected a multi-thread Tokio runtime");
    };
    let result = run(
        rt,
        app,
        TokioConfig::default(),
        &(),
        InstanceId::from_seed(0),
        &mut NoWitness,
    );
    assert_eq!(result.exit, ExitReason::Clean, "{result}");
}
