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
fn a_draw_follows_its_seed_and_stays_below_the_total() {
    let drawn = |seed| {
        let mut draw = Draw(seed);
        core::iter::from_fn(move || draw.below(50))
            .take(200)
            .collect::<Vec<_>>()
    };
    assert_eq!(drawn(1), drawn(1));
    assert_ne!(drawn(1), drawn(2));
    assert_eq!(
        drawn(1).into_iter().collect::<BTreeSet<_>>().last(),
        Some(&49)
    );
    assert_eq!(Draw(1).below(0), None);
}

#[test]
fn a_due_outcome_is_told_by_the_number_of_its_command() {
    let due = |number| Event::Due {
        instance: 1,
        by: "`a` (plugin #0)".into(),
        command: "Work".into(),
        number,
        outcome: "Left(0)".into(),
        at: VirtualTime(3),
    };
    assert_eq!(due(0), due(0));
    assert_ne!(due(0), due(1));
    assert_eq!(
        due(1).describe(),
        "the Outcome `Left(0)` of `Work`, Command 2 of instance 1, was due for `a` (plugin #0) at 3 ms"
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
    /// Notes something down, with no Outcome.
    Note,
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
        let answers = !matches!(command, Do::Note);
        let left = self.jobs.change(cx, |jobs| {
            *jobs = match command {
                Do::Enqueue => jobs.saturating_add(self.adds),
                Do::Work => jobs.saturating_sub(1),
                Do::Note => *jobs,
            };
            *jobs
        });
        let VirtualTime(now) = cx.now();
        if answers {
            cx.schedule_at(VirtualTime(now.saturating_add(self.takes)), Left(left));
        }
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

/// Gives several Commands at once when it starts.
#[derive(Clone, Copy)]
struct Burst {
    commands: u32,
    /// How many more it gives, one for each Outcome.
    more: u32,
    /// How many Outcomes are left before it stops the instance, if it does.
    stops_after: Option<u32>,
}

impl LogicDefinition for Burst {
    type Command = Do;
    type Outcome = Left;
    fn name() -> Cow<'static, str> {
        "burst".into()
    }
}

impl Logic<Msg> for Burst {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|this: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
            for _ in 0..this.commands {
                out.command(Do::Enqueue);
            }
        })
        .on(|this: &mut Self, _: &Left, out: &mut Out<Msg, Self>| {
            if let Some(more) = this.more.checked_sub(1) {
                this.more = more;
                out.command(Do::Enqueue);
            }
            this.stops_after = this.stops_after.map(|left| left.saturating_sub(1));
            if this.stops_after == Some(0) {
                out.send(ShutdownRequested);
            }
        });
    }
}

/// Gives one Command, and notes its Outcome down.
struct Notes;

impl LogicDefinition for Notes {
    type Command = Do;
    type Outcome = Left;
    fn name() -> Cow<'static, str> {
        "notes".into()
    }
}

impl Logic<Msg> for Notes {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Started, out: &mut Out<Msg, Self>| out.command(Do::Enqueue))
            .on(|_: &mut Self, _: &Left, out: &mut Out<Msg, Self>| out.command(Do::Note));
    }
}

/// An adapter with several Outcomes on the way, beside another one with one.
/// `takes` is how long each of the two takes for a Command.
fn burst_and_notes(
    jobs: &Shared<u32>,
    burst: Burst,
    takes: [u64; 2],
) -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg> + use<>> {
    let [a, b] = takes.map(|takes| queue(jobs, 1, takes));
    App::builder().add_plugin((burst, a)).add_plugin((Notes, b))
}

fn exploration<B: Fn(Trial<'_>)>(settings: &Settings, body: B) -> Exploration<'_, B> {
    Exploration {
        settings,
        body,
        seen: Seen::default(),
        bases: Vec::new(),
        coverage: Coverage::new("every_run", settings),
        logs: Vec::new(),
    }
}

/// Tries every plan in the plain way: each count, and the far end, is chosen
/// together with its fault, whether or not the run gets that far.
fn plainly<B: Fn(Trial<'_>)>(naive: &mut Exploration<'_, B>, plan: &Plan, most: u64) {
    let run = naive
        .run(plan.clone(), Last::None, Vec::new())
        .unwrap_or_else(|failure| panic!("{failure}"));
    let after = plan.faults.last().map(|f| f.place);
    let settings = naive.settings.clone();
    // An instance stands still once after a Command, and not again before the
    // next one.
    let freeze = |thawed: bool| {
        let lasts = settings.freeze().filter(|_| !thawed);
        lasts.map(|lasts| Fault::Freeze { lasts })
    };
    for point in &run.points {
        if after.is_some_and(|after| point.place <= after) {
            continue;
        }
        let faults: Vec<Fault> = match &point.what {
            What::Carried { thawed, .. } => settings
                .times_off()
                .filter(|_| !settings.power_stays_on)
                .map(|off| Fault::PowerLoss { off })
                .chain(freeze(*thawed))
                .collect(),
            What::SecondCarried { thawed, .. } => freeze(*thawed).into_iter().collect(),
            What::Due if !settings.outcomes_on_time => (1..=most)
                .chain([FAR_END])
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

fn assert_nothing_is_missed<B: Fn(Trial<'_>)>(settings: &Settings, body: B) {
    let settings = settings.clone().thorough().run_all();
    let text = |log: &Vec<Rc<Event>>| log.iter().map(|e| e.describe()).collect::<Vec<_>>();
    let mut explored = exploration(&settings, &body);
    explored.all().unwrap_or_else(|failure| panic!("{failure}"));
    let runs: BTreeSet<Vec<String>> = explored.logs.iter().map(text).collect();

    let mut naive = exploration(&settings, &body);
    naive.bases = explored.bases.clone();
    // Further than any of these programs goes while an Outcome waits, unless
    // it is told to stop before.
    let most = settings.clock_moves.unwrap_or(12);
    assert!(
        explored.coverage.stopped_at.is_none() || settings.clock_moves.is_some(),
        "it goes further than the plain plans"
    );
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
        .outcomes_on_time()
        .thaws_within(VirtualDuration(0));
    assert_nothing_is_missed(&settings, |trial| {
        trial.run(0, one_worker);
    });
}

#[test]
fn no_run_is_missed_with_late_outcomes() {
    let settings = Settings::default()
        .faults(3)
        .never_stopped()
        .power_stays_on()
        .one_instance()
        .thaws_within(VirtualDuration(0));
    for adds in [0, 1] {
        for takes in [[0, 0], [1, 2], [2, 2], [3, 1], [3, 2]] {
            assert_nothing_is_missed(&settings, |trial| {
                trial.run(0, |jobs| two_workers(&jobs, adds, takes));
            });
        }
    }
    // Two late ones can come through at the clock's last move.
    for takes in [[2, 2, 3, 1], [1, 2, 3, 3], [0, 1, 1, 2]] {
        assert_nothing_is_missed(&settings, |trial| {
            trial.run(0, |jobs| four_workers(&jobs, takes));
        });
    }
}

#[test]
fn no_run_is_missed_with_several_outcomes_on_the_way_in_one_adapter() {
    let settings = Settings::default()
        .never_stopped()
        .power_stays_on()
        .one_instance()
        .thaws_within(VirtualDuration(0));
    let burst = |commands, more, stops_after| Burst {
        commands,
        more,
        stops_after,
    };
    // One that has waited long enough can also stand behind one that is let go
    // only because nothing else is left to do. That takes four faults.
    let cases = [
        (3, burst(2, 0, None)),
        (3, burst(2, 0, Some(2))),
        (3, burst(3, 0, None)),
        (4, burst(2, 0, None)),
        (4, burst(2, 2, None)),
        (5, burst(2, 2, None)),
    ];
    for (faults, burst) in cases {
        for takes in [[0, 1], [1, 0], [1, 1], [2, 1], [1, 2]] {
            let settings = settings.clone().faults(faults);
            assert_nothing_is_missed(&settings, |trial| {
                trial.run(0, |jobs| burst_and_notes(&jobs, burst, takes));
            });
        }
    }
}

/// Counts to `most`, one each millisecond, until the instance stops.
struct Ticks {
    most: u32,
}

impl LogicDefinition for Ticks {
    type Command = Do;
    type Outcome = Left;
    fn name() -> Cow<'static, str> {
        "ticks".into()
    }
}

impl Logic<Msg> for Ticks {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Started, out: &mut Out<Msg, Self>| out.command(Do::Note))
            .on(|this: &mut Self, _: &Left, out: &mut Out<Msg, Self>| {
                if let Some(most) = this.most.checked_sub(1) {
                    this.most = most;
                    out.command(Do::Enqueue);
                }
            });
    }
}

/// Answers every Command after 1 ms, and adds one job for each.
struct Clock(Shared<u32>);

impl Adapter for Clock {
    type Ecosystem = Sim;
    type Command = Do;
    type Outcome = Left;
    fn execute(&mut self, _: Do, cx: &mut SimCx<Left>) {
        let ticks = self.0.change(cx, |ticks| {
            *ticks = ticks.saturating_add(1);
            *ticks
        });
        let VirtualTime(now) = cx.now();
        cx.schedule_at(VirtualTime(now.saturating_add(1)), Left(ticks));
    }
}

/// A worker that is done at once, beside ticks that go on until then.
fn stops_ticking(
    ticks: &Shared<u32>,
    most: u32,
) -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg> + use<>> {
    let done = Burst {
        commands: 1,
        more: 0,
        stops_after: Some(1),
    };
    App::builder()
        .add_plugin((done, queue(ticks, 0, 0)))
        .add_plugin((Ticks { most }, Clock(ticks.clone())))
}

#[test]
fn no_run_is_missed_when_work_goes_on_only_while_an_outcome_waits() {
    let settings = Settings::default()
        .faults(3)
        .never_stopped()
        .power_stays_on()
        .one_instance()
        .thaws_within(VirtualDuration(0));
    // The clock never moves without a fault.
    assert_nothing_is_missed(&settings, |trial| {
        trial.run(0, |ticks| stops_ticking(&ticks, 6));
    });
    // The clock stops before the largest count, at it, and after it.
    let largest = |most| Settings {
        clock_moves: Some(most),
        ..settings.clone()
    };
    for most in 1..=8 {
        assert_nothing_is_missed(&largest(most), |trial| {
            trial.run(0, |ticks| stops_ticking(&ticks, 4));
        });
        assert_nothing_is_missed(&largest(most), |trial| {
            trial.run(0, |jobs| two_workers(&jobs, 1, [1, 2]));
        });
    }
    assert_nothing_is_missed(&largest(4), |trial| {
        trial.run(0, |ticks| stops_ticking(&ticks, u32::MAX));
    });

    let settings = settings.faults(2);
    let mut explored = exploration(&settings, |trial| {
        trial.run(0, |ticks| stops_ticking(&ticks, u32::MAX));
    });
    explored.all().unwrap_or_else(|failure| panic!("{failure}"));
    let text = explored.coverage.to_string();
    assert!(text.contains("by up to 20 clock moves"), "{text}");
    assert!(
        text.contains("not tried: an answer late by more than 20 clock moves"),
        "{text}"
    );
}

#[test]
fn no_run_is_missed_when_a_second_instance_moves_the_clock() {
    let settings = Settings::default()
        .faults(3)
        .never_stopped()
        .power_stays_on()
        .thaws_within(VirtualDuration(0));
    for takes in [[3, 2], [1, 1]] {
        assert_nothing_is_missed(&settings, |trial| {
            trial.run(0, |jobs| two_workers(&jobs, 1, takes));
        });
    }
}

#[test]
fn no_run_is_missed_with_every_fault() {
    let settings = Settings::default()
        .faults(2)
        .power_back_within(VirtualDuration(4))
        .thaws_within(VirtualDuration(2));
    for takes in [[3, 2], [1, 1], [0, 2]] {
        assert_nothing_is_missed(&settings, |trial| {
            trial.run(0, |jobs| two_workers(&jobs, 1, takes));
        });
    }
}

#[test]
fn no_run_is_missed_with_freezes_and_second_instances() {
    // The time off is shorter than a freeze, so a power loss right after one
    // leaves a World and a time that no single fault does.
    let settings = Settings::default()
        .faults(3)
        .never_stopped()
        .outcomes_on_time()
        .power_back_within(VirtualDuration(1))
        .thaws_within(VirtualDuration(5));
    assert_nothing_is_missed(&settings, |trial| {
        trial.run(0, one_worker);
    });
}

#[test]
fn no_run_is_missed_with_freezes_in_a_batch() {
    let settings = Settings::default()
        .faults(3)
        .one_instance()
        .outcomes_on_time()
        .power_back_within(VirtualDuration(1))
        .thaws_within(VirtualDuration(5));
    let burst = Burst {
        commands: 3,
        more: 1,
        stops_after: Some(4),
    };
    assert_nothing_is_missed(&settings, |trial| {
        trial.run(0, |jobs| {
            App::builder().add_plugin((burst, queue(&jobs, 1, 2)))
        });
    });
}

#[test]
fn no_run_is_missed_with_freezes_and_late_outcomes() {
    for lasts in [1, 2, 7] {
        let settings = Settings::default()
            .faults(3)
            .never_stopped()
            .power_stays_on()
            .one_instance()
            .thaws_within(VirtualDuration(lasts));
        for takes in [[3, 2], [1, 1], [0, 2]] {
            assert_nothing_is_missed(&settings, |trial| {
                trial.run(0, |jobs| two_workers(&jobs, 1, takes));
            });
        }
        // Work goes on by itself up to the largest count, and past it.
        let largest = Settings {
            clock_moves: Some(3),
            ..settings
        };
        assert_nothing_is_missed(&largest, |trial| {
            trial.run(0, |ticks| stops_ticking(&ticks, 5));
        });
    }
}

#[test]
fn a_later_stop_can_let_an_outcome_be_overtaken() {
    let settings = Settings::default()
        .faults(3)
        .power_stays_on()
        .one_instance()
        .thaws_within(VirtualDuration(0));
    assert_nothing_is_missed(&settings, |trial| {
        trial.run(0, |jobs| closing(&jobs));
    });

    // The answer waits, and the other plugin's adapter goes first.
    let mut explored = exploration(&settings, |trial| {
        trial.run(0, |jobs| closing(&jobs));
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
