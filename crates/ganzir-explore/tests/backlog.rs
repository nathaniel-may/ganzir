//! Outcomes that pile up behind a late one: the program must still have steps
//! left to handle them.
#![deny(dead_code)]
#![allow(clippy::panic, reason = "tests")]

extern crate alloc;

use alloc::borrow::Cow;

use ganzir::{
    Adapter, Answer, App, AppBuilder, Logic, LogicDefinition, Out, Plugins, RequestId,
    ShutdownRequested, Started, Wiring,
};
use ganzir_ecosystem_sim::{Sim, SimCx};
use ganzir_explore::{Settings, Shared, explore};
use ganzir_time::{TimeIs, TimeOutcome, TimerFired, TimerRequested, When};
use ganzir_time_sim::SimTime;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ping;
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pong;
ganzir_macros::outcome!(Pong);
ganzir_macros::messages! {
    pub enum Msg {
        Pong(Pong),
        TimeIs(TimeIs),
        TimerRequested(TimerRequested),
        TimerFired(TimerFired),
        TimeOutcome(TimeOutcome),
    }
}

/// Pings every shard once a second, until the first one answers.
struct Pinger {
    shards: u32,
    done: bool,
}

impl Pinger {
    fn beat(&self, out: &mut Out<Msg, Self>) {
        if !self.done {
            for _ in 0..self.shards {
                out.command(Ping);
            }
            let when = When::After(1_000);
            let _ = out.request(TimerRequested { when });
        }
    }
}

impl LogicDefinition for Pinger {
    type Command = Ping;
    type Outcome = Pong;
    fn name() -> Cow<'static, str> {
        "pinger".into()
    }
}

impl Logic<Msg> for Pinger {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|this: &mut Self, _: &Started, out: &mut Out<Msg, Self>| this.beat(out))
            .on(
                |this: &mut Self,
                 _: Answer<'_, TimerRequested>,
                 _: RequestId<TimerRequested>,
                 out: &mut Out<Msg, Self>| this.beat(out),
            )
            .on(|this: &mut Self, _: &Pong, out: &mut Out<Msg, Self>| {
                if !this.done {
                    this.done = true;
                    out.send(ShutdownRequested);
                }
            });
    }
}

/// Notes when it was last pinged, and answers at once.
struct Shards(Shared<Option<u64>>);

impl Adapter for Shards {
    type Ecosystem = Sim;
    type Command = Ping;
    type Outcome = Pong;
    fn execute(&mut self, _: Ping, cx: &mut SimCx<Pong>) {
        let now = cx.now().0;
        self.0.change(cx, |last| *last = Some(now));
        cx.submit_now(Pong);
    }
}

fn application(
    world: Shared<Option<u64>>,
    shards: u32,
) -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>> {
    let pinger = Pinger {
        shards,
        done: false,
    };
    App::builder()
        .add_plugin(ganzir_time::plugin(SimTime))
        .add_plugin((pinger, Shards(world)))
}

#[test]
fn a_program_that_asks_for_much_while_an_outcome_is_late_passes() {
    for (shards, steps) in [(1, 1_000_000), (10, 1_000_000), (20, 10_000), (100, 10_000)] {
        let covered = explore("pings", &Settings::default().max_steps(steps), |trial| {
            let end = trial.run(None, |w| application(w, shards));
            assert!(end.is_some());
        });
        let covered = covered.unwrap_or_else(|f| panic!("{shards} shards: {f}"));
        let text = covered.to_string();
        assert!(
            text.contains("while the application took many steps"),
            "{text}"
        );
    }
}
