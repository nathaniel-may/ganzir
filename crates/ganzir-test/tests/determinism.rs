//! `check_determinism` catches a logic that reads the outside world, and
//! `determinism_test!`'s message says how to recreate the failure.
#![allow(clippy::expect_used, clippy::panic, reason = "tests")]

extern crate alloc;

use core::convert::Infallible;
use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

// Shared with the sim's own tests, which keep it: `plugin_order.rs` uses it.
#[path = "../../ganzir-sim/tests/stopping/mod.rs"]
mod stopping;

use ganzir::{
    App, AppBuilder, ExitReason, Logic, LogicDefinition, Out, Plugins, ShutdownRequested, Started,
    Wiring,
};
use ganzir_ecosystem_sim::Sim;
use ganzir_sim::{SimConfig, SimExit};
use ganzir_test::{DEFAULT_RUNS_PER_SEED, DeterminismHeader, DeterminismReport, check_determinism};

/// Fact: a value a logic sends once it has started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said(u128);
ganzir_macros::fact!(Said);

ganzir_macros::messages! {
    pub enum Msg {
        Said(Said),
    }
}

/// What a [`Speaker`] says once it has started.
#[derive(Clone, Copy)]
enum Says {
    /// The wall clock's nanoseconds: outside the Messages.
    Clock,
    /// One Fact per key of a `HashMap`, in its iteration order, which is
    /// random per map: outside the Messages.
    HashMapKeys,
    /// The keys `0..32` in order: deterministic.
    InOrder,
}

/// The number of keys [`Says::HashMapKeys`] iterates. With this many, two
/// maps iterating in the same order is negligible, so the test is not
/// flaky.
const KEYS: u128 = 32;

/// Says what [`Says`] names on `Started`, then asks to shut down.
struct Speaker(Says);
impl LogicDefinition for Speaker {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> alloc::borrow::Cow<'static, str> {
        "speaker".into()
    }
}
impl Logic<Msg> for Speaker {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(Self::on_started);
    }
}
impl Speaker {
    fn on_started(&mut self, _: &Started, out: &mut Out<Msg, Self>) {
        match self.0 {
            Says::Clock => {
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .expect("after the epoch");
                out.send(Said(now.as_nanos()));
            }
            Says::HashMapKeys => {
                let keys: HashMap<u128, ()> = (0..KEYS).map(|k| (k, ())).collect();
                for k in keys.keys() {
                    out.send(Said(*k));
                }
            }
            Says::InOrder => (0..KEYS).for_each(|k| out.send(Said(k))),
        }
        out.send(ShutdownRequested);
    }
}

fn speaker(says: Says) -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>> {
    App::builder().add_plugin(Speaker(says))
}

fn check(says: Says) -> Result<(), DeterminismReport> {
    check_determinism(
        || speaker(says),
        SimConfig::default(),
        DEFAULT_RUNS_PER_SEED,
    )
}

#[test]
fn reading_the_clock_is_a_within_seed_mismatch() {
    let report = check(Says::Clock).expect_err("the clock differs between runs");
    let DeterminismReport::RecordDiffers {
        seed: 0,
        ref expected,
        ref actual,
        ..
    } = report
    else {
        panic!("{report:?}")
    };
    assert!(expected.contains("Said"), "{expected}");
    assert!(actual.contains("Said"), "{actual}");
    assert!(report.to_string().contains("not a flaky test"), "{report}");
}

#[test]
fn iterating_a_hash_map_is_a_within_seed_mismatch() {
    let report = check(Says::HashMapKeys).expect_err("each map iterates in its own order");
    assert!(
        matches!(report, DeterminismReport::RecordDiffers { seed: 0, .. }),
        "{report:?}"
    );
}

#[test]
fn a_deterministic_application_passes() {
    assert_eq!(check(Says::InOrder), Ok(()));
}

#[test]
fn fewer_than_two_runs_per_seed_still_compares_two() {
    let report = check_determinism(|| speaker(Says::Clock), SimConfig::default(), 0)
        .expect_err("runs_per_seed 0 is treated as 2");
    assert!(
        matches!(report, DeterminismReport::RecordDiffers { run: 1, .. }),
        "{report:?}"
    );
}

/// Hears `Started` and does nothing, so an application of only this never exits.
struct Idle;
impl LogicDefinition for Idle {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> alloc::borrow::Cow<'static, str> {
        "idle".into()
    }
}
impl Logic<Msg> for Idle {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Started, _: &mut Out<Msg, Self>| {});
    }
}

#[test]
fn an_application_that_never_exits_is_reported_as_such() {
    let cfg = SimConfig {
        seed: 7,
        ..SimConfig::default()
    };
    let report = check_determinism(|| App::<Sim, Msg>::builder().add_plugin(Idle), cfg, 2)
        .expect_err("nothing shuts it down");
    let DeterminismReport::NotExited {
        seed: 7, ref run, ..
    } = report
    else {
        panic!("{report:?}")
    };
    assert_eq!(run.exit, SimExit::Stalled);
    assert_eq!(report.seed(), cfg.seed);
    let message = report.to_string();
    assert!(message.contains("`Stalled`"), "{message}");
    assert!(message.contains("SimConfig::shutdown_at"), "{message}");
}

#[test]
fn a_step_limit_report_names_the_limit_and_seed() {
    let cfg = SimConfig {
        seed: 9,
        max_steps: 1,
        ..SimConfig::default()
    };
    let report = check_determinism(|| App::<Sim, Msg>::builder().add_plugin(Idle), cfg, 2)
        .expect_err("the step limit prevents an exit");
    assert!(matches!(
        report,
        DeterminismReport::NotExited { ref run, .. } if run.exit == SimExit::StepLimit
    ));
    assert_eq!(report.seed(), cfg.seed);
    let message = report.to_string();
    assert!(
        message.contains("under seed 9, ended `StepLimit`"),
        "{message}"
    );
}

#[test]
fn exiting_differently_across_seeds_is_an_exit_mismatch() {
    // design-basis:order-independence's example exits `Clean` under some seeds and
    // `ShutdownDeadlineExceeded` under others, and replays exactly under each.
    let report = check_determinism(stopping::application, stopping::config(0), 2)
        .expect_err("the exit depends on the delivery order");
    let DeterminismReport::ExitDiffers {
        first_seed: 0,
        seed,
        ref expected,
        ref actual,
        choices,
    } = report
    else {
        panic!("{report:?}")
    };
    // The failing seed's trace length is reported with it (design-basis:choice-points).
    assert!(choices > 0, "{report:?}");
    assert_eq!(report.choices(), Some(choices));
    let exits = [&**expected, &**actual].map(|e| match e {
        SimExit::Exited(reason) => reason.clone(),
        other => panic!("{other:?}"),
    });
    assert!(exits.contains(&ExitReason::Clean), "{exits:?}");
    assert!(exits.iter().any(stopping::detached), "{exits:?}");
    let message = report.to_string();
    assert!(
        message.starts_with(&format!("seed {seed} exited differently from seed 0:")),
        "{message}"
    );
    assert!(
        message.contains("design-basis:order-independence"),
        "{message}"
    );
    assert!(
        message.contains(&format!("made {choices} scheduling choices")),
        "{message}"
    );
}

#[test]
fn the_message_leads_with_how_to_recreate_it() {
    // The header the macro writes, from the same arguments it would pass.
    let header = DeterminismHeader {
        package: env!("CARGO_PKG_NAME"),
        test: "the_application_is_deterministic",
        application: "speaker(Says::Clock)",
        config: "SimConfig::default()",
        seed: 4,
    }
    .to_string();
    let mut lines = header.lines();
    assert_eq!(
        lines.next(),
        Some("application is not deterministic: the_application_is_deterministic")
    );
    assert!(
        header.contains("    cargo test -p ganzir-test the_application_is_deterministic\n"),
        "{header}"
    );
    assert!(
        header.contains(
            "    run(speaker(Says::Clock).build().unwrap(), SimConfig { seed: 4, ..SimConfig::default() }, &mut Recorder::new())\n"
        ),
        "{header}"
    );
}

/// Wires one input twice, so an application with it fails Preflight.
struct Twice;
impl LogicDefinition for Twice {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> alloc::borrow::Cow<'static, str> {
        "twice".into()
    }
}
impl Logic<Msg> for Twice {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Started, _: &mut Out<Msg, Self>| {})
            .on(|_: &mut Self, _: &Started, _: &mut Out<Msg, Self>| {});
    }
}

#[test]
#[allow(
    unnameable_test_items,
    reason = "the generated test must fail, so this one calls it"
)]
fn the_macro_prints_only_the_problems_when_the_application_fails_preflight() {
    ganzir_test::determinism_test!(
        rejected,
        App::<Sim, Msg>::builder().add_plugin(Twice),
        SimConfig::default()
    );
    let panic = std::panic::catch_unwind(rejected).expect_err("`Started` is wired twice");
    let message = panic.downcast_ref::<String>().expect("a formatted panic");
    assert!(
        message.starts_with("Preflight found 1 problem(s):\n  - `#0 twice"),
        "{message}"
    );
}

// The macro itself, on a deterministic application, in both forms.
ganzir_test::determinism_test!(
    the_macro_passes_a_deterministic_application,
    speaker(Says::InOrder),
    SimConfig::default()
);
ganzir_test::determinism_test!(
    the_macro_takes_runs_per_seed,
    speaker(Says::InOrder),
    SimConfig::default(),
    runs_per_seed = 2
);

/// What a [`Confirmer`] names as its confirmation.
#[derive(Clone, Copy)]
enum Names {
    /// The wall clock's nanoseconds: outside the Messages.
    Clock,
    /// `Said(1)`: deterministic.
    One,
}

/// Sends `Said(0)` with [`Out::send_then`] on `Started`, naming what
/// [`Names`] says, and asks to shut down once the confirmation arrives.
struct Confirmer(Names);
impl LogicDefinition for Confirmer {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> alloc::borrow::Cow<'static, str> {
        "confirmer".into()
    }
}
impl Logic<Msg> for Confirmer {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(Self::on_started)
            .on(Self::on_said)
            .confirmation::<Said>();
    }
}
impl Confirmer {
    fn on_started(&mut self, _: &Started, out: &mut Out<Msg, Self>) {
        let then = match self.0 {
            Names::Clock => SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("after the epoch")
                .as_nanos()
                .max(1),
            Names::One => 1,
        };
        out.send_then(Said(0), Said(then));
    }
    /// Hears both its own `Said(0)` and the confirmation.
    fn on_said(&mut self, said: &Said, out: &mut Out<Msg, Self>) {
        if said.0 != 0 {
            out.send(ShutdownRequested);
        }
    }
}

fn confirmer(names: Names) -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>> {
    App::builder()
        .add_plugin(Confirmer(names))
        .add_plugin(Speaker(Says::InOrder))
}

#[test]
fn a_confirmation_named_from_the_clock_is_a_within_seed_mismatch() {
    let report = check_determinism(
        || confirmer(Names::Clock),
        SimConfig::default(),
        DEFAULT_RUNS_PER_SEED,
    )
    .expect_err("the confirmation differs between runs");
    let DeterminismReport::RecordDiffers {
        ref expected,
        ref actual,
        ..
    } = report
    else {
        panic!("{report:?}")
    };
    assert!(expected.contains("Confirmation"), "{expected}");
    assert!(actual.contains("Confirmation"), "{actual}");
}

// A confirmation's route and its place among the other plugin's Facts are
// part of the record the macro compares.
ganzir_test::determinism_test!(
    the_macro_passes_an_application_that_confirms_a_fact,
    confirmer(Names::One),
    SimConfig::default()
);
