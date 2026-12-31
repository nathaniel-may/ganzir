//! An Outcome that is later than a lease lasts: while nothing else is left to
//! do, and beside a heartbeat that never ends.
#![deny(dead_code)]
#![allow(clippy::expect_used, clippy::panic, reason = "tests")]

extern crate alloc;

use alloc::borrow::Cow;

use ganzir::{
    Adapter, Answer, App, AppBuilder, Logic, LogicDefinition, Out, Plugins, RequestId,
    ShutdownRequested, Started, Wiring,
};
use ganzir_ecosystem_sim::{Sim, SimCx};
use ganzir_explore::{Coverage, Failure, FailureKind, Fault, Settings, Shared, explore};
use ganzir_time::{TimeIs, TimeOutcome, TimerFired, TimerRequested, When};
use ganzir_time_sim::SimTime;

/// How long a lease lasts.
const LEASE: u64 = 30_000;

#[derive(Debug, Hash, Default)]
struct World {
    leased_until: u64,
    value: u32,
    /// Whether something was written under a lease that had run out.
    too_late: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Do {
    TakeLease,
    Read,
    Write(u32),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Done {
    Leased,
    Read(u32),
    Written,
    /// The lease had run out.
    Refused,
}
ganzir_macros::outcome!(Done);
/// How many more steps to take at this moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Work(u32);
ganzir_macros::fact!(Work);
ganzir_macros::messages! {
    pub enum Msg {
        Done(Done),
        Work(Work),
        TimeIs(TimeIs),
        TimerRequested(TimerRequested),
        TimerFired(TimerFired),
        TimeOutcome(TimeOutcome),
    }
}

/// Takes a lease, reads, and writes 1 if nothing is written yet. It never looks
/// at the lease again, but starts over when a write is refused.
struct Counter {
    /// Whether it also asks for a timer every second, until the instance stops.
    beats: bool,
    /// How many steps of work it does after the tenth beat, if it has read
    /// nothing by then.
    work: u32,
    beaten: u32,
}

impl Counter {
    fn beat(&mut self, out: &mut Out<Msg, Self>) {
        self.beaten += 1;
        if self.beaten == 10 {
            out.send(Work(self.work));
        }
        if self.beats {
            let when = When::After(1_000);
            let _ = out.request(TimerRequested { when });
        }
    }
}

impl LogicDefinition for Counter {
    type Command = Do;
    type Outcome = Done;
    fn name() -> Cow<'static, str> {
        "counter".into()
    }
}

impl Logic<Msg> for Counter {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|this: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
            out.command(Do::TakeLease);
            this.beat(out);
        })
        .on(
            |this: &mut Self,
             _: Answer<'_, TimerRequested>,
             _: RequestId<TimerRequested>,
             out: &mut Out<Msg, Self>| this.beat(out),
        )
        .on(|_: &mut Self, work: &Work, out: &mut Out<Msg, Self>| {
            if let Some(left) = work.0.checked_sub(1) {
                out.send(Work(left));
            }
        })
        .on(
            |this: &mut Self, _: &ShutdownRequested, _: &mut Out<Msg, Self>| {
                this.beats = false;
            },
        )
        .on(
            |_: &mut Self, done: &Done, out: &mut Out<Msg, Self>| match done {
                Done::Leased => out.command(Do::Read),
                Done::Read(0) => out.command(Do::Write(1)),
                Done::Read(_) | Done::Written => out.send(ShutdownRequested),
                Done::Refused => out.command(Do::TakeLease),
            },
        );
    }
}

/// The store. It refuses a write under a lease that has run out if it
/// `checks`.
struct Store {
    world: Shared<World>,
    checks: bool,
}

impl Adapter for Store {
    type Ecosystem = Sim;
    type Command = Do;
    type Outcome = Done;
    fn execute(&mut self, command: Do, cx: &mut SimCx<Done>) {
        let now = cx.now().0;
        let done = self.world.change(cx, |w| match command {
            Do::TakeLease => {
                w.leased_until = now + LEASE;
                Done::Leased
            }
            Do::Read => Done::Read(w.value),
            Do::Write(_) if self.checks && now >= w.leased_until => Done::Refused,
            Do::Write(value) => {
                w.too_late |= now >= w.leased_until;
                w.value = value;
                Done::Written
            }
        });
        cx.submit_now(done);
    }
}

fn application(
    world: Shared<World>,
    checks: bool,
    beats: bool,
    work: u32,
) -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>> {
    let counter = Counter {
        beats,
        work,
        beaten: 0,
    };
    App::builder()
        .add_plugin(ganzir_time::plugin(SimTime))
        .add_plugin((counter, Store { world, checks }))
}

/// Explores the program, with a store that `checks` the lease or not, and with
/// a heartbeat or without.
fn check(checks: bool, beats: bool, settings: &Settings) -> Result<Coverage, Failure> {
    check_with_work(checks, beats, 0, settings)
}

/// The same, with so many steps of work at one moment.
fn check_with_work(
    checks: bool,
    beats: bool,
    work: u32,
    settings: &Settings,
) -> Result<Coverage, Failure> {
    explore("writes_in_time", settings, |trial| {
        let end = trial.run(World::default(), |w| application(w, checks, beats, work));
        assert!(!end.too_late, "written after the lease had run out");
        assert_eq!(end.value, 1);
    })
}

/// The default settings, with nothing but late Outcomes.
fn only_late() -> Settings {
    Settings::default()
        .power_stays_on()
        .never_stopped()
        .one_instance()
}

#[test]
fn a_read_that_takes_longer_than_the_lease_is_found() {
    let failures = [
        check(false, false, &only_late()),
        check(false, true, &only_late()),
    ];
    let told = [
        "arrived late: ten years after nothing else was left to do.",
        "ms, in which the instance had taken many steps.",
    ];
    for (result, told) in failures.into_iter().zip(told) {
        let failure = result.expect_err("the lease has run out");
        assert_eq!(failure.kind(), FailureKind::Body, "{failure}");
        let plan = failure.plan().expect("a run failed");
        assert!(
            matches!(plan.faults[..], [f] if matches!(f.fault, Fault::LateOutcome { .. })),
            "{failure}"
        );
        assert!(failure.to_string().contains(told), "{failure}");
    }
}

#[test]
fn a_store_that_checks_the_lease_makes_the_same_programs_pass() {
    let covered = check(true, false, &only_late()).unwrap_or_else(|f| panic!("{f}"));
    let text = covered.to_string();
    let far = "until ten years after nothing else was left to do";
    assert!(text.contains(far), "{text}");
    assert!(!text.contains("not tried"), "{text}");

    let covered = check(true, true, &only_late()).unwrap_or_else(|f| panic!("{f}"));
    let text = covered.to_string();
    let far = "ms while the application took many steps";
    assert!(text.contains(far), "{text}");
    assert!(text.contains("not tried: higher counts"), "{text}");
    assert!(!text.contains("not tried in full"), "{text}");

    // With a second fault the counts go up to the largest one.
    let settings = only_late().faults(2).clock_moves(3);
    let covered = check(true, true, &settings).unwrap_or_else(|f| panic!("{f}"));
    let text = covered.to_string();
    let gap = "not tried: an Outcome late by more than 3 clock moves";
    assert!(text.contains(gap), "{text}");
    assert_eq!(covered.largest_clock_moves(), 3, "{text}");
}

#[test]
fn a_far_end_cut_short_by_work_at_one_moment_is_told_so() {
    let settings = only_late();
    let covered = check_with_work(true, true, 1_100, &settings).unwrap_or_else(|f| panic!("{f}"));
    let text = covered.to_string();
    assert!(text.contains("not tried in full: a late Outcome"), "{text}");
}

#[test]
fn time_that_does_not_matter_stays_where_it_is() {
    let settings = only_late().time_does_not_matter();
    check(false, false, &settings).unwrap_or_else(|f| panic!("{f}"));
}
