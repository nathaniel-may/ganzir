//! What a report tells a reader to do must be what the run did.
#![deny(dead_code)]
#![allow(clippy::expect_used, clippy::panic, reason = "tests")]

extern crate alloc;

use alloc::borrow::Cow;
use alloc::collections::BTreeSet;
use core::fmt::Debug;
use core::sync::atomic::{AtomicU32, Ordering};

use ganzir::{
    Adapter, App, AppBuilder, HoldKey, Logic, LogicDefinition, Messages, Out, Plugins,
    ShutdownRequested, Started, Starting, Stopping, Wiring,
};
use ganzir_ecosystem_sim::{Sim, SimCx, VirtualDuration, VirtualTime};
use ganzir_explore::{FailureKind, Settings, Shared, TEN_YEARS, explore};

/// A row was added.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Added;
ganzir_macros::outcome!(Added);
ganzir_macros::messages! { pub enum Msg { Added(Added) } }

/// Adds a row to the World. The answer takes a while.
#[derive(Debug, Clone)]
pub struct Add {
    takes: u64,
}

/// Adds its rows one after another, then stops the instance.
struct Adder {
    rows: u32,
    takes: u64,
    /// Whether the first row is part of Starting.
    holds: bool,
    held: Option<HoldKey>,
}

impl LogicDefinition for Adder {
    type Command = Add;
    type Outcome = Added;
    fn name() -> Cow<'static, str> {
        "adder".into()
    }
}

impl Adder {
    fn add(&mut self, out: &mut Out<Msg, Self>) {
        match self.rows.checked_sub(1) {
            Some(left) => {
                self.rows = left;
                out.command(Add { takes: self.takes });
            }
            None => out.send(ShutdownRequested),
        }
    }
}

impl Logic<Msg> for Adder {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|this: &mut Self, _: &Starting, out: &mut Out<Msg, Self>| {
            if this.holds {
                this.held = out.hold("the first row");
                this.add(out);
            }
        })
        .on(|this: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
            if !this.holds {
                this.add(out);
            }
        })
        .on(|this: &mut Self, _: &Added, out: &mut Out<Msg, Self>| {
            if let Some(key) = this.held.take() {
                out.release(key);
            }
            this.add(out);
        });
    }
}

/// Adds two rows at once.
struct Both;

impl LogicDefinition for Both {
    type Command = Add;
    type Outcome = Added;
    fn name() -> Cow<'static, str> {
        "both".into()
    }
}

impl Logic<Msg> for Both {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
            out.command(Add { takes: 5 });
            out.command(Add { takes: 10 });
        })
        .on(|_: &mut Self, _: &Added, _: &mut Out<Msg, Self>| {});
    }
}

/// Adds a row when it is stopped, and waits for the answer.
struct Closes(Option<HoldKey>);

impl LogicDefinition for Closes {
    type Command = Add;
    type Outcome = Added;
    fn name() -> Cow<'static, str> {
        "closes".into()
    }
}

impl Logic<Msg> for Closes {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Started, _: &mut Out<Msg, Self>| {})
            .on(|this: &mut Self, _: &Stopping, out: &mut Out<Msg, Self>| {
                this.0 = out.hold("the last row");
                out.command(Add { takes: 0 });
            })
            .on(|this: &mut Self, _: &Added, out: &mut Out<Msg, Self>| {
                if let Some(key) = this.0.take() {
                    out.release(key);
                }
            });
    }
}

/// Two late answers, and no other fault.
fn only_late() -> Settings {
    Settings::default()
        .faults(2)
        .power_stays_on()
        .never_stopped()
        .one_instance()
        .thaws_within(VirtualDuration(0))
}

/// The World is the number of rows.
struct Rows(Shared<u32>);

impl Adapter for Rows {
    type Ecosystem = Sim;
    type Command = Add;
    type Outcome = Added;
    fn execute(&mut self, add: Add, cx: &mut SimCx<Added>) {
        self.0.change(cx, |rows| *rows += 1);
        cx.schedule_at(VirtualTime(cx.now().0 + add.takes), Added);
    }
}

fn adder(rows: u32, takes: u64) -> Adder {
    Adder {
        rows,
        takes,
        holds: false,
        held: None,
    }
}

fn one(world: Shared<u32>, adder: Adder) -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>> {
    App::builder().add_plugin((adder, Rows(world)))
}

/// The report of each run with a fault, up to its last numbered line and what
/// rules the faults out: a body that fails only in one run gets that run's report.
fn told<M: Messages + Debug, P: Plugins<Sim, M>>(
    settings: &Settings,
    application: impl Fn(Shared<u32>) -> AppBuilder<Sim, M, P>,
) -> Vec<String> {
    let mut all = Vec::new();
    for fails in 1.. {
        let runs = AtomicU32::new(0);
        let result = explore("it", settings, |trial| {
            let run = runs.fetch_add(1, Ordering::Relaxed);
            trial.run(0, &application);
            assert!(run != fails, "this one");
        });
        match result {
            // The rest of this run was known, so the body never got to fail.
            Ok(_) if runs.load(Ordering::Relaxed) > fails => {}
            Ok(_) => break,
            Err(failure) => {
                let text = failure.to_string();
                assert!(text.contains("this one"), "{text}");
                let (told, _) = text.split_once("\nThe world at the end:").expect("a world");
                all.push(told.replace("    this one\n\n", ""));
            }
        }
    }
    all
}

/// Whether one of the reports has exactly these numbered lines, and ends with
/// these rules.
fn assert_told(all: &[String], when: &str, steps: &[&str], rules: &str) {
    let steps: String = (steps.iter().enumerate())
        .map(|(i, step)| format!("  {}. {step}.\n", i + 1))
        .collect();
    let report = format!("it fails when {when}.\n\nTo reproduce:\n{steps}\n{rules}\n");
    assert!(all.contains(&report), "no\n{report}\nin\n{}", all.concat());
}

#[test]
fn no_two_runs_have_the_same_steps() {
    // Two plugins of one name, the same Command twice, and the same Messages.
    let settings = Settings::default().faults(2).thorough();
    let all = told(&settings, |w| one(w, adder(2, 5)));
    // Runs under different orders, too.
    let twins = told(
        &Settings::default().orders(2).thorough(),
        |w: Shared<u32>| one(w.clone(), adder(1, 0)).add_plugin((adder(2, 3), Rows(w))),
    );
    let order = "1. Start the application under order 1 of Ganzir's own choices.";
    assert!(twins.iter().any(|told| told.contains(order)));
    // Two answers of one adapter on their way at once.
    let both = |w| App::<Sim, Msg>::builder().add_plugin((Both, Rows(w)));
    let both = told(&only_late().thorough(), both);
    for all in [all, twins, both] {
        let different: BTreeSet<_> = all.iter().collect();
        assert!(all.len() > 5, "{}", all.len());
        assert_eq!(different.len(), all.len());
    }
}

#[test]
fn a_plugin_named_like_the_number_of_another_is_told_apart() {
    let settings = Settings::default()
        .one_instance()
        .never_stopped()
        .outcomes_on_time()
        .thorough();
    let all = told(&settings, |w: Shared<u32>| {
        one(w.clone(), adder(1, 5))
            .add_plugin((adder(1, 5), Rows(w.clone())))
            .add_plugin_as("#0 adder", (adder(1, 5), Rows(w)))
    });
    let text = all.concat();
    for by in ["`adder` (plugin #0)", "`adder` (plugin #1)", "`#0 adder`"] {
        assert!(text.contains(&format!("from {by} is carried")), "{text}");
    }
    // Each one carries out a single Command before the power goes.
    assert!(!text.contains("second `Add"), "{text}");
}

#[test]
fn answers_that_arrive_at_one_moment_are_told_so() {
    let all = told(&only_late(), |w: Shared<u32>| {
        App::<Sim, Msg>::builder().add_plugin((Both, Rows(w)))
    });
    let last = "Let the answer to `Add { takes: 10 }` from `both` arrive at the same moment";
    assert!(
        all.iter().any(|told| told.contains(last)),
        "{}",
        all.concat()
    );
}

#[test]
fn a_second_pause_at_one_place_has_the_time_of_the_pause() {
    let settings = Settings::default()
        .faults(2)
        .power_stays_on()
        .outcomes_on_time()
        .never_stopped();
    let all = told(&settings, |w: Shared<u32>| {
        one(w.clone(), adder(1, 5)).add_plugin((adder(1, 5), Rows(w)))
    });
    let place = "right after `Started(Started)` is delivered, before any Command that it leads \
                 to is carried out";
    assert_told(
        &all,
        "a second copy of the application is at work (2 times)",
        &[
            "Start the application",
            &format!("Pause it {place}"),
            "Start a second copy on the same World, and let it finish",
            "Let the first copy go on at 5 ms",
            &format!("Pause the first copy at 5 ms, {place}"),
            "Start a third copy on the same World, and let it finish",
            "Let the first copy go on at 10 ms, and let it finish",
        ],
        "If step 3 can't happen, use `assume(OneInstance)`.\n\
         If step 6 can't happen, use `assume(OneInstance)`.",
    );
}

#[test]
fn an_overdue_answer_is_told_with_the_time_it_was_due() {
    #[derive(Debug, Clone, PartialEq, Eq)]
    struct Next;
    ganzir_macros::fact!(Next);
    ganzir_macros::messages! { enum Steps { Added(Added), Next(Next) } }

    /// Adds a second row while the answer to the first one is on its way.
    struct Overlap;
    impl LogicDefinition for Overlap {
        type Command = Add;
        type Outcome = Added;
        fn name() -> Cow<'static, str> {
            "overlap".into()
        }
    }
    impl Logic<Steps> for Overlap {
        fn wire(w: &mut Wiring<Self, Steps>) {
            w.on(|_: &mut Self, _: &Started, out: &mut Out<Steps, Self>| {
                out.command(Add { takes: 5 });
                out.send(Next);
            })
            .on(|_: &mut Self, _: &Next, out: &mut Out<Steps, Self>| {
                out.command(Add { takes: 10 });
            })
            .on(|_: &mut Self, _: &Added, _: &mut Out<Steps, Self>| {});
        }
    }

    let settings = Settings::default()
        .faults(2)
        .power_stays_on()
        .never_stopped();
    let all = told(&settings, |w: Shared<u32>| {
        App::<Sim, Steps>::builder().add_plugin((Overlap, Rows(w)))
    });
    // The second copy ran until 10 ms, so the first one gets it no sooner.
    let steps = [
        "Let the first copy go on at 10 ms.",
        "In the first copy, hold back the answer to `Add { takes: 5 }` from `overlap`, which is \
         due at 5 ms,",
    ];
    assert!(
        all.iter()
            .any(|told| steps.iter().all(|step| told.contains(step))),
        "{}",
        all.concat()
    );
}

#[test]
fn a_place_is_told_from_an_earlier_one_like_it() {
    let all = told(&Settings::default(), |w| one(w, adder(2, 5)));
    let add = "`Add { takes: 5 }` from `adder`";
    assert_told(
        &all,
        "the application is stopped and started again",
        &[
            "Start the application",
            &format!("Stop it right after the second {add} is carried out at 5 ms"),
            "Start it again on the same World, and let it finish",
        ],
        "If this can't happen, use `assume(NeverStopped)`.",
    );
    assert_told(
        &all,
        "the application is stopped and started again",
        &[
            "Start the application",
            "Stop it right after the second `Added(Added)` is delivered at 10 ms",
            "Start it again on the same World, and let it finish",
        ],
        "If this can't happen, use `assume(NeverStopped)`.",
    );
    assert_told(
        &all,
        "an answer arrives late",
        &[
            "Start the application",
            &format!(
                "Hold back the answer to the second {add}, which is due at 10 ms, and every later answer \
                 to `adder` until that one has arrived"
            ),
            &format!(
                "Let the answer to the second {add} arrive ten years after nothing else is left \
                 to do"
            ),
            "Let it finish",
        ],
        "If this can't happen, use `assume(OutcomesOnTime)`.",
    );

    // Two plugins of one name are told apart by their number.
    let twins = told(&Settings::default(), |w: Shared<u32>| {
        one(w.clone(), adder(1, 0)).add_plugin((adder(1, 3), Rows(w)))
    });
    assert_told(
        &twins,
        "the power goes out before an answer arrives",
        &[
            "Start the application",
            "Cut the power right after `Add { takes: 0 }` from `adder` (plugin #0) is carried out",
            "Start it again at once on the same World, and let it finish",
        ],
        "If this can't happen, use `assume(PowerStaysOn)`.",
    );
}

#[test]
fn the_time_the_power_is_off_has_a_rule_of_its_own() {
    /// Keeps the time of the last row in the World.
    struct LastRow(Shared<u64>);
    impl Adapter for LastRow {
        type Ecosystem = Sim;
        type Command = Add;
        type Outcome = Added;
        fn execute(&mut self, _: Add, cx: &mut SimCx<Added>) {
            let now = cx.now().0;
            self.0.change(cx, |last| *last = now);
            cx.submit_now(Added);
        }
    }

    let fails = |settings: &Settings| {
        explore("it", settings, |trial| {
            let last = trial.run(0, |w| {
                App::<Sim, Msg>::builder().add_plugin((adder(1, 0), LastRow(w)))
            });
            assert!(last < 1_000, "too late");
        })
    };
    let told = fails(&Settings::default())
        .expect_err("a row is added after ten years")
        .to_string();
    let (told, _) = told.split_once("\nThe world at the end:").expect("a world");
    assert_told(
        &[told.replace("    too late\n\n", "")],
        "the power goes out before an answer arrives",
        &[
            "Start the application",
            "Cut the power right after `Add { takes: 0 }` from `adder` is carried out",
            "Start it again ten years later on the same World, and let it finish",
        ],
        "If step 2 can't happen, use `assume(PowerStaysOn)`.\n\
         If step 3 can't happen, use `assume(PowerBackWithin(..))` with the longest time the power is \
         off.",
    );
    // Each of the two does what its line says.
    for settings in [
        Settings::default().power_stays_on(),
        Settings::default().power_back_within(VirtualDuration(999)),
    ] {
        fails(&settings).unwrap_or_else(|f| panic!("{f}"));
    }
}

#[test]
fn a_freeze_is_told_with_what_bounds_it() {
    let rule =
        "`assume(ThawsWithin(..))` with the longest time that the application can stand still.";
    let add = "`Add { takes: 5 }` from `adder`";
    let later = TEN_YEARS.0;
    let two = told(&Settings::default().faults(2).thorough(), |w| {
        one(w, adder(1, 5))
    });
    let freeze = format!("Freeze the application for ten years right after {add} is carried out");
    assert_told(
        &two,
        "the application freezes",
        &["Start the application", &freeze, "Let it finish"],
        &format!("If this can't happen, use {rule}"),
    );
    // The Command was carried out long before what follows the freeze.
    assert_told(
        &two,
        "the application freezes, and the application is stopped and started again",
        &[
            "Start the application",
            &freeze,
            &format!("Stop it as soon as it goes on at {later} ms"),
            "Start it again on the same World, and let it finish",
        ],
        &format!(
            "If step 2 can't happen, use {rule}\n\
             If step 3 can't happen, use `assume(NeverStopped)`."
        ),
    );
    // A second copy can freeze too, and the first one goes on after it.
    assert_told(
        &two,
        "a second copy of the application is at work, and a second copy of the application \
         freezes",
        &[
            "Start the application",
            &format!("Pause it right before {add} is carried out"),
            "Start a second copy on the same World",
            &format!("Freeze the second copy for ten years right after {add} is carried out"),
            "Let the second copy finish",
            &format!("Let the first copy go on at {later} ms, and let it finish"),
        ],
        &format!(
            "If step 3 can't happen, use `assume(OneInstance)`.\n\
             If step 4 can't happen, use {rule}"
        ),
    );

    // One that freezes after its stop still finishes before it starts again.
    let closes = |w| App::<Sim, Msg>::builder().add_plugin((Closes(None), Rows(w)));
    let settings = Settings::default()
        .faults(2)
        .power_stays_on()
        .outcomes_on_time()
        .one_instance()
        .thaws_within(VirtualDuration(50))
        .thorough();
    let add = "`Add { takes: 0 }` from `closes`";
    assert_told(
        &told(&settings, closes),
        "the application is stopped and started again, and the application freezes",
        &[
            "Start the application",
            "Stop it right after `Started(Started)` is delivered",
            &format!("Freeze the application for 50 ms right after {add} is carried out"),
            "Let it finish",
            "Start it again on the same World, and let it run until nothing is left to do",
        ],
        &format!(
            "If step 2 can't happen, use `assume(NeverStopped)`.\n\
             If step 3 can't happen, use {rule}"
        ),
    );
}

#[test]
fn a_second_copy_that_is_stopped_is_not_started_again() {
    let all = told(&Settings::default().faults(2), |w| one(w, adder(1, 5)));
    let add = "`Add { takes: 5 }` from `adder`";
    assert_told(
        &all,
        "a second copy of the application is at work, and a second copy of the application is \
         stopped",
        &[
            "Start the application",
            &format!("Pause it right before {add} is carried out"),
            "Start a second copy on the same World",
            &format!("Stop the second copy right after {add} is carried out"),
            "Let the second copy finish. Don't start it again",
            "Let the first copy go on, and let it finish",
        ],
        "If step 3 can't happen, use `assume(OneInstance)`.\n\
         If step 4 can't happen, use `assume(NeverStopped)`.",
    );
}

#[test]
fn a_third_copy_that_is_stopped_is_told_by_its_number() {
    let settings = Settings::default()
        .faults(3)
        .power_stays_on()
        .outcomes_on_time();
    let all = told(&settings, |w| one(w, adder(1, 5)));
    let add = "`Add { takes: 5 }` from `adder`";
    assert_told(
        &all,
        "a second copy of the application is at work (2 times), and a third copy of the \
         application is stopped",
        &[
            "Start the application",
            &format!("Pause it right before {add} is carried out"),
            "Start a second copy on the same World",
            &format!("Pause the second copy right before {add} is carried out"),
            "Start a third copy on the same World",
            &format!("Stop the third copy right after {add} is carried out"),
            "Let the third copy finish. Don't start it again",
            "Let the second copy go on, and let it finish",
            "Let the first copy go on at 5 ms, and let it finish",
        ],
        "If step 3 can't happen, use `assume(OneInstance)`.\n\
         If step 5 can't happen, use `assume(OneInstance)`.\n\
         If step 6 can't happen, use `assume(NeverStopped)`.",
    );
}

#[test]
fn each_step_of_a_second_copy_names_what_rules_it_out() {
    let settings = Settings::default().outcomes_on_time().never_stopped();
    let all = told(&settings, |w| one(w, adder(1, 5)));
    let add = "`Add { takes: 5 }` from `adder`";
    assert_told(
        &all,
        "a second copy of the application is at work",
        &[
            "Start the application",
            &format!("Pause it right before {add} is carried out"),
            "Start a second copy on the same World",
            &format!("Cut the power of the second copy right after {add} is carried out"),
            "Let the first copy go on, and let it finish",
        ],
        "If step 3 can't happen, use `assume(OneInstance)`.\n\
         If step 4 can't happen, use `assume(PowerStaysOn)`.",
    );
}

#[test]
fn a_missed_deadline_is_told_with_its_restart() {
    let holds = |w| {
        let holds = Adder {
            holds: true,
            ..adder(1, 5)
        };
        one(w, holds)
    };
    let settings = Settings::default().starting_deadline(VirtualDuration(100));
    assert_told(
        &told(&settings, holds),
        "an answer never arrives",
        &[
            "Start the application",
            "Hold back the answer to `Add { takes: 5 }` from `adder`, which is due at 5 ms, and every later \
             answer to `adder` until that one has arrived",
            "Let it run until Starting's deadline ends it at 100 ms",
            "Start it again on the same World, and let it finish",
        ],
        "If this can't happen, use `assume(OutcomesOnTime)`.",
    );
}

#[test]
fn starts_that_a_deadline_cuts_short_are_counted() {
    /// Is never ready once the World has a row.
    struct Never(Shared<u32>);
    impl Adapter for Never {
        type Ecosystem = Sim;
        type Command = Add;
        type Outcome = Added;
        fn execute(&mut self, _: Add, cx: &mut SimCx<Added>) {
            let rows = self.0.change(cx, |rows| {
                *rows += 1;
                *rows
            });
            // Ready again after the deadline ended three starts.
            if rows == 1 || rows > 4 {
                cx.submit_now(Added);
            }
        }
    }
    let settings = Settings::default()
        .one_instance()
        .outcomes_on_time()
        .never_stopped()
        .starting_deadline(VirtualDuration(100));
    let all = told(&settings, |w| {
        let holds = Adder {
            holds: true,
            ..adder(1, 0)
        };
        App::<Sim, Msg>::builder().add_plugin((holds, Never(w)))
    });
    assert_told(
        &all,
        "the power goes out before an answer arrives",
        &[
            "Start the application",
            "Cut the power right after `Add { takes: 0 }` from `adder` is carried out",
            "Start it again at once on the same World, and let it run until Starting's deadline \
             ends it at 100 ms",
            "Start it again on the same World each time that a deadline ends it, 3 times in all, \
             and let it finish",
        ],
        "If this can't happen, use `assume(PowerStaysOn)`.",
    );
}

#[test]
fn a_step_limit_after_a_late_answer_names_what_to_do() {
    #[derive(Debug, Clone, PartialEq, Eq)]
    struct Turn;
    ganzir_macros::fact!(Turn);
    ganzir_macros::messages! { enum Turns { Added(Added), Turn(Turn) } }

    /// Takes a turn, in no virtual time, until its answer is there.
    struct Poller {
        answered: bool,
    }
    impl LogicDefinition for Poller {
        type Command = Add;
        type Outcome = Added;
        fn name() -> Cow<'static, str> {
            "poller".into()
        }
    }
    impl Logic<Turns> for Poller {
        fn wire(w: &mut Wiring<Self, Turns>) {
            w.on(|_: &mut Self, _: &Started, out: &mut Out<Turns, Self>| {
                out.command(Add { takes: 0 });
                out.send(Turn);
            })
            .on(|this: &mut Self, _: &Added, _: &mut Out<Turns, Self>| this.answered = true)
            .on(|this: &mut Self, _: &Turn, out: &mut Out<Turns, Self>| {
                if this.answered {
                    out.send(ShutdownRequested);
                } else {
                    out.send(Turn);
                }
            });
        }
    }

    let settings = Settings::default()
        .one_instance()
        .power_stays_on()
        .never_stopped()
        .max_steps(100);
    let failure = explore("it", &settings, |trial| {
        trial.run(0, |w: Shared<u32>| {
            let poller = Poller { answered: false };
            App::<Sim, Turns>::builder().add_plugin((poller, Rows(w)))
        });
    })
    .expect_err("the answer never comes");
    assert_eq!(failure.kind(), FailureKind::Instance, "{failure}");
    let text = failure.to_string();
    for told in [
        "it fails when an answer never arrives.",
        "took 100 steps without exiting, the most that `max_steps` allows.",
        "Let it run.",
        "If this can't happen, use `assume(OutcomesOnTime)`.",
    ] {
        assert!(text.contains(told), "{text}");
    }
}
