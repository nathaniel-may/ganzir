//! What the sim tells a `RunWitness` when a run starts: the
//! resolved settings, its own config, the instance id, and the order of
//! the records.
// design-basis:instance-id
#![allow(clippy::expect_used, clippy::panic, reason = "tests")]

extern crate alloc;

use core::convert::Infallible;

use ganzir::{
    App, AppBuilder, ChoicePoint, Envelope, ExitReason, Logic, LogicDefinition, Out, PluginId,
    Plugins, Start, Stopping, Wiring, Witness,
};
use ganzir_ecosystem_sim::{Sim, VirtualDuration, VirtualTime};
use ganzir_run::{DriverDefaults, InstanceId, RunStart, RunWitness};
use ganzir_signal::SignalOutcome;
use ganzir_signal_sim::SimSignal;
use ganzir_sim::{Record, Recorder, Replay, SimConfig, SimExit, run, run_replay, run_with};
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

fn seeded(seed: u64) -> SimConfig {
    SimConfig {
        seed,
        ..SimConfig::default()
    }
}

/// The `RunStarted` records, in order.
fn run_started(rec: &Recorder<Msg>) -> Vec<&Record<Msg>> {
    rec.records
        .iter()
        .filter(|r| matches!(r, Record::RunStarted { .. }))
        .collect()
}

/// The one `RunStarted` record's instance id.
fn instance(rec: &Recorder<Msg>) -> InstanceId {
    match run_started(rec).as_slice() {
        [Record::RunStarted { instance, .. }] => *instance,
        other => panic!("expected one RunStarted, got {other:?}"),
    }
}

fn record(cfg: SimConfig) -> Recorder<Msg> {
    let mut rec = Recorder::new();
    let out = run(application().build().expect("preflight"), cfg, &mut rec);
    assert_eq!(out.exit, SimExit::Exited(ExitReason::Clean), "{out}");
    rec
}

#[test]
fn the_witness_gets_the_explicit_instance_and_the_settings_that_ran() {
    let driver = ganzir::DriverSettings {
        stopping_deadline: Some(VirtualDuration(250)),
        ..Sim::default_settings()
    };
    let cfg = SimConfig {
        driver,
        instance: Some(InstanceId::from_seed(77)),
        ..seeded(5)
    };
    let mut rec = Recorder::new();
    let _ = run_with(
        application().build().expect("preflight"),
        cfg,
        &"main's config",
        &mut rec,
    );
    let [
        Record::RunStarted {
            instance,
            settings,
            runtime,
            config,
        },
    ] = run_started(&rec).as_slice()
    else {
        panic!("expected one RunStarted: {:?}", rec.records);
    };
    assert!(runtime.contains("seed: 5"), "{runtime}");
    assert_eq!(*settings, format!("{driver:?}"));
    assert_eq!(*runtime, format!("{cfg:?}"));
    assert_eq!(config, "\"main's config\"");
    assert_eq!(*instance, InstanceId::from_seed(77));
    // The typed runtime config, for replay.
    assert_eq!(
        rec.runs()
            .expect("a sim recording")
            .first()
            .map(|run| *run.config()),
        Some(cfg)
    );
}

#[test]
fn run_uses_the_id_from_the_seed_and_no_config() {
    let rec = record(seeded(3));
    assert_eq!(instance(&rec), InstanceId::from_seed(3));
    let [Record::RunStarted { config, .. }] = run_started(&rec).as_slice() else {
        panic!("expected one RunStarted");
    };
    assert_eq!(config, "()");
}

#[test]
fn the_same_seed_gives_the_same_instance_and_different_seeds_different_ones() {
    assert_eq!(instance(&record(seeded(1))), instance(&record(seeded(1))));
    assert_ne!(instance(&record(seeded(1))), instance(&record(seeded(2))));
}

#[test]
fn the_roster_comes_first_then_one_run_started_then_the_first_delivery() {
    for seed in 0..8 {
        let rec = record(seeded(seed));
        assert!(
            matches!(
                rec.records.get(..3),
                Some([
                    Record::Started { .. },
                    Record::RunStarted { .. },
                    Record::Delivered(_)
                ])
            ),
            "seed {seed}: {:?}",
            rec.records.get(..3)
        );
        assert_eq!(run_started(&rec).len(), 1, "seed {seed}");
    }
}

/// A Witness that forwards everything to two others, as every wrapper must:
/// `RunWitness::run_started` and the kernel's Witness hooks are required, so
/// a wrapper cannot drop one by omission. A forwarding Witness keeps `commanded`'s full
/// `Debug + Any` bound, or the calls it forwards fail with E0310.
// design-basis:instance-id, design-basis:witness-command-type
struct Tee<A, B>(A, B);
impl<M, A: Witness<M>, B: Witness<M>> Witness<M> for Tee<A, B> {
    fn started(&mut self, start: &Start<'_>) {
        self.0.started(start);
        self.1.started(start);
    }
    fn delivered(&mut self, env: &Envelope<M>) {
        self.0.delivered(env);
        self.1.delivered(env);
    }
    fn commanded<C: core::fmt::Debug + core::any::Any>(&mut self, plugin: PluginId, cmd: &C) {
        self.0.commanded(plugin, cmd);
        self.1.commanded(plugin, cmd);
    }
    fn chose(&mut self, point: &ChoicePoint<'_>, picked: usize) {
        self.0.chose(point, picked);
        self.1.chose(point, picked);
    }
}
impl<M, A: RunWitness<M>, B: RunWitness<M>> RunWitness<M> for Tee<A, B> {
    fn run_started(&mut self, run: &RunStart<'_>) {
        self.0.run_started(run);
        self.1.run_started(run);
    }
}

#[test]
fn a_wrapper_witness_forwards_run_started_to_both() {
    let mut tee = Tee(Recorder::<Msg>::new(), Recorder::<Msg>::new());
    let _ = run(
        application().build().expect("preflight"),
        seeded(4),
        &mut tee,
    );
    let Tee(a, b) = tee;
    assert_eq!(instance(&a), InstanceId::from_seed(4));
    assert_eq!(instance(&b), InstanceId::from_seed(4));
    assert_eq!(
        a.runs()
            .expect("a sim recording")
            .first()
            .map(|run| *run.config()),
        Some(seeded(4))
    );
    assert_eq!(a, b);
}

#[test]
fn a_wrapper_witness_forwards_every_hook_to_both() {
    for seed in 0..8 {
        let mut tee = Tee(Recorder::<Msg>::new(), Recorder::<Msg>::new());
        let out = run(
            application().build().expect("preflight"),
            seeded(seed),
            &mut tee,
        );
        assert_eq!(
            out.exit,
            SimExit::Exited(ExitReason::Clean),
            "seed {seed}: {out}"
        );
        let Tee(a, b) = tee;
        // Every hook reached the inner Witnesses, so a wrapper that dropped
        // one would fail here, not just compile.
        let saw = |f: fn(&Record<Msg>) -> bool| a.records.iter().any(f);
        assert!(
            saw(|r| matches!(r, Record::Started { .. })),
            "seed {seed}: started"
        );
        assert!(
            saw(|r| matches!(r, Record::RunStarted { .. })),
            "seed {seed}: run_started"
        );
        assert!(
            saw(|r| matches!(r, Record::Delivered(_))),
            "seed {seed}: delivered"
        );
        assert!(
            saw(|r| matches!(r, Record::Commanded { .. })),
            "seed {seed}: commanded"
        );
        assert!(
            saw(|r| matches!(r, Record::Chose { .. })),
            "seed {seed}: chose"
        );
        assert_eq!(a, b, "seed {seed}");
    }
}

struct HoldsStopping;

impl LogicDefinition for HoldsStopping {
    type Command = Infallible;
    type Outcome = Infallible;

    fn name() -> alloc::borrow::Cow<'static, str> {
        "holds-stopping".into()
    }
}

impl Logic<Msg> for HoldsStopping {
    fn wire(w: &mut Wiring<'_, Self, Msg>) {
        w.on(|_: &mut Self, _: &Stopping, out: &mut Out<Msg, Self>| {
            let _ = out.hold("forever");
        });
    }
}

#[test]
fn the_recorded_config_replays_under_the_settings_that_ran() {
    let cfg = SimConfig {
        driver: ganzir::DriverSettings {
            stopping_deadline: Some(VirtualDuration(250)),
            ..Sim::default_settings()
        },
        instance: Some(InstanceId::from_seed(77)),
        ..seeded(7)
    };
    let mut rec = Recorder::new();
    let out = run_with(
        application()
            .add_plugin(HoldsStopping)
            .build()
            .expect("preflight"),
        cfg,
        &(),
        &mut rec,
    );
    assert!(matches!(
        out.exit,
        SimExit::Exited(ExitReason::ShutdownDeadlineExceeded { .. })
    ));
    assert_eq!(out.now, VirtualTime(350));
    assert_eq!(out.deadline, Some(VirtualDuration(250)));

    let runs = rec.runs().expect("a sim recording");
    let [recorded] = runs.as_slice() else {
        panic!("expected one run, got {}", runs.len());
    };
    let mut replay = Replay::from(recorded);
    assert_eq!(replay.config(), &cfg);
    let mut again = Recorder::new();
    let replayed = run_replay(
        application()
            .add_plugin(HoldsStopping)
            .build()
            .expect("preflight"),
        &mut replay,
        &(),
        &mut again,
    );
    assert_eq!(replayed, out);

    assert_eq!(
        recorded.config().driver.stopping_deadline,
        Some(VirtualDuration(250))
    );
    assert_eq!(again.records, rec.records);
    assert_eq!(
        again.runs().expect("a sim recording"),
        core::slice::from_ref(recorded)
    );
}
