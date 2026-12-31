#![allow(clippy::panic, reason = "tests")]

use alloc::borrow::Cow;
use alloc::vec;

use ganzir::{
    Adapter, App, AppBuilder, HoldKey, Logic, LogicDefinition, Out, Plugins, ShutdownRequested,
    Started, Wiring,
};
use ganzir_ecosystem_sim::{Sim, SimCx, VirtualDuration, VirtualTime};

use super::*;
use crate::world::Shared;

#[test]
fn a_draw_gives_each_number_once() {
    for total in [0, 1, 2, 50] {
        let mut drawn: Vec<u64> = Draw::new(7, total).collect();
        drawn.sort_unstable();
        assert_eq!(drawn, (0..total).collect::<Vec<_>>());
    }
    assert_ne!(
        Draw::new(1, 50).collect::<Vec<_>>(),
        Draw::new(2, 50).collect::<Vec<_>>()
    );
}

/// The jobs left, after a [`Do`] was carried out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Left(u32);
ganzir_macros::outcome!(Left);
/// Gives the operator a moment to stop the instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Tick;
ganzir_macros::fact!(Tick);
ganzir_macros::messages! { pub(crate) enum Msg { Left(Left), Tick(Tick) } }

#[derive(Debug, Clone)]
enum Do {
    Enqueue,
    Work,
}

/// Queues jobs and works until none is left. The queue is shared, so an
/// instance that finds more jobs carries out more Commands.
struct Worker {
    stops: bool,
}

impl LogicDefinition for Worker {
    type Command = Do;
    type Outcome = Left;
    fn name() -> Cow<'static, str> {
        "worker".into()
    }
}

impl Logic<Msg> for Worker {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Started, out: &mut Out<Msg, Self>| out.command(Do::Enqueue))
            .on(|this: &mut Self, left: &Left, out: &mut Out<Msg, Self>| {
                if left.0 > 0 {
                    out.command(Do::Work);
                } else if this.stops {
                    out.send(ShutdownRequested);
                }
            });
    }
}

struct Queue {
    jobs: Shared<u32>,
    adds: u32,
    takes: u64,
}

impl Adapter for Queue {
    type Ecosystem = Sim;
    type Command = Do;
    type Outcome = Left;
    fn execute(&mut self, command: Do, cx: &mut SimCx<Left>) {
        let left = self.jobs.change(cx, |jobs| {
            *jobs = match command {
                Do::Enqueue => jobs.saturating_add(self.adds),
                Do::Work => jobs.saturating_sub(1),
            };
            *jobs
        });
        let VirtualTime(now) = cx.now();
        cx.schedule_at(VirtualTime(now.saturating_add(self.takes)), Left(left));
    }
}

fn queue(jobs: &Shared<u32>, adds: u32, takes: u64) -> Queue {
    Queue {
        jobs: jobs.clone(),
        adds,
        takes,
    }
}

fn one_worker(jobs: Shared<u32>) -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>> {
    App::builder().add_plugin((Worker { stops: true }, queue(&jobs, 2, 0)))
}

/// Two workers, whose adapters take so long for each Command.
fn two_workers(
    jobs: &Shared<u32>,
    adds: u32,
    takes: [u64; 2],
) -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg> + use<>> {
    let [a, b] = takes.map(|takes| queue(jobs, adds, takes));
    App::builder()
        .add_plugin((Worker { stops: true }, a))
        .add_plugin((Worker { stops: false }, b))
}

/// Four workers, none of which stops the instance.
fn four_workers(
    jobs: &Shared<u32>,
    takes: [u64; 4],
) -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg> + use<>> {
    let [a, b, c, d] = takes.map(|takes| queue(jobs, 1, takes));
    App::builder()
        .add_plugin((Worker { stops: false }, a))
        .add_plugin((Worker { stops: false }, b))
        .add_plugin((Worker { stops: false }, c))
        .add_plugin((Worker { stops: false }, d))
}

/// Asks once and holds Stopping open until the answer is there.
#[derive(Default)]
struct Asks {
    answered: bool,
    held: Option<HoldKey>,
}

/// Tells its adapter to close once the operator stops the instance.
#[derive(Default)]
struct Closes {
    held: Option<HoldKey>,
}

impl LogicDefinition for Asks {
    type Command = Do;
    type Outcome = Left;
    fn name() -> Cow<'static, str> {
        "asks".into()
    }
}

impl LogicDefinition for Closes {
    type Command = Do;
    type Outcome = Left;
    fn name() -> Cow<'static, str> {
        "closes".into()
    }
}

impl Logic<Msg> for Asks {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
            out.command(Do::Enqueue);
            out.send(Tick);
        })
        .on(|_: &mut Self, _: &Tick, _: &mut Out<Msg, Self>| {})
        .on(
            |this: &mut Self, _: &ShutdownRequested, out: &mut Out<Msg, Self>| {
                if !this.answered {
                    this.held = out.hold("the answer");
                }
            },
        )
        .on(|this: &mut Self, _: &Left, out: &mut Out<Msg, Self>| {
            if !this.answered {
                this.answered = true;
                out.command(Do::Work);
            }
            if let Some(key) = this.held.take() {
                out.release(key);
            }
        });
    }
}

impl Logic<Msg> for Closes {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(
            |this: &mut Self, _: &ShutdownRequested, out: &mut Out<Msg, Self>| {
                this.held = out.hold("close");
                out.command(Do::Enqueue);
            },
        )
        .on(|this: &mut Self, _: &Left, out: &mut Out<Msg, Self>| {
            if let Some(key) = this.held.take() {
                out.release(key);
            }
        });
    }
}

/// An Outcome that another one overtakes only once the operator stops the
/// instance.
fn closing(jobs: &Shared<u32>) -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg> + use<>> {
    App::builder()
        .add_plugin((Asks::default(), queue(jobs, 1, 0)))
        .add_plugin((Closes::default(), queue(jobs, 1, 0)))
}

fn exploration<B: Fn(Explorer<'_>)>(settings: &Settings, body: B) -> Exploration<'_, B> {
    Exploration {
        settings,
        body,
        seen: Seen::default(),
        bases: Vec::new(),
        coverage: Coverage::new("every_run", settings),
        logs: Vec::new(),
    }
}

/// Tries every plan in the plain way: each count is chosen together with its
/// fault, whether or not the run gets that far.
fn plainly<B: Fn(Explorer<'_>)>(naive: &mut Exploration<'_, B>, plan: &Plan, most: u64) {
    let run = naive
        .run(plan.clone(), Last::None, Vec::new())
        .unwrap_or_else(|failure| panic!("{failure}"));
    let after = plan.faults.last().map(|f| f.place);
    let settings = naive.settings.clone();
    for point in &run.points {
        if after.is_some_and(|after| point.place <= after) {
            continue;
        }
        let faults: Vec<Fault> = match &point.what {
            What::Carried { .. } if !settings.power_stays_on => settings
                .times_off()
                .map(|off| Fault::PowerLoss { off })
                .collect(),
            What::Due if !settings.outcomes_on_time => (1..=most)
                .map(|clock_moves| Fault::LateOutcome { clock_moves })
                .collect(),
            What::Delivered if !settings.never_stopped => vec![Fault::Stop],
            What::Batch if !settings.one_instance => [None]
                .into_iter()
                .chain((1..=9).map(Some).filter(|_| !settings.power_stays_on))
                .map(|commands| Fault::SecondInstance { commands })
                .collect(),
            _ => vec![],
        };
        for fault in faults {
            let mut plan = plan.clone();
            plan.faults.push(PlannedFault {
                place: point.place,
                fault,
            });
            if plan.weight() <= settings.faults {
                plainly(naive, &plan, most);
            }
        }
    }
}

fn assert_nothing_is_missed<B: Fn(Explorer<'_>)>(settings: &Settings, body: B) {
    let settings = settings.clone().thorough().run_all();
    let text = |log: &Vec<Rc<Event>>| log.iter().map(|e| e.describe()).collect::<Vec<_>>();
    let mut explored = exploration(&settings, &body);
    explored.all().unwrap_or_else(|failure| panic!("{failure}"));
    let runs: BTreeSet<Vec<String>> = explored.logs.iter().map(text).collect();

    let mut naive = exploration(&settings, &body);
    naive.bases = explored.bases.clone();
    let most = explored
        .bases
        .first()
        .map_or(0, |base| base.clock_moves)
        .saturating_add(2);
    plainly(&mut naive, &Plan::default(), most);
    let plain: BTreeSet<Vec<String>> = naive.logs.iter().map(text).collect();
    if let Some(missed) = plain.difference(&runs).next() {
        panic!(
            "{} of {} different runs were missed, such as {missed:#?}",
            plain.difference(&runs).count(),
            plain.len()
        );
    }
    assert!(runs.is_subset(&plain), "a run that no plan describes");
}

#[test]
fn no_run_is_missed_with_second_instances() {
    let settings = Settings::default()
        .faults(3)
        .never_stopped()
        .outcomes_on_time();
    assert_nothing_is_missed(&settings, |sim| {
        sim.run(0, one_worker);
    });
}

#[test]
fn no_run_is_missed_with_late_outcomes() {
    let settings = Settings::default()
        .faults(3)
        .never_stopped()
        .power_stays_on()
        .one_instance();
    for adds in [0, 1] {
        for takes in [[0, 0], [1, 2], [2, 2], [3, 1], [3, 2]] {
            assert_nothing_is_missed(&settings, |sim| {
                sim.run(0, |jobs| two_workers(&jobs, adds, takes));
            });
        }
    }
    // Two late ones can come through at the clock's last move.
    for takes in [[2, 2, 3, 1], [1, 2, 3, 3], [0, 1, 1, 2]] {
        assert_nothing_is_missed(&settings, |sim| {
            sim.run(0, |jobs| four_workers(&jobs, takes));
        });
    }
}

#[test]
fn no_run_is_missed_when_a_second_instance_moves_the_clock() {
    let settings = Settings::default()
        .faults(3)
        .never_stopped()
        .power_stays_on();
    for takes in [[3, 2], [1, 1]] {
        assert_nothing_is_missed(&settings, |sim| {
            sim.run(0, |jobs| two_workers(&jobs, 1, takes));
        });
    }
}

#[test]
fn no_run_is_missed_with_every_fault() {
    let settings = Settings::default()
        .faults(2)
        .back_within(VirtualDuration(4));
    for takes in [[3, 2], [1, 1], [0, 2]] {
        assert_nothing_is_missed(&settings, |sim| {
            sim.run(0, |jobs| two_workers(&jobs, 1, takes));
        });
    }
}

#[test]
fn a_later_stop_can_let_an_outcome_be_overtaken() {
    let settings = Settings::default()
        .faults(3)
        .power_stays_on()
        .one_instance();
    assert_nothing_is_missed(&settings, |sim| {
        sim.run(0, |jobs| closing(&jobs));
    });

    // The answer waits, and the other plugin's adapter goes first.
    let mut explored = exploration(&settings, |sim| {
        sim.run(0, |jobs| closing(&jobs));
    });
    explored.all().unwrap_or_else(|failure| panic!("{failure}"));
    let overtaken = explored.logs.iter().any(|log| {
        let by: Vec<String> = log
            .iter()
            .filter(|event| matches!(***event, Event::Carried { instance: 1, .. }))
            .map(|event| event.describe())
            .collect();
        matches!(&by[..], [asked, closed, noted]
            if asked.contains("asks") && closed.contains("closes") && noted.contains("asks"))
    });
    assert!(overtaken, "the answer was never late enough");
}
