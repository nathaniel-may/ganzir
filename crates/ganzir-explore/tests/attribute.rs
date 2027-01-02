//! The attribute: every setting, and what a failing test looks like.
#![deny(dead_code)]

extern crate alloc;

use alloc::borrow::Cow;

use ganzir::{
    Adapter, App, AppBuilder, Logic, LogicDefinition, Out, Plugins, ShutdownRequested, Started,
    Wiring,
};
use ganzir_ecosystem_sim::{Sim, SimCx, VirtualDuration, VirtualTime};
use ganzir_explore::{Shared, Trial};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Counted;
ganzir_macros::outcome!(Counted);
ganzir_macros::messages! { pub enum Msg { Counted(Counted) } }

/// Counts once, and stops.
struct Count;
impl LogicDefinition for Count {
    type Command = ();
    type Outcome = Counted;
    fn name() -> Cow<'static, str> {
        "count".into()
    }
}
impl Logic<Msg> for Count {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Started, out: &mut Out<Msg, Self>| out.command(()))
            .on(|_: &mut Self, _: &Counted, out: &mut Out<Msg, Self>| out.send(ShutdownRequested));
    }
}

struct SimCounter(Shared<u32>);
impl Adapter for SimCounter {
    type Ecosystem = Sim;
    type Command = ();
    type Outcome = Counted;
    fn execute(&mut self, (): (), cx: &mut SimCx<Counted>) {
        self.0.change(cx, |n| *n += 1);
        cx.submit_now(Counted);
    }
}

fn application(world: Shared<u32>) -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>> {
    App::builder().add_plugin((Count, SimCounter(world)))
}

#[ganzir_explore::test]
fn it_counts_at_least_once(trial: Trial) {
    let end = trial.run(0, application);
    assert!(end >= 1);
}

/// Under these assume statements nothing can go wrong.
#[ganzir_explore::test(assume(
    PowerStaysOn,
    NeverStopped,
    OneInstance,
    OutcomesOnTime,
    ThawsWithin(VirtualDuration(0)),
))]
fn it_counts_once_when_nothing_goes_wrong(trial: Trial) {
    assert_eq!(trial.run(0, application), 1);
}

#[ganzir_explore::test(
    faults = 2,
    orders = 2,
    max_runs = 1,
    over_limit = run_all,
    thorough,
    assume(
        PowerBackWithin(VirtualDuration(1_000)),
        ThawsWithin(VirtualDuration(1_000)),
        TimeDoesNotMatter,
    ),
    start = VirtualTime(5),
    starting_deadline = VirtualDuration(50),
    stopping_deadline = None,
    max_steps = 1_000,
)]
fn every_setting_is_accepted(trial: Trial<'_>) {
    assert!(trial.run(0, application) >= 1);
}

#[ganzir_explore::test(faults = 3, max_runs = 300, over_limit = sample(10, seed = 7))]
fn a_sample_is_accepted(trial: ganzir_explore::Trial) {
    assert!(trial.run(0, application) >= 1);
}

#[ganzir_explore::test]
#[should_panic(expected = "it_fails_with_the_report fails when the application is stopped")]
fn it_fails_with_the_report(trial: Trial) {
    assert_eq!(trial.run(0, application), 1);
}
