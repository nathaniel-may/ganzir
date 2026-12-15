//! An application of the time and signal plugins under simulation, plus the
//! Preflight, Lifecycle and `Miswired` cases.
#![allow(clippy::expect_used, clippy::panic, reason = "tests")]

extern crate alloc;

use core::convert::Infallible;
use core::num::NonZeroU32;

use ganzir::PluginOrder;
use ganzir::{
    Adapter, AdapterFor, Answer, App, AppBuilder, Canceled, Cancellation, DriverSettings, Envelope,
    ExitReason, HoldKey, Logic, LogicDefinition, Messages, Miswired, OrderingLevel, Out, Plugins,
    PreflightError, PreflightReport, Progress, Reply, RequestId, Route, ShutdownRequested, Started,
    Starting, Stopping, Wiring,
};
use ganzir_ecosystem_sim::{Sim, SimCx, SimHub, VirtualDuration, VirtualTime};
use ganzir_run::{DriverDefaults, InstanceId};
use ganzir_signal::SignalOutcome;
use ganzir_signal_sim::SimSignal;
use ganzir_sim::{Record, Recorder, SimConfig, SimExit, SimRun, run};
use ganzir_time::{Instant, TimeCommand, TimeIs, TimeOutcome, TimerFired, TimerRequested, When};
use ganzir_time_sim::SimTime;

ganzir_macros::messages! {
    pub enum Msg {
        TimeIs(TimeIs),
        TimerRequested(TimerRequested),
        TimerFired(TimerFired),
        Leaked(Leaked),
        Seen(Seen),
        Woke(Woke),
        Read(Read),
        // Outcomes: listed here, delivered only to the plugin whose adapter reports them.
        TimeOutcome(TimeOutcome),
        SignalOutcome(SignalOutcome),
        Arrived(Arrived),
        CleanedUp(CleanedUp),
        JobDone(JobDone),
    }
}

/// Time is plugin 0, signal is plugin 1.
fn application(signal: SimSignal) -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>> {
    App::builder()
        .add_plugin(ganzir_time::plugin(SimTime))
        .add_plugin(ganzir_signal::plugin(signal))
}

/// Run under simulation, recording everything a Witness sees.
fn record<P: Plugins<Sim, Msg>>(
    app: AppBuilder<Sim, Msg, P>,
    cfg: SimConfig,
) -> (SimRun, Recorder<Msg>) {
    let mut rec = Recorder::new();
    let out = run(app.build().expect("preflight"), cfg, &mut rec);
    (out, rec)
}

fn exit(out: &SimRun) -> &ExitReason {
    match &out.exit {
        SimExit::Exited(reason) => reason,
        other => panic!("expected an exit, got {other:?}"),
    }
}

/// The names of the delivered Messages, in order.
fn names(rec: &Recorder<Msg>) -> Vec<&'static str> {
    rec.delivered()
        .map(|e| Msg::NAMES.get(e.msg.index()).copied().unwrap_or("?"))
        .collect()
}

#[test]
fn signal_plugin_runs_with_a_non_send_message_enum() -> Result<(), PreflightReport> {
    use alloc::rc::Rc;

    #[derive(Debug, Clone, PartialEq, Eq)]
    struct LocalFact(Rc<str>);
    ganzir_macros::fact!(LocalFact);
    ganzir_macros::messages! {
        enum LocalMsg {
            LocalFact(LocalFact),
            SignalOutcome(SignalOutcome),
        }
    }

    let at = VirtualTime(100);
    let app = App::<Sim, LocalMsg>::builder()
        .add_plugin(ganzir_signal::plugin(SimSignal::at(at)))
        .build()?;
    let run = run(app, SimConfig::default(), &mut ganzir_run::NoWitness);

    assert_eq!(run.now, at);
    assert_eq!(run.exit, SimExit::Exited(ExitReason::Clean));
    Ok(())
}

#[test]
fn application_passes_preflight() -> Result<(), PreflightReport> {
    let _ = application(SimSignal::never()).build()?;
    Ok(())
}

// -------------------------------------------------------------- the application

#[test]
fn an_injected_shutdown_exits_cleanly() {
    let cfg = SimConfig {
        shutdown_at: Some(VirtualTime(5_000)),
        ..SimConfig::default()
    };
    let (out, rec) = record(application(SimSignal::never()), cfg);
    let exit = exit(&out);
    assert_eq!(*exit, ExitReason::Clean, "{exit}");
    assert_eq!(out.now, VirtualTime(5_000));
    assert_eq!(
        names(&rec),
        [
            "Starting",
            "TimeOutcome",
            "TimeIs",
            "Started",
            "ShutdownRequested",
            "Stopping"
        ]
    );
}

#[test]
fn a_simulated_signal_exits_cleanly() {
    let (out, rec) = record(
        application(SimSignal::at(VirtualTime(1_500))),
        SimConfig::default(),
    );
    let exit = exit(&out);
    assert_eq!(*exit, ExitReason::Clean, "{exit}");
    assert_eq!(out.now, VirtualTime(1_500));
    assert_eq!(
        names(&rec),
        [
            "Starting",
            "TimeOutcome",
            "TimeIs",
            "Started",
            "SignalOutcome",
            "ShutdownRequested",
            "Stopping"
        ]
    );
    // The signal plugin emitted ShutdownRequested while handling its Outcome.
    let seq_of = |name: &str| {
        rec.delivered()
            .find(|e| Msg::NAMES.get(e.msg.index()) == Some(&name))
    };
    let signal = seq_of("SignalOutcome").expect("delivered");
    let shutdown = seq_of("ShutdownRequested").expect("delivered");
    assert_eq!(shutdown.cause, Some(signal.seq));
}

#[test]
fn a_fact_names_its_sender() {
    for seed in 0..16 {
        let cfg = SimConfig {
            seed,
            ..SimConfig::default()
        };
        let (_, rec) = record(application(SimSignal::at(VirtualTime(1_500))), cfg);
        let from = |name: &str| {
            let e = rec
                .delivered()
                .find(|e| Msg::NAMES.get(e.msg.index()) == Some(&name))
                .expect("delivered");
            match e.route {
                Route::Fact { from } => from.map(|p| p.index()),
                other => panic!("{name} was not routed as a Fact: {other:?}"),
            }
        };
        // The kernel's own Lifecycle Fact.
        assert_eq!(from("Starting"), None, "seed {seed}");
        // The time plugin's Fact.
        assert_eq!(from("TimeIs"), Some(0), "seed {seed}");
        // The signal plugin's Fact.
        assert_eq!(from("ShutdownRequested"), Some(1), "seed {seed}");
    }
}

#[test]
fn with_nothing_to_stop_it_the_application_stalls_while_running() {
    let (out, _) = record(application(SimSignal::never()), SimConfig::default());
    assert_eq!(out.exit, SimExit::Stalled);
}

#[test]
fn simulation_is_deterministic() {
    let a = record(
        application(SimSignal::at(VirtualTime(700))),
        SimConfig::default(),
    );
    let b = record(
        application(SimSignal::at(VirtualTime(700))),
        SimConfig::default(),
    );
    assert_eq!(a, b);
}

#[test]
fn outcomes_reach_only_their_own_plugin() {
    let (_, rec) = record(
        application(SimSignal::at(VirtualTime(1_500))),
        SimConfig::default(),
    );
    for e in rec.delivered() {
        match e.msg {
            Msg::TimeOutcome(_) => {
                assert!(matches!(e.route, Route::Outcome { to } if to.index() == 0))
            }
            Msg::SignalOutcome(_) => {
                assert!(matches!(e.route, Route::Outcome { to } if to.index() == 1))
            }
            _ => assert!(!matches!(e.route, Route::Outcome { .. })),
        }
    }
    // Delivery order is not `seq` order across senders (design-basis:flows-served-in-turn), but each
    // sender's own Envelopes are delivered in the order it enqueued them.
    // Here a plugin emits only while handling its own Outcome, so an
    // Envelope's sender is its Outcome's owner, or its cause's; anything
    // else is the kernel's.
    let delivered: Vec<_> = rec.delivered().collect();
    let owner = |e: &Envelope<Msg>| match e.route {
        Route::Outcome { to } => Some(to.index()),
        _ => None,
    };
    let sender = |e: &Envelope<Msg>| {
        owner(e).or_else(|| {
            let cause = delivered.iter().find(|c| Some(c.seq) == e.cause)?;
            owner(cause)
        })
    };
    for s in [None, Some(0), Some(1)] {
        let seqs: Vec<u64> = delivered
            .iter()
            .filter(|e| sender(e) == s)
            .map(|e| e.seq)
            .collect();
        assert!(!seqs.is_empty(), "{s:?} delivered nothing");
        assert!(
            seqs.windows(2).all(|w| w.first() < w.get(1)),
            "{s:?}: {seqs:?}"
        );
    }
}

#[test]
fn witnesses_see_commands() {
    for seed in 0..16 {
        let cfg = SimConfig {
            seed,
            ..SimConfig::default()
        };
        let (_, rec) = record(application(SimSignal::never()), cfg);
        let mut commands: Vec<_> = rec
            .records
            .iter()
            .filter_map(|r| match r {
                Record::Commanded { plugin, cmd } => Some((plugin.index(), cmd.as_str())),
                _ => None,
            })
            .collect();
        // Both plugins command on Starting, in whichever order they heard it
        // (design-basis:order-independence).
        commands.sort_unstable();
        assert_eq!(commands, [(0, "ReadClock"), (1, "Listen")], "seed {seed}");
        // A Command is witnessed right after the delivery that caused it,
        // but for the choice of who hears that delivery first (design-basis:choice-points).
        let records: Vec<_> = rec
            .records
            .iter()
            .filter(|r| !matches!(r, Record::Chose { .. }))
            .collect();
        let first = records
            .iter()
            .position(|r| matches!(r, Record::Delivered(_)))
            .expect("Starting was delivered");
        assert!(matches!(
            records.get(first + 1),
            Some(Record::Commanded { .. })
        ));
    }
}

#[test]
fn the_recorder_keeps_the_settings_and_config_that_ran_before_any_delivery() {
    // The defaults: the Sim Ecosystem's, with 10 s deadlines.
    let defaults = Sim::default_settings();
    assert_eq!(defaults.starting_deadline, Some(VirtualDuration(10_000)));
    assert_eq!(defaults.stopping_deadline, Some(VirtualDuration(10_000)));
    let overridden = SimConfig {
        driver: DriverSettings {
            starting_deadline: Some(VirtualDuration(500)),
            stopping_deadline: None,
            quantum: NonZeroU32::new(4).expect("positive"),
        },
        ..SimConfig::default()
    };
    let cases = [
        (SimConfig::default(), defaults),
        (
            overridden,
            DriverSettings::<Sim> {
                starting_deadline: Some(VirtualDuration(500)),
                stopping_deadline: None,
                quantum: NonZeroU32::new(4).expect("positive"),
            },
        ),
    ];
    for (cfg, settings) in cases {
        let (_, rec) = record(application(SimSignal::never()), cfg);
        // The roster comes first: see the next test.
        assert_eq!(
            rec.records.get(1),
            Some(&Record::RunStarted {
                instance: InstanceId::from_seed(cfg.seed),
                settings: format!("{settings:?}"),
                runtime: format!("{cfg:?}"),
                config: "()".to_string(),
            })
        );
        assert_eq!(
            rec.runs()
                .expect("a sim recording")
                .first()
                .map(|run| *run.config()),
            Some(cfg)
        );
    }
}

#[test]
fn the_recorder_gets_the_roster_once_before_what_the_run_started_with() {
    // The roster is in plugin order whatever order the sim's scheduler
    // picks for deliveries.
    for seed in 0..8 {
        let cfg = SimConfig {
            seed,
            ..SimConfig::default()
        };
        let (out, rec) = record(application(SimSignal::at(VirtualTime(100))), cfg);
        assert!(
            matches!(out.exit, SimExit::Exited(ExitReason::Clean)),
            "{out}"
        );
        let Some(Record::Started { roster }) = rec.records.first() else {
            panic!(
                "the first record is not the roster: {:?}",
                rec.records.first()
            )
        };
        let names: Vec<_> = roster.iter().map(|(id, name)| (id.index(), name)).collect();
        assert_eq!(names, [(0, "time"), (1, "signal")]);
        let started = rec
            .records
            .iter()
            .filter(|r| matches!(r, Record::Started { .. }))
            .count();
        assert_eq!(started, 1);
        assert!(matches!(
            rec.records.get(1),
            Some(Record::RunStarted { .. })
        ));
    }
}

// ----------------------------------------------------- test-only plugins

ganzir_macros::uses!(trait Uses: TimeIs, TimerRequested, TimerFired, TimeOutcome, Leaked, Seen, Arrived, CleanedUp, JobDone);

/// Declares each test logic pure, with its plugin name: no Command, no
/// Outcome.
macro_rules! pure {
    ($($logic:ty = $name:literal),+ $(,)?) => {$(
        impl LogicDefinition for $logic {
            type Command = Infallible;
            type Outcome = Infallible;
            fn name() -> alloc::borrow::Cow<'static, str> {
                $name.into()
            }
        }
    )+};
}
pure!(
    Napper = "napper",
    Strict = "strict",
    Muddled = "muddled",
    Stubborn = "stubborn",
    HoldsStopping = "holds-stopping",
    HoldsWhileRunning = "holds-while-running",
    Deaf = "deaf",
    Kick = "kick",
    Leaky = "leaky",
    Thief = "thief",
    ShutsDown = "shuts-down",
);

/// Asks for one timer a second after it learns the time, and asks to shut
/// down when it fires.
struct Napper;
impl<M: Uses> Logic<M> for Napper {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(Self::on_time).on(Self::on_fired);
    }
}
impl Napper {
    fn on_time<M: Uses>(&mut self, t: &TimeIs, out: &mut Out<M, Self>) {
        let _ = out.request(TimerRequested {
            when: When::At(t.now.plus_ms(1_000)),
        });
    }
    fn on_fired<M: Uses>(
        &mut self,
        _: Answer<'_, TimerRequested>,
        _: RequestId<TimerRequested>,
        out: &mut Out<M, Self>,
    ) {
        out.send(ShutdownRequested);
    }
}

#[test]
fn responses_reach_only_the_requester() {
    let (out, rec) = record(
        application(SimSignal::never()).add_plugin(Napper),
        SimConfig::default(),
    );
    let exit = exit(&out);
    assert_eq!(*exit, ExitReason::Clean, "{exit}");
    assert_eq!(out.now, VirtualTime(1_000));
    let mut seen = 0;
    for e in rec.delivered() {
        // Napper is plugin 2.
        if let Msg::TimerRequested(_) = e.msg {
            assert!(matches!(e.route, Route::Request { from, .. } if from.index() == 2));
            seen += 1;
        }
        if let Msg::TimerFired(_) = e.msg {
            assert!(matches!(e.route, Route::Response { to, .. } if to.index() == 2));
            seen += 1;
        }
    }
    assert_eq!(seen, 2);
}

// ------------------------------------------------------------------ Preflight

#[test]
fn preflight_reports_a_missing_request_handler() {
    let report = App::<Sim, Msg>::builder()
        .add_plugin(Napper)
        .build()
        .expect_err("TimerRequested has no handler");
    assert!(
        matches!(
            report.errors.as_slice(),
            [PreflightError::MissingRequestHandler { request: "TimerRequested", senders }]
                if senders.iter().map(|l| l.name.as_ref()).eq(["napper"])
        ),
        "{report}"
    );
}

#[test]
fn preflight_reports_duplicate_request_handlers() {
    // Two time plugins share `TimeOutcome`, which is allowed; both handling
    // `TimerRequested` is not. The second is renamed, so the report tells
    // them apart by name as well as by position.
    let app = application(SimSignal::never()).add_plugin_as("time-2", ganzir_time::plugin(SimTime));
    let report = app.build().expect_err("two time plugins");
    assert!(
        matches!(
            report.errors.as_slice(),
            [PreflightError::DuplicateRequestHandler { request: "TimerRequested", handlers }]
                if handlers.iter().map(|l| l.name.as_ref()).eq(["time", "time-2"])
        ),
        "{report}"
    );
}

/// Declares nothing about ordering, so requires strict serializable.
struct Strict;
impl<M: Uses> Logic<M> for Strict {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(|_: &mut Self, _: &Starting, _: &mut Out<M, Self>| {});
    }
}

#[test]
fn preflight_checks_ordering_levels() {
    // Time and signal both tolerate causal, so weakening is allowed...
    assert_eq!(
        application(SimSignal::never())
            .with_ordering(OrderingLevel::Causal)
            .build()
            .err(),
        None
    );
    // ...until a plugin that needs strict serializable joins.
    let report = application(SimSignal::never())
        .add_plugin(Strict)
        .with_ordering(OrderingLevel::Serializable)
        .build()
        .expect_err("Strict needs strict serializable");
    assert!(
        matches!(
            report.errors.as_slice(),
            [PreflightError::OrderingTooWeak {
                plugin,
                requires: OrderingLevel::StrictSerializable,
                application: OrderingLevel::Serializable,
            }] if plugin.name == "strict"
        ),
        "{report}"
    );
}

/// Every static wiring mistake at once: an input wired twice, a Request wired
/// without its Reply, and someone else's Outcome.
struct Muddled;
impl<M: Uses> Logic<M> for Muddled {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(Self::on_time)
            .on(Self::on_time_again)
            .on(Self::on_timer)
            .on(Self::on_outcome);
    }
}
impl Muddled {
    fn on_time<M: Uses>(&mut self, _: &TimeIs, _: &mut Out<M, Self>) {}
    fn on_time_again<M: Uses>(&mut self, _: &TimeIs, _: &mut Out<M, Self>) {}
    fn on_timer<M: Uses>(&mut self, _: &TimerRequested, _: &mut Out<M, Self>) {}
    fn on_outcome<M: Uses>(&mut self, _: &TimeOutcome, _: &mut Out<M, Self>) {}
}

#[test]
fn preflight_reports_static_wiring_mistakes() {
    let report = application(SimSignal::never())
        .add_plugin(Muddled)
        .build()
        .expect_err("muddled");
    assert!(
        matches!(
            report.errors.as_slice(),
            [
                PreflightError::WiredTwice {
                    plugin: a,
                    message: "TimeIs"
                },
                PreflightError::RequestWithoutReply {
                    plugin: b,
                    request: "TimerRequested"
                },
                PreflightError::NotItsOutcome {
                    plugin: c,
                    outcome: "TimeOutcome"
                },
            ] if [a, b, c].iter().all(|p| p.name == "muddled")
        ),
        "{report}"
    );
}

/// A time logic that forgets to wire its Outcome handler.
struct Amnesiac;
impl LogicDefinition for Amnesiac {
    type Command = TimeCommand;
    type Outcome = TimeOutcome;
    fn name() -> alloc::borrow::Cow<'static, str> {
        "amnesiac".into()
    }
}
impl<M: Uses> Logic<M> for Amnesiac {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(Self::on_timer);
    }
}
impl Amnesiac {
    fn on_timer<M: Uses>(
        &mut self,
        _: &TimerRequested,
        _: Reply<TimerRequested>,
        _: &mut Out<M, Self>,
    ) {
    }
}

#[test]
fn preflight_reports_an_unhandled_outcome() {
    let report = App::<Sim, Msg>::builder()
        .add_plugin((Amnesiac, SimTime))
        .build()
        .expect_err("Amnesiac");
    assert!(
        matches!(
            report.errors.as_slice(),
            [PreflightError::UnhandledOutcome { plugin, outcome: "TimeOutcome" }]
                if plugin.name == "amnesiac"
        ),
        "{report}"
    );
}

// ------------------------------------------------------------------ Lifecycle

/// Holds Starting forever.
struct Stubborn;
impl<M: Uses> Logic<M> for Stubborn {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(|_: &mut Self, _: &Starting, out: &mut Out<M, Self>| {
            let _ = out.hold("forever");
        });
    }
}

#[test]
fn a_missed_starting_deadline_exits_instead_of_running() {
    let cfg = SimConfig {
        driver: DriverSettings {
            starting_deadline: Some(VirtualDuration(500)),
            ..Sim::default_settings()
        },
        ..SimConfig::default()
    };
    let (out, rec) = record(application(SimSignal::never()).add_plugin(Stubborn), cfg);
    let e = exit(&out);
    assert!(
        matches!(e, ExitReason::StartupDeadlineExceeded { outstanding }
            if outstanding.iter().map(|h| (h.plugin.name.as_ref(), h.label)).eq([("stubborn", "forever")])),
        "{e}"
    );
    assert_eq!(out.now, VirtualTime(500));
    // The kernel names the Hold; the runtime, which owns the deadline, adds its
    // length.
    let ExitReason::StartupDeadlineExceeded { outstanding } = exit(&out) else {
        panic!("{out}");
    };
    let stubborn = &outstanding.first().expect("one Hold").plugin;
    assert_eq!(
        stubborn.to_string(),
        format!(
            "#{} stubborn ({})",
            stubborn.id.index(),
            core::any::type_name::<Stubborn>()
        )
    );
    assert_eq!(
        out.to_string(),
        format!(
            r#"at 500 ms: Starting's deadline passed: `{stubborn}` blocked Starting on "forever" (deadline 500 ms)"#
        )
    );
    assert!(!rec.delivered().any(|e| matches!(e.msg, Msg::Started(_))));
}

/// Holds Stopping forever.
struct HoldsStopping;
impl<M: Uses> Logic<M> for HoldsStopping {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(|_: &mut Self, _: &Stopping, out: &mut Out<M, Self>| {
            let _ = out.hold("forever");
        });
    }
}

#[test]
fn a_missed_stopping_deadline_exits_with_its_holds() {
    let cfg = SimConfig {
        driver: DriverSettings {
            stopping_deadline: Some(VirtualDuration(250)),
            ..Sim::default_settings()
        },
        shutdown_at: Some(VirtualTime(3_000)),
        ..SimConfig::default()
    };
    let (out, _) = record(
        application(SimSignal::never()).add_plugin(HoldsStopping),
        cfg,
    );
    let e = exit(&out);
    assert!(
        matches!(e, ExitReason::ShutdownDeadlineExceeded { outstanding }
            if outstanding.iter().map(|h| (h.plugin.name.as_ref(), h.label)).eq([("holds-stopping", "forever")])),
        "{e}"
    );
    assert_eq!(out.now, VirtualTime(3_250));
    assert_eq!(out.deadline, Some(VirtualDuration(250)));
}

/// Tries to hold Running, which nothing gates, and asks to shut down when
/// it is refused.
struct HoldsWhileRunning;
impl<M: Uses> Logic<M> for HoldsWhileRunning {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(|_: &mut Self, _: &Started, out: &mut Out<M, Self>| {
            if out.hold("too late").is_none() {
                out.send(ShutdownRequested);
            }
        });
    }
}

#[test]
fn a_hold_outside_starting_and_stopping_is_refused() {
    let (out, _) = record(
        application(SimSignal::never()).add_plugin(HoldsWhileRunning),
        SimConfig::default(),
    );
    let exit = exit(&out);
    assert_eq!(*exit, ExitReason::Clean, "{exit}");
    assert_eq!(out.deadline, None);
}

/// What `SetupAndCleanup` asks its adapter to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Job {
    Setup,
    Cleanup,
}

/// Its adapter's report that a Job finished.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobDone(pub Job);
ganzir_macros::outcome!(JobDone);

/// Holds Starting for setup and Stopping for cleanup, keeping each key, and
/// releases the Job's key when its adapter reports it done.
#[derive(Default)]
struct SetupAndCleanup {
    setup: Option<HoldKey>,
    cleanup: Option<HoldKey>,
}
impl LogicDefinition for SetupAndCleanup {
    type Command = Job;
    type Outcome = JobDone;
    fn name() -> alloc::borrow::Cow<'static, str> {
        "setup-and-cleanup".into()
    }
}
impl<M: Uses> Logic<M> for SetupAndCleanup {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(Self::on_starting)
            .on(Self::on_stopping)
            .on(Self::on_done);
    }
}
impl SetupAndCleanup {
    fn on_starting<M: Uses>(&mut self, _: &Starting, out: &mut Out<M, Self>) {
        self.setup = out.hold("setup");
        out.command(Job::Setup);
    }
    fn on_stopping<M: Uses>(&mut self, _: &Stopping, out: &mut Out<M, Self>) {
        self.cleanup = out.hold("cleanup");
        out.command(Job::Cleanup);
    }
    fn on_done<M: Uses>(&mut self, done: &JobDone, out: &mut Out<M, Self>) {
        let key = match done.0 {
            Job::Setup => self.setup.take(),
            Job::Cleanup => self.cleanup.take(),
        };
        if let Some(key) = key {
            out.release(key);
        }
    }
}

/// Setup finishes at 5, cleanup at 10.
struct SimJobs;
impl Adapter for SimJobs {
    type Ecosystem = Sim;
    type Command = Job;
    type Outcome = JobDone;
    fn execute(&mut self, job: Job, cx: &mut SimCx<JobDone>) {
        let at = match job {
            Job::Setup => VirtualTime(5),
            Job::Cleanup => VirtualTime(10),
        };
        cx.schedule_at(at, JobDone(job));
    }
}

#[test]
fn shutdown_during_starting_lets_setup_finish_then_stops() {
    // Shutdown at 1 does not interrupt Starting: the setup Hold stays until
    // its Outcome at 5, and the instance then goes to Stopping, not Running.
    // Stopping places the cleanup Hold, which its Outcome at 10 releases.
    let cfg = SimConfig {
        shutdown_at: Some(VirtualTime(1)),
        ..SimConfig::default()
    };
    let app = App::<Sim, Msg>::builder().add_plugin((SetupAndCleanup::default(), SimJobs));
    let (out, rec) = record(app, cfg);
    let exit = exit(&out);
    assert_eq!(*exit, ExitReason::Clean, "{exit}");
    assert_eq!(out.now, VirtualTime(10));
    assert_eq!(
        names(&rec),
        [
            "Starting",
            "ShutdownRequested",
            "JobDone",
            "Stopping",
            "JobDone"
        ]
    );
    let done: Vec<Job> = rec
        .delivered()
        .filter_map(|e| match &e.msg {
            Msg::JobDone(d) => Some(d.0),
            _ => None,
        })
        .collect();
    assert_eq!(done, [Job::Setup, Job::Cleanup]);
    // Stopping is caused by the shutdown request it waited on.
    let seq_of = |name| {
        rec.delivered()
            .find(|e| Msg::NAMES.get(e.msg.index()) == Some(&name))
            .expect("delivered")
    };
    assert_eq!(
        seq_of("Stopping").cause,
        Some(seq_of("ShutdownRequested").seq)
    );
}

#[test]
fn shutdown_during_starting_uses_the_stopping_deadline_as_a_fallback() {
    // A setup Hold that never releases and no Starting deadline: the
    // request at 1_000 bounds Starting by the Stopping deadline counted
    // from it, and the instance exits without Stopping.
    let cfg = SimConfig {
        driver: DriverSettings {
            starting_deadline: None,
            stopping_deadline: Some(VirtualDuration(250)),
            ..Sim::default_settings()
        },
        shutdown_at: Some(VirtualTime(1_000)),
        ..SimConfig::default()
    };
    let (out, rec) = record(application(SimSignal::never()).add_plugin(Stubborn), cfg);
    let e = exit(&out);
    assert!(
        matches!(e, ExitReason::StartupDeadlineExceeded { outstanding }
            if outstanding.iter().map(|h| (h.plugin.name.as_ref(), h.label)).eq([("stubborn", "forever")])),
        "{e}"
    );
    assert_eq!(out.now, VirtualTime(1_250));
    assert_eq!(out.deadline, Some(VirtualDuration(250)));
    assert!(
        rec.delivered()
            .any(|e| matches!(e.msg, Msg::ShutdownRequested(_)))
    );
    assert!(
        !rec.delivered()
            .any(|e| matches!(e.msg, Msg::Started(_) | Msg::Stopping(_)))
    );
}

#[test]
fn shutdown_during_starting_with_a_starting_deadline_is_bounded_by_it() {
    // The Starting deadline, counted from Starting's first step, bounds the
    // wait; the longer Stopping deadline from the request does not.
    let cfg = SimConfig {
        driver: DriverSettings {
            starting_deadline: Some(VirtualDuration(500)),
            stopping_deadline: Some(VirtualDuration(10_000)),
            ..Sim::default_settings()
        },
        shutdown_at: Some(VirtualTime(100)),
        ..SimConfig::default()
    };
    let (out, rec) = record(application(SimSignal::never()).add_plugin(Stubborn), cfg);
    let e = exit(&out);
    assert!(
        matches!(e, ExitReason::StartupDeadlineExceeded { outstanding }
            if outstanding.iter().map(|h| (h.plugin.name.as_ref(), h.label)).eq([("stubborn", "forever")])),
        "{e}"
    );
    assert_eq!(out.now, VirtualTime(500));
    assert_eq!(out.deadline, Some(VirtualDuration(500)));
    assert!(
        !rec.delivered()
            .any(|e| matches!(e.msg, Msg::Started(_) | Msg::Stopping(_)))
    );
}

// ------------------------------------------------------------------- Miswired

/// Asks for a timer but wires no handler for `TimerFired`.
struct Deaf;
impl<M: Uses> Logic<M> for Deaf {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(Self::on_time);
    }
}
impl Deaf {
    fn on_time<M: Uses>(&mut self, t: &TimeIs, out: &mut Out<M, Self>) {
        let _ = out.request(TimerRequested {
            when: When::At(t.now),
        });
    }
}

#[test]
fn a_request_whose_response_is_unhandled_stops_the_instance() {
    // Deaf handles no Response, so Preflight sees it sending nothing.
    assert_eq!(
        application(SimSignal::never())
            .add_plugin(Deaf)
            .build()
            .err(),
        None
    );
    let (out, rec) = record(
        application(SimSignal::never()).add_plugin(Deaf),
        SimConfig::default(),
    );
    let e = exit(&out);
    assert!(
        matches!(e, ExitReason::Miswired(Miswired::UnhandledResponse { plugin, request: "TimerRequested", response: "TimerFired" }) if plugin.name == "deaf"),
        "{e}"
    );
    // The sentence a failing `assert_eq!(exit, ExitReason::Clean, "{exit}")`
    // prints names the fix.
    let ExitReason::Miswired(Miswired::UnhandledResponse { plugin: deaf, .. }) = exit(&out) else {
        panic!("{out}");
    };
    assert_eq!(
        exit(&out).to_string(),
        format!(
            "miswired: `{deaf}` sent Request `TimerRequested` but wires no `Answer<'_, TimerRequested>` handler for its Response `TimerFired`, which would reach nobody"
        )
    );
    // Nothing it sent was delivered.
    assert!(
        !rec.delivered()
            .any(|e| matches!(e.msg, Msg::TimerRequested(_)))
    );
}

#[test]
fn an_undeclared_request_fails_when_sent_even_when_another_plugin_declares_it() {
    // `TimerRequested` has a provider and a declared sender, Napper, but
    // Preflight gave Deaf no route for it: Deaf's send fails at admission,
    // and nothing Deaf sent is enqueued.
    let (out, rec) = record(
        application(SimSignal::never())
            .add_plugin(Napper)
            .add_plugin(Deaf),
        SimConfig::default(),
    );
    let e = exit(&out);
    assert!(
        matches!(e, ExitReason::Miswired(Miswired::UnhandledResponse { plugin, request: "TimerRequested", response: "TimerFired" }) if plugin.name == "deaf"),
        "{e}"
    );
    let ExitReason::Miswired(Miswired::UnhandledResponse { plugin: deaf, .. }) = e else {
        panic!("{out}");
    };
    assert!(!rec.delivered().any(|e| {
        matches!(e.msg, Msg::TimerRequested(_))
            && matches!(e.route, Route::Request { from, .. } if from == deaf.id)
    }));
}

/// Sends `TimeIs` once Running, for applications whose time logic never reads
/// the clock.
struct Kick;
impl<M: Uses> Logic<M> for Kick {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(|_: &mut Self, _: &Started, out: &mut Out<M, Self>| {
            out.send(TimeIs { now: Instant(0) })
        });
    }
}

/// A time logic that answers every timer twice.
struct Eager {
    answer_later: bool,
}
pure!(Eager = "eager");
impl<M: Uses> Logic<M> for Eager {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(Self::on_timer)
            .on(|_: &mut Self, l: &Leaked, out: &mut Out<M, Self>| {
                out.respond(l.reply, TimerFired { now: Instant(0) });
            });
    }
}
impl Eager {
    fn on_timer<M: Uses>(
        &mut self,
        _: &TimerRequested,
        reply: Reply<TimerRequested>,
        out: &mut Out<M, Self>,
    ) {
        out.respond(reply, TimerFired { now: Instant(0) });
        if self.answer_later {
            out.send(Leaked { reply });
        } else {
            out.respond(reply, TimerFired { now: Instant(0) });
        }
    }
}

#[test]
fn answering_twice_stops_the_instance() {
    for answer_later in [false, true] {
        let app = App::<Sim, Msg>::builder()
            .add_plugin(Eager { answer_later })
            .add_plugin(Napper)
            .add_plugin(Kick);
        let (out, rec) = record(app, SimConfig::default());
        let e = exit(&out);
        assert!(
            matches!(e, ExitReason::Miswired(Miswired::AnsweredTwice { plugin, request: "TimerRequested" }) if plugin.name == "eager"),
            "{e}"
        );
        assert_eq!(
            rec.delivered()
                .filter(|e| matches!(e.msg, Msg::TimerFired(_)))
                .count(),
            usize::from(answer_later)
        );
    }
}

/// A Fact carrying a copied `Reply`, so another plugin can try to answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leaked {
    reply: Reply<TimerRequested>,
}
ganzir_macros::fact!(Leaked);

/// Handles timers by handing the `Reply` to whoever listens.
struct Leaky;
impl<M: Uses> Logic<M> for Leaky {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(
            |_: &mut Self,
             _: &TimerRequested,
             reply: Reply<TimerRequested>,
             out: &mut Out<M, Self>| { out.send(Leaked { reply }) },
        );
    }
}

/// Answers a Request that was delivered to Leaky.
struct Thief {
    stopped: bool,
}
impl<M: Uses> Logic<M> for Thief {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(|me: &mut Self, l: &Leaked, out: &mut Out<M, Self>| {
            if me.stopped {
                out.stopped(l.reply);
            } else {
                out.respond(l.reply, TimerFired { now: Instant(0) });
            }
        });
    }
}

#[test]
fn answering_someone_elses_request_stops_the_instance() {
    for stopped in [false, true] {
        let app = App::<Sim, Msg>::builder()
            .add_plugin(Leaky)
            .add_plugin(Thief { stopped })
            .add_plugin(Napper)
            .add_plugin(Kick);
        let (out, rec) = record(app, SimConfig::default());
        let e = exit(&out);
        assert!(
            matches!(e, ExitReason::Miswired(Miswired::NotItsRequest { plugin, request: "TimerRequested" }) if plugin.name == "thief"),
            "{e}"
        );
        assert!(!rec.delivered().any(|e| matches!(e.msg, Msg::TimerFired(_))));
    }
}

// ------------------------------------------------------ Outcomes by owner

/// An Outcome type any number of plugins' adapters may share: input from
/// outside, tagged with which source it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Arrived {
    pub tag: u32,
}
ganzir_macros::outcome!(Arrived);

/// A Fact: the source logic tagged `by` received the input tagged `tag`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub by: u32,
    pub tag: u32,
}
ganzir_macros::fact!(Seen);

/// The Command a source logic gives its inbox, once, while Starting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Listen;

/// A simulation adapter: input tagged `tag` arrives at `at`.
struct Inbox {
    at: VirtualTime,
    tag: u32,
}
impl Adapter for Inbox {
    type Ecosystem = Sim;
    type Command = Listen;
    type Outcome = Arrived;
    fn execute(&mut self, _: Listen, cx: &mut SimCx<Arrived>) {
        cx.schedule_at(self.at, Arrived { tag: self.tag });
    }
}

/// Listens while Starting and reports each input it receives as `Seen`.
struct Source {
    tag: u32,
}
impl LogicDefinition for Source {
    type Command = Listen;
    type Outcome = Arrived;
    fn name() -> alloc::borrow::Cow<'static, str> {
        "source".into()
    }
}
impl<M: Uses> Logic<M> for Source {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(Self::on_starting).on(Self::on_arrived);
    }
}
impl Source {
    fn on_starting<M: Uses>(&mut self, _: &Starting, out: &mut Out<M, Self>) {
        out.command(Listen);
    }
    fn on_arrived<M: Uses>(&mut self, a: &Arrived, out: &mut Out<M, Self>) {
        out.send(Seen {
            by: self.tag,
            tag: a.tag,
        });
    }
}

#[test]
fn plugins_sharing_an_outcome_type_each_receive_only_their_own() {
    // Plugins 2 and 3 share `Arrived`, which `record` shows Preflight allows.
    let app = application(SimSignal::at(VirtualTime(100)))
        .add_plugin((
            Source { tag: 1 },
            Inbox {
                at: VirtualTime(10),
                tag: 1,
            },
        ))
        .add_plugin_as(
            "source-2",
            (
                Source { tag: 2 },
                Inbox {
                    at: VirtualTime(20),
                    tag: 2,
                },
            ),
        );
    let (out, rec) = record(app, SimConfig::default());
    let exit = exit(&out);
    assert_eq!(*exit, ExitReason::Clean, "{exit}");

    let routed: Vec<(u32, usize)> = rec
        .delivered()
        .filter_map(|e| match (&e.msg, e.route) {
            (Msg::Arrived(a), Route::Outcome { to }) => Some((a.tag, to.index())),
            _ => None,
        })
        .collect();
    assert_eq!(routed, [(1, 2), (2, 3)]);
    let seen: Vec<&Seen> = rec
        .delivered()
        .filter_map(|e| match &e.msg {
            Msg::Seen(s) => Some(s),
            _ => None,
        })
        .collect();
    assert_eq!(seen, [&Seen { by: 1, tag: 1 }, &Seen { by: 2, tag: 2 }]);
}

// ------------------------------------------------------------- time plugin

/// When input arrives, retries five units later, then asks to shut down.
struct Retrier;
impl LogicDefinition for Retrier {
    type Command = Listen;
    type Outcome = Arrived;
    fn name() -> alloc::borrow::Cow<'static, str> {
        "retrier".into()
    }
}
impl<M: Uses> Logic<M> for Retrier {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(Self::on_starting)
            .on(Self::on_arrived)
            .on(Self::on_fired);
    }
}
impl Retrier {
    fn on_starting<M: Uses>(&mut self, _: &Starting, out: &mut Out<M, Self>) {
        out.command(Listen);
    }
    fn on_arrived<M: Uses>(&mut self, _: &Arrived, out: &mut Out<M, Self>) {
        let _ = out.request(TimerRequested {
            when: When::After(5),
        });
    }
    fn on_fired<M: Uses>(
        &mut self,
        _: Answer<'_, TimerRequested>,
        _: RequestId<TimerRequested>,
        out: &mut Out<M, Self>,
    ) {
        out.send(ShutdownRequested);
    }
}

#[test]
fn a_relative_timer_counts_from_when_it_is_asked_for() {
    // The only `TimeIs` says 0; the input arrives at 10.
    let app = application(SimSignal::never()).add_plugin((
        Retrier,
        Inbox {
            at: VirtualTime(10),
            tag: 0,
        },
    ));
    let (out, rec) = record(app, SimConfig::default());
    let exit = exit(&out);
    assert_eq!(*exit, ExitReason::Clean, "{exit}");
    assert_eq!(out.now, VirtualTime(15));
    let fired: Vec<&TimerFired> = rec
        .delivered()
        .filter_map(|e| match &e.msg {
            Msg::TimerFired(f) => Some(f),
            _ => None,
        })
        .collect();
    assert_eq!(fired, [&TimerFired { now: Instant(15) }]);
}

/// Fact: how a [`Sleeper`]'s or a [`GraceTimer`]'s timer ended: `None` if it
/// fired.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Woke(pub Option<Canceled>);
ganzir_macros::fact!(Woke);
ganzir_macros::uses!(trait Sleeps: TimeIs, TimerRequested, TimerFired, TimeOutcome, Woke);

/// Asks for one timer, an hour away, as soon as it learns the time, and says
/// how it ended.
struct Sleeper;
impl LogicDefinition for Sleeper {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> alloc::borrow::Cow<'static, str> {
        "sleeper".into()
    }
}
impl<M: Sleeps> Logic<M> for Sleeper {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(Self::on_time).on(Self::on_answer);
    }
}
impl Sleeper {
    fn on_time<M: Sleeps>(&mut self, _: &TimeIs, out: &mut Out<M, Self>) {
        let _ = out.request(TimerRequested {
            when: When::After(3_600_000),
        });
    }
    fn on_answer<M: Sleeps>(
        &mut self,
        a: Answer<'_, TimerRequested>,
        _: RequestId<TimerRequested>,
        out: &mut Out<M, Self>,
    ) {
        out.send(Woke(match a {
            Answer::Response(_) => None,
            Answer::Canceled(how) => Some(how),
        }));
    }
}

/// Runs the time plugin and a [`Sleeper`] with `seed` until a shutdown at
/// 5 s, and checks what holds for its one timer in every order: the exit is
/// Clean at the shutdown instant, the Sleeper heard `Canceled::Stopped`
/// once, and the Witness saw exactly one terminal answer for the Request on
/// `Route::Response`, a `Cancellation`, and no `TimerFired`.
fn a_sleeper_is_stopped(seed: u64) {
    let app = App::builder()
        .add_plugin(ganzir_time::plugin(SimTime))
        .add_plugin(Sleeper);
    let cfg = SimConfig {
        seed,
        shutdown_at: Some(VirtualTime(5_000)),
        ..SimConfig::default()
    };
    let (out, rec) = record(app, cfg);
    let exit = exit(&out);
    assert_eq!(*exit, ExitReason::Clean, "seed {seed}: {exit}");
    assert_eq!(out.now, VirtualTime(5_000), "seed {seed}");
    let woke: Vec<&Woke> = rec
        .delivered()
        .filter_map(|e| match &e.msg {
            Msg::Woke(w) => Some(w),
            _ => None,
        })
        .collect();
    assert_eq!(woke, [&Woke(Some(Canceled::Stopped))], "seed {seed}");
    let requests: Vec<u64> = rec
        .delivered()
        .filter_map(|e| match (&e.msg, &e.route) {
            (Msg::TimerRequested(_), Route::Request { id, .. }) => Some(*id),
            _ => None,
        })
        .collect();
    let [id] = *requests else {
        panic!("seed {seed}: {requests:?}")
    };
    let answers: Vec<&Msg> = rec
        .delivered()
        .filter(|e| matches!(e.route, Route::Response { id: a, .. } if a == id))
        .map(|e| &e.msg)
        .collect();
    assert!(
        matches!(
            answers.as_slice(),
            [Msg::Cancellation(Cancellation {
                how: Canceled::Stopped,
                ..
            })]
        ),
        "seed {seed}: {answers:?}"
    );
    assert!(
        !rec.delivered().any(|e| matches!(e.msg, Msg::TimerFired(_))),
        "seed {seed}"
    );
}

#[test]
fn an_open_timer_is_stopped_when_the_application_stops() {
    for seed in 0..16 {
        a_sleeper_is_stopped(seed);
    }
}

/// How long a [`GraceTimer`] waits during Stopping.
const GRACE_MS: u64 = 250;

/// Cleans up on Stopping by waiting a grace period: it holds Stopping,
/// asks for a timer [`GRACE_MS`] away, and releases the Hold when the timer
/// answers, saying how it ended.
#[derive(Default)]
struct GraceTimer {
    grace: Option<HoldKey>,
}
impl LogicDefinition for GraceTimer {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> alloc::borrow::Cow<'static, str> {
        "grace-timer".into()
    }
}
impl<M: Sleeps> Logic<M> for GraceTimer {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(Self::on_stopping).on(Self::on_answer);
    }
}
impl GraceTimer {
    fn on_stopping<M: Sleeps>(&mut self, _: &Stopping, out: &mut Out<M, Self>) {
        self.grace = out.hold("grace timer");
        let _ = out.request(TimerRequested {
            when: When::After(GRACE_MS),
        });
    }
    fn on_answer<M: Sleeps>(
        &mut self,
        a: Answer<'_, TimerRequested>,
        _: RequestId<TimerRequested>,
        out: &mut Out<M, Self>,
    ) {
        out.send(Woke(match a {
            Answer::Response(_) => None,
            Answer::Canceled(how) => Some(how),
        }));
        if let Some(key) = self.grace.take() {
            out.release(key);
        }
    }
}

#[test]
fn a_timer_requested_on_stopping_fires_while_a_hold_waits_for_it() {
    for seed in 0..16 {
        let app = App::builder()
            .add_plugin(ganzir_time::plugin(SimTime))
            .add_plugin(GraceTimer::default());
        let cfg = SimConfig {
            seed,
            shutdown_at: Some(VirtualTime(5_000)),
            ..SimConfig::default()
        };
        let (out, rec) = record(app, cfg);
        let exit = exit(&out);
        assert_eq!(*exit, ExitReason::Clean, "seed {seed}: {exit}");
        let fired_at = 5_000 + GRACE_MS;
        assert_eq!(out.now, VirtualTime(fired_at), "seed {seed}");
        let woke: Vec<&Woke> = rec
            .delivered()
            .filter_map(|e| match &e.msg {
                Msg::Woke(w) => Some(w),
                _ => None,
            })
            .collect();
        assert_eq!(woke, [&Woke(None)], "seed {seed}");
        let requests: Vec<u64> = rec
            .delivered()
            .filter_map(|e| match (&e.msg, &e.route) {
                (Msg::TimerRequested(_), Route::Request { id, .. }) => Some(*id),
                _ => None,
            })
            .collect();
        let [id] = *requests else {
            panic!("seed {seed}: {requests:?}")
        };
        let answers: Vec<&Msg> = rec
            .delivered()
            .filter(|e| matches!(e.route, Route::Response { id: a, .. } if a == id))
            .map(|e| &e.msg)
            .collect();
        assert_eq!(
            answers,
            [&Msg::TimerFired(TimerFired {
                now: Instant(fired_at)
            })],
            "seed {seed}"
        );
    }
}

/// Fact: how one of a [`ClockReader`]'s timers ended: `clock` if it was the
/// clock read, and `how` is `None` if it fired.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Read {
    pub clock: bool,
    pub how: Option<Canceled>,
}
ganzir_macros::fact!(Read);
ganzir_macros::uses!(trait Reads: TimeIs, TimerRequested, TimerFired, TimeOutcome, Read);

/// Once Running, reads the clock (`When::After(0)`) alongside a long
/// operation, an hour-long timer. Run beside [`ShutsDown`], the clock read
/// may still be open when Stopping is delivered.
#[derive(Default)]
struct ClockReader {
    clock: Option<RequestId<TimerRequested>>,
}
impl LogicDefinition for ClockReader {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> alloc::borrow::Cow<'static, str> {
        "clock-reader".into()
    }
}
impl<M: Reads> Logic<M> for ClockReader {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(Self::on_started).on(Self::on_answer);
    }
}
impl ClockReader {
    fn on_started<M: Reads>(&mut self, _: &Started, out: &mut Out<M, Self>) {
        self.clock = Some(out.request(TimerRequested {
            when: When::After(0),
        }));
        let _ = out.request(TimerRequested {
            when: When::After(3_600_000),
        });
    }
    fn on_answer<M: Reads>(
        &mut self,
        a: Answer<'_, TimerRequested>,
        id: RequestId<TimerRequested>,
        out: &mut Out<M, Self>,
    ) {
        out.send(Read {
            clock: self.clock == Some(id),
            how: match a {
                Answer::Response(_) => None,
                Answer::Canceled(how) => Some(how),
            },
        });
    }
}

/// Asks to shut down as soon as the instance is Running.
struct ShutsDown;
impl<M: Uses> Logic<M> for ShutsDown {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(|_: &mut Self, _: &Started, out: &mut Out<M, Self>| {
            out.send(ShutdownRequested);
        });
    }
}

#[test]
fn a_clock_read_open_at_stopping_is_answered() {
    let mut open_at_stopping = 0;
    for seed in 0..32 {
        let app = App::builder()
            .add_plugin(ganzir_time::plugin(SimTime))
            .add_plugin(ClockReader::default())
            .add_plugin(ShutsDown);
        let cfg = SimConfig {
            seed,
            ..SimConfig::default()
        };
        let (out, rec) = record(app, cfg);
        let exit = exit(&out);
        assert_eq!(*exit, ExitReason::Clean, "seed {seed}: {exit}");
        let reads: Vec<&Read> = rec
            .delivered()
            .filter_map(|e| match &e.msg {
                Msg::Read(r) => Some(r),
                _ => None,
            })
            .collect();
        // The clock read is answered with its `TimerFired`, never
        // `Canceled`; the long timer never fires (it is stopped, or, if it
        // reached the time plugin only after Stopping, left unanswered).
        assert_eq!(
            reads.iter().filter(|r| r.clock).collect::<Vec<_>>(),
            [&&Read {
                clock: true,
                how: None
            }],
            "seed {seed}: {reads:?}"
        );
        assert!(
            reads
                .iter()
                .filter(|r| !r.clock)
                .all(|r| r.how == Some(Canceled::Stopped)),
            "seed {seed}: {reads:?}"
        );
        // Was the clock read open in the time plugin's table when Stopping
        // was delivered: asked for before it, and fired after it? That is
        // the case this test is for.
        let delivered: Vec<_> = rec.delivered().collect();
        let asked = delivered
            .iter()
            .enumerate()
            .find_map(|(i, e)| match (&e.msg, &e.route) {
                (
                    Msg::TimerRequested(TimerRequested {
                        when: When::After(0),
                    }),
                    Route::Request { id, .. },
                ) => Some((i, *id)),
                _ => None,
            });
        let stopping = delivered
            .iter()
            .position(|e| matches!(e.msg, Msg::Stopping(_)));
        let fired = asked.and_then(|(_, id)| {
            delivered.iter().position(|e| {
                matches!(&e.msg, Msg::TimeOutcome(TimeOutcome::Elapsed { reply, .. })
                    if reply.id().as_u64() == id)
            })
        });
        if let (Some((asked, _)), Some(stopping), Some(fired)) = (asked, stopping, fired)
            && asked < stopping
            && stopping < fired
        {
            open_at_stopping += 1;
        }
    }
    assert!(
        open_at_stopping > 0,
        "no seed had the clock read open at Stopping"
    );
}

/// The sim's time adapter, but it reports `Settled` this many milliseconds
/// late, or never with `None`.
struct SlowSettle(Option<u64>);
impl Adapter for SlowSettle {
    type Ecosystem = Sim;
    type Command = TimeCommand;
    type Outcome = TimeOutcome;
    fn execute(&mut self, cmd: TimeCommand, cx: &mut SimCx<TimeOutcome>) {
        match (cmd, self.0) {
            (TimeCommand::Settle, Some(ms)) => {
                cx.schedule_at(VirtualTime(cx.now().0 + ms), TimeOutcome::Settled);
            }
            (TimeCommand::Settle, None) => {}
            (cmd, _) => SimTime.execute(cmd, cx),
        }
    }
}

/// A [`Sleeper`] with its hour-long timer open at a shutdown at 5 s, and the
/// time plugin's adapter `time`.
fn settling<A: AdapterFor<ganzir_time::TimeLogic, Ecosystem = Sim>>(
    time: A,
    seed: u64,
    stopping_deadline: Option<VirtualDuration>,
) -> (SimRun, Recorder<Msg>) {
    let app = App::builder()
        .add_plugin(ganzir_time::plugin(time))
        .add_plugin(Sleeper);
    let cfg = SimConfig {
        driver: DriverSettings {
            stopping_deadline,
            ..Sim::default_settings()
        },
        seed,
        shutdown_at: Some(VirtualTime(5_000)),
        ..SimConfig::default()
    };
    record(app, cfg)
}

#[test]
fn stopping_waits_for_the_adapter_to_settle() {
    for seed in 0..16 {
        let (out, rec) = settling(SlowSettle(Some(100)), seed, None);
        let exit = exit(&out);
        assert_eq!(*exit, ExitReason::Clean, "seed {seed}: {exit}");
        // Not at the shutdown instant: once `Settled` arrives.
        assert_eq!(out.now, VirtualTime(5_100), "seed {seed}");
        let woke: Vec<&Woke> = rec
            .delivered()
            .filter_map(|e| match &e.msg {
                Msg::Woke(w) => Some(w),
                _ => None,
            })
            .collect();
        assert_eq!(woke, [&Woke(Some(Canceled::Stopped))], "seed {seed}");
    }
}

#[test]
fn an_adapter_that_never_settles_holds_stopping_until_its_deadline() {
    for seed in 0..16 {
        let (out, _) = settling(SlowSettle(None), seed, Some(VirtualDuration(250)));
        let e = exit(&out);
        assert!(
            matches!(e, ExitReason::ShutdownDeadlineExceeded { outstanding }
                if outstanding.iter().map(|h| (h.plugin.name.as_ref(), h.label)).eq([("time", "settle timers")])),
            "seed {seed}: {e}"
        );
        assert_eq!(out.now, VirtualTime(5_250), "seed {seed}");
    }
}

// --------------------------------------------------- a batching runtime

/// What the janitor's adapter reports once cleanup is done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanedUp;
ganzir_macros::outcome!(CleanedUp);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cleanup;

/// Cleans up on Stopping with one Command and no Hold.
struct Janitor;
impl LogicDefinition for Janitor {
    type Command = Cleanup;
    type Outcome = CleanedUp;
    fn name() -> alloc::borrow::Cow<'static, str> {
        "janitor".into()
    }
}
impl<M: Uses> Logic<M> for Janitor {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(|_: &mut Self, _: &Stopping, out: &mut Out<M, Self>| out.command(Cleanup))
            .on(|_: &mut Self, _: &CleanedUp, _: &mut Out<M, Self>| {});
    }
}
struct SimJanitor;
impl Adapter for SimJanitor {
    type Ecosystem = Sim;
    type Command = Cleanup;
    type Outcome = CleanedUp;
    fn execute(&mut self, _: Cleanup, cx: &mut SimCx<CleanedUp>) {
        cx.submit_now(CleanedUp);
    }
}

/// A runtime that batches: it runs Commands only when the driver is Idle,
/// never right after a delivery. It asks to shut down once Running goes
/// idle, and stops stepping as soon as Stopping is entered if `stop_early`.
fn run_batching(rec: &mut Recorder<Msg>, stop_early: bool) -> (ExitReason, SimHub<Msg>) {
    let mut driver = App::<Sim, Msg>::builder()
        .add_plugin((Janitor, SimJanitor))
        .build()
        .expect("preflight")
        .into_driver();
    let mut hub = SimHub::new(VirtualTime(0));
    let settings = DriverSettings {
        stopping_deadline: Some(VirtualDuration(250)),
        ..Sim::default_settings()
    };
    driver.start(rec, settings);
    for _ in 0..100 {
        match driver.step(hub.now(), hub.take_due(), rec, &mut PluginOrder) {
            Progress::Delivered { .. } => {
                let stopping_delivered = rec.delivered().any(|e| matches!(e.msg, Msg::Stopping(_)));
                if stop_early && stopping_delivered {
                    // The next step sees the deadline has passed.
                    hub.advance_to(VirtualTime(250));
                    match driver.step(hub.now(), hub.take_due(), rec, &mut PluginOrder) {
                        Progress::Exited(reason) => return (reason, hub),
                        other => panic!("expected the deadline to pass, got {other:?}"),
                    }
                }
            }
            Progress::Idle { .. } => {
                driver.execute(&mut hub, rec, &mut PluginOrder);
                // Running: Started was delivered, and no shutdown yet.
                let running = rec.delivered().any(|e| matches!(e.msg, Msg::Started(_)))
                    && !rec
                        .delivered()
                        .any(|e| matches!(e.msg, Msg::ShutdownRequested(_)));
                match hub.next_at() {
                    Some(at) => hub.advance_to(at),
                    None if running => driver.request_shutdown(),
                    None => panic!("stalled after {:?}", names(rec)),
                }
            }
            Progress::Exited(reason) => return (reason, hub),
        }
    }
    panic!("step limit");
}

#[test]
fn a_command_given_while_stopping_runs_before_the_clean_exit() {
    let mut rec = Recorder::new();
    let (exit, _) = run_batching(&mut rec, false);
    assert_eq!(exit, ExitReason::Clean, "{exit}");
    assert_eq!(
        names(&rec),
        [
            "Starting",
            "Started",
            "ShutdownRequested",
            "Stopping",
            "CleanedUp"
        ]
    );
}

#[test]
fn a_passed_deadline_drops_commands_still_waiting() {
    let mut rec = Recorder::new();
    let (exit, mut hub) = run_batching(&mut rec, true);
    assert_eq!(
        exit,
        ExitReason::ShutdownDeadlineExceeded {
            outstanding: vec![]
        }
    );
    // The Cleanup was witnessed but never reached the adapter.
    assert!(
        rec.records
            .iter()
            .any(|r| matches!(r, Record::Commanded { cmd, .. } if cmd == "Cleanup"))
    );
    assert_eq!(hub.pop_next(), None);
}

#[test]
fn an_outcome_from_the_wrong_owner_is_dropped() {
    let mut driver = application(SimSignal::never())
        .build()
        .expect("preflight")
        .into_driver();
    let mut hub = SimHub::new(VirtualTime(0));
    let mut rec = Recorder::new();
    driver.start(&mut rec, Sim::default_settings());
    // Starting: the time plugin (0) asks to read the clock.
    assert!(matches!(
        driver.step(hub.now(), hub.take_due(), &mut rec, &mut PluginOrder),
        Progress::Delivered { .. }
    ));
    driver.execute(&mut hub, &mut rec, &mut PluginOrder);
    let (owner, outcome) = hub.pop_next().expect("ClockRead");
    assert_eq!(owner.index(), 0);
    let outcome_delivered = |rec: &Recorder<Msg>| {
        rec.delivered()
            .any(|e| matches!(e.route, Route::Outcome { .. }))
    };
    // The signal plugin's adapter does not report `TimeOutcome`.
    let signal = rec
        .records
        .iter()
        .find_map(|r| match r {
            Record::Commanded { plugin, cmd } if cmd == "Listen" => Some(*plugin),
            _ => None,
        })
        .expect("signal listened");
    // Handed in as the signal plugin's, it is dropped by the drain: nothing
    // is left to deliver, and no Outcome was delivered.
    let mut wrong = Some((signal, outcome.clone()));
    for _ in 0..10 {
        if let Progress::Idle { .. } =
            driver.step(hub.now(), wrong.take(), &mut rec, &mut PluginOrder)
        {
            break;
        }
    }
    assert!(!outcome_delivered(&rec));
    // Handed in as its owner's, it is delivered.
    let mut right = Some((owner, outcome));
    for _ in 0..10 {
        driver.step(hub.now(), right.take(), &mut rec, &mut PluginOrder);
    }
    assert!(outcome_delivered(&rec));
}
