//! What each fault does to a run, which correct programs survive it, and how
//! each kind of failure is reported.
#![allow(clippy::expect_used, clippy::panic, reason = "tests")]

extern crate alloc;

use alloc::borrow::Cow;
use alloc::collections::BTreeSet;
use alloc::sync::Arc;
use core::hash::{Hash, Hasher};
use core::panic::AssertUnwindSafe;
use core::sync::atomic::{AtomicU32, Ordering};
use std::collections::HashSet;
use std::panic::catch_unwind;
use std::sync::Mutex;
use std::time::SystemTime;

use ganzir::{
    Adapter, App, AppBuilder, HoldKey, Logic, LogicDefinition, Out, Plugins, ShutdownRequested,
    Started, Starting, Wiring,
};
use ganzir_ecosystem_sim::{Sim, SimCx, VirtualDuration, VirtualTime};
use ganzir_explore::{
    Coverage, Failure, FailureKind, Fault, Settings, Shared, TEN_YEARS, Trial, explore,
};

/// The outcome of a [`Write`], back from the adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wrote(pub u32);
ganzir_macros::outcome!(Wrote);
ganzir_macros::messages! { pub enum Msg { Wrote(Wrote) } }

/// Tells the adapter to write a number, and to answer after a while.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Write {
    number: u32,
    takes: u64,
}

/// What was written, and when.
type Notes = Vec<(u32, u64)>;

struct Notebook(Shared<Notes>);

impl Adapter for Notebook {
    type Ecosystem = Sim;
    type Command = Write;
    type Outcome = Wrote;
    fn execute(&mut self, Write { number, takes }: Write, cx: &mut SimCx<Wrote>) {
        let now = cx.now().0;
        self.0.change(cx, |notes| notes.push((number, now)));
        cx.schedule_at(VirtualTime(now + takes), Wrote(number));
    }
}

/// Logic given as plain functions, so each test shows its own.
struct Script {
    started: fn(&mut Out<Msg, Self>),
    wrote: fn(u32, &mut Out<Msg, Self>),
    /// Starts under a Hold, which the Outcome of a Write of 0 releases.
    hold: bool,
    held: Option<HoldKey>,
}

impl LogicDefinition for Script {
    type Command = Write;
    type Outcome = Wrote;
    fn name() -> Cow<'static, str> {
        "script".into()
    }
}

impl Logic<Msg> for Script {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|this: &mut Self, _: &Starting, out: &mut Out<Msg, Self>| {
            if this.hold {
                this.held = out.hold("open the notebook");
                out.command(write(0, 0));
            }
        })
        .on(|this: &mut Self, _: &Started, out: &mut Out<Msg, Self>| (this.started)(out))
        .on(|this: &mut Self, wrote: &Wrote, out: &mut Out<Msg, Self>| {
            if let Some(key) = this.held.take_if(|_| wrote.0 == 0) {
                out.release(key);
            } else {
                (this.wrote)(wrote.0, out);
            }
        });
    }
}

fn write(number: u32, takes: u64) -> Write {
    Write { number, takes }
}

fn script(started: fn(&mut Out<Msg, Script>), wrote: fn(u32, &mut Out<Msg, Script>)) -> Script {
    Script {
        started,
        wrote,
        hold: false,
        held: None,
    }
}

/// Writes 1, and stops once that is done.
fn write_and_stop() -> Script {
    script(
        |out| out.command(write(1, 0)),
        |_, out| out.send(ShutdownRequested),
    )
}

/// Ignores everything.
fn idle() -> Script {
    script(|_| {}, |_, _| {})
}

fn one(script: Script, world: Shared<Notes>) -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>> {
    App::builder().add_plugin((script, Notebook(world)))
}

fn two(a: Script, b: Script, world: Shared<Notes>) -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>> {
    App::builder()
        .add_plugin((a, Notebook(world.clone())))
        .add_plugin((b, Notebook(world)))
}

/// Explores `application` and returns every world it ended in.
fn ends<P: Plugins<Sim, Msg>>(
    settings: &Settings,
    application: impl Fn(Shared<Notes>) -> AppBuilder<Sim, Msg, P>,
) -> (BTreeSet<Notes>, Result<Coverage, Failure>) {
    let ends = Mutex::new(BTreeSet::new());
    let result = explore("the_test", settings, |trial| {
        let end = trial.run(vec![], &application);
        ends.lock().expect("one thread").insert(end);
    });
    (ends.into_inner().expect("one thread"), result)
}

fn only_power() -> Settings {
    Settings::default()
        .one_instance()
        .never_stopped()
        .outcomes_on_time()
}

fn only_late() -> Settings {
    Settings::default()
        .one_instance()
        .never_stopped()
        .power_stays_on()
}

fn only_stop() -> Settings {
    Settings::default()
        .one_instance()
        .power_stays_on()
        .outcomes_on_time()
}

fn only_second() -> Settings {
    Settings::default().never_stopped().outcomes_on_time()
}

#[test]
fn a_power_loss_in_a_batch_leaves_the_rest_of_it_undone() {
    let (ends, result) = ends(&only_power(), |w| {
        let both = script(
            |out| {
                out.command(write(1, 0));
                out.command(write(2, 0));
            },
            |n, out| {
                if n == 2 {
                    out.send(ShutdownRequested);
                }
            },
        );
        one(both, w)
    });
    result.unwrap_or_else(|f| panic!("{f}"));
    let late = TEN_YEARS.0;
    let expected: BTreeSet<Notes> = [
        vec![(1, 0), (2, 0)],
        // The power went after the first of the two.
        vec![(1, 0), (1, 0), (2, 0)],
        vec![(1, 0), (1, late), (2, late)],
        vec![(1, 0), (2, 0), (1, 0), (2, 0)],
        vec![(1, 0), (2, 0), (1, late), (2, late)],
    ]
    .into();
    assert_eq!(ends, expected);
}

#[test]
fn a_late_outcome_is_overtaken_by_another_adapters() {
    // Each plugin writes its next number once the one before is done. The run
    // stops when 13 is done.
    let application = |w| {
        let a = script(
            |out| out.command(write(1, 10)),
            |n, out| {
                if n == 1 {
                    out.command(write(2, 0));
                }
            },
        );
        let b = script(
            |out| out.command(write(11, 20)),
            |n, out| match n {
                11 | 12 => out.command(write(n + 1, 20)),
                _ => out.send(ShutdownRequested),
            },
        );
        two(a, b, w)
    };
    let (ends, result) = ends(&only_late().faults(2), application);
    let covered = result.unwrap_or_else(|f| panic!("{f}"));
    let second_write: BTreeSet<Option<u64>> = ends
        .iter()
        .map(|notes| notes.iter().find(|(n, _)| *n == 2).map(|(_, at)| *at))
        .collect();
    // On time at 10, after one more move at 20, and after two at 40.
    assert!(second_write.contains(&Some(10)), "{ends:?}");
    assert!(second_write.contains(&Some(20)), "{ends:?}");
    assert!(second_write.contains(&Some(40)), "{ends:?}");
    assert!(covered.largest_clock_moves() >= 2, "{covered}");
}

#[test]
fn a_late_outcome_comes_through_although_the_application_is_busy() {
    /// Its first Outcome comes after `first` ms. From then on it asks for the
    /// next one at once, until the instance stops.
    struct Ticks {
        first: u64,
        stopping: bool,
    }
    impl LogicDefinition for Ticks {
        type Command = Write;
        type Outcome = Wrote;
        fn name() -> Cow<'static, str> {
            "ticks".into()
        }
    }
    impl Logic<Msg> for Ticks {
        fn wire(w: &mut Wiring<Self, Msg>) {
            w.on(|this: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
                out.command(write(2, this.first));
            })
            .on(|this: &mut Self, _: &Wrote, out: &mut Out<Msg, Self>| {
                if !this.stopping {
                    out.command(write(2, 0));
                }
            })
            .on(
                |this: &mut Self, _: &ShutdownRequested, _: &mut Out<Msg, Self>| {
                    this.stopping = true;
                },
            );
        }
    }
    for (first, faults) in [(0, 1), (0, 2), (1, 1), (1, 2)] {
        let application = |w: Shared<Notes>| {
            let ticks = Ticks {
                first,
                stopping: false,
            };
            App::<Sim, Msg>::builder()
                .add_plugin((write_and_stop(), Notebook(w.clone())))
                .add_plugin((ticks, Notebook(w)))
        };
        let settings = only_late().faults(faults).max_steps(200);
        let (_, result) = ends(&settings, application);
        result.unwrap_or_else(|f| panic!("{first} ms, {faults} faults: {f}"));
    }

    let failure = explore("busy", &only_late().max_steps(200), |trial| {
        let end = trial.run(vec![], |w: Shared<Notes>| {
            let ticks = Ticks {
                first: 0,
                stopping: false,
            };
            App::<Sim, Msg>::builder()
                .add_plugin((write_and_stop(), Notebook(w.clone())))
                .add_plugin((ticks, Notebook(w)))
        });
        assert!(end.len() < 20, "too many ticks");
    })
    .expect_err("it ticks while the Outcome waits")
    .to_string();
    assert!(
        failure.contains("late: after 0 ms, in which the instance had taken many steps."),
        "{failure}"
    );
}

#[test]
fn an_outcome_is_late_also_after_many_steps_at_one_time() {
    /// How many rows are still to be read.
    #[derive(Debug, Clone, PartialEq, Eq)]
    struct Row(u32);
    ganzir_macros::fact!(Row);
    ganzir_macros::messages! { enum Import { Wrote(Wrote), Row(Row) } }

    /// Reads many rows at 0 ms, one step for each, then commits and stops.
    struct Reader;
    impl LogicDefinition for Reader {
        type Command = Write;
        type Outcome = Wrote;
        fn name() -> Cow<'static, str> {
            "reader".into()
        }
    }
    impl Logic<Import> for Reader {
        fn wire(w: &mut Wiring<Self, Import>) {
            w.on(|_: &mut Self, _: &Started, out: &mut Out<Import, Self>| out.send(Row(1_200)))
                .on(
                    |_: &mut Self, row: &Row, out: &mut Out<Import, Self>| match row.0 {
                        0 => out.command(write(1, 0)),
                        n => out.send(Row(n - 1)),
                    },
                )
                .on(|_: &mut Self, _: &Wrote, out: &mut Out<Import, Self>| {
                    out.send(ShutdownRequested);
                });
        }
    }

    /// Gives up after 1 ms, unless the instance has stopped by then.
    struct Timeout;
    impl LogicDefinition for Timeout {
        type Command = Write;
        type Outcome = Wrote;
        fn name() -> Cow<'static, str> {
            "timeout".into()
        }
    }
    impl Logic<Import> for Timeout {
        fn wire(w: &mut Wiring<Self, Import>) {
            w.on(|_: &mut Self, _: &Started, out: &mut Out<Import, Self>| out.command(write(2, 1)))
                .on(|_: &mut Self, wrote: &Wrote, out: &mut Out<Import, Self>| {
                    if wrote.0 == 2 {
                        out.command(write(3, 0));
                    }
                });
        }
    }

    let gave_up = Mutex::new(false);
    let covered = explore("import", &only_late(), |trial| {
        let end = trial.run(vec![], |w: Shared<Notes>| {
            App::<Sim, Import>::builder()
                .add_plugin((Reader, Notebook(w.clone())))
                .add_plugin((Timeout, Notebook(w)))
        });
        *gave_up.lock().expect("one thread") |= end.iter().any(|(n, _)| *n == 3);
    })
    .unwrap_or_else(|f| panic!("{f}"));
    assert!(gave_up.into_inner().expect("one thread"), "{covered}");
    assert!(
        !covered.to_string().contains("not tried in full"),
        "{covered}"
    );
}

#[test]
fn a_program_that_polls_for_each_answer_passes_under_any_step_limit() {
    /// Tells the poller whether to poll.
    #[derive(Debug, Clone, PartialEq, Eq)]
    struct Poll(bool);
    ganzir_macros::fact!(Poll);
    /// How many steps to take before the first question.
    #[derive(Debug, Clone, PartialEq, Eq)]
    struct Row(u64);
    ganzir_macros::fact!(Row);
    ganzir_macros::messages! { enum Polled { Wrote(Wrote), Poll(Poll), Row(Row) } }

    /// Asks once so many rows are read, and again after 5 ms.
    struct Asker {
        rows: u64,
    }
    impl LogicDefinition for Asker {
        type Command = Write;
        type Outcome = Wrote;
        fn name() -> Cow<'static, str> {
            "asker".into()
        }
    }
    impl Logic<Polled> for Asker {
        fn wire(w: &mut Wiring<Self, Polled>) {
            w.on(
                |this: &mut Self, _: &Started, out: &mut Out<Polled, Self>| {
                    out.send(Row(this.rows));
                },
            )
            .on(|_: &mut Self, row: &Row, out: &mut Out<Polled, Self>| {
                if let Some(rows) = row.0.checked_sub(1) {
                    out.send(Row(rows));
                } else {
                    out.command(write(1, 0));
                    out.send(Poll(true));
                }
            })
            .on(|_: &mut Self, wrote: &Wrote, out: &mut Out<Polled, Self>| {
                if wrote.0 == 1 {
                    out.send(Poll(false));
                    out.command(write(2, 5));
                } else {
                    out.send(ShutdownRequested);
                }
            });
        }
    }

    /// Polls in no virtual time until each answer is there.
    struct Poller {
        on: bool,
    }
    impl LogicDefinition for Poller {
        type Command = Write;
        type Outcome = Wrote;
        fn name() -> Cow<'static, str> {
            "poller".into()
        }
    }
    impl Logic<Polled> for Poller {
        fn wire(w: &mut Wiring<Self, Polled>) {
            w.on(
                |this: &mut Self, poll: &Poll, out: &mut Out<Polled, Self>| {
                    this.on = poll.0;
                    out.command(if poll.0 { write(9, 0) } else { write(8, 5) });
                },
            )
            .on(
                |this: &mut Self, wrote: &Wrote, out: &mut Out<Polled, Self>| {
                    this.on |= wrote.0 == 8;
                    if this.on {
                        out.command(write(9, 0));
                    }
                },
            )
            .on(
                |this: &mut Self, _: &ShutdownRequested, _: &mut Out<Polled, Self>| {
                    this.on = false;
                },
            );
        }
    }
    for (max_steps, rows) in [(100, 0), (200, 0), (400, 0), (1_000, 850)] {
        for faults in [0, 1, 2] {
            let settings = only_late().faults(faults).max_steps(max_steps);
            let covered = explore("poll", &settings, |trial| {
                trial.run(vec![], |w: Shared<Notes>| {
                    App::<Sim, Polled>::builder()
                        .add_plugin((Asker { rows }, Notebook(w.clone())))
                        .add_plugin((Poller { on: false }, Notebook(w)))
                });
            })
            .unwrap_or_else(|f| panic!("{max_steps} steps, {rows} rows, {faults} faults: {f}"));
            let hurried = covered.to_string().contains("not tried in full");
            assert_eq!(hurried, faults > 0, "{covered}");
        }
    }
}

#[test]
fn several_late_outcomes_of_one_adapter_repeat() {
    // The first adapter answers both at once, the second one after 1 ms. Once
    // the clock has made its last move, only another adapter's Outcome, or an
    // earlier one of the same adapter, can still overtake a late one.
    let application = |w| {
        let both = script(
            |out| {
                out.command(write(1, 0));
                out.command(write(2, 0));
            },
            |_, _| {},
        );
        let slow = script(|out| out.command(write(3, 1)), |_, _| {});
        two(both, slow, w)
    };
    for faults in 1..=4 {
        let (ends, result) = ends(&only_late().faults(faults), application);
        result.unwrap_or_else(|f| panic!("{faults} faults: {f}"));
        assert_eq!(ends.len(), 1, "{ends:?}");
    }
}

#[test]
fn an_outcome_that_nothing_overtakes_changes_nothing() {
    let (ends, result) = ends(&only_late(), |w| one(write_and_stop(), w));
    let covered = result.unwrap_or_else(|f| panic!("{f}"));
    assert_eq!(ends, [vec![(1, 0)]].into());
    assert_eq!(covered.largest_clock_moves(), 0, "{covered}");
    let text = covered.to_string();
    assert!(
        text.contains("until ten years after nothing else was left to do"),
        "{text}"
    );

    let settings = only_late().time_does_not_matter();
    let covered = explore("quiet", &settings, |trial| {
        trial.run(vec![], |w| one(write_and_stop(), w));
    });
    let text = covered.unwrap_or_else(|f| panic!("{f}")).to_string();
    assert!(
        text.contains("1 time, until nothing else was left to do\n"),
        "{text}"
    );
}

#[test]
fn a_stop_is_followed_by_a_fresh_instance() {
    let (ends, result) = ends(&only_stop(), |w| one(write_and_stop(), w));
    result.unwrap_or_else(|f| panic!("{f}"));
    // Stopped before it wrote, the first instance leaves all to the second.
    assert_eq!(ends, [vec![(1, 0)], vec![(1, 0), (1, 0)]].into());
}

#[test]
fn the_first_instance_goes_on_when_the_second_one_ended() {
    // It writes at once, and is done 7 ms later.
    let (ends, result) = ends(&only_second(), |w| {
        let slow = script(
            |out| out.command(write(1, 7)),
            |_, out| out.send(ShutdownRequested),
        );
        one(slow, w)
    });
    result.unwrap_or_else(|f| panic!("{f}"));
    assert!(ends.contains(&vec![(1, 0), (1, 7)]), "{ends:?}");
    // The second one's power went after its Command, before any time passed.
    assert!(ends.contains(&vec![(1, 0), (1, 0)]), "{ends:?}");
}

#[test]
fn a_late_outcome_may_make_a_program_miss_its_starting_deadline() {
    // Both release a Hold once their first Outcome is there. Either one can
    // be late, and the deadline is the next thing the clock moves to.
    let application = |w| {
        let holding = Script {
            hold: true,
            ..write_and_stop()
        };
        let slow = Script {
            hold: true,
            ..idle()
        };
        two(holding, slow, w)
    };
    for faults in [1, 2] {
        let (ends, result) = ends(&Settings::default().faults(faults), application);
        let covered = result.unwrap_or_else(|f| panic!("{f}"));
        // The late Outcome never arrived, so no count was tried.
        assert_eq!(covered.largest_clock_moves(), 0, "{covered}");
        // A fresh instance started after the deadline, with nothing off.
        let late = |at| at > 0 && at < TEN_YEARS.0;
        assert!(ends.iter().flatten().any(|(_, at)| late(*at)), "{ends:?}");
    }
}

#[test]
fn a_late_outcome_that_never_arrived_is_told_so() {
    // Each plugin releases its Hold once its Outcome is there. A late one is
    // still waiting when Starting's deadline ends the instance.
    let application = |w| {
        let holding = Script {
            hold: true,
            ..write_and_stop()
        };
        let other = Script {
            hold: true,
            ..idle()
        };
        two(holding, other, w)
    };
    let covered = explore("covered", &only_late(), |trial| {
        trial.run(vec![], application);
    })
    .unwrap_or_else(|f| panic!("{f}"));
    let text = covered.to_string();
    assert!(
        text.contains(
            "late Outcome: 3 times, until ten years after nothing else was left to do, or not \
             arrived"
        ),
        "{text}"
    );
    assert!(!text.contains("clock move"), "{text}");

    let failure = explore("reported", &only_late(), |trial| {
        let end = trial.run(vec![], application);
        assert_eq!(end.len(), 3, "an instance started again");
    })
    .expect_err("the first instance misses its deadline")
    .to_string();
    assert!(
        failure.contains("was late, and it had not arrived when that instance ended."),
        "{failure}"
    );
    assert!(!failure.contains("clock move"), "{failure}");
}

#[test]
fn a_restart_with_fewer_steps_left_is_not_skipped() {
    #[derive(Debug, Clone)]
    enum Do {
        /// Empties the journal, and answers how much was in it.
        Open,
        /// Leaves so much in the journal.
        Journal(u32),
        /// Answers with this number.
        Step(u32),
    }
    /// The world is how much the journal holds.
    struct Journal(Shared<u32>);
    impl Adapter for Journal {
        type Ecosystem = Sim;
        type Command = Do;
        type Outcome = Wrote;
        fn execute(&mut self, command: Do, cx: &mut SimCx<Wrote>) {
            let answer = self.0.change(cx, |journal| match command {
                Do::Open => core::mem::take(journal),
                Do::Journal(entries) => {
                    *journal = entries;
                    0
                }
                Do::Step(left) => left,
            });
            cx.submit_now(Wrote(answer));
        }
    }
    /// Replays what the journal holds, one step for each entry, and is then
    /// never ready. With an empty journal it starts and does its work.
    struct Recovers {
        held: Option<HoldKey>,
        replays: bool,
        /// What is still to do, the last one first.
        work: Vec<Do>,
    }
    impl LogicDefinition for Recovers {
        type Command = Do;
        type Outcome = Wrote;
        fn name() -> Cow<'static, str> {
            "recovers".into()
        }
    }
    impl Logic<Msg> for Recovers {
        fn wire(w: &mut Wiring<Self, Msg>) {
            w.on(|this: &mut Self, _: &Starting, out: &mut Out<Msg, Self>| {
                this.held = out.hold("open the journal");
                out.command(Do::Open);
            })
            .on(|_: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
                out.command(Do::Journal(10));
            })
            .on(|this: &mut Self, wrote: &Wrote, out: &mut Out<Msg, Self>| {
                if let Some(left) = wrote.0.checked_sub(1) {
                    this.replays = this.held.is_some();
                    out.command(Do::Step(left));
                } else if this.replays {
                    // It waits until Starting's deadline.
                } else if let Some(key) = this.held.take() {
                    out.release(key);
                } else if let Some(next) = this.work.pop() {
                    out.command(next);
                } else {
                    out.send(ShutdownRequested);
                }
            });
        }
    }
    // The power goes while the journal holds 10 entries, and in a later run
    // while it holds 60. The second instance replays them and misses its
    // deadline, so the third one starts on the same world at the same time in
    // both. Only after 10 are there enough steps left for it.
    let explored = |settings: &Settings| {
        explore("journal", settings, |trial| {
            trial.run(0, |w| {
                let recovers = Recovers {
                    held: None,
                    replays: false,
                    work: vec![Do::Step(150), Do::Journal(0), Do::Journal(60)],
                };
                App::<Sim, Msg>::builder().add_plugin((recovers, Journal(w)))
            });
        })
    };
    let settings = only_power().max_steps(200);
    let [skipping, thorough] = [settings.clone(), settings.thorough()]
        .map(|settings| explored(&settings).expect_err("too few steps are left"));
    for failure in [&skipping, &thorough] {
        assert_eq!(failure.kind(), FailureKind::Instance, "{failure}");
        let text = failure.to_string();
        assert!(
            text.contains("kept missing a phase deadline, for 200 steps in all"),
            "{text}"
        );
        assert!(text.contains("carried out `Journal(60)`"), "{text}");
    }
    assert_eq!(skipping.plan(), thorough.plan());
}

#[test]
fn a_service_that_waits_for_a_signal_passes() {
    ganzir_macros::messages! {
        enum Service { SignalOutcome(ganzir_signal::SignalOutcome) }
    }
    for faults in [1, 2] {
        explore(
            "service",
            &Settings::default().faults(faults),
            |trial: Trial| {
                trial.run((), |_| {
                    App::<Sim, Service>::builder()
                        .add_plugin(ganzir_signal::plugin(ganzir_signal_sim::SimSignal::never()))
                });
            },
        )
        .unwrap_or_else(|f| panic!("{f}"));
    }
}

#[test]
fn a_program_that_stalls_only_after_a_fault_fails() {
    // It takes a note as a sign that all is done, and forgets to stop.
    struct Look(Shared<Notes>);
    impl Adapter for Look {
        type Ecosystem = Sim;
        type Command = Write;
        type Outcome = Wrote;
        fn execute(&mut self, _: Write, cx: &mut SimCx<Wrote>) {
            let first = self.0.change(cx, |notes| {
                notes.push((1, 0));
                notes.len() == 1
            });
            if first {
                cx.submit_now(Wrote(1));
            }
        }
    }
    let (_, result) = ends(&only_power(), |w| {
        App::builder().add_plugin((write_and_stop(), Look(w)))
    });
    let failure = result.expect_err("the fresh instance waits for ever");
    assert_eq!(failure.kind(), FailureKind::Instance);
    let plan = failure.plan().expect("a run failed");
    assert!(matches!(plan.faults[..], [f] if matches!(f.fault, Fault::PowerLoss { .. })));
    assert!(
        failure.to_string().contains("instance 2 stalled at 0 ms"),
        "{failure}"
    );
}

#[test]
fn an_instance_that_fails_without_a_fault_is_an_ordinary_failure() {
    let busy = |out: &mut Out<Msg, Script>| out.command(write(1, 0));
    let (_, endless) = ends(&Settings::default().max_steps(500), |w| {
        one(script(busy, |_, out| out.command(write(1, 0))), w)
    });
    let endless = endless.expect_err("it never exits").to_string();
    assert!(
        endless.starts_with("the_test failed without a fault:"),
        "{endless}"
    );
    assert!(endless.contains("took 500 steps"), "{endless}");

    let (_, panics) = ends(&Settings::default(), |w| {
        one(script(|_| panic!("a bug in a handler"), |_, _| {}), w)
    });
    let panics = panics.expect_err("it panics").to_string();
    assert!(
        panics.contains("The application panicked: a bug in a handler"),
        "{panics}"
    );

    let (_, late) = ends(&Settings::default(), |w| {
        let stuck = Script {
            hold: true,
            ..idle()
        };
        // Nothing carries out its Command in time.
        struct Slow(#[expect(dead_code, reason = "keeps the handle")] Shared<Notes>);
        impl Adapter for Slow {
            type Ecosystem = Sim;
            type Command = Write;
            type Outcome = Wrote;
            fn execute(&mut self, _: Write, _: &mut SimCx<Wrote>) {}
        }
        App::builder().add_plugin((stuck, Slow(w)))
    });
    let late = late.expect_err("it never starts").to_string();
    assert!(late.contains("Starting's deadline passed"), "{late}");
}

#[test]
fn a_world_on_which_no_instance_can_start_ends_the_run() {
    // A number that was written before gets no Outcome.
    struct Once(Shared<Notes>);
    impl Adapter for Once {
        type Ecosystem = Sim;
        type Command = Write;
        type Outcome = Wrote;
        fn execute(&mut self, w: Write, cx: &mut SimCx<Wrote>) {
            let first = self.0.change(cx, |notes| {
                let first = notes.iter().all(|(n, _)| *n != w.number);
                notes.push((w.number, 0));
                first
            });
            if first {
                cx.submit_now(Wrote(w.number));
            }
        }
    }
    let (_, result) = ends(&only_power().max_steps(200), |w| {
        let holding = Script {
            hold: true,
            ..write_and_stop()
        };
        App::builder().add_plugin((holding, Once(w)))
    });
    let failure = result.expect_err("it can't start again").to_string();
    assert!(
        failure.contains("kept missing a phase deadline"),
        "{failure}"
    );
}

#[test]
fn a_program_that_does_not_repeat_fails() {
    let causes = "A `HashSet` or `HashMap` whose order shows, a real clock, and a random number";
    let causes = causes.to_lowercase();

    let unordered = |out: &mut Out<Msg, Script>| {
        for number in (0..20).collect::<HashSet<u32>>() {
            out.command(write(number, 0));
        }
    };
    let (_, result) = ends(&Settings::default(), |w| {
        one(
            script(unordered, |n, out| {
                if n == 7 {
                    out.send(ShutdownRequested);
                }
            }),
            w,
        )
    });
    let failure = result.expect_err("the order differs");
    assert_eq!(failure.kind(), FailureKind::NotRepeatable, "{failure}");
    assert!(
        failure
            .to_string()
            .starts_with("the_test passed without a fault, but it isn't repeatable:"),
        "{failure}"
    );
    assert!(
        failure.to_string().to_lowercase().contains(&causes),
        "{failure}"
    );

    struct RealClock(Shared<Notes>);
    impl Adapter for RealClock {
        type Ecosystem = Sim;
        type Command = Write;
        type Outcome = Wrote;
        fn execute(&mut self, w: Write, cx: &mut SimCx<Wrote>) {
            let real = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .expect("after 1970")
                .as_nanos();
            let real = u64::try_from(real).expect("before 2554");
            self.0.change(cx, |notes| notes.push((w.number, real)));
            cx.submit_now(Wrote(w.number));
        }
    }
    let (_, result) = ends(&Settings::default(), |w| {
        App::builder().add_plugin((write_and_stop(), RealClock(w)))
    });
    let failure = result.expect_err("the time differs");
    assert_eq!(failure.kind(), FailureKind::NotRepeatable, "{failure}");
    assert!(
        failure.to_string().to_lowercase().contains(&causes),
        "{failure}"
    );
}

/// What a body that catches the unwind of `run` does next.
#[derive(Debug, Clone, Copy)]
enum Then {
    Returns,
    Panics,
}

/// Explores `application` with a body that catches the unwind of `run`.
fn caught<P: Plugins<Sim, Msg>>(
    then: Then,
    application: impl Fn(Shared<Notes>) -> AppBuilder<Sim, Msg, P>,
) -> Result<Coverage, Failure> {
    explore("catches", &Settings::default(), |trial| {
        let caught = catch_unwind(AssertUnwindSafe(|| {
            trial.run(vec![], &application);
        }));
        if caught.is_err() && matches!(then, Then::Panics) {
            panic!("the body's own panic");
        }
    })
}

#[test]
fn a_body_that_catches_the_unwind_hides_no_failure_of_the_application() {
    /// Panics when it is told to write a number again.
    struct Once(Shared<Notes>);
    impl Adapter for Once {
        type Ecosystem = Sim;
        type Command = Write;
        type Outcome = Wrote;
        fn execute(&mut self, w: Write, cx: &mut SimCx<Wrote>) {
            self.0.change(cx, |notes| {
                assert!(notes.is_empty(), "written again");
                notes.push((w.number, 0));
            });
            cx.submit_now(Wrote(w.number));
        }
    }
    for then in [Then::Returns, Then::Panics] {
        let without = caught(then, |w| {
            one(script(|_| panic!("a bug in a handler"), |_, _| {}), w)
        });
        let without = without.expect_err("it fails without a fault");
        assert_eq!(without.kind(), FailureKind::Instance, "{then:?}: {without}");
        assert_eq!(without.runs(), 1, "{then:?}: {without}");
        assert!(
            without.to_string().contains("a bug in a handler"),
            "{then:?}: {without}"
        );

        let under = caught(then, |w| {
            App::builder().add_plugin((write_and_stop(), Once(w)))
        });
        let under = under.expect_err("it fails under a fault");
        assert_eq!(under.kind(), FailureKind::Instance, "{then:?}: {under}");
        assert!(under.runs() > 1, "{then:?}: {under}");
        assert!(
            under.to_string().contains("written again"),
            "{then:?}: {under}"
        );

        // `run` also unwinds when the rest of a run is known. That is no
        // failure.
        let covered = caught(then, |w| one(write_and_stop(), w));
        let covered = covered.unwrap_or_else(|f| panic!("{then:?}: {f}"));
        assert!(covered.cut_short() > 0, "{covered}");
    }
}

#[test]
fn misuse_says_what_to_do() {
    let failure = explore("never", &Settings::default(), |_| {}).expect_err("no run");
    assert_eq!(failure.kind(), FailureKind::NeverRan);
    assert!(
        failure
            .to_string()
            .contains("Call `trial.run(world, application)`"),
        "{failure}"
    );

    let kept = Mutex::new(vec![]);
    // A handle isn't `Send`, so it can't leave the thread, but it can leave
    // the application.
    let (_, result) = ends(&Settings::default(), |w| {
        kept.lock().expect("one thread").push(w.clone());
        one(write_and_stop(), w)
    });
    let failure = result.expect_err("a handle is alive");
    assert_eq!(failure.kind(), FailureKind::WorldKept);
    assert!(
        failure
            .to_string()
            .contains("Keep each `Shared` only in the adapters"),
        "{failure}"
    );

    let failure = explore("wiring", &Settings::default(), |trial: Trial| {
        ganzir_macros::messages! { enum Two { Wrote(Wrote) } }
        struct Deaf;
        impl LogicDefinition for Deaf {
            type Command = Write;
            type Outcome = Wrote;
            fn name() -> Cow<'static, str> {
                "deaf".into()
            }
        }
        impl Logic<Two> for Deaf {
            fn wire(_: &mut Wiring<Self, Two>) {}
        }
        trial.run(vec![], |w| {
            App::<Sim, Two>::builder().add_plugin((Deaf, Notebook(w)))
        });
    })
    .expect_err("an unhandled Outcome");
    assert_eq!(failure.kind(), FailureKind::Preflight, "{failure}");
}

#[test]
fn a_sample_is_drawn_by_its_seed_and_says_so() {
    let sampled = |seed| {
        let settings = Settings::default().faults(3).max_runs(100).sample(20, seed);
        let (_, result) = ends(&settings, |w| one(write_and_stop(), w));
        result.unwrap_or_else(|f| panic!("{f}"))
    };
    let covered = sampled(1);
    let (runs, about) = covered.sampled().expect("it was sampled");
    assert_eq!(runs, 20);
    assert!(about > 100, "{covered}");
    let text = covered.to_string();
    assert!(
        text.contains(&format!("sampled 20 of about {about}")),
        "{text}"
    );
    assert_eq!(sampled(1), covered);
}

#[test]
fn a_sample_claims_no_more_than_it_tried() {
    let covered = |settings: &Settings| {
        let (_, result) = ends(settings, |w| one(write_and_stop(), w));
        result.unwrap_or_else(|f| panic!("{f}")).to_string()
    };
    let text = covered(&Settings::default().faults(4).max_runs(30).sample(5, 1));
    assert!(
        text.contains("every run for up to 1 fault, then sampled 5 of"),
        "{text}"
    );
    assert!(text.contains("with 2 faults"), "{text}");
    assert!(
        text.contains("not tried: more than 2 faults at once"),
        "{text}"
    );

    // One run can't have covered every fault, nor both times off.
    let text = covered(&Settings::default().max_runs(2).sample(1, 1));
    assert!(text.contains("not tried, the sample has none"), "{text}");
    assert!(!text.contains("no place for it"), "{text}");
    assert!(!text.contains("at once or"), "{text}");

    for seed in 0..12 {
        let text = covered(&only_second().max_runs(2).sample(1, seed));
        assert!(!text.contains("to its end or until"), "{text}");
    }

    let text = covered(&Settings::default().faults(0));
    assert!(
        text.contains("not tried, the test asks for no faults"),
        "{text}"
    );
}

#[test]
fn a_second_instance_inside_another_loses_its_power_after_each_command() {
    /// Counts down, and tells who did.
    struct Counter(Shared<Countdown>, u32);
    /// Which instance counted, and how much is left.
    type Countdown = (Vec<u32>, u32);
    impl Adapter for Counter {
        type Ecosystem = Sim;
        type Command = Write;
        type Outcome = Wrote;
        fn execute(&mut self, _: Write, cx: &mut SimCx<Wrote>) {
            let left = self.0.change(cx, |(log, left)| {
                log.push(self.1);
                *left = left.saturating_sub(1);
                *left
            });
            cx.submit_now(Wrote(left));
        }
    }
    let ends = Mutex::new(BTreeSet::new());
    let settings = Settings::default()
        .faults(3)
        .never_stopped()
        .outcomes_on_time();
    explore("countdown", &settings, |trial| {
        let instances = Mutex::new(0);
        let end = trial.run((vec![], 3), |w| {
            let mut instance = instances.lock().expect("one thread");
            *instance += 1;
            let count = script(
                |out| out.command(write(0, 0)),
                |left, out| match left {
                    0 => out.send(ShutdownRequested),
                    _ => out.command(write(0, 0)),
                },
            );
            App::<Sim, Msg>::builder().add_plugin((count, Counter(w, *instance)))
        });
        ends.lock().expect("one thread").insert(end.0);
    })
    .unwrap_or_else(|f| panic!("{f}"));
    let ends = ends.into_inner().expect("one thread");
    // The third one, inside the second, after one Command and after two.
    assert!(ends.contains(&vec![3, 2, 2, 1]), "{ends:?}");
    assert!(ends.contains(&vec![3, 3, 2, 1]), "{ends:?}");
}

#[test]
fn the_limit_fails_with_the_choices() {
    let settings = Settings::default().max_runs(3);
    let (_, result) = ends(&settings, |w| one(write_and_stop(), w));
    let failure = result.expect_err("over the limit");
    assert_eq!(
        (failure.kind(), failure.runs()),
        (FailureKind::OverLimit, 1)
    );
    let text = failure.to_string();
    for choice in [
        "max_runs = ..",
        "faults = ..",
        "assume(",
        "run_all",
        "sample(",
    ] {
        assert!(text.contains(choice), "{text}");
    }
    let (_, all) = ends(&settings.run_all(), |w| one(write_and_stop(), w));
    assert!(all.unwrap_or_else(|f| panic!("{f}")).runs() > 3);
}

#[test]
fn each_statement_rules_its_fault_out() {
    let run = |settings: &Settings| {
        let (_, result) = ends(settings, |w| two(write_and_stop(), idle(), w));
        result.unwrap_or_else(|f| panic!("{f}")).to_string()
    };
    let all = Settings::default()
        .power_stays_on()
        .outcomes_on_time()
        .never_stopped()
        .one_instance();
    let text = run(&all);
    assert!(text.contains(": 1 run passed"), "{text}");
    for statement in [
        "PowerStaysOn",
        "OutcomesOnTime",
        "NeverStopped",
        "OneInstance",
    ] {
        assert!(
            text.contains(&format!("ruled out by `assume({statement})`")),
            "{text}"
        );
    }
    // A second instance still works to its end when no power goes.
    let text = run(&Settings::default().power_stays_on());
    assert!(
        text.contains("second instance") && text.contains("to its end\n"),
        "{text}"
    );
    // The long time off goes with the time.
    let text = run(&only_power().time_does_not_matter());
    assert!(text.contains("power back at once\n"), "{text}");
    let text = run(&only_power().back_within(VirtualDuration(30)));
    assert!(text.contains("back at once or 30 ms later\n"), "{text}");
}

#[test]
fn orders_and_a_start_time_reach_each_run() {
    let settings = only_power().faults(0).orders(3).start(VirtualTime(40));
    let (ends, result) = ends(&settings, |w| one(write_and_stop(), w));
    assert_eq!(result.unwrap_or_else(|f| panic!("{f}")).runs(), 3);
    assert_eq!(ends, [vec![(1, 40)]].into());
}

#[test]
fn a_test_fails_when_virtual_time_ends() {
    let start =
        |settings: Settings, before_the_end| settings.start(VirtualTime(u64::MAX - before_the_end));
    let fails = |settings: &Settings, script: fn() -> Script, told: &str| {
        let (_, result) = ends(settings, |w| one(script(), w));
        let failure = result.expect_err(told);
        assert_eq!(failure.kind(), FailureKind::Instance, "{failure}");
        let text = failure.to_string();
        let ended = format!("Virtual time ended at {} ms, before {told}.", u64::MAX);
        assert!(text.contains(&ended), "{text}");
        assert!(
            text.contains("A `start` or a timer is too far ahead."),
            "{text}"
        );
        failure.plan().expect("a run failed").faults.len()
    };
    let no_faults = Settings::default().faults(0);
    let timer: fn() -> Script = || {
        script(
            |out| out.command(write(1, 10)),
            |_, out| out.send(ShutdownRequested),
        )
    };
    let timer_far_ahead: fn() -> Script = || {
        script(
            |out| out.command(write(1, u64::MAX - 1)),
            |_, out| out.send(ShutdownRequested),
        )
    };
    let next = "the next thing scheduled in instance 1";

    // Without a fault.
    let faults = fails(
        &start(no_faults.clone(), 0),
        write_and_stop,
        "the first instance could start",
    );
    assert_eq!(faults, 0);
    assert_eq!(fails(&start(no_faults.clone(), 10), timer, next), 0);
    let settings = no_faults.clone().start(VirtualTime(1));
    assert_eq!(fails(&settings, timer_far_ahead, next), 0);
    // One millisecond earlier it fits.
    let (_, result) = ends(&start(no_faults, 11), |w| one(timer(), w));
    result.unwrap_or_else(|f| panic!("{f}"));

    // With one.
    let power = "the power of instance 1 was back";
    for before_the_end in [1, TEN_YEARS.0] {
        let settings = start(only_power(), before_the_end);
        assert_eq!(fails(&settings, write_and_stop, power), 1);
    }
    let late = "a late Outcome of instance 1 arrived";
    let settings = start(only_late(), TEN_YEARS.0);
    assert_eq!(fails(&settings, write_and_stop, late), 1);
    // A phase deadline that would come after the end counts too.
    let settings = start(only_late(), 10_000);
    let holding: fn() -> Script = || Script {
        hold: true,
        ..write_and_stop()
    };
    assert_eq!(fails(&settings, holding, next), 1);

    // The second instance needs 10 ms, and then so does the first.
    let settings = start(only_second().power_stays_on(), 20);
    let second = "the next thing scheduled in instance 1";
    assert_eq!(fails(&settings, timer, second), 1);
}

#[test]
fn an_outcome_that_differs_before_a_fault_is_not_repeatable() {
    /// Answers with another number each time, over all runs.
    struct Counts(Shared<Notes>, Arc<AtomicU32>);
    impl Adapter for Counts {
        type Ecosystem = Sim;
        type Command = Write;
        type Outcome = Wrote;
        fn execute(&mut self, _: Write, cx: &mut SimCx<Wrote>) {
            self.0.change(cx, |notes| notes.push((1, 0)));
            cx.submit_now(Wrote(self.1.fetch_add(1, Ordering::Relaxed)));
        }
    }
    let answers = Arc::new(AtomicU32::new(0));
    let (_, result) = ends(&only_stop().thorough(), |w| {
        App::builder().add_plugin((write_and_stop(), Counts(w, Arc::clone(&answers))))
    });
    let failure = result.expect_err("the Outcome differs");
    assert_eq!(failure.kind(), FailureKind::NotRepeatable, "{failure}");
    let text = failure.to_string();
    assert!(
        text.contains("reporting `Wrote(Wrote(0))` for 0 ms"),
        "{text}"
    );
    assert!(
        text.contains("The details can differ when the test runs again."),
        "{text}"
    );
}

/// A world whose `Hash` keeps the contract, but tells no two worlds apart.
#[derive(Debug)]
struct Last(u32);
impl Hash for Last {
    fn hash<H: Hasher>(&self, state: &mut H) {
        state.write_u8(0);
    }
}

#[test]
fn an_outcome_that_goes_to_another_plugin_is_not_repeatable() {
    /// Carries out every Command, and answers if it may.
    struct Answers(Shared<Notes>, bool);
    impl Adapter for Answers {
        type Ecosystem = Sim;
        type Command = Write;
        type Outcome = Wrote;
        fn execute(&mut self, w: Write, cx: &mut SimCx<Wrote>) {
            self.0.change(cx, |notes| notes.push((w.number, 0)));
            if self.1 {
                cx.submit_now(Wrote(w.number));
            }
        }
    }
    // Both plugins do the same. In every other run the other one is answered.
    for settings in [only_late(), only_stop()] {
        let runs = AtomicU32::new(0);
        let failure = explore("turns", &settings.thorough(), |trial| {
            let first = runs.fetch_add(1, Ordering::Relaxed).is_multiple_of(2);
            trial.run(vec![], |w| {
                App::<Sim, Msg>::builder()
                    .add_plugin((write_and_stop(), Answers(w.clone(), first)))
                    .add_plugin((write_and_stop(), Answers(w, !first)))
            });
        })
        .expect_err("another plugin gets the Outcome");
        assert_eq!(failure.kind(), FailureKind::NotRepeatable, "{failure}");
        let text = failure.to_string();
        assert!(
            text.contains("reporting `Wrote(Wrote(1))` for 0 ms"),
            "{text}"
        );
        assert!(text.contains("reporting no Outcome"), "{text}");
    }
}

#[test]
fn an_answer_to_the_other_of_two_identical_commands_is_not_repeatable() {
    /// Answers only the Command with this number.
    struct AnswersOne(Shared<Notes>, u64);
    impl Adapter for AnswersOne {
        type Ecosystem = Sim;
        type Command = Write;
        type Outcome = Wrote;
        fn execute(&mut self, w: Write, cx: &mut SimCx<Wrote>) {
            self.0.change(cx, |notes| notes.push((w.number, 0)));
            if cx.command() == self.1 {
                cx.submit_now(Wrote(w.number));
            }
        }
    }
    for settings in [only_late(), only_stop()] {
        let runs = AtomicU32::new(0);
        let failure = explore("turns", &settings.thorough(), |trial| {
            let answered = runs.fetch_add(1, Ordering::Relaxed) % 2;
            trial.run(vec![], |w| {
                let twice = script(
                    |out| {
                        out.command(write(1, 0));
                        out.command(write(1, 0));
                    },
                    |_, out| out.send(ShutdownRequested),
                );
                App::<Sim, Msg>::builder().add_plugin((twice, AnswersOne(w, answered.into())))
            });
        })
        .expect_err("the other Command is answered");
        assert_eq!(failure.kind(), FailureKind::NotRepeatable, "{failure}");
    }
}

#[test]
fn another_recipient_of_a_fact_is_not_repeatable() {
    /// Handles `Started`, or nothing.
    struct Listens<const STARTED: bool>;
    impl<const STARTED: bool> LogicDefinition for Listens<STARTED> {
        type Command = core::convert::Infallible;
        type Outcome = core::convert::Infallible;
        fn name() -> Cow<'static, str> {
            "listens".into()
        }
    }
    impl<const STARTED: bool> Logic<Msg> for Listens<STARTED> {
        fn wire(w: &mut Wiring<Self, Msg>) {
            if STARTED {
                w.on(|_: &mut Self, _: &Started, _: &mut Out<Msg, Self>| {});
            }
        }
    }
    let runs = AtomicU32::new(0);
    let failure = explore("listens", &only_second(), |trial| {
        // The application is of another type, so `run` is called in two places.
        if runs.fetch_add(1, Ordering::Relaxed) == 0 {
            trial.run(vec![], |w| {
                one(write_and_stop(), w).add_plugin(Listens::<false>)
            });
        } else {
            trial.run(vec![], |w| {
                one(write_and_stop(), w).add_plugin(Listens::<true>)
            });
        }
    })
    .expect_err("another plugin gets `Started`");
    assert_eq!(failure.kind(), FailureKind::NotRepeatable, "{failure}");
    let text = failure.to_string();
    assert!(text.contains("handling nothing"), "{text}");
    assert!(text.contains("handling `Started`"), "{text}");
}

#[test]
fn a_panic_whose_payload_panics_when_dropped_is_reported() {
    struct Payload;
    impl Drop for Payload {
        fn drop(&mut self) {
            panic!("the payload's own panic");
        }
    }
    let body = explore("payload", &Settings::default(), |_| {
        std::panic::panic_any(Payload)
    });
    let body = body.expect_err("the body panics");
    assert_eq!(body.kind(), FailureKind::Body, "{body}");

    let (_, instance) = ends(&Settings::default(), |w| {
        one(script(|_| std::panic::panic_any(Payload), |_, _| {}), w)
    });
    let instance = instance.expect_err("a handler panics");
    assert_eq!(instance.kind(), FailureKind::Instance, "{instance}");
}

#[test]
fn a_batch_that_differs_is_not_blamed_on_a_second_instance() {
    // In every run but the first, the first instance gives another Command and
    // the second instance panics.
    let runs = AtomicU32::new(0);
    let failure = explore("batch", &only_second(), |trial| {
        let again = runs.fetch_add(1, Ordering::Relaxed) > 0;
        let instances = AtomicU32::new(0);
        trial.run(vec![], |w| {
            let first = instances.fetch_add(1, Ordering::Relaxed) == 0;
            let logic = match (again, first) {
                (false, _) => write_and_stop(),
                (true, true) => script(
                    |out| out.command(write(2, 0)),
                    |_, out| out.send(ShutdownRequested),
                ),
                (true, false) => script(|_| panic!("a bug in the second one"), |_, _| {}),
            };
            one(logic, w)
        });
    })
    .expect_err("the batch differs");
    assert_eq!(failure.kind(), FailureKind::NotRepeatable, "{failure}");
    let text = failure.to_string();
    assert!(
        text.contains("gave `Write { number: 1, takes: 0 }`"),
        "{text}"
    );
    assert!(
        text.contains("gave `Write { number: 2, takes: 0 }`"),
        "{text}"
    );
    assert!(!text.contains("a bug in the second one"), "{text}");
}

#[test]
fn an_answer_time_that_differs_is_not_blamed_on_a_stop_before_it() {
    /// Takes 1 ms longer in each run.
    struct Slower(Shared<Notes>, u64);
    impl Adapter for Slower {
        type Ecosystem = Sim;
        type Command = Write;
        type Outcome = Wrote;
        fn execute(&mut self, w: Write, cx: &mut SimCx<Wrote>) {
            self.0.change(cx, |notes| notes.push((w.number, 0)));
            cx.schedule_at(VirtualTime(cx.now().0 + self.1), Wrote(w.number));
        }
    }
    let runs = AtomicU32::new(0);
    let failure = explore("slower", &only_stop(), |trial| {
        let takes = runs.fetch_add(1, Ordering::Relaxed);
        let end = trial.run(vec![], |w| {
            App::<Sim, Msg>::builder().add_plugin((write_and_stop(), Slower(w, takes.into())))
        });
        assert_eq!(end.len(), 1, "written more than once");
    })
    .expect_err("the answer comes later");
    assert_eq!(failure.kind(), FailureKind::NotRepeatable, "{failure}");
}

/// A world that can't be shown or dropped once it is broken.
#[derive(Hash)]
struct Fragile {
    broken: bool,
}
impl core::fmt::Debug for Fragile {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        assert!(!self.broken, "a broken world has no text");
        f.write_str("Fragile")
    }
}
impl Drop for Fragile {
    fn drop(&mut self) {
        assert!(!self.broken, "a broken world can't be dropped");
    }
}

#[test]
fn a_world_that_cannot_be_shown_hides_no_failure() {
    struct Breaks(Shared<Fragile>);
    impl Adapter for Breaks {
        type Ecosystem = Sim;
        type Command = Write;
        type Outcome = Wrote;
        fn execute(&mut self, _: Write, cx: &mut SimCx<Wrote>) {
            self.0.change(cx, |world| {
                world.broken = true;
                panic!("the adapter's own message");
            })
        }
    }
    let failure = explore("fragile", &Settings::default(), |trial| {
        let caught = catch_unwind(AssertUnwindSafe(|| {
            trial.run(Fragile { broken: false }, |w| {
                App::<Sim, Msg>::builder().add_plugin((write_and_stop(), Breaks(w)))
            })
        }));
        assert!(caught.is_err());
    })
    .expect_err("the adapter panics");
    assert_eq!(failure.kind(), FailureKind::Instance, "{failure}");
    let text = failure.to_string();
    assert!(text.contains("the adapter's own message"), "{text}");
    assert!(
        text.contains("It can't be shown, because its `Debug` panicked: a broken world has"),
        "{text}"
    );
}

#[test]
fn a_caught_panic_of_the_world_itself_fails_the_test() {
    struct Hides(Shared<Fragile>);
    impl Adapter for Hides {
        type Ecosystem = Sim;
        type Command = Write;
        type Outcome = Wrote;
        fn execute(&mut self, w: Write, cx: &mut SimCx<Wrote>) {
            let caught = catch_unwind(AssertUnwindSafe(|| {
                self.0.change(cx, |world| world.broken = true);
            }));
            assert!(caught.is_err());
            // Whole again, but nobody knows what it was in between.
            let _ = catch_unwind(AssertUnwindSafe(|| {
                self.0.change(cx, |world| world.broken = false);
            }));
            cx.submit_now(Wrote(w.number));
        }
    }
    let failure = explore("fragile", &Settings::default(), |trial| {
        trial.run(Fragile { broken: false }, |w| {
            App::<Sim, Msg>::builder().add_plugin((write_and_stop(), Hides(w)))
        });
    })
    .expect_err("a world can't be compared");
    assert_eq!(failure.kind(), FailureKind::Instance, "{failure}");
    let text = failure.to_string();
    assert!(text.contains("caught a panic of the world's"), "{text}");
}

#[test]
fn a_change_before_a_caught_panic_is_not_skipped() {
    /// A Write of 0 looks, 1 debits and panics on the way, and 2 credits.
    struct Bank(Shared<Notes>);
    impl Adapter for Bank {
        type Ecosystem = Sim;
        type Command = Write;
        type Outcome = Wrote;
        fn execute(&mut self, w: Write, cx: &mut SimCx<Wrote>) {
            match w.number {
                0 => {
                    let debits = self.0.change(cx, |notes| notes.len());
                    cx.submit_now(Wrote(u32::from(debits > 0)));
                }
                1 => {
                    let caught = catch_unwind(AssertUnwindSafe(|| {
                        self.0.change(cx, |notes| {
                            notes.push((1, 0));
                            panic!("after the debit");
                        })
                    }));
                    assert!(caught.is_err());
                }
                _ => self.0.change(cx, Vec::clear),
            }
        }
    }
    let (ends, result) = ends(&only_power(), |w| {
        let logic = script(
            |out| out.command(write(0, 0)),
            |debits, out| {
                // The planted bug: a restart that finds the debit leaves it.
                if debits == 0 {
                    out.command(write(1, 0));
                    out.command(write(2, 0));
                }
                out.send(ShutdownRequested);
            },
        );
        App::builder().add_plugin((logic, Bank(w)))
    });
    let coverage = result.expect("the body asserts nothing");
    assert!(ends.contains(&vec![(1, 0)]), "{ends:?}\n{coverage}");
}

#[test]
fn an_adapter_that_panics_when_dropped_hides_no_failure() {
    /// Never answers, and checks in its `Drop` that it did.
    struct Mute(Shared<Notes>);
    impl Adapter for Mute {
        type Ecosystem = Sim;
        type Command = Write;
        type Outcome = Wrote;
        fn execute(&mut self, w: Write, cx: &mut SimCx<Wrote>) {
            self.0.change(cx, |notes| notes.push((w.number, 0)));
        }
    }
    impl Drop for Mute {
        fn drop(&mut self) {
            panic!("never answered");
        }
    }
    // It asks again and again, up to the step limit.
    struct Busy;
    impl LogicDefinition for Busy {
        type Command = Write;
        type Outcome = Wrote;
        fn name() -> Cow<'static, str> {
            "busy".into()
        }
    }
    impl Logic<Msg> for Busy {
        fn wire(w: &mut Wiring<Self, Msg>) {
            w.on(|_: &mut Self, _: &Wrote, _: &mut Out<Msg, Self>| {});
        }
    }
    let (_, result) = ends(&Settings::default().max_steps(1), |w| {
        App::builder().add_plugin((Busy, Mute(w)))
    });
    let failure = result.expect_err("the step limit").to_string();
    assert!(failure.contains("took 1 steps"), "{failure}");
    assert!(!failure.contains("never answered"), "{failure}");
}

#[test]
fn a_world_whose_hash_hides_a_change_must_still_repeat() {
    /// Leaves another number each time, over all runs.
    struct Counts(Shared<Last>, Arc<AtomicU32>);
    impl Adapter for Counts {
        type Ecosystem = Sim;
        type Command = Write;
        type Outcome = Wrote;
        fn execute(&mut self, w: Write, cx: &mut SimCx<Wrote>) {
            let next = self.1.fetch_add(1, Ordering::Relaxed);
            self.0.change(cx, |last| last.0 = next);
            cx.submit_now(Wrote(w.number));
        }
    }
    let count = Arc::new(AtomicU32::new(1));
    let failure = explore("last", &only_stop(), |trial| {
        trial.run(Last(0), |w| {
            App::<Sim, Msg>::builder().add_plugin((write_and_stop(), Counts(w, Arc::clone(&count))))
        });
    })
    .expect_err("the world differs");
    assert_eq!(failure.kind(), FailureKind::NotRepeatable, "{failure}");
}

#[test]
fn a_world_whose_hash_hides_a_change_is_not_skipped() {
    struct Keeps(Shared<Last>);
    impl Adapter for Keeps {
        type Ecosystem = Sim;
        type Command = Write;
        type Outcome = Wrote;
        fn execute(&mut self, w: Write, cx: &mut SimCx<Wrote>) {
            // A fresh instance finds what the one before it left.
            self.0.change(cx, |last| {
                if last.0 == w.number.saturating_sub(1) {
                    last.0 = w.number;
                }
            });
            cx.submit_now(Wrote(w.number));
        }
    }
    let failure = explore("last", &only_power(), |trial| {
        let seen = Mutex::new(false);
        let end = trial.run(Last(0), |w| {
            // The first instance counts to 3. A fresh one leaves all as it is.
            let mut seen = seen.lock().expect("one thread");
            let fresh = core::mem::replace(&mut *seen, true);
            let count = if fresh {
                script(|out| out.send(ShutdownRequested), |_, _| {})
            } else {
                script(
                    |out| out.command(write(1, 0)),
                    |n, out| match n {
                        3 => out.send(ShutdownRequested),
                        _ => out.command(write(n + 1, 0)),
                    },
                )
            };
            App::<Sim, Msg>::builder().add_plugin((count, Keeps(w)))
        });
        assert_ne!(end.0, 2, "cut short after 2");
    })
    .expect_err("the power can go after 2");
    assert_eq!(failure.kind(), FailureKind::Body, "{failure}");
}

#[test]
fn a_sample_draws_no_count_that_is_never_reached() {
    // The second instance gives no Command, so its power can't go after one.
    let covered = |settings: &Settings| {
        explore("quiet", settings, |trial| {
            let seen = Mutex::new(false);
            trial.run(vec![], |w| {
                let second = core::mem::replace(&mut *seen.lock().expect("one thread"), true);
                let quiet = script(|out| out.send(ShutdownRequested), |_, _| {});
                one(if second { quiet } else { write_and_stop() }, w)
            });
        })
        .unwrap_or_else(|f| panic!("{f}"))
    };
    let all = covered(&only_second());
    let sampled = covered(&only_second().max_runs(1).sample(10, 0));
    assert_eq!(sampled.runs(), all.runs());
    let drawn = all.runs() - 1;
    assert_eq!(sampled.sampled(), Some((drawn, drawn)), "{sampled}");
    assert_eq!(sampled.largest_commands(), 0, "{sampled}");
}

#[test]
fn a_failure_before_its_fault_is_not_blamed_on_a_fault() {
    // Its second run fails at the start, whatever is planned for later.
    let runs = Mutex::new(0);
    let (_, result) = ends(&only_power(), |w| {
        let mut runs = runs.lock().expect("one thread");
        *runs += 1;
        let first = *runs == 1;
        one(
            if first {
                write_and_stop()
            } else {
                script(|_| panic!("the second time"), |_, _| {})
            },
            w,
        )
    });
    let failure = result.expect_err("it panics");
    assert_eq!(failure.kind(), FailureKind::NotRepeatable, "{failure}");
    let failure = failure.to_string();
    assert!(
        failure.starts_with("the_test passed without a fault, but it isn't repeatable:"),
        "{failure}"
    );
    assert!(failure.contains("the second time"), "{failure}");
}

#[test]
fn a_failure_is_the_same_every_time() {
    let report = || {
        explore("twice", &Settings::default(), |trial| {
            let end = trial.run(vec![], |w| one(write_and_stop(), w));
            assert_eq!(end.len(), 1, "written more than once");
        })
        .expect_err("a second instance writes again")
        .to_string()
    };
    assert_eq!(report(), report());
}

#[test]
fn a_world_that_grows_without_end_fails_the_test() {
    /// Refuses every number, and logs each request.
    struct Refusing(Shared<Vec<String>>);
    impl Adapter for Refusing {
        type Ecosystem = Sim;
        type Command = Write;
        type Outcome = Wrote;
        fn execute(&mut self, w: Write, cx: &mut SimCx<Wrote>) {
            let entry = "x".repeat(100_000);
            self.0.change(cx, |log| log.push(entry));
            cx.schedule_at(VirtualTime(cx.now().0 + 1_000), Wrote(w.number));
        }
    }
    // It asks again and again. The default step limit is far too high to stop
    // it: the worlds after each Command would fill the memory first.
    let result = explore("the_test", &Settings::default(), |trial| {
        trial.run(vec![], |world| {
            let again = script(
                |out| out.command(write(1, 0)),
                |number, out| out.command(write(number + 1, 0)),
            );
            App::builder().add_plugin((again, Refusing(world)))
        });
    });
    let failure = result.expect_err("the recording limit");
    assert_eq!(failure.kind(), FailureKind::Instance);
    let text = failure.to_string();
    assert!(text.contains("(the recording limit)"), "{text}");
}

#[test]
fn a_world_that_differs_only_within_a_command_is_not_repeatable() {
    /// Writes how many runs there were, and takes it back in the same Command.
    struct Undoing(Shared<Notes>, Arc<AtomicU32>);
    impl Adapter for Undoing {
        type Ecosystem = Sim;
        type Command = Write;
        type Outcome = Wrote;
        fn execute(&mut self, w: Write, cx: &mut SimCx<Wrote>) {
            let run = self.1.fetch_add(1, Ordering::Relaxed);
            self.0.change(cx, |notes| notes.push((run, 0)));
            self.0.change(cx, |notes| notes.pop());
            cx.submit_now(Wrote(w.number));
        }
    }
    let runs = Arc::new(AtomicU32::new(7));
    let (_, result) = ends(&Settings::default(), |w| {
        App::builder().add_plugin((write_and_stop(), Undoing(w, Arc::clone(&runs))))
    });
    let failure = result.expect_err("the runs differ");
    assert_eq!(failure.kind(), FailureKind::NotRepeatable, "{failure}");
    let text = failure.to_string();
    assert!(text.contains("the world was [(7, 0)], then []"), "{text}");
    assert_eq!(text.matches("], then []").count(), 2, "{text}");
}

/// Logs large entries, `rows` of them for each Write, one at a time. It answers
/// 0 to a Write that found the log empty, and 1 to any other.
struct Logging {
    world: Shared<Vec<String>>,
    rows: usize,
}

impl Adapter for Logging {
    type Ecosystem = Sim;
    type Command = Write;
    type Outcome = Wrote;
    fn execute(&mut self, _: Write, cx: &mut SimCx<Wrote>) {
        let first = self.world.change(cx, |log| log.is_empty());
        for _ in 0..self.rows {
            self.world.change(cx, |log| log.push("x".repeat(100_000)));
        }
        cx.schedule_at(VirtualTime(cx.now().0 + 1_000), Wrote(u32::from(!first)));
    }
}

/// Ends once the log was empty, and writes again otherwise.
fn until_first(
    world: Shared<Vec<String>>,
    rows: usize,
) -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>> {
    let logic = script(
        |out| out.command(write(1, 0)),
        |found, out| match found {
            0 => out.send(ShutdownRequested),
            _ => out.command(write(1, 0)),
        },
    );
    App::builder().add_plugin((logic, Logging { world, rows }))
}

#[test]
fn the_recording_limit_names_the_instance_that_went_on() {
    let settings = Settings::default()
        .power_stays_on()
        .outcomes_on_time()
        .never_stopped();
    let result = explore("the_test", &settings, |trial| {
        trial.run(vec![], |world| until_first(world, 1));
    });
    // The second instance ended. The first one then found its entry.
    let text = result.expect_err("the recording limit").to_string();
    assert!(text.contains("instance 1 hadn't exited"), "{text}");
}

#[test]
fn a_command_may_open_a_large_world_many_times() {
    // The worlds on the way take more than the recording limit in all.
    let settings = Settings::default()
        .power_stays_on()
        .outcomes_on_time()
        .never_stopped()
        .one_instance();
    let result = explore("the_test", &settings, |trial| {
        let end = trial.run(vec![], |world| until_first(world, 110));
        assert_eq!(end.len(), 110);
    });
    result.expect("only the last world is kept");
}
