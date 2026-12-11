//! A timer whose instant has already passed fires at once under
//! simulation, and its `TimerFired` reports the current virtual time, not
//! the instant it asked for.
#![allow(clippy::expect_used, clippy::panic, reason = "tests")]

extern crate alloc;

use core::convert::Infallible;

use ganzir::{
    Answer, App, ExitReason, Logic, LogicDefinition, Out, RequestId, ShutdownRequested, Wiring,
};
use ganzir_ecosystem_sim::VirtualTime;
use ganzir_sim::{Recorder, SimConfig, SimExit, run};
use ganzir_time::{Instant, TimeIs, TimeOutcome, TimerFired, TimerRequested, When};
use ganzir_time_sim::SimTime;

ganzir_macros::messages! {
    pub enum Msg {
        TimeIs(TimeIs),
        TimerRequested(TimerRequested),
        TimerFired(TimerFired),
        TimeOutcome(TimeOutcome),
    }
}

/// When the first timer fires: well past 10.
const LATER: u64 = 25;

/// Once it learns the time, waits until [`LATER`]; then asks for a timer at
/// `Instant(0)`, long past, and asks to shut down when that one fires.
#[derive(Default)]
struct AsksForThePast {
    waited: bool,
}
impl LogicDefinition for AsksForThePast {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> alloc::borrow::Cow<'static, str> {
        "asks-for-the-past".into()
    }
}
impl Logic<Msg> for AsksForThePast {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(Self::on_time).on(Self::on_fired);
    }
}
impl AsksForThePast {
    fn on_time(&mut self, _: &TimeIs, out: &mut Out<Msg, Self>) {
        let _ = out.request(TimerRequested {
            when: When::At(Instant(LATER)),
        });
    }
    fn on_fired(
        &mut self,
        _: Answer<'_, TimerRequested>,
        _: RequestId<TimerRequested>,
        out: &mut Out<Msg, Self>,
    ) {
        if self.waited {
            out.send(ShutdownRequested);
        } else {
            self.waited = true;
            let _ = out.request(TimerRequested {
                when: When::At(Instant(0)),
            });
        }
    }
}

#[test]
fn a_timer_already_past_fires_now_and_says_so() {
    for seed in 0..8 {
        let app = App::builder()
            .add_plugin(ganzir_time::plugin(SimTime))
            .add_plugin(AsksForThePast::default())
            .build()
            .expect("preflight");
        let cfg = SimConfig {
            seed,
            ..SimConfig::default()
        };
        let mut rec = Recorder::new();
        let out = run(app, cfg, &mut rec);
        match &out.exit {
            SimExit::Exited(reason) => assert_eq!(*reason, ExitReason::Clean, "seed {seed}"),
            other => panic!("seed {seed}: expected an exit, got {other:?}"),
        }
        // The clock never moved past LATER, so the second timer fired then.
        assert_eq!(out.now, VirtualTime(LATER), "seed {seed}");
        let fired: Vec<_> = rec
            .delivered()
            .filter_map(|e| match &e.msg {
                Msg::TimerFired(f) => Some(f.now),
                _ => None,
            })
            .collect();
        assert_eq!(fired, [Instant(LATER), Instant(LATER)], "seed {seed}");
    }
}
