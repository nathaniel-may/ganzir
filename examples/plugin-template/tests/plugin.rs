use std::{borrow::Cow, convert::Infallible};

use ganzir::{
    Answer, App, ExitReason, Logic, LogicDefinition, Out, Plugins, RequestId, ShutdownRequested,
    Started, Wiring,
};
use ganzir_ecosystem_sim::Sim;
use ganzir_plugin_template::{Echo, EchoLogic, EchoOutcome, Echoed, SimEcho};
use ganzir_sim::{Recorder, SimConfig, SimExit, run};

ganzir_macros::messages! {
    enum Msg {
        Echo(Echo),
        Echoed(Echoed),
        EchoOutcome(EchoOutcome),
    }
}

const VALUE: u32 = 42;

struct EchoThenStop;

impl LogicDefinition for EchoThenStop {
    type Command = Infallible;
    type Outcome = Infallible;

    fn name() -> Cow<'static, str> {
        "echo-then-stop".into()
    }
}

impl Logic<Msg> for EchoThenStop {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(Self::on_started).on(Self::on_answer);
    }
}

impl EchoThenStop {
    fn on_started(&mut self, _: &Started, out: &mut Out<Msg, Self>) {
        let _ = out.request(Echo(VALUE));
    }

    fn on_answer(
        &mut self,
        answer: Answer<'_, Echo>,
        _: RequestId<Echo>,
        out: &mut Out<Msg, Self>,
    ) {
        if let Answer::Response(Echoed(VALUE)) = answer {
            out.send(ShutdownRequested);
        }
    }
}

fn app() -> App<Sim, Msg, impl Plugins<Sim, Msg>> {
    App::new()
        .add_plugin((EchoLogic::default(), SimEcho))
        .add_plugin(EchoThenStop)
}

ganzir_test::preflight_test!(echo_passes_preflight, app());
ganzir_test::determinism_test!(echo_is_deterministic, app(), SimConfig::default());

#[test]
fn echoes_the_value_and_stops_cleanly() -> Result<(), ganzir::PreflightReport> {
    let mut recorder = Recorder::new();
    let result = run(app(), SimConfig::default(), &mut recorder)?;
    let echoed: Vec<_> = recorder
        .delivered()
        .filter_map(|event| match event.msg {
            Msg::Echoed(Echoed(value)) => Some(value),
            _ => None,
        })
        .collect();

    assert_eq!(echoed, [VALUE]);
    assert_eq!(result.exit, SimExit::Exited(ExitReason::Clean));
    Ok(())
}
