//! The time plugin settles its open timers on Stopping under the tokio
//! runtime: each requester gets exactly one answer, `TimerFired` for a due
//! timer and `Stopped` for one still in the future.
#![allow(clippy::expect_used, clippy::panic, reason = "tests")]

use core::convert::Infallible;
use core::fmt::Debug;
use std::collections::BTreeMap;
use std::time::Duration;

use ganzir::{
    Answer, App, Canceled, ChoicePoint, DriverSettings, Envelope, ExitReason, HoldKey, Logic,
    LogicDefinition, Out, PluginId, RequestId, ShutdownRequested, Start, Started, Stopping, Wiring,
    Witness,
};
use ganzir_ecosystem_tokio::Tokio;
use ganzir_run::{DriverDefaults, InstanceId, RunStart, RunWitness};
use ganzir_time::{TimeIs, TimeOutcome, TimerFired, TimerRequested, When};
use ganzir_time_tokio::TokioTime;
use ganzir_tokio::{MultiThread, TokioConfig, run};

/// Fact: how one of [`Settles`]' timers was answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answered {
    /// The timer's Request id.
    id: u64,
    /// Whether it was asked for with `When::After(0)`, so was due by Stopping.
    due: bool,
    /// Whether it got `TimerFired`, rather than a Cancellation.
    fired: bool,
    /// Whether the Cancellation, if any, was `Canceled::Stopped`.
    stopped: bool,
}
ganzir_macros::fact!(Answered);

ganzir_macros::messages! {
    pub enum Msg {
        TimeIs(TimeIs),
        TimerRequested(TimerRequested),
        TimerFired(TimerFired),
        TimeOutcome(TimeOutcome),
        Answered(Answered),
    }
}

/// How many timers of each kind [`Settles`] asks for.
const EACH: usize = 3;

/// Once Running, asks for [`EACH`] timers due at once and [`EACH`] an hour
/// away, then asks to shut down. It holds Stopping until every timer has
/// been answered, and reports each answer as [`Answered`].
#[derive(Default)]
struct Settles {
    due: Vec<RequestId<TimerRequested>>,
    answered: usize,
    waiting: Option<HoldKey>,
}
impl LogicDefinition for Settles {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> std::borrow::Cow<'static, str> {
        "settles".into()
    }
}
impl Logic<Msg> for Settles {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(Self::on_started)
            .on(Self::on_stopping)
            .on(Self::on_answer);
    }
}
impl Settles {
    fn on_started(&mut self, _: &Started, out: &mut Out<Msg, Self>) {
        for _ in 0..EACH {
            self.due.push(out.request(TimerRequested {
                when: When::After(0),
            }));
            let _ = out.request(TimerRequested {
                when: When::After(3_600_000),
            });
        }
        out.send(ShutdownRequested);
    }
    fn on_stopping(&mut self, _: &Stopping, out: &mut Out<Msg, Self>) {
        if self.answered < 2 * EACH {
            self.waiting = out.hold("every timer answered");
        }
    }
    fn on_answer(
        &mut self,
        a: Answer<'_, TimerRequested>,
        id: RequestId<TimerRequested>,
        out: &mut Out<Msg, Self>,
    ) {
        out.send(Answered {
            id: id.as_u64(),
            due: self.due.contains(&id),
            fired: matches!(a, Answer::Response(_)),
            stopped: matches!(a, Answer::Canceled(Canceled::Stopped)),
        });
        self.answered += 1;
        if self.answered == 2 * EACH
            && let Some(key) = self.waiting.take()
        {
            out.release(key);
        }
    }
}

/// Records every [`Answered`] delivered.
#[derive(Default)]
struct Answers(Vec<Answered>);
impl RunWitness<Msg> for Answers {
    fn run_started(&mut self, _: &RunStart<'_>) {}
}
impl Witness<Msg> for Answers {
    fn started(&mut self, _: &Start<'_>) {}
    fn delivered(&mut self, env: &Envelope<Msg>) {
        if let Msg::Answered(a) = &env.msg {
            self.0.push(a.clone());
        }
    }
    fn commanded<C: Debug>(&mut self, _: PluginId, _: &C) {}
    fn chose(&mut self, _: &ChoicePoint<'_>, _: usize) {}
}

#[test]
fn stopping_answers_each_open_timer_once() {
    let rt = tokio::runtime::Runtime::new().expect("build the tokio runtime");
    let Ok(rt) = MultiThread::try_from(rt) else {
        panic!("expected a multi-thread Tokio runtime");
    };
    let app = App::builder()
        .add_plugin(ganzir_time::plugin(TokioTime::default()))
        .add_plugin(Settles::default())
        .build()
        .expect("preflight");
    let cfg = TokioConfig {
        driver: DriverSettings {
            stopping_deadline: Some(Duration::from_secs(5)),
            ..Tokio::default_settings()
        },
    };
    let mut answers = Answers::default();
    let result = run(rt, app, cfg, &(), InstanceId::from_seed(0), &mut answers);
    assert_eq!(result.exit, ExitReason::Clean, "{result}");

    // The set of answers, by Request id: the order is not promised.
    let mut by_id = BTreeMap::new();
    for a in &answers.0 {
        assert!(by_id.insert(a.id, a).is_none(), "answered twice: {a:?}");
    }
    assert_eq!(by_id.len(), 2 * EACH, "{:?}", answers.0);
    assert_eq!(by_id.values().filter(|a| a.due).count(), EACH);
    for a in by_id.values() {
        // Due fires; future ends Stopped.
        assert_eq!((a.fired, a.stopped), (a.due, !a.due), "{a:?}");
    }
}
