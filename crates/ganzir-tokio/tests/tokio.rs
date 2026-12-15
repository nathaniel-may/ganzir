//! The time and signal plugins with their tokio adapters, run on the tokio
//! runtime: a clean exit, adapters running concurrently, both deadlines,
//! and timers measured from when their Command runs.
#![allow(clippy::expect_used, clippy::panic, reason = "tests")]

use core::convert::Infallible;
use core::fmt::Debug;
use std::time::{Duration, Instant};

use ganzir::{
    Adapter, Answer, App, AppBuilder, ChoicePoint, DriverSettings, Envelope, ExitReason, Logic,
    LogicDefinition, Out, Plugin, PluginId, Plugins, PreflightReport, RequestId, ShutdownRequested,
    Start, Started, Starting, Stopping, Wiring, Witness,
};
use ganzir_ecosystem_tokio::{Tokio, TokioCx};
use ganzir_run::{DriverDefaults, InstanceId, NoWitness, RunStart, RunWitness};
use ganzir_signal::SignalOutcome;
use ganzir_signal_tokio::TokioSignal;
use ganzir_time::{TimeIs, TimeOutcome, TimerFired, TimerRequested, When};
use ganzir_time_tokio::TokioTime;
use ganzir_tokio::{MultiThread, TokioConfig, TokioRun, run};

ganzir_macros::messages! {
    pub enum Msg {
        TimeIs(TimeIs),
        TimerRequested(TimerRequested),
        TimerFired(TimerFired),
        TimeOutcome(TimeOutcome),
        Tick(Tick),
        SignalOutcome(SignalOutcome),
        Parked(Parked),
        Flood(Flood),
        Blocked(Blocked),
    }
}

/// A Fact a plugin keeps sending itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tick;
ganzir_macros::fact!(Tick);

/// The Outcome of blocking work that never finishes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parked;
ganzir_macros::outcome!(Parked);

/// An Outcome an adapter reports without end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Flood;
ganzir_macros::outcome!(Flood);

/// The Outcome of work that blocked a worker thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blocked;
ganzir_macros::outcome!(Blocked);

/// The time and signal plugins with their tokio adapters, then `extra`.
fn application<X, K>(extra: X) -> AppBuilder<Tokio, Msg, impl Plugins<Tokio, Msg>>
where
    X: Plugin<Tokio, Msg, K>,
{
    App::builder()
        .add_plugin(ganzir_time::plugin(TokioTime::default()))
        .add_plugin(ganzir_signal::plugin(TokioSignal))
        .add_plugin(extra)
}

fn run_it<P: Plugins<Tokio, Msg>>(app: AppBuilder<Tokio, Msg, P>, cfg: TokioConfig) -> TokioRun {
    let rt = tokio::runtime::Runtime::new().expect("build the tokio runtime");
    let Ok(rt) = MultiThread::try_from(rt) else {
        panic!("expected a multi-thread Tokio runtime");
    };
    run(
        rt,
        app.build().expect("preflight"),
        cfg,
        &(),
        InstanceId::from_seed(0),
        &mut NoWitness,
    )
}

/// Once Running, asks for `n` timers `ms` apart from now and stops when all
/// have fired.
struct Timers {
    n: u32,
    ms: u64,
    fired: u32,
}
impl LogicDefinition for Timers {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> std::borrow::Cow<'static, str> {
        "timers".into()
    }
}
impl Logic<Msg> for Timers {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(Self::on_started).on(Self::on_fired);
    }
}
impl Timers {
    fn on_started(&mut self, _: &Started, out: &mut Out<Msg, Self>) {
        for _ in 0..self.n {
            let _ = out.request(TimerRequested {
                when: When::After(self.ms),
            });
        }
    }
    fn on_fired(
        &mut self,
        _: Answer<'_, TimerRequested>,
        _: RequestId<TimerRequested>,
        out: &mut Out<Msg, Self>,
    ) {
        self.fired += 1;
        if self.fired == self.n {
            out.send(ShutdownRequested);
        }
    }
}

#[test]
fn the_tokio_application_passes_preflight() -> Result<(), PreflightReport> {
    let _ = application(Timers {
        n: 1,
        ms: 0,
        fired: 0,
    })
    .build()?;
    Ok(())
}

/// Records the roster and the order of the start-up calls.
#[derive(Default)]
struct StartLog {
    calls: Vec<String>,
}
impl<M> RunWitness<M> for StartLog {
    fn run_started(&mut self, run: &RunStart<'_>) {
        self.calls.push(format!(
            "run_started {} {:?} {:?} {:?}",
            run.instance, run.settings, run.runtime, run.config
        ));
        // The runtime's config reads back typed.
        assert!(run.runtime.as_any().downcast_ref::<TokioConfig>().is_some());
    }
}
impl<M> Witness<M> for StartLog {
    fn started(&mut self, start: &Start<'_>) {
        let names: Vec<_> = start
            .roster
            .iter()
            .map(|(id, n)| format!("{}={n}", id.index()))
            .collect();
        self.calls.push(format!("started {}", names.join(" ")));
    }
    fn delivered(&mut self, _: &Envelope<M>) {}
    fn commanded<C: Debug>(&mut self, _: PluginId, _: &C) {}
    // Logged, so the exact logs below also show tokio never makes a choice:
    // it runs in plugin order (design-basis:choice-points).
    fn chose(&mut self, point: &ChoicePoint<'_>, picked: usize) {
        self.calls.push(format!("chose {picked} at {point:?}"));
    }
}

#[test]
fn a_witness_gets_the_roster_once_then_what_the_run_started_with() {
    let rt = tokio::runtime::Runtime::new().expect("build the tokio runtime");
    let Ok(rt) = MultiThread::try_from(rt) else {
        panic!("expected a multi-thread Tokio runtime");
    };
    let app = application(Timers {
        n: 1,
        ms: 0,
        fired: 0,
    })
    .build()
    .expect("preflight");
    let mut log = StartLog::default();
    let cfg = TokioConfig::default();
    let instance = InstanceId::from_seed(6);
    let result = run(rt, app, cfg, &"loaded", instance, &mut log);
    assert_eq!(result.exit, ExitReason::Clean, "{result}");
    let settings = Tokio::default_settings();
    assert_eq!(
        log.calls,
        [
            "started 0=time 1=signal 2=timers".to_string(),
            format!("run_started {instance} {settings:?} {cfg:?} \"loaded\""),
        ]
    );
}

#[test]
fn a_non_default_deadline_and_the_config_value_are_recorded() {
    let cfg = TokioConfig {
        driver: DriverSettings {
            stopping_deadline: Some(Duration::from_secs(7)),
            ..Tokio::default_settings()
        },
    };
    let config = "nightly";

    let rt = tokio::runtime::Runtime::new().expect("build the tokio runtime");
    let Ok(rt) = MultiThread::try_from(rt) else {
        panic!("expected a multi-thread Tokio runtime");
    };
    let app = application(Timers {
        n: 1,
        ms: 0,
        fired: 0,
    })
    .build()
    .expect("preflight");
    let mut log = StartLog::default();
    let instance = InstanceId::from_seed(9);
    let result = run(rt, app, cfg, &config, instance, &mut log);
    assert_eq!(result.exit, ExitReason::Clean, "{result}");

    let [_, run_started] = log.calls.as_slice() else {
        panic!("expected the roster, then one run_started: {:?}", log.calls);
    };
    let settings = DriverSettings::<Tokio> {
        starting_deadline: None,
        stopping_deadline: Some(Duration::from_secs(7)),
        quantum: std::num::NonZeroU32::MIN,
    };
    assert_eq!(
        *run_started,
        format!("run_started {instance} {settings:?} {cfg:?} {config:?}")
    );
    // Both non-default values are in the record: the deadline in the
    // settings the driver ran with, and the config value passed to the runtime.
    assert!(
        run_started.contains("stopping_deadline: Some(7s)"),
        "{run_started}"
    );
    assert!(run_started.contains("nightly"), "{run_started}");
}

#[test]
fn an_application_stopped_by_a_plugin_exits_cleanly() {
    let result = run_it(
        application(Timers {
            n: 1,
            ms: 10,
            fired: 0,
        }),
        TokioConfig::default(),
    );
    assert_eq!(result.exit, ExitReason::Clean, "{result}");
    assert_eq!(result.deadline, None);
}

#[test]
fn timers_run_concurrently() {
    let started = Instant::now();
    let result = run_it(
        application(Timers {
            n: 4,
            ms: 200,
            fired: 0,
        }),
        TokioConfig::default(),
    );
    let took = started.elapsed();
    assert_eq!(result.exit, ExitReason::Clean, "{result}");
    assert!(took >= Duration::from_millis(200), "{took:?}");
    // Run one after another, four 200 ms timers would take 800 ms.
    assert!(took < Duration::from_millis(600), "{took:?}");
}

/// Places a Hold it never releases, on Starting or on Stopping.
struct Stuck {
    on_stopping: bool,
}
impl LogicDefinition for Stuck {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> std::borrow::Cow<'static, str> {
        "stuck".into()
    }
}
impl Logic<Msg> for Stuck {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(Self::on_starting)
            .on(Self::on_started)
            .on(Self::on_stopping);
    }
}
impl Stuck {
    fn on_starting(&mut self, _: &Starting, out: &mut Out<Msg, Self>) {
        if !self.on_stopping {
            let _ = out.hold("never");
        }
    }
    fn on_started(&mut self, _: &Started, out: &mut Out<Msg, Self>) {
        out.send(ShutdownRequested);
    }
    fn on_stopping(&mut self, _: &Stopping, out: &mut Out<Msg, Self>) {
        let _ = out.hold("never");
    }
}

const SHORT: Duration = Duration::from_millis(50);

#[test]
fn an_unreleased_hold_is_reported_at_its_phase_deadline() {
    for on_stopping in [false, true] {
        let mut driver = Tokio::default_settings();
        if on_stopping {
            driver.stopping_deadline = Some(SHORT);
        } else {
            driver.starting_deadline = Some(SHORT);
        }
        let result = run_it(application(Stuck { on_stopping }), TokioConfig { driver });
        let outstanding = match (&result.exit, on_stopping) {
            (ExitReason::StartupDeadlineExceeded { outstanding }, false)
            | (ExitReason::ShutdownDeadlineExceeded { outstanding }, true) => outstanding,
            _ => panic!("{result}"),
        };
        assert!(
            outstanding
                .iter()
                .map(|h| (h.plugin.name.as_ref(), h.label))
                .eq([("stuck", "never")]),
            "{result}"
        );
        assert_eq!(result.deadline, Some(SHORT));
        assert!(result.to_string().ends_with("(deadline 50 ms)"), "{result}");
    }
}

/// Holds Starting and keeps the queue from ever emptying.
struct Busy;
impl LogicDefinition for Busy {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> std::borrow::Cow<'static, str> {
        "busy".into()
    }
}
impl Logic<Msg> for Busy {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Starting, out: &mut Out<Msg, Self>| {
            let _ = out.hold("busy");
            out.send(Tick);
        })
        .on(|_: &mut Self, _: &Tick, out: &mut Out<Msg, Self>| out.send(Tick));
    }
}

#[test]
fn a_queue_that_never_empties_starves_neither_outcomes_nor_the_deadline() {
    let cfg = TokioConfig {
        driver: DriverSettings {
            starting_deadline: Some(SHORT),
            ..Tokio::default_settings()
        },
    };
    let result = run_it(application(Busy), cfg);
    // The time plugin's Hold is gone: its Outcome got in despite the busy
    // queue.
    assert!(
        matches!(&result.exit, ExitReason::StartupDeadlineExceeded { outstanding }
            if outstanding.iter().map(|h| (h.plugin.name.as_ref(), h.label)).eq([("busy", "busy")])),
        "{result}"
    );
    assert_eq!(result.deadline, Some(SHORT));
}

/// Stops as soon as it runs, and on Stopping holds it while its adapter
/// starts blocking work that never returns.
struct Cleanup;
impl LogicDefinition for Cleanup {
    type Command = ();
    type Outcome = Parked;
    fn name() -> std::borrow::Cow<'static, str> {
        "cleanup".into()
    }
}
impl Logic<Msg> for Cleanup {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Started, out: &mut Out<Msg, Self>| out.send(ShutdownRequested))
            .on(|_: &mut Self, _: &Stopping, out: &mut Out<Msg, Self>| {
                let _ = out.hold("blocking cleanup");
                out.command(());
            })
            .on(|_: &mut Self, _: &Parked, _: &mut Out<Msg, Self>| {});
    }
}
struct BlockForever;
impl Adapter for BlockForever {
    type Ecosystem = Tokio;
    type Command = ();
    type Outcome = Parked;
    fn execute(&mut self, (): (), cx: &mut TokioCx<Parked>) {
        let reporter = cx.reporter();
        drop(cx.handle().spawn_blocking(move || {
            std::thread::sleep(Duration::from_secs(3_600));
            reporter.report(Parked);
        }));
    }
}

#[test]
fn blocking_work_that_never_returns_does_not_keep_run_from_returning() {
    let cfg = TokioConfig {
        driver: DriverSettings {
            stopping_deadline: Some(SHORT),
            ..Tokio::default_settings()
        },
    };
    let started = Instant::now();
    let result = run_it(
        App::builder()
            .add_plugin(ganzir_time::plugin(TokioTime::default()))
            .add_plugin((Cleanup, BlockForever)),
        cfg,
    );
    assert!(
        matches!(&result.exit, ExitReason::ShutdownDeadlineExceeded { outstanding }
            if outstanding.iter().map(|h| (h.plugin.name.as_ref(), h.label)).eq([("cleanup", "blocking cleanup")])),
        "{result}"
    );
    assert!(started.elapsed() < Duration::from_secs(10));
}

/// Holds Starting while its adapter floods it with Outcomes.
struct Flooded;
impl LogicDefinition for Flooded {
    type Command = ();
    type Outcome = Flood;
    fn name() -> std::borrow::Cow<'static, str> {
        "flooded".into()
    }
}
impl Logic<Msg> for Flooded {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Starting, out: &mut Out<Msg, Self>| {
            let _ = out.hold("flooded");
            out.command(());
        })
        .on(|_: &mut Self, _: &Flood, _: &mut Out<Msg, Self>| {});
    }
}
/// Reports [`Flood`] from every worker thread, as fast as it can, forever.
struct Flooder;
impl Adapter for Flooder {
    type Ecosystem = Tokio;
    type Command = ();
    type Outcome = Flood;
    fn execute(&mut self, (): (), cx: &mut TokioCx<Flood>) {
        for _ in 0..4 {
            let reporter = cx.reporter();
            cx.spawn(async move {
                loop {
                    for _ in 0..1_000 {
                        reporter.report(Flood);
                    }
                    tokio::task::yield_now().await;
                }
            });
        }
    }
}

#[test]
fn continuous_outcomes_starve_neither_the_queue_nor_the_deadline() {
    let cfg = TokioConfig {
        driver: DriverSettings {
            starting_deadline: Some(SHORT),
            ..Tokio::default_settings()
        },
    };
    // A starved run would never return: give up on it after a while.
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let app = App::builder()
            .add_plugin(ganzir_time::plugin(TokioTime::default()))
            .add_plugin((Flooded, Flooder));
        let _ = tx.send(run_it(app, cfg));
    });
    let result = rx
        .recv_timeout(Duration::from_secs(20))
        .expect("run returns despite the flood");
    assert!(
        matches!(&result.exit, ExitReason::StartupDeadlineExceeded { outstanding }
            if outstanding.iter().map(|h| (h.plugin.name.as_ref(), h.label)).eq([("flooded", "flooded")])),
        "{result}"
    );
}

/// Once Running, blocks the runtime's worker for [`BLOCK`] and asks for a
/// timer [`DELAY`] from now, then stops when it fires.
struct Saturate;
impl LogicDefinition for Saturate {
    type Command = ();
    type Outcome = Blocked;
    fn name() -> std::borrow::Cow<'static, str> {
        "saturate".into()
    }
}
impl Logic<Msg> for Saturate {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
            out.command(());
            let _ = out.request(TimerRequested {
                when: When::After(DELAY.as_millis().try_into().expect("fits")),
            });
        })
        .on(|_: &mut Self, _: &Blocked, _: &mut Out<Msg, Self>| {})
        .on(
            |_: &mut Self,
             _: Answer<'_, TimerRequested>,
             _: RequestId<TimerRequested>,
             out: &mut Out<Msg, Self>| {
                out.send(ShutdownRequested);
            },
        );
    }
}
const BLOCK: Duration = Duration::from_millis(400);
const DELAY: Duration = Duration::from_millis(300);

/// Occupies a worker thread for [`BLOCK`] without yielding.
struct Hog;
impl Adapter for Hog {
    type Ecosystem = Tokio;
    type Command = ();
    type Outcome = Blocked;
    fn execute(&mut self, (): (), cx: &mut TokioCx<Blocked>) {
        let reporter = cx.reporter();
        cx.spawn(async move {
            std::thread::sleep(BLOCK);
            reporter.report(Blocked);
        });
    }
}

#[test]
fn a_timer_counts_from_its_command_not_from_when_its_task_first_runs() {
    // One worker, which the Hog occupies before the timer's task can run.
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("build the tokio runtime");
    let Ok(rt) = MultiThread::try_from(rt) else {
        panic!("expected a multi-thread Tokio runtime");
    };
    let app = App::builder()
        .add_plugin(ganzir_time::plugin(TokioTime::default()))
        .add_plugin((Saturate, Hog))
        .build()
        .expect("preflight");
    let started = Instant::now();
    let result = run(
        rt,
        app,
        TokioConfig::default(),
        &(),
        InstanceId::from_seed(0),
        &mut NoWitness,
    );
    let took = started.elapsed();
    assert_eq!(result.exit, ExitReason::Clean, "{result}");
    // The timer was due DELAY after its Command ran, long before the worker
    // came free, so it fires as soon as its task first runs. Counted from
    // that first run instead, it would fire DELAY later than that.
    assert!(took >= BLOCK, "{took:?}");
    assert!(took < BLOCK + DELAY, "{took:?}");
}

/// Once Running, reads the clock (`When::After(0)`) alongside an hour-long
/// timer and asks to shut down. It holds Stopping until the clock read has
/// fired and the hour-long timer has been stopped, and never releases the
/// Hold if either ends any other way.
#[derive(Default)]
struct ReadsThenStops {
    clock: Option<RequestId<TimerRequested>>,
    clock_fired: bool,
    long_stopped: bool,
    wrong: bool,
    waiting: Option<ganzir::HoldKey>,
}
impl LogicDefinition for ReadsThenStops {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> std::borrow::Cow<'static, str> {
        "reads-then-stops".into()
    }
}
impl Logic<Msg> for ReadsThenStops {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(Self::on_started)
            .on(Self::on_stopping)
            .on(Self::on_answer);
    }
}
impl ReadsThenStops {
    fn done(&self) -> bool {
        self.clock_fired && self.long_stopped && !self.wrong
    }
    fn on_started(&mut self, _: &Started, out: &mut Out<Msg, Self>) {
        self.clock = Some(out.request(TimerRequested {
            when: When::After(0),
        }));
        let _ = out.request(TimerRequested {
            when: When::After(3_600_000),
        });
        out.send(ShutdownRequested);
    }
    fn on_stopping(&mut self, _: &Stopping, out: &mut Out<Msg, Self>) {
        if !self.done() {
            self.waiting = out.hold("both timers answered");
        }
    }
    fn on_answer(
        &mut self,
        a: Answer<'_, TimerRequested>,
        id: RequestId<TimerRequested>,
        out: &mut Out<Msg, Self>,
    ) {
        match (self.clock == Some(id), a) {
            (true, Answer::Response(_)) => self.clock_fired = true,
            (false, Answer::Canceled(ganzir::Canceled::Stopped)) => {
                self.long_stopped = true;
            }
            _ => self.wrong = true,
        }
        if self.done()
            && let Some(key) = self.waiting.take()
        {
            out.release(key);
        }
    }
}

#[test]
fn stopping_fires_a_due_timer_and_stops_a_future_one() {
    let cfg = TokioConfig {
        driver: DriverSettings {
            stopping_deadline: Some(Duration::from_secs(5)),
            ..Tokio::default_settings()
        },
    };
    let started = Instant::now();
    let result = run_it(application(ReadsThenStops::default()), cfg);
    assert_eq!(result.exit, ExitReason::Clean, "{result}");
    // The hour-long timer was dropped, not waited for.
    assert!(started.elapsed() < Duration::from_secs(5));
}
