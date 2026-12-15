//! Liveness and flow isolation under the sim runtime, end to end through
//! [`run`]: deadlines pass while Outcomes keep arriving, a
//! flooding plugin delays only itself, and each sender's order holds, even
//! under adversarial schedulers. And a seeded run replays from
//! its recorded choices, failing loudly when they do not match.
// design-basis:flows-served-in-turn, design-basis:choice-points
#![allow(clippy::expect_used, clippy::panic, reason = "tests")]

extern crate alloc;

use core::convert::Infallible;
use core::num::NonZeroU32;

use ganzir::{
    Adapter, App, AppBuilder, ChoicePoint, DriverSettings, Envelope, ExitReason, HoldKey, Logic,
    LogicDefinition, Out, Pick, Plugins, Route, Scheduler, ShutdownRequested, Started, Starting,
    Stopping, Wiring,
};
use ganzir_ecosystem_sim::{Sim, SimCx, VirtualDuration, VirtualTime};
use ganzir_run::DriverDefaults;
use ganzir_sim::{
    Choice, ChoiceKind, Divergence, Record, RecordedRun, Recorder, Replay, SimConfig, SimExit,
    SimRun, run, run_replay, run_scheduled,
};

// ---------------------------------------------------------------- messages

/// Fact: one of the flooder's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Flood {
    pub from: usize,
}
/// Fact: a quiet plugin's one Message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hello {
    pub from: usize,
}
/// Fact: the `n`th Message a chatter sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    pub from: usize,
    pub n: u32,
}
ganzir_macros::fact!(Flood, Hello, Said);

/// Outcome: a waiter's setup finished.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetupDone;
/// Outcome: one of a burst nobody waits on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Noise;
/// Outcome: a poller's poll came back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Polled;
/// Outcome: a chatter's adapter ticked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tick;
ganzir_macros::outcome!(SetupDone, Noise, Polled, Tick);

ganzir_macros::messages! {
    pub enum Msg {
        Flood(Flood),
        Hello(Hello),
        Said(Said),
        SetupDone(SetupDone),
        Noise(Noise),
        Polled(Polled),
        Tick(Tick),
    }
}

// ----------------------------------------------------------------- plugins

/// Sends `size` Floods at once on `Starting` or on `Started`, so its flow
/// holds a backlog of `size` Envelopes that drains one turn at a time.
struct Flooder {
    me: usize,
    size: u32,
    on_started: bool,
}
/// Says Hello once, when it hears the first Flood: by then the flooder's
/// backlog is already waiting, so in one global queue Hello would wait
/// behind all of it.
#[derive(Default)]
struct Quiet {
    me: usize,
    said: bool,
}
/// Holds Starting forever.
struct Stubborn;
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
pure!(Flooder = "flooder", Quiet = "quiet", Stubborn = "stubborn");

impl Flooder {
    fn begin(&mut self, out: &mut Out<Msg, Self>) {
        for _ in 0..self.size {
            out.send(Flood { from: self.me });
        }
    }
}
impl Logic<Msg> for Flooder {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|f: &mut Self, _: &Starting, out: &mut Out<Msg, Self>| {
            if !f.on_started {
                f.begin(out);
            }
        })
        .on(|f: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
            if f.on_started {
                f.begin(out);
            }
        })
        .on(|_: &mut Self, _: &Flood, _: &mut Out<Msg, Self>| {});
    }
}
impl Logic<Msg> for Quiet {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|q: &mut Self, _: &Flood, out: &mut Out<Msg, Self>| {
            if !q.said {
                q.said = true;
                out.send(Hello { from: q.me });
            }
        });
    }
}
impl Logic<Msg> for Stubborn {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Starting, out: &mut Out<Msg, Self>| {
            let _ = out.hold("forever");
        });
    }
}

/// Holds Starting until its adapter reports setup done.
#[derive(Default)]
struct Waiter {
    setup: Option<HoldKey>,
}
impl LogicDefinition for Waiter {
    type Command = ();
    type Outcome = SetupDone;
    fn name() -> alloc::borrow::Cow<'static, str> {
        "waiter".into()
    }
}
impl Logic<Msg> for Waiter {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|w: &mut Self, _: &Starting, out: &mut Out<Msg, Self>| {
            w.setup = out.hold("setup");
            out.command(());
        })
        .on(|w: &mut Self, _: &SetupDone, out: &mut Out<Msg, Self>| {
            if let Some(key) = w.setup.take() {
                out.release(key);
            }
        });
    }
}
/// Setup finishes at once.
struct SetupNow;
impl Adapter for SetupNow {
    type Ecosystem = Sim;
    type Command = ();
    type Outcome = SetupDone;
    fn execute(&mut self, _: (), cx: &mut SimCx<SetupDone>) {
        cx.submit_now(SetupDone);
    }
}

/// Asks its adapter for a burst of Noise on Starting and ignores it.
struct Noisy;
impl LogicDefinition for Noisy {
    type Command = ();
    type Outcome = Noise;
    fn name() -> alloc::borrow::Cow<'static, str> {
        "noisy".into()
    }
}
impl Logic<Msg> for Noisy {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Starting, out: &mut Out<Msg, Self>| out.command(()))
            .on(|_: &mut Self, _: &Noise, _: &mut Out<Msg, Self>| {});
    }
}
/// Reports `0` Noise Outcomes at once.
struct Burst(u32);
impl Adapter for Burst {
    type Ecosystem = Sim;
    type Command = ();
    type Outcome = Noise;
    fn execute(&mut self, _: (), cx: &mut SimCx<Noise>) {
        for _ in 0..self.0 {
            cx.submit_now(Noise);
        }
    }
}

/// Holds Stopping and polls forever: each Polled asks for the next.
struct Poller;
impl LogicDefinition for Poller {
    type Command = ();
    type Outcome = Polled;
    fn name() -> alloc::borrow::Cow<'static, str> {
        "poller".into()
    }
}
impl Logic<Msg> for Poller {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Stopping, out: &mut Out<Msg, Self>| {
            let _ = out.hold("polling");
            out.command(());
        })
        .on(|_: &mut Self, _: &Polled, out: &mut Out<Msg, Self>| out.command(()));
    }
}
/// Each poll comes back one virtual millisecond later, so the Hub always
/// has the next one scheduled.
struct PollSoon;
impl Adapter for PollSoon {
    type Ecosystem = Sim;
    type Command = ();
    type Outcome = Polled;
    fn execute(&mut self, _: (), cx: &mut SimCx<Polled>) {
        cx.schedule_at(VirtualTime(cx.now().0 + 1), Polled);
    }
}

/// How a [`Restless`] plugin keeps the queue busy.
#[derive(Debug, Clone, Copy)]
enum Busy {
    /// Sends itself a Flood on every Flood, from Started on.
    Facts,
    /// The same, but from Starting on, so setup never finishes by itself.
    FactsFromStarting,
    /// Its adapter reports a Noise due now for every Noise, from Started on.
    Outcomes,
}
/// Always has one more Message coming at the same instant, until it hears
/// `ShutdownRequested`.
struct Restless {
    busy: Busy,
    resting: bool,
}
impl LogicDefinition for Restless {
    type Command = ();
    type Outcome = Noise;
    fn name() -> alloc::borrow::Cow<'static, str> {
        "restless".into()
    }
}
impl Restless {
    fn again(&mut self, out: &mut Out<Msg, Self>) {
        match self.busy {
            _ if self.resting => {}
            Busy::Facts | Busy::FactsFromStarting => out.send(Flood { from: 0 }),
            Busy::Outcomes => out.command(()),
        }
    }
}
impl Logic<Msg> for Restless {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|r: &mut Self, _: &Starting, out: &mut Out<Msg, Self>| {
            if matches!(r.busy, Busy::FactsFromStarting) {
                r.again(out);
            }
        })
        .on(|r: &mut Self, _: &Started, out: &mut Out<Msg, Self>| r.again(out))
        .on(|r: &mut Self, _: &Flood, out: &mut Out<Msg, Self>| r.again(out))
        .on(|r: &mut Self, _: &Noise, out: &mut Out<Msg, Self>| r.again(out))
        .on(|r: &mut Self, _: &ShutdownRequested, _: &mut Out<Msg, Self>| r.resting = true);
    }
}

/// Once Running, asks its adapter for ticks; on each it says two numbered
/// Messages.
struct Chatter {
    me: usize,
    said: u32,
}
impl LogicDefinition for Chatter {
    type Command = ();
    type Outcome = Tick;
    fn name() -> alloc::borrow::Cow<'static, str> {
        "chatter".into()
    }
}
impl Logic<Msg> for Chatter {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Started, out: &mut Out<Msg, Self>| out.command(()))
            .on(|c: &mut Self, _: &Tick, out: &mut Out<Msg, Self>| {
                for _ in 0..2 {
                    out.send(Said {
                        from: c.me,
                        n: c.said,
                    });
                    c.said += 1;
                }
            });
    }
}
/// Ticks `count` times, three at each of the instants `offset`,
/// `offset + every`, …, so two chatters' Outcomes interleave.
struct Ticks {
    offset: u64,
    every: u64,
    count: u64,
}
impl Adapter for Ticks {
    type Ecosystem = Sim;
    type Command = ();
    type Outcome = Tick;
    fn execute(&mut self, _: (), cx: &mut SimCx<Tick>) {
        for i in 0..self.count {
            let at = cx.now().0 + self.offset + (i / 3) * self.every;
            cx.schedule_at(VirtualTime(at), Tick);
        }
    }
}

// ----------------------------------------------------------------- harness

fn record<P: Plugins<Sim, Msg>>(
    app: AppBuilder<Sim, Msg, P>,
    cfg: SimConfig,
) -> (SimRun, Recorder<Msg>) {
    let mut rec = Recorder::new();
    let out = run(app.build().expect("preflight"), cfg, &mut rec);
    (out, rec)
}

fn quantum(q: u32) -> NonZeroU32 {
    NonZeroU32::new(q).expect("positive")
}

/// The flow an Envelope waited in: its sender's plugin index, or `None` for
/// the kernel's. Every Fact a plugin here sends names it.
fn sender(e: &Envelope<Msg>) -> Option<usize> {
    match (&e.route, &e.msg) {
        (Route::Outcome { to }, _) => Some(to.index()),
        (_, Msg::Flood(f)) => Some(f.from),
        (_, Msg::Hello(h)) => Some(h.from),
        (_, Msg::Said(s)) => Some(s.from),
        _ => None,
    }
}

/// Asserts that each sender's Envelopes were delivered in the order it
/// enqueued them.
fn assert_each_senders_order(rec: &Recorder<Msg>, senders: &[Option<usize>]) {
    for s in senders {
        let seqs: Vec<u64> = rec
            .delivered()
            .filter(|e| sender(e) == *s)
            .map(|e| e.seq)
            .collect();
        assert!(!seqs.is_empty(), "{s:?} delivered nothing");
        assert!(
            seqs.windows(2).all(|w| w.first() < w.get(1)),
            "{s:?}: {seqs:?}"
        );
    }
}

/// How many Envelopes matching `other` were delivered between the first
/// matching `from` and the first matching `to`.
fn between(
    rec: &Recorder<Msg>,
    from: impl Fn(&Envelope<Msg>) -> bool,
    to: impl Fn(&Envelope<Msg>) -> bool,
    other: impl Fn(&Envelope<Msg>) -> bool,
) -> usize {
    let delivered: Vec<_> = rec.delivered().collect();
    let start = delivered.iter().position(|e| from(e)).expect("from");
    let end = delivered.iter().position(|e| to(e)).expect("to");
    delivered
        .get(start..end)
        .expect("in order")
        .iter()
        .filter(|e| other(e))
        .count()
}

// ------------------------------------------------------------------- tests

#[test]
fn a_self_replenishing_poller_in_stopping_still_hits_the_stopping_deadline() {
    let cfg = SimConfig {
        driver: DriverSettings {
            stopping_deadline: Some(VirtualDuration(250)),
            ..Sim::default_settings()
        },
        shutdown_at: Some(VirtualTime(1_000)),
        ..SimConfig::default()
    };
    let app = App::<Sim, Msg>::builder().add_plugin((Poller, PollSoon));
    let (out, rec) = record(app, cfg);
    let SimExit::Exited(ExitReason::ShutdownDeadlineExceeded { outstanding }) = &out.exit else {
        panic!("{out}");
    };
    let holds: Vec<_> = outstanding
        .iter()
        .map(|h| (h.plugin.name.as_ref(), h.label))
        .collect();
    assert_eq!(holds, [("poller", "polling")], "{out}");
    assert_eq!(out.now, VirtualTime(1_250));
    assert_eq!(out.deadline, Some(VirtualDuration(250)));
    // The Hub was never empty: a poll came back every millisecond until
    // the deadline.
    let polls = rec
        .delivered()
        .filter(|e| matches!(e.msg, Msg::Polled(_)))
        .count();
    assert_eq!(polls, 249);
}

#[test]
fn startup_chooses_the_earliest_event_and_breaks_ties() {
    struct SetupAt(VirtualTime);
    impl Adapter for SetupAt {
        type Ecosystem = Sim;
        type Command = ();
        type Outcome = SetupDone;
        fn execute(&mut self, _: (), cx: &mut SimCx<SetupDone>) {
            cx.schedule_at(self.0, SetupDone);
        }
    }
    for (setup_at, shutdown_at, deadline, started) in [
        (5, 5, 10, true),
        (6, 5, 10, false),
        (5, 5, 5, false),
        (15, 12, 10, false),
    ] {
        let cfg = SimConfig {
            driver: DriverSettings {
                starting_deadline: Some(VirtualDuration(deadline)),
                ..Sim::default_settings()
            },
            shutdown_at: Some(VirtualTime(shutdown_at)),
            ..SimConfig::default()
        };
        let (out, rec) = record(
            App::<Sim, Msg>::builder()
                .add_plugin((Waiter::default(), SetupAt(VirtualTime(setup_at)))),
            cfg,
        );
        assert_eq!(
            rec.delivered().any(|e| matches!(e.msg, Msg::Started(_))),
            started
        );
        if deadline <= setup_at && deadline <= shutdown_at {
            assert!(
                matches!(
                    out.exit,
                    SimExit::Exited(ExitReason::StartupDeadlineExceeded { .. })
                ),
                "{out}"
            );
            assert_eq!(out.now, VirtualTime(deadline));
            assert!(!rec.delivered().any(|e| matches!(e.msg, Msg::SetupDone(_))));
        } else {
            assert_eq!(out.exit, SimExit::Exited(ExitReason::Clean), "{out}");
            assert_eq!(out.now, VirtualTime(setup_at));
            assert!(rec.delivered().any(|e| matches!(e.msg, Msg::SetupDone(_))));
        }
    }
}

#[test]
fn a_due_shutdown_arrives_while_a_plugin_stays_busy() {
    for busy in [Busy::Facts, Busy::FactsFromStarting, Busy::Outcomes] {
        // Due when the run starts, and before it starts.
        for start in [0, 5] {
            for seed in 0..8 {
                let cfg = SimConfig {
                    start: VirtualTime(start),
                    shutdown_at: Some(VirtualTime(0)),
                    max_steps: 100,
                    seed,
                    ..SimConfig::default()
                };
                let app = || {
                    App::<Sim, Msg>::builder().add_plugin((
                        Restless {
                            busy,
                            resting: false,
                        },
                        Burst(1),
                    ))
                };
                let (out, rec) = record(app(), cfg);
                let case = format!("{busy:?} from {start}, seed {seed}: {out}");
                assert_eq!(out.exit, SimExit::Exited(ExitReason::Clean), "{case}");
                assert_eq!(out.now, VirtualTime(start), "{case}");
                let lifecycle: Vec<_> = rec
                    .delivered()
                    .filter_map(|e| match e.msg {
                        Msg::Starting(_) => Some("Starting"),
                        Msg::Started(_) => Some("Started"),
                        Msg::ShutdownRequested(_) => Some("ShutdownRequested"),
                        Msg::Stopping(_) => Some("Stopping"),
                        _ => None,
                    })
                    .collect();
                // Busy from Starting, setup only finishes once the plugin
                // hears the request, so the instance never runs.
                let expected: &[_] = match busy {
                    Busy::FactsFromStarting => &["Starting", "ShutdownRequested", "Stopping"],
                    Busy::Facts | Busy::Outcomes => {
                        &["Starting", "Started", "ShutdownRequested", "Stopping"]
                    }
                };
                assert_eq!(lifecycle, expected, "{case}");

                let mut again = Recorder::new();
                let replayed = run_replay(
                    app().build().expect("preflight"),
                    &mut Replay::from(&only_run(&rec)),
                    &(),
                    &mut again,
                );
                assert_eq!(replayed, out, "{case}");
                assert_eq!(again.records, rec.records, "{case}");
            }
        }
    }
}

#[test]
fn every_outcome_due_with_the_shutdown_goes_before_it() {
    // All due at 5. The uneven counts matter: one chatter runs out of ticks
    // and starts talking while the other's are still waiting.
    let ticks = |count| Ticks {
        offset: 5,
        every: 0,
        count,
    };
    for seed in 0..32 {
        let cfg = SimConfig {
            shutdown_at: Some(VirtualTime(5)),
            seed,
            ..SimConfig::default()
        };
        let app = || {
            App::<Sim, Msg>::builder()
                .add_plugin((Chatter { me: 0, said: 0 }, ticks(5)))
                .add_plugin_as("chatter-1", (Chatter { me: 1, said: 0 }, ticks(1)))
        };
        let (out, rec) = record(app(), cfg);
        assert_eq!(out.exit, SimExit::Exited(ExitReason::Clean), "{out}");
        let delivered: Vec<_> = rec.delivered().collect();
        let request = delivered
            .iter()
            .position(|e| matches!(e.msg, Msg::ShutdownRequested(_)))
            .expect("requested");
        let (before, after) = delivered.split_at(request);
        let ticks = before.iter().filter(|e| matches!(e.msg, Msg::Tick(_)));
        assert_eq!(ticks.count(), 6, "seed {seed}");
        // The chatters were still talking, so this was not the idle path.
        assert!(
            after.iter().any(|e| matches!(e.msg, Msg::Said(_))),
            "seed {seed}"
        );

        let mut again = Recorder::new();
        let replayed = run_replay(
            app().build().expect("preflight"),
            &mut Replay::from(&only_run(&rec)),
            &(),
            &mut again,
        );
        assert_eq!(replayed, out, "seed {seed}");
        assert_eq!(again.records, rec.records, "seed {seed}");
    }
}

#[test]
fn a_hold_waiting_on_an_outcome_is_released_next_to_a_neighbor_flooding_messages() {
    for q in [1, 3] {
        let cfg = SimConfig {
            driver: DriverSettings {
                quantum: quantum(q),
                ..Sim::default_settings()
            },
            shutdown_at: Some(VirtualTime(1)),
            ..SimConfig::default()
        };
        let app = App::<Sim, Msg>::builder()
            .add_plugin(Flooder {
                me: 0,
                size: 500,
                on_started: false,
            })
            .add_plugin((Waiter::default(), SetupNow));
        let (out, rec) = record(app, cfg);
        assert_eq!(out.exit, SimExit::Exited(ExitReason::Clean), "{out}");
        // SetupDone arrived right after Starting was delivered, with the
        // flooder's 500 Floods already waiting, and waited fewer than
        // design-basis:flows-served-in-turn's 2 × flows × quantum deliveries, whatever the scheduler
        // picked: three flows, the two plugins' and the kernel's.
        let floods = between(
            &rec,
            |e| matches!(e.msg, Msg::Starting(_)),
            |e| matches!(e.msg, Msg::SetupDone(_)),
            |e| matches!(e.msg, Msg::Flood(_)),
        );
        assert!(floods < 2 * 3 * q as usize, "quantum {q}: waited {floods}");
        // Starting ended once the flood ran out and the Hold was released.
        assert!(rec.delivered().any(|e| matches!(e.msg, Msg::Started(_))));
    }
}

#[test]
fn a_hold_waiting_on_an_outcome_is_released_next_to_a_neighbor_flooding_outcomes() {
    for q in [1, 3] {
        let cfg = SimConfig {
            driver: DriverSettings {
                quantum: quantum(q),
                ..Sim::default_settings()
            },
            shutdown_at: Some(VirtualTime(1)),
            ..SimConfig::default()
        };
        // Noisy is first, so its adapter runs first and the whole burst is
        // scheduled ahead of SetupDone at the same instant.
        let app = App::<Sim, Msg>::builder()
            .add_plugin((Noisy, Burst(1_000)))
            .add_plugin((Waiter::default(), SetupNow));
        let (out, rec) = record(app, cfg);
        assert_eq!(out.exit, SimExit::Exited(ExitReason::Clean), "{out}");
        let noise = between(
            &rec,
            |e| matches!(e.msg, Msg::Starting(_)),
            |e| matches!(e.msg, Msg::SetupDone(_)),
            |e| matches!(e.msg, Msg::Noise(_)),
        );
        // Fewer than design-basis:flows-served-in-turn's 2 × flows × quantum, with three flows.
        assert!(noise < 2 * 3 * q as usize, "quantum {q}: waited {noise}");
        assert!(rec.delivered().any(|e| matches!(e.msg, Msg::Started(_))));
    }
}

#[test]
fn a_quiet_flow_delivers_within_one_round_while_another_floods() {
    for q in [1, 3] {
        let cfg = SimConfig {
            driver: DriverSettings {
                quantum: quantum(q),
                ..Sim::default_settings()
            },
            shutdown_at: Some(VirtualTime(1)),
            ..SimConfig::default()
        };
        let app = App::<Sim, Msg>::builder()
            .add_plugin(Flooder {
                me: 0,
                size: 500,
                on_started: true,
            })
            .add_plugin(Quiet {
                me: 1,
                ..Quiet::default()
            });
        let (out, rec) = record(app, cfg);
        assert_eq!(out.exit, SimExit::Exited(ExitReason::Clean), "{out}");
        // Quiet sent Hello on hearing the first Flood, with the other 499
        // still waiting in the flooder's flow. In one global queue Hello
        // would wait behind all of them; in flows it waits fewer than
        // design-basis:flows-served-in-turn's 2 × flows × quantum deliveries, whatever the scheduler
        // picked: three flows, the two plugins' and the kernel's.
        let floods = between(
            &rec,
            |e| matches!(e.msg, Msg::Flood(_)),
            |e| matches!(e.msg, Msg::Hello(_)),
            |e| matches!(e.msg, Msg::Flood(_)),
        );
        assert!(floods < 2 * 3 * q as usize, "quantum {q}: waited {floods}");
        // And the flood went on long after.
        let after = rec
            .delivered()
            .skip_while(|e| !matches!(e.msg, Msg::Hello(_)))
            .filter(|e| matches!(e.msg, Msg::Flood(_)))
            .count();
        assert_eq!(after, 500 - floods);
    }
}

#[test]
fn each_senders_own_order_holds_across_a_full_run() {
    for q in [1, 2, 5] {
        let cfg = SimConfig {
            driver: DriverSettings {
                quantum: quantum(q),
                ..Sim::default_settings()
            },
            shutdown_at: Some(VirtualTime(100)),
            ..SimConfig::default()
        };
        let app = App::<Sim, Msg>::builder()
            .add_plugin((
                Chatter { me: 0, said: 0 },
                Ticks {
                    offset: 0,
                    every: 7,
                    count: 30,
                },
            ))
            .add_plugin_as(
                "chatter-1",
                (
                    Chatter { me: 1, said: 0 },
                    Ticks {
                        offset: 3,
                        every: 5,
                        count: 30,
                    },
                ),
            )
            .add_plugin(Flooder {
                me: 2,
                size: 50,
                on_started: true,
            });
        let (out, rec) = record(app, cfg);
        assert_eq!(out.exit, SimExit::Exited(ExitReason::Clean), "{out}");
        assert_each_senders_order(&rec, &[None, Some(0), Some(1), Some(2)]);
        // Delivery interleaved the senders: it was not one global order.
        let seqs: Vec<u64> = rec.delivered().map(|e| e.seq).collect();
        assert!(
            !seqs.windows(2).all(|w| w.first() < w.get(1)),
            "quantum {q}: delivered in seq order"
        );
        // Each chatter's Messages arrived in the order it numbered them.
        for me in [0, 1] {
            let said: Vec<u32> = rec
                .delivered()
                .filter_map(|e| match &e.msg {
                    Msg::Said(s) if s.from == me => Some(s.n),
                    _ => None,
                })
                .collect();
            assert_eq!(said, (0..60).collect::<Vec<_>>(), "quantum {q}");
        }
    }
}

#[test]
fn with_no_deadlines_a_hold_never_released_keeps_the_run_in_starting() {
    let cfg = SimConfig {
        driver: DriverSettings {
            starting_deadline: None,
            stopping_deadline: None,
            ..Sim::default_settings()
        },
        ..SimConfig::default()
    };
    let (out, rec) = record(App::<Sim, Msg>::builder().add_plugin(Stubborn), cfg);
    // Not an exit: nothing is scheduled and Starting has no deadline, so a
    // real runtime would wait on the Hold forever.
    assert_eq!(out.exit, SimExit::Stalled);
    assert_eq!(out.now, VirtualTime(0));
    assert_eq!(out.deadline, None);
    assert_eq!(
        out.to_string(),
        "at 0 ms: stalled, with nothing queued or scheduled"
    );
    assert!(!rec.delivered().any(|e| matches!(e.msg, Msg::Started(_))));
}

// ------------------------------------------------- adversarial schedulers

/// Always the last option offered: ends every round as early as it may,
/// and otherwise serves the flows against the rotation.
struct Last;
impl Scheduler for Last {
    fn choose(&mut self, p: &ChoicePoint<'_>) -> Pick {
        Pick::Index(p.len().saturating_sub(1))
    }
}

/// Always the eligible flow with the most waiting, which here is the
/// flooder's (`flow`) whenever it may deliver; the last option otherwise.
struct Greedy {
    flow: usize,
}
impl Scheduler for Greedy {
    fn choose(&mut self, p: &ChoicePoint<'_>) -> Pick {
        Pick::Index(match p {
            ChoicePoint::Flow { eligible, .. } => eligible
                .iter()
                .position(|f| *f == self.flow)
                .unwrap_or(p.len().saturating_sub(1)),
            _ => p.len().saturating_sub(1),
        })
    }
}

/// The most deliveries any Envelope a handler emitted waited once it was at
/// the front of its flow: after both its cause and the Envelope before it
/// from the same sender were delivered.
fn longest_wait_at_front(rec: &Recorder<Msg>) -> usize {
    let delivered: Vec<_> = rec.delivered().collect();
    let at = |seq: u64| delivered.iter().position(|e| e.seq == seq);
    let mut longest = 0;
    for (i, e) in delivered.iter().enumerate() {
        let Some(cause) = e.cause.and_then(at) else {
            continue;
        };
        let before = delivered
            .get(..i)
            .unwrap_or_default()
            .iter()
            .rposition(|d| sender(e).is_some() && sender(d) == sender(e));
        let front = before.map_or(cause, |b| b.max(cause));
        longest = longest.max(i - front - 1);
    }
    longest
}

/// Two chatters ticking at interleaved instants, a flooder and a quiet
/// plugin: five flows with the kernel's.
fn crowd(flood: u32) -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>> {
    App::<Sim, Msg>::builder()
        .add_plugin((
            Chatter { me: 0, said: 0 },
            Ticks {
                offset: 0,
                every: 7,
                count: 30,
            },
        ))
        .add_plugin_as(
            "chatter-1",
            (
                Chatter { me: 1, said: 0 },
                Ticks {
                    offset: 3,
                    every: 5,
                    count: 30,
                },
            ),
        )
        .add_plugin(Flooder {
            me: 2,
            size: flood,
            on_started: true,
        })
        .add_plugin(Quiet {
            me: 3,
            ..Quiet::default()
        })
}

#[test]
fn adversarial_schedulers_keep_the_wait_bound_and_each_senders_order() {
    // Four plugins and the kernel's.
    let flows = 5;
    for q in [1, 2, 5] {
        let cfg = SimConfig {
            driver: DriverSettings {
                quantum: quantum(q),
                ..Sim::default_settings()
            },
            shutdown_at: Some(VirtualTime(100)),
            ..SimConfig::default()
        };
        let mut last = Recorder::new();
        let out = run_scheduled(
            crowd(200).build().expect("preflight"),
            cfg,
            &(),
            &mut last,
            &mut Last,
        );
        assert_eq!(out.exit, SimExit::Exited(ExitReason::Clean), "Last: {out}");
        let mut greedy = Recorder::new();
        let out = run_scheduled(
            crowd(200).build().expect("preflight"),
            cfg,
            &(),
            &mut greedy,
            &mut Greedy { flow: 2 },
        );
        assert_eq!(
            out.exit,
            SimExit::Exited(ExitReason::Clean),
            "Greedy: {out}"
        );
        for (name, rec) in [("Last", &last), ("Greedy", &greedy)] {
            assert!(
                rec.choices().count() > 50,
                "{name} chose too little to test"
            );
            assert_each_senders_order(rec, &[None, Some(0), Some(1), Some(2), Some(3)]);
            let wait = longest_wait_at_front(rec);
            assert!(
                wait < 2 * flows * q as usize,
                "quantum {q}, {name}: waited {wait}"
            );
        }
    }
}

// ------------------------------------------------------------------ replay

fn replay_cfg(seed: u64) -> SimConfig {
    SimConfig {
        driver: DriverSettings {
            quantum: quantum(2),
            ..Sim::default_settings()
        },
        seed,
        shutdown_at: Some(VirtualTime(100)),
        ..SimConfig::default()
    }
}

/// Records a seeded run of [`crowd`].
fn seeded(seed: u64) -> Recorder<Msg> {
    let mut rec = Recorder::new();
    let out = run(
        crowd(50).build().expect("preflight"),
        replay_cfg(seed),
        &mut rec,
    );
    assert_eq!(out.exit, SimExit::Exited(ExitReason::Clean), "{out}");
    rec
}

/// The one run `rec` holds.
fn only_run(rec: &Recorder<Msg>) -> RecordedRun<'_, Msg> {
    let mut runs = rec.runs().expect("a sim recording");
    assert_eq!(runs.len(), 1, "expected one run");
    runs.pop().expect("one run")
}

/// Replays [`crowd`] with the config in `replay`.
fn replayed(replay: &mut Replay) -> (SimRun, Recorder<Msg>) {
    let mut rec = Recorder::new();
    let out = run_replay(crowd(50).build().expect("preflight"), replay, &(), &mut rec);
    (out, rec)
}

#[test]
fn a_seeded_run_replayed_from_its_trace_gives_identical_records() {
    for seed in 0..8 {
        let rec = seeded(seed);
        assert!(rec.choices().count() > 50, "seed {seed}: too few choices");
        assert!(
            rec.choices().any(|c| c.kind == ChoiceKind::Command),
            "seed {seed}: no Command choice"
        );
        let (out, again) = replayed(&mut Replay::from(&only_run(&rec)));
        assert_eq!(out.exit, SimExit::Exited(ExitReason::Clean), "{out}");
        assert_eq!(again.records, rec.records, "seed {seed}");
    }
}

/// The index and kind of the first recorded choice of `kind`.
fn first(rec: &Recorder<Msg>, kind: ChoiceKind) -> (usize, Choice) {
    rec.choices()
        .enumerate()
        .find(|(_, c)| c.kind == kind)
        .expect("a choice of that kind")
}

/// Where choice `n` of `rec` is: the index of its record, and how many
/// Envelopes were delivered before it. Each step delivers at most one, so
/// the step that asked for it is at least that.
fn position_of(rec: &Recorder<Msg>, n: usize) -> (usize, u64) {
    let mut chosen = 0;
    let mut delivered = 0;
    for (i, r) in rec.records.iter().enumerate() {
        match r {
            Record::Delivered(_) => delivered += 1,
            Record::Chose { .. } if chosen == n => return (i, delivered),
            Record::Chose { .. } => chosen += 1,
            _ => {}
        }
    }
    panic!("no choice {n}")
}

/// Asserts that `d`, replaying `rec` with choice `n` changed, names that
/// choice's step, and that `again` holds exactly `rec`'s records before it.
fn assert_stopped_at(rec: &Recorder<Msg>, again: &Recorder<Msg>, d: &Divergence, n: usize) {
    let (at, delivered) = position_of(rec, n);
    assert!(
        d.step >= delivered.saturating_sub(1),
        "{d}: {delivered} delivered before"
    );
    // The Witness heard exactly what was recorded before that choice, and
    // nothing from it on.
    assert_eq!(Some(again.records.as_slice()), rec.records.get(..at), "{d}");
}

#[test]
fn a_changed_choice_kind_or_count_reports_divergence() {
    for (kind, wrong_kind) in [
        (ChoiceKind::Recipient, None),
        (ChoiceKind::Command, Some(ChoiceKind::Flow)),
    ] {
        let rec = seeded(3);
        let (n, choice) = first(&rec, kind);
        let mut trace: Vec<Choice> = rec.choices().collect();
        let recorded = match wrong_kind {
            Some(kind) => Choice { kind, ..choice },
            None => Choice {
                options: choice.options + 1,
                ..choice
            },
        };
        *trace.get_mut(n).expect("choice n") = recorded;
        let (out, again) = replayed(&mut Replay::new(*only_run(&rec).config(), trace));
        let SimExit::Diverged(d) = &out.exit else {
            panic!("expected a divergence, got {out}");
        };
        assert_eq!(
            (d.choice, d.recorded, d.offered),
            (n, Some(recorded), Some((kind, choice.options)))
        );
        assert_stopped_at(&rec, &again, d, n);
        assert_eq!(d.step, 1, "the first {kind} choice occurs on Started");
        let kind_name = |kind| match kind {
            ChoiceKind::Flow => "a flow",
            ChoiceKind::Recipient => "a recipient",
            ChoiceKind::Command => "a Command",
        };
        assert_eq!(
            d.to_string(),
            format!(
                "replay diverged at step {}, choice {n}: recorded {} of {} options, but the run offered {} of {} options",
                d.step,
                kind_name(recorded.kind),
                recorded.options,
                kind_name(kind),
                choice.options
            )
        );
    }
}

#[test]
fn a_tampered_pick_out_of_range_fails_the_replay_loudly() {
    let rec = seeded(2);
    let (n, choice) = first(&rec, ChoiceKind::Flow);
    let mut trace: Vec<Choice> = rec.choices().collect();
    trace.get_mut(n).expect("choice n").picked = choice.options;
    let (out, again) = replayed(&mut Replay::new(*only_run(&rec).config(), trace));
    let SimExit::Diverged(d) = &out.exit else {
        panic!("expected a divergence, not a fall back to option 0: {out}");
    };
    assert_eq!(d.choice, n);
    assert_eq!(d.offered, Some((ChoiceKind::Flow, choice.options)));
    assert_stopped_at(&rec, &again, d, n);
    assert!(d.to_string().contains("which is out of range"), "{d}");
}

#[test]
fn a_trace_too_short_or_too_long_fails_the_replay_loudly() {
    let rec = seeded(1);
    let all: Vec<Choice> = rec.choices().collect();

    // Asked for more choices than were recorded.
    let short = all.len() / 2;
    let (out, again) = replayed(&mut Replay::new(
        *only_run(&rec).config(),
        all.iter().copied().take(short),
    ));
    let SimExit::Diverged(d) = out.exit else {
        panic!("expected a divergence, got {out}");
    };
    assert_eq!((d.choice, d.recorded), (short, None));
    assert_stopped_at(&rec, &again, &d, short);
    assert!(
        d.to_string().contains("the recording had no more choices"),
        "{d}"
    );

    // Ended with recorded choices left over.
    let extra = Choice {
        kind: ChoiceKind::Flow,
        options: 2,
        picked: 1,
    };
    let (out, again) = replayed(&mut Replay::new(
        *only_run(&rec).config(),
        all.iter().copied().chain([extra]),
    ));
    let SimExit::Diverged(d) = out.exit else {
        panic!("expected a divergence, got {out}");
    };
    assert_eq!(
        (d.choice, d.recorded, d.offered),
        (all.len(), Some(extra), None)
    );
    // Everything before the end matched.
    assert_eq!(again.records, rec.records);
    assert!(
        d.to_string()
            .contains("the run ended without asking for it"),
        "{d}"
    );
}
