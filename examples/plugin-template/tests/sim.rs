//! Exercises the work protocol through an application under simulation.
#![allow(clippy::expect_used, clippy::panic, reason = "tests")]

extern crate alloc;

use core::convert::Infallible;

use ganzir::{
    Answer, App, Canceled, Envelope, ExitReason, Logic, LogicDefinition, Out, Plugins, RequestId,
    ShutdownRequested, Started, Stopping, Wiring,
};
use ganzir_ecosystem_sim::{Sim, VirtualTime};
use ganzir_plugin_template::sim::SimWork;
use ganzir_plugin_template::{WorkFinished, WorkOutcome, WorkProgress, WorkRequested};
use ganzir_sim::{Record, Recorder, SimConfig, SimExit, run};

// Records each terminal Answer from inside the requester.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
struct Heard(RequestId<WorkRequested>, Result<WorkFinished, Canceled>);
ganzir_macros::fact!(Heard);

ganzir_macros::messages! {
    #[cfg_attr(feature = "serde", derive(serde::Serialize))]
    enum Msg {
        WorkRequested(WorkRequested),
        WorkFinished(WorkFinished),
        WorkProgress(WorkProgress),
        Heard(Heard),
        WorkOutcome(WorkOutcome),
    }
}

struct Requester(&'static [u32]);

impl LogicDefinition for Requester {
    type Command = Infallible;
    type Outcome = Infallible;

    fn name() -> alloc::borrow::Cow<'static, str> {
        "requester".into()
    }
}

impl Logic<Msg> for Requester {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(Self::on_started).on(Self::on_answer);
    }
}

impl Requester {
    fn on_started(&mut self, _: &Started, out: &mut Out<Msg, Self>) {
        for &steps in self.0 {
            let _ = out.request(WorkRequested { steps });
        }
    }

    fn on_answer(
        &mut self,
        answer: Answer<'_, WorkRequested>,
        id: RequestId<WorkRequested>,
        out: &mut Out<Msg, Self>,
    ) {
        let terminal = match answer {
            Answer::Response(response) => Ok(*response),
            Answer::Canceled(how) => Err(how),
        };
        out.send(Heard(id, terminal));
    }
}

fn heard_answers(rec: &Recorder<Msg>) -> Vec<Heard> {
    rec.delivered()
        .filter_map(|envelope| match &envelope.msg {
            Msg::Heard(heard) => Some(*heard),
            _ => None,
        })
        .collect()
}

fn application() -> App<Sim, Msg, impl Plugins<Sim, Msg>> {
    App::new()
        .add_plugin(ganzir_plugin_template::plugin(SimWork { step_ms: 10 }))
        .add_plugin(Requester(&[3, 1]))
}

// Both Requests finish before the scheduled shutdown.
fn cfg() -> SimConfig {
    SimConfig {
        shutdown_at: Some(VirtualTime(1_000)),
        ..SimConfig::default()
    }
}

// One line per application turns Preflight into a test.
ganzir_test::preflight_test!(the_application_passes_preflight, application());

// And one more checks that its logic is deterministic: every run of a seed
// records the same thing.
ganzir_test::determinism_test!(the_application_is_deterministic, application(), cfg());

#[test]
fn work_items_finish_out_of_order_and_are_told_apart() {
    let mut rec = Recorder::new();
    let out = run(application(), cfg(), &mut rec).expect("preflight");
    assert_eq!(out.exit, SimExit::Exited(ExitReason::Clean));
    let heard = heard_answers(&rec);
    let [
        Heard(short, Ok(WorkFinished::Succeeded)),
        Heard(long, Ok(WorkFinished::Succeeded)),
    ] = heard.as_slice()
    else {
        panic!("{heard:?}")
    };
    assert!(long < short, "the longer Request was sent first");
}

// Vary the scheduling choices around Stopping (design-basis:order-independence).
const SEEDS: core::ops::Range<u64> = 0..16;

// Asks for shutdown as soon as the instance has started.
struct Stopper;
impl LogicDefinition for Stopper {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> alloc::borrow::Cow<'static, str> {
        "stopper".into()
    }
}
impl Logic<Msg> for Stopper {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
            out.send(ShutdownRequested);
        });
    }
}

// Both plugins react to Started, so the Request can arrive before or after Stopping.
fn stop_and_work() -> App<Sim, Msg, impl Plugins<Sim, Msg>> {
    App::new()
        .add_plugin(Stopper)
        .add_plugin(Requester(&[1]))
        .add_plugin(ganzir_plugin_template::plugin(SimWork { step_ms: 100 }))
}

fn position(rec: &Recorder<Msg>, is: impl Fn(&Envelope<Msg>) -> bool) -> Option<usize> {
    rec.records
        .iter()
        .position(|r| matches!(r, Record::Delivered(e) if is(e)))
}

#[test]
fn shutdown_answers_requests_delivered_before_and_after_stopping() {
    let mut arrived_before_stopping = false;
    let mut arrived_after_stopping = false;
    for seed in SEEDS {
        let mut rec = Recorder::new();
        let cfg = SimConfig {
            seed,
            ..SimConfig::default()
        };
        let out = run(stop_and_work(), cfg, &mut rec).expect("preflight");
        assert_eq!(
            out.exit,
            SimExit::Exited(ExitReason::Clean),
            "seed {seed}: {out}"
        );
        let stopping = position(&rec, |e| matches!(e.msg, Msg::Stopping(Stopping)))
            .unwrap_or_else(|| panic!("seed {seed}: Stopping delivered"));
        let requested = position(&rec, |e| matches!(e.msg, Msg::WorkRequested(_)))
            .unwrap_or_else(|| panic!("seed {seed}: WorkRequested delivered"));
        // Shutdown is immediate. The virtual clock has no time to finish a step.
        let answers = heard_answers(&rec);
        assert!(
            matches!(answers.as_slice(), [Heard(_, Err(Canceled::Stopped))]),
            "seed {seed}: {answers:?}"
        );
        if requested > stopping {
            arrived_after_stopping = true;
        } else {
            arrived_before_stopping = true;
        }
        // Nothing starts once Stopping has been delivered.
        let started_late = rec
            .records
            .iter()
            .skip(stopping)
            .any(|r| matches!(r, Record::Commanded { cmd, .. } if cmd.starts_with("Start ")));
        assert!(!started_late, "seed {seed}: a Work started after Stopping");
    }
    assert!(arrived_before_stopping, "no seed stopped an open Request");
    assert!(
        arrived_after_stopping,
        "no seed delivered the Request after Stopping"
    );
}

#[cfg(feature = "serde")]
#[test]
fn log_witness_records_messages_and_commands() {
    use ganzir_log::{Format, Level, LogLevel, LogLevels, LogWitness};

    let logging = ganzir_log_sim::install(
        LogLevels {
            level: LogLevel::Debug,
            ..LogLevels::default()
        },
        Format::Text,
        None,
    );
    let (sink, capture) = logging.capture(Format::Text, None);
    let app = App::new()
        .add_plugin(ganzir_plugin_template::plugin(SimWork { step_ms: 10 }))
        .add_plugin(Requester(&[1]));
    let mut witness = LogWitness::for_app(&app, |_| Level::Info, sink);
    let out = run(app, cfg(), &mut witness).expect("preflight");

    assert_eq!(out.exit, SimExit::Exited(ExitReason::Clean));
    let lines = capture.lines();
    for entry in [
        "↓ Start ",
        "→ WorkRequested ",
        "↑ Stepped ",
        "↑ Completed ",
        "← Succeeded ",
        "• WorkProgress ",
    ] {
        assert!(lines.iter().any(|line| line.contains(entry)), "{lines:?}");
    }
}
