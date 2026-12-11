//! A recording parses into runs, each replays exactly, and replay stops
//! before an unrecorded choice has any effect.
// design-basis:simulation-replay
#![allow(clippy::expect_used, clippy::panic, reason = "tests")]

use ganzir::{App, AppBuilder, ExitReason, Plugins};
use ganzir_ecosystem_sim::{Sim, VirtualTime};
use ganzir_run::InstanceId;
use ganzir_signal::SignalOutcome;
use ganzir_signal_sim::SimSignal;
use ganzir_sim::{Record, Recorder, RecordingError, Replay, SimConfig, SimExit, run, run_replay};
use ganzir_time::{TimeIs, TimeOutcome, TimerFired, TimerRequested};
use ganzir_time_sim::SimTime;

ganzir_macros::messages! {
    pub enum Msg {
        TimeIs(TimeIs),
        TimerRequested(TimerRequested),
        TimerFired(TimerFired),
        TimeOutcome(TimeOutcome),
        SignalOutcome(SignalOutcome),
    }
}

/// The time and signal plugins, stopped by a signal at 100 ms.
fn application() -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>> {
    App::builder()
        .add_plugin(ganzir_time::plugin(SimTime))
        .add_plugin(ganzir_signal::plugin(SimSignal::at(VirtualTime(100))))
}

#[test]
fn replay_stops_before_an_unrecorded_choice_has_any_effect() {
    // What the run does up to its first choice, under any scheduler.
    let mut seeded = Recorder::new();
    let out = run(
        application().build().expect("preflight"),
        SimConfig::default(),
        &mut seeded,
    );
    assert_eq!(out.exit, SimExit::Exited(ExitReason::Clean), "{out}");
    let first = seeded
        .records
        .iter()
        .position(|r| matches!(r, Record::Chose { .. }))
        .expect("the run makes a choice");

    let mut replay = Replay::new(SimConfig::default(), []);
    let mut again = Recorder::new();
    let out = run_replay(
        application().build().expect("preflight"),
        &mut replay,
        &(),
        &mut again,
    );
    let SimExit::Diverged(d) = &out.exit else {
        panic!("expected a divergence, got {out}");
    };
    assert_eq!((d.choice, d.recorded), (0, None), "{d}");
    let after = |r: &&Record<Msg>| {
        matches!(
            r,
            Record::Chose { .. } | Record::Delivered(_) | Record::Commanded { .. }
        )
    };
    assert!(
        again
            .records
            .get(first..)
            .unwrap_or_default()
            .iter()
            .all(|r| !after(&r)),
        "recorded past the unrecorded choice: {:#?}",
        again.records.get(first..)
    );
    // Up to it, the Witness saw exactly what any run sees.
    assert_eq!(
        again.records.as_slice(),
        seeded.records.get(..first).expect("prefix")
    );
}

/// Records one seeded run of [`application`] into `rec`.
fn record_into(rec: &mut Recorder<Msg>, cfg: SimConfig) {
    let out = run(application().build().expect("preflight"), cfg, rec);
    assert_eq!(out.exit, SimExit::Exited(ExitReason::Clean), "{out}");
}

#[test]
fn one_recorder_holds_two_runs_that_each_replay_exactly() {
    let first = SimConfig {
        seed: 3,
        ..SimConfig::default()
    };
    let second = SimConfig {
        seed: 11,
        start: VirtualTime(40),
        instance: Some(InstanceId::from_seed(99)),
        ..SimConfig::default()
    };
    let mut rec = Recorder::new();
    record_into(&mut rec, first);
    let split = rec.records.len();
    record_into(&mut rec, second);

    let runs = rec.runs().expect("a sim recording");
    let [a, b] = runs.as_slice() else {
        panic!("expected two runs, got {}", runs.len());
    };
    assert_eq!((*a.config(), *b.config()), (first, second));
    assert_eq!(
        (a.instance(), b.instance()),
        (first.instance(), InstanceId::from_seed(99))
    );
    // Each run's once-only entries are its own; its events are the rest of
    // its records.
    assert_eq!(a.events().len(), split - 2);
    assert_eq!(b.events().len(), rec.records.len() - split - 2);
    assert_eq!(a.runtime_text(), format!("{first:?}"));
    assert_eq!(b.runtime_text(), format!("{second:?}"));
    assert_eq!(b.settings_text(), format!("{:?}", second.driver));
    assert_eq!((a.config_text(), b.config_text()), ("()", "()"));
    assert!(
        matches!(rec.records.get(split), Some(Record::Started { roster }) if roster == b.roster())
    );
    assert!(a.choices().count() > 0 && b.choices().count() > 0);
    for recorded in [a, b] {
        let mut again = Recorder::new();
        let out = run_replay(
            application().build().expect("preflight"),
            &mut Replay::from(recorded),
            &(),
            &mut again,
        );
        assert_eq!(out.exit, SimExit::Exited(ExitReason::Clean), "{out}");
        assert_eq!(
            again.runs().expect("a sim recording"),
            core::slice::from_ref(recorded)
        );
    }
}

#[test]
fn an_empty_recorder_holds_no_runs() {
    assert_eq!(Recorder::<Msg>::new().runs(), Ok(Vec::new()));
}

#[test]
fn records_before_the_first_start_are_an_error() {
    let mut rec = Recorder::new();
    record_into(&mut rec, SimConfig::default());
    rec.records.insert(
        0,
        Record::Chose {
            kind: ganzir_sim::ChoiceKind::Flow,
            options: 2,
            picked: 0,
        },
    );
    let err = rec.runs().expect_err("a record before Started");
    assert_eq!(err, RecordingError::BeforeStart { records: 1 });
    assert_eq!(
        err.to_string(),
        "the recording has 1 records before its first Started, in no run"
    );
}

#[test]
fn a_run_with_no_sim_config_is_an_error() {
    // A second run's records, copied without the config the other Recorder
    // kept, under a config this Recorder never kept: what a run under
    // another runtime leaves.
    let mut rec = Recorder::new();
    record_into(&mut rec, SimConfig::default());
    let mut other = Recorder::new();
    record_into(
        &mut other,
        SimConfig {
            seed: 7,
            ..SimConfig::default()
        },
    );
    rec.records.extend(other.records);

    let err = rec.runs().expect_err("a run with no SimConfig");
    assert_eq!(err, RecordingError::NoSimConfig { run: 1 });
    assert_eq!(
        err.to_string(),
        "run 1 of the recording has no SimConfig: it ran under another runtime"
    );
    let _: &dyn core::error::Error = &err;
}

#[test]
fn a_run_without_its_run_started_is_an_error() {
    let mut rec = Recorder::new();
    record_into(&mut rec, SimConfig::default());
    rec.records
        .retain(|r| !matches!(r, Record::RunStarted { .. }));
    let err = rec.runs().expect_err("a run with no RunStarted");
    assert_eq!(err, RecordingError::MissingRunStarted { run: 0 });
    assert_eq!(
        err.to_string(),
        "run 0 of the recording has no RunStarted right after its Started"
    );
}

#[test]
fn a_run_with_two_run_started_records_is_rejected() {
    let mut rec = Recorder::new();
    record_into(&mut rec, SimConfig::default());
    let again = rec.records.get(1).cloned().expect("the RunStarted");
    assert!(matches!(again, Record::RunStarted { .. }));
    rec.records.insert(4, again);
    let err = rec.runs().expect_err("a run with two RunStarted");
    assert_eq!(err, RecordingError::RepeatedRunStarted { run: 0 });
    assert_eq!(
        err.to_string(),
        "run 0 of the recording has a second RunStarted"
    );
}

#[test]
fn a_recorder_cleared_and_reused_keeps_only_the_new_runs_config() {
    let mut rec = Recorder::new();
    record_into(&mut rec, SimConfig::default());
    rec.records.clear();
    let cfg = SimConfig {
        seed: 5,
        ..SimConfig::default()
    };
    record_into(&mut rec, cfg);
    let runs = rec.runs().expect("a sim recording");
    assert_eq!(runs.iter().map(|r| *r.config()).collect::<Vec<_>>(), [cfg]);
}

#[test]
fn removing_an_earlier_run_keeps_each_config_with_its_own_run() {
    let cfg = |seed| SimConfig {
        seed,
        ..SimConfig::default()
    };
    let mut rec = Recorder::new();
    record_into(&mut rec, cfg(1));
    let split = rec.records.len();
    record_into(&mut rec, cfg(2));
    rec.records.drain(..split);

    let runs = rec.runs().expect("a sim recording");
    let [only] = runs.as_slice() else {
        panic!("expected one run, got {}", runs.len());
    };
    assert_eq!(*only.config(), cfg(2));
    let mut again = Recorder::new();
    let out = run_replay(
        application().build().expect("preflight"),
        &mut Replay::from(only),
        &(),
        &mut again,
    );
    assert_eq!(out.exit, SimExit::Exited(ExitReason::Clean), "{out}");
    assert_eq!(again.records, rec.records);
}

#[test]
fn a_kept_config_that_its_run_does_not_report_is_never_bound() {
    // Edit the run's report so it names a config the Recorder never kept.
    let mut rec = Recorder::new();
    record_into(&mut rec, SimConfig::default());
    let Some(Record::RunStarted { runtime, .. }) = rec.records.get_mut(1) else {
        panic!("expected a RunStarted");
    };
    *runtime = format!(
        "{:?}",
        SimConfig {
            seed: 9,
            ..SimConfig::default()
        }
    );
    assert_eq!(rec.runs(), Err(RecordingError::NoSimConfig { run: 0 }));
}

#[test]
fn recording_again_after_removing_a_run_keeps_every_config() {
    let cfg = |seed| SimConfig {
        seed,
        ..SimConfig::default()
    };
    let mut rec = Recorder::new();
    record_into(&mut rec, cfg(1));
    let split = rec.records.len();
    record_into(&mut rec, cfg(2));
    rec.records.drain(..split);
    record_into(&mut rec, cfg(3));
    let runs = rec.runs().expect("a sim recording");
    assert_eq!(
        runs.iter().map(|r| *r.config()).collect::<Vec<_>>(),
        [cfg(2), cfg(3)]
    );
}
