//! The driver's flows, rounds and liveness and its settings,
//! driven by hand against a small Ecosystem with a `u64` clock.
// design-basis:flows-served-in-turn, design-basis:instance-id
#![allow(clippy::expect_used, clippy::panic, reason = "tests")]

extern crate alloc;

use core::convert::Infallible;
use core::fmt::Debug;
use core::marker::PhantomData;
use core::num::NonZeroU32;

use ganzir::{
    Adapter, App, AppBuilder, ChoicePoint, Contains, Driver, DriverSettings, Ecosystem, Envelope,
    ExitReason, Logic, LogicDefinition, Out, Outcome, Pick, PluginId, PluginOrder, Plugins,
    Progress, Route, Scheduler, Start, Started, Starting, Stopping, Wiring, Witness,
};
use proptest::prelude::*;

// ------------------------------------------------------------ the Ecosystem

/// Runs each Command at once; Outcomes wait in a `Vec`; the clock counts
/// milliseconds.
pub enum Here {}
impl Ecosystem for Here {
    type Cx<O> = Vec<O>;
    type Hub<M> = Vec<(PluginId, M)>;
    type Instant = u64;
    type Duration = u64;
    fn after(at: u64, d: u64) -> u64 {
        at.saturating_add(d)
    }
}

impl<M: 'static> ganzir::Executes<M> for Here {
    fn execute<A>(hub: &mut Self::Hub<M>, owner: PluginId, adapter: &mut A, cmd: A::Command)
    where
        A: Adapter<Ecosystem = Self>,
        M: Contains<A::Outcome>,
    {
        let mut cx = Vec::new();
        adapter.execute(cmd, &mut cx);
        hub.extend(cx.into_iter().map(|o| (owner, M::inject(o))));
    }
}

/// The settings every test here starts with unless it says otherwise. The
/// kernel has no defaults, so a test states every setting.
fn settings() -> DriverSettings<Here> {
    DriverSettings {
        starting_deadline: None,
        stopping_deadline: Some(25_000),
        quantum: NonZeroU32::MIN,
    }
}

// ---------------------------------------------------------------- messages

/// An Outcome for one talker: how many [`Said`] Facts to emit on it.
pub trait Tick: Outcome {
    /// The talker's position in every application here.
    const FROM: usize;
    fn count(&self) -> u8;
}
macro_rules! ticks {
    ($($t:ident = $i:expr),+) => {$(
        #[derive(Debug, Clone, PartialEq, Eq)]
        pub struct $t(pub u8);
        ganzir_macros::outcome!($t);
        impl Tick for $t {
            const FROM: usize = $i;
            fn count(&self) -> u8 {
                self.0
            }
        }
    )+};
}
ticks!(Tick0 = 0, Tick1 = 1, Tick2 = 2, Tick3 = 3);

/// Fact: emitted by talker `from`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    pub from: usize,
}
/// Fact: the flooder's, which it re-sends twice whenever it hears it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Flood;
/// Fact: the looper's, which it re-sends whenever it hears it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Again;
ganzir_macros::fact!(Said, Flood, Again);

ganzir_macros::messages! {
    pub enum Msg {
        Tick0(Tick0),
        Tick1(Tick1),
        Tick2(Tick2),
        Tick3(Tick3),
        Said(Said),
        Flood(Flood),
        Again(Again),
    }
}

// ----------------------------------------------------------------- plugins

/// Gives its adapter one Command on Starting, so a Witness learns its
/// [`PluginId`], and on each `T` emits `T::count()` [`Said`] Facts.
pub struct Talker<T>(PhantomData<T>);
impl<T: Tick> LogicDefinition for Talker<T> {
    type Command = ();
    type Outcome = T;
    /// One talker per `Tick`, so each is named for its position.
    fn name() -> alloc::borrow::Cow<'static, str> {
        format!("talker-{}", T::FROM).into()
    }
}
impl<T: Tick> Logic<Msg> for Talker<T>
where
    Msg: Contains<T>,
{
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Starting, out: &mut Out<Msg, Self>| out.command(()))
            .on(|_: &mut Self, t: &T, out: &mut Out<Msg, Self>| {
                for _ in 0..t.count() {
                    out.send::<Said>(Said { from: T::FROM });
                }
            });
    }
}
/// An adapter that reports nothing: its plugin's Outcomes are handed to
/// the driver directly, as `arrived`.
pub struct Mute<T>(PhantomData<T>);
impl<T: Tick> Adapter for Mute<T> {
    type Ecosystem = Here;
    type Command = ();
    type Outcome = T;
    fn execute(&mut self, _: (), _: &mut Vec<T>) {}
}
fn talker<T: Tick>() -> (Talker<T>, Mute<T>) {
    (Talker(PhantomData), Mute(PhantomData))
}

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

/// Floods its own flow from Started on: every Flood it hears, it sends two.
pub struct Flooder;
/// Keeps its own flow busy in Stopping: every Again it hears, it sends one.
pub struct Looper;
/// Holds Starting and Stopping forever.
pub struct Stubborn;
pure!(
    Flooder = "flooder",
    Looper = "looper",
    Stubborn = "stubborn"
);

impl Logic<Msg> for Flooder {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Started, out: &mut Out<Msg, Self>| out.send(Flood))
            .on(|_: &mut Self, _: &Flood, out: &mut Out<Msg, Self>| {
                out.send(Flood);
                out.send(Flood);
            });
    }
}
impl Logic<Msg> for Looper {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Stopping, out: &mut Out<Msg, Self>| out.send(Again))
            .on(|_: &mut Self, _: &Again, out: &mut Out<Msg, Self>| out.send(Again));
    }
}
impl Logic<Msg> for Stubborn {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Starting, out: &mut Out<Msg, Self>| {
            let _ = out.hold("setup");
        })
        .on(|_: &mut Self, _: &Stopping, out: &mut Out<Msg, Self>| {
            let _ = out.hold("cleanup");
        });
    }
}

// ----------------------------------------------------------------- harness

/// Records everything it sees.
#[derive(Default)]
struct Rec {
    delivered: Vec<Envelope<Msg>>,
    /// Every plugin that gave a Command, by index.
    ids: Vec<PluginId>,
    /// How many times the roster was given.
    started: usize,
    roster: Vec<PluginId>,
    /// How many choices it heard of.
    chose: usize,
}
impl Witness<Msg> for Rec {
    fn delivered(&mut self, env: &Envelope<Msg>) {
        self.delivered.push(env.clone());
    }
    fn commanded<C: Debug>(&mut self, plugin: PluginId, _: &C) {
        if !self.ids.contains(&plugin) {
            self.ids.push(plugin);
            self.ids.sort();
        }
    }
    fn started(&mut self, start: &Start<'_>) {
        self.started += 1;
        self.roster.extend(start.roster.iter().map(|(id, _)| id));
    }
    fn chose(&mut self, _: &ChoicePoint<'_>, _: usize) {
        self.chose += 1;
    }
}

/// A driver under test, with its Hub, Witness, clock and scheduler: plugin
/// order unless a test says otherwise.
struct Run<P, S = PluginOrder> {
    driver: Driver<Here, Msg, P>,
    hub: Vec<(PluginId, Msg)>,
    rec: Rec,
    now: u64,
    scheduler: S,
}
impl<P: Plugins<Here, Msg>> Run<P> {
    fn new(app: AppBuilder<Here, Msg, P>, settings: DriverSettings<Here>) -> Self {
        Run::with(app, settings, PluginOrder)
    }
}
impl<P: Plugins<Here, Msg>, S: Scheduler> Run<P, S> {
    fn with(app: AppBuilder<Here, Msg, P>, settings: DriverSettings<Here>, scheduler: S) -> Self {
        let mut run = Self {
            driver: app.build().expect("preflight").into_driver(),
            hub: Vec::new(),
            rec: Rec::default(),
            now: 0,
            scheduler,
        };
        assert!(run.driver.start(&mut run.rec, settings));
        run
    }
    /// One step at the current time, running its Commands at once.
    fn step(&mut self, arrived: Vec<(PluginId, Msg)>) -> Progress<u64> {
        let p = self
            .driver
            .step(self.now, arrived, &mut self.rec, &mut self.scheduler);
        self.driver
            .execute(&mut self.hub, &mut self.rec, &mut self.scheduler);
        p
    }
    /// Steps until Started has been delivered.
    fn until_running(&mut self) {
        for _ in 0..100 {
            self.step(Vec::new());
            if self.has_delivered(|m| matches!(m, Msg::Started(_))) {
                return;
            }
        }
        panic!("Started was never delivered");
    }
    /// Steps until nothing is left to deliver.
    fn until_idle(&mut self) {
        for _ in 0..100_000 {
            if let Progress::Idle { .. } = self.step(Vec::new()) {
                return;
            }
        }
        panic!("never idle");
    }
    fn has_delivered(&self, f: impl Fn(&Msg) -> bool) -> bool {
        self.rec.delivered.iter().any(|e| f(&e.msg))
    }
    /// The talker at `index`.
    fn id(&self, index: usize) -> PluginId {
        *self
            .rec
            .ids
            .iter()
            .find(|p| p.index() == index)
            .expect("the talker gave its Command on Starting")
    }
    /// Hands in `msg` as `owner`'s Outcome, then counts the deliveries
    /// before it is delivered.
    fn waits_for(&mut self, mut arrived: Vec<(PluginId, Msg)>, msg: &Msg) -> usize {
        let before = self.rec.delivered.len();
        for _ in 0..10_000 {
            self.step(core::mem::take(&mut arrived));
            if let Some(at) = self.rec.delivered.get(before..).and_then(|new| {
                new.iter()
                    .position(|e| &e.msg == msg && matches!(e.route, Route::Outcome { .. }))
            }) {
                return at;
            }
        }
        panic!("{msg:?} never delivered");
    }
}

fn with_quantum(q: u32) -> DriverSettings<Here> {
    DriverSettings {
        quantum: NonZeroU32::new(q).expect("positive"),
        ..settings()
    }
}

// ------------------------------------------------------------------- tests

#[test]
fn driver_settings_compare_every_field() {
    let baseline = settings();
    assert_eq!(baseline, settings());
    for changed in [
        DriverSettings {
            starting_deadline: Some(1),
            ..baseline
        },
        DriverSettings {
            stopping_deadline: None,
            ..baseline
        },
        with_quantum(2),
    ] {
        assert_ne!(baseline, changed);
    }
    assert_eq!(
        format!("{baseline:?}"),
        "DriverSettings { starting_deadline: None, stopping_deadline: Some(25000), quantum: 1 }"
    );
}

#[test]
fn start_gives_the_roster_once_and_delivers_nothing() {
    let mut driver = App::<Here, Msg>::builder()
        .add_plugin(Looper)
        .build()
        .expect("preflight")
        .into_driver();
    let mut rec = Rec::default();
    let settings = with_quantum(3);
    assert!(driver.start(&mut rec, settings));
    assert!(rec.delivered.is_empty());
    assert_eq!(rec.started, 1);
    // A second start changes nothing and gives nothing.
    assert!(!driver.start(&mut rec, settings));
    assert_eq!(rec.started, 1);
}

#[test]
fn a_passed_deadline_is_seen_while_the_queue_never_empties() {
    let settings = DriverSettings {
        stopping_deadline: Some(10),
        ..settings()
    };
    let mut run = Run::new(App::builder().add_plugin(Looper), settings);
    run.until_running();
    run.driver.request_shutdown();
    let mut stopping_from = None;
    for now in 0..1_000 {
        run.now = now;
        match run.step(Vec::new()) {
            Progress::Delivered { .. } => {
                // Delivering ShutdownRequested while Running enters
                // Stopping, and the phase began at the next step. Stopping
                // itself can be delivered later, after the Looper's turn.
                let entered = run
                    .rec
                    .delivered
                    .last()
                    .is_some_and(|e| matches!(e.msg, Msg::ShutdownRequested(_)));
                if stopping_from.is_none() && entered {
                    stopping_from = Some(now + 1);
                }
            }
            Progress::Exited(reason) => {
                assert_eq!(
                    reason,
                    ExitReason::ShutdownDeadlineExceeded {
                        outstanding: vec![]
                    }
                );
                assert_eq!(Some(now), stopping_from.map(|t| t + 10));
                return;
            }
            Progress::Idle { .. } => panic!("the Looper's flow emptied at {now}"),
        }
    }
    panic!("the deadline was never seen");
}

#[test]
fn a_deadline_discards_commands_the_runtime_has_not_executed() {
    struct MustNotRun;
    impl Adapter for MustNotRun {
        type Ecosystem = Here;
        type Command = ();
        type Outcome = Tick0;
        fn execute(&mut self, (): (), _: &mut Vec<Tick0>) {
            panic!("an adapter executed after exit");
        }
    }
    let app = App::builder().add_plugin((Talker::<Tick0>(PhantomData), MustNotRun));
    let mut run = Run::new(
        app,
        DriverSettings {
            starting_deadline: Some(1),
            ..settings()
        },
    );
    assert!(matches!(
        run.driver.step(0, [], &mut run.rec, &mut run.scheduler),
        Progress::Delivered { .. }
    ));
    assert_eq!(run.rec.ids.len(), 1);
    run.now = 1;
    assert!(matches!(
        run.step(Vec::new()),
        Progress::Exited(ExitReason::StartupDeadlineExceeded { .. })
    ));
}

#[test]
fn idle_wakes_at_the_deadline() {
    let settings = DriverSettings {
        starting_deadline: Some(500),
        ..settings()
    };
    let mut run = Run::new(App::builder().add_plugin(Stubborn), settings);
    run.now = 7;
    assert!(matches!(run.step(Vec::new()), Progress::Delivered { .. }));
    run.now = 100;
    assert_eq!(run.step(Vec::new()), Progress::Idle { wake_at: Some(507) });
    run.now = 507;
    let progress = run.step(Vec::new());
    let Progress::Exited(ExitReason::StartupDeadlineExceeded { outstanding }) = &progress else {
        panic!("{progress:?}");
    };
    let holds: Vec<_> = outstanding
        .iter()
        .map(|h| (h.plugin.name.as_ref(), h.label))
        .collect();
    assert_eq!(holds, [("stubborn", "setup")]);
}

#[test]
fn a_starting_deadline_of_none_waits_on_its_holds() {
    let settings = DriverSettings {
        starting_deadline: None,
        stopping_deadline: None,
        ..settings()
    };
    // Starting, held forever.
    let mut driver = App::<Here, Msg>::builder()
        .add_plugin(Stubborn)
        .build()
        .expect("preflight")
        .into_driver();
    let mut rec = Rec::default();
    driver.start(&mut rec, settings);
    assert!(matches!(
        driver.step(0, None, &mut rec, &mut PluginOrder),
        Progress::Delivered { .. }
    ));
    for now in [1, 1_000_000, u64::MAX] {
        assert_eq!(
            driver.step(now, None, &mut rec, &mut PluginOrder),
            Progress::Idle { wake_at: None }
        );
    }
    // Still Starting: neither Started nor Stopping was delivered.
    let names: Vec<_> = rec.delivered.iter().map(|e| e.msg.clone()).collect();
    assert!(matches!(names.as_slice(), [Msg::Starting(_)]), "{names:?}");
}

#[test]
fn a_stopping_deadline_of_none_waits_on_its_holds() {
    /// Holds only in Stopping.
    pub struct Cleaner;
    pure!(Cleaner = "cleaner");
    impl Logic<Msg> for Cleaner {
        fn wire(w: &mut Wiring<Self, Msg>) {
            w.on(|_: &mut Self, _: &Stopping, out: &mut Out<Msg, Self>| {
                let _ = out.hold("cleanup");
            });
        }
    }
    let settings = DriverSettings {
        stopping_deadline: None,
        ..settings()
    };
    let mut run = Run::new(App::builder().add_plugin(Cleaner), settings);
    run.until_running();
    run.driver.request_shutdown();
    run.until_idle();
    assert!(run.has_delivered(|m| matches!(m, Msg::Stopping(_))));
    for now in [1_000_000, u64::MAX] {
        run.now = now;
        assert_eq!(run.step(Vec::new()), Progress::Idle { wake_at: None });
    }
}

#[test]
fn an_outcome_is_delivered_within_one_round_while_another_plugin_emits_a_flood() {
    for q in [1, 3] {
        let mut run = Run::new(
            App::builder()
                .add_plugin(talker::<Tick0>())
                .add_plugin(Flooder),
            with_quantum(q),
        );
        run.until_running();
        for _ in 0..50 {
            run.step(Vec::new());
        }
        let quiet = run.id(0);
        // Two flows wait: the Flooder's and the quiet talker's.
        let waits = run.waits_for(vec![(quiet, Msg::Tick0(Tick0(0)))], &Msg::Tick0(Tick0(0)));
        assert!(waits <= q as usize, "quantum {q}: waited {waits}");
    }
}

#[test]
fn an_outcome_is_delivered_within_one_round_after_a_large_arrived_batch() {
    for q in [1, 3] {
        let mut run = Run::new(
            App::builder()
                .add_plugin(talker::<Tick0>())
                .add_plugin(talker::<Tick1>()),
            with_quantum(q),
        );
        run.until_running();
        let (quiet, loud) = (run.id(0), run.id(1));
        let flood = || (0..10_000).map(|_| (loud, Msg::Tick1(Tick1(1))));
        // The loud flow takes its turn first, then more of the flood
        // arrives in the same batch as the quiet talker's Outcome, ahead of
        // it.
        run.step(flood().collect());
        let mut arrived: Vec<_> = flood().collect();
        arrived.push((quiet, Msg::Tick0(Tick0(0))));
        let waits = run.waits_for(arrived, &Msg::Tick0(Tick0(0)));
        assert!(waits <= q as usize, "quantum {q}: waited {waits}");
    }
}

#[test]
fn an_outcome_of_a_type_its_owner_does_not_declare_is_dropped() {
    let mut run = Run::new(
        App::builder()
            .add_plugin(talker::<Tick0>())
            .add_plugin(talker::<Tick1>()),
        settings(),
    );
    run.until_running();
    let (zero, one) = (run.id(0), run.id(1));
    run.step(vec![
        // Tick1 is the other talker's Outcome.
        (zero, Msg::Tick1(Tick1(1))),
        // A Fact is no adapter's Outcome.
        (zero, Msg::Said(Said { from: 0 })),
        (one, Msg::Tick1(Tick1(0))),
    ]);
    run.until_idle();
    let outcomes: Vec<_> = run
        .rec
        .delivered
        .iter()
        .filter(|e| matches!(e.route, Route::Outcome { .. }))
        .collect();
    assert!(
        matches!(outcomes.as_slice(), [e] if e.route == Route::Outcome { to: one }),
        "{outcomes:?}"
    );
    assert!(!run.has_delivered(|m| matches!(m, Msg::Said(_))));
}

/// Each sender's flow: a plugin's index, or `None` for the kernel.
fn sender(e: &Envelope<Msg>) -> Option<usize> {
    match (&e.route, &e.msg) {
        (Route::Outcome { to }, _) => Some(to.index()),
        (_, Msg::Said(s)) => Some(s.from),
        _ => None,
    }
}

proptest! {
    #[test]
    fn a_message_at_the_front_of_a_quiet_flow_waits_at_most_a_round(
        q in 1_u32..=4,
        warmup in 0_usize..30,
        floods in proptest::collection::vec(1_usize..200, 3),
    ) {
        let mut run = Run::new(
            App::builder()
                .add_plugin(talker::<Tick0>())
                .add_plugin(talker::<Tick1>())
                .add_plugin(talker::<Tick2>())
                .add_plugin(talker::<Tick3>())
                .add_plugin(Flooder),
            with_quantum(q),
        );
        run.until_running();
        let mut arrived = Vec::new();
        for (talker, n) in floods.iter().enumerate() {
            let owner = run.id(talker + 1);
            for _ in 0..*n {
                arrived.push(match talker {
                    0 => (owner, Msg::Tick1(Tick1(1))),
                    1 => (owner, Msg::Tick2(Tick2(1))),
                    _ => (owner, Msg::Tick3(Tick3(1))),
                });
            }
        }
        run.step(arrived);
        for _ in 0..warmup {
            run.step(Vec::new());
        }
        let quiet = run.id(0);
        let waits = run.waits_for(vec![(quiet, Msg::Tick0(Tick0(0)))], &Msg::Tick0(Tick0(0)));
        // At most five flows wait: four talkers and the Flooder.
        prop_assert!(waits <= 4 * q as usize, "quantum {}: waited {}", q, waits);
    }

    #[test]
    fn each_senders_order_holds(
        q in 1_u32..=4,
        batches in proptest::collection::vec(
            proptest::collection::vec((0_usize..4, 0_u8..4), 0..20),
            1..30,
        ),
    ) {
        let mut run = Run::new(
            App::builder()
                .add_plugin(talker::<Tick0>())
                .add_plugin(talker::<Tick1>())
                .add_plugin(talker::<Tick2>())
                .add_plugin(talker::<Tick3>()),
            with_quantum(q),
        );
        run.until_running();
        let ids: Vec<_> = (0..4).map(|i| run.id(i)).collect();
        for batch in batches {
            let arrived = batch
                .into_iter()
                .filter_map(|(t, n)| {
                    let owner = *ids.get(t)?;
                    Some(match t {
                        0 => (owner, Msg::Tick0(Tick0(n))),
                        1 => (owner, Msg::Tick1(Tick1(n))),
                        2 => (owner, Msg::Tick2(Tick2(n))),
                        _ => (owner, Msg::Tick3(Tick3(n))),
                    })
                })
                .collect();
            run.step(arrived);
        }
        run.until_idle();

        let delivered = &run.rec.delivered;
        // Each sender's Envelopes are delivered in the order it sent them.
        for s in [None, Some(0), Some(1), Some(2), Some(3)] {
            let seqs: Vec<u64> = delivered
                .iter()
                .filter(|e| sender(e) == s)
                .map(|e| e.seq)
                .collect();
            prop_assert!(seqs.windows(2).all(|w| w.first() < w.get(1)), "{:?}: {:?}", s, seqs);
        }
        // A Message's cause was delivered before it.
        for (i, e) in delivered.iter().enumerate() {
            if let Some(cause) = e.cause {
                let earlier = delivered.get(..i).unwrap_or_default();
                prop_assert!(earlier.iter().any(|c| c.seq == cause), "{:?}", e);
            }
        }
    }
}

// ------------------------------------------------------- the choice point

/// Option 0 at every choice point, but asked: plugin order through the
/// exploring path.
// design-basis:choice-points
struct First;
impl Scheduler for First {
    fn choose(&mut self, _: &ChoicePoint<'_>) -> Pick {
        Pick::Index(0)
    }
}

/// Four talkers that each command on Starting, so Starting has four
/// handlers and four plugins have a Command waiting at once, and a Flooder,
/// so several flows wait together: run at quantum `q` until each talker has
/// heard its Tick and said `said[i]` Facts, and 200 steps more.
fn busy<S: Scheduler>(scheduler: S, q: u32, said: [u8; 4]) -> Run<impl Plugins<Here, Msg>, S> {
    let mut run = Run::with(
        App::builder()
            .add_plugin(talker::<Tick0>())
            .add_plugin(talker::<Tick1>())
            .add_plugin(talker::<Tick2>())
            .add_plugin(talker::<Tick3>())
            .add_plugin(Flooder),
        with_quantum(q),
        scheduler,
    );
    run.until_running();
    let [a, b, c, d] = said;
    let ticks = vec![
        (run.id(0), Msg::Tick0(Tick0(a))),
        (run.id(1), Msg::Tick1(Tick1(b))),
        (run.id(2), Msg::Tick2(Tick2(c))),
        (run.id(3), Msg::Tick3(Tick3(d))),
    ];
    run.step(ticks);
    for _ in 0..200 {
        run.step(Vec::new());
    }
    run
}

#[test]
fn a_new_round_is_offered_after_every_owed_flow_delivers() {
    #[derive(Default)]
    struct RoundChoices(Vec<(u64, bool)>);
    impl Scheduler for RoundChoices {
        fn choose(&mut self, point: &ChoicePoint<'_>) -> Pick {
            let ChoicePoint::Flow {
                round,
                eligible,
                new_round,
            } = point
            else {
                return Pick::Index(0);
            };
            self.0.push((*round, *new_round));
            Pick::Index(match self.0.len() {
                1 | 3 => eligible.len() - 1,
                4 => eligible.len(),
                _ => 0,
            })
        }
    }
    let mut run = Run::with(
        App::builder()
            .add_plugin(talker::<Tick0>())
            .add_plugin(talker::<Tick1>()),
        with_quantum(3),
        RoundChoices::default(),
    );
    let [first, second] = run.rec.roster[..] else {
        panic!("expected two talkers")
    };
    assert!(matches!(
        run.step(vec![
            (first, Msg::Tick0(Tick0(2))),
            (second, Msg::Tick1(Tick1(2))),
        ]),
        Progress::Delivered { .. }
    ));
    for _ in 0..3 {
        assert!(matches!(run.step(Vec::new()), Progress::Delivered { .. }));
    }
    assert_eq!(
        run.scheduler.0,
        [(0, false), (0, false), (0, false), (0, true), (1, false)]
    );
}

#[test]
fn choosing_the_option_count_falls_back_to_option_zero() {
    struct OutOfRange;
    impl Scheduler for OutOfRange {
        fn choose(&mut self, point: &ChoicePoint<'_>) -> Pick {
            Pick::Index(point.len())
        }
    }
    let asked = busy(OutOfRange, 2, [3, 2, 1, 4]);
    let first = busy(First, 2, [3, 2, 1, 4]);
    assert_eq!(asked.rec.delivered, first.rec.delivered);
}

#[test]
fn plugin_order_and_borrowed_schedulers_pick_their_documented_options() {
    struct Last;
    impl Scheduler for Last {
        fn choose(&mut self, point: &ChoicePoint<'_>) -> Pick {
            Pick::Index(point.len() - 1)
        }
    }
    let empty = ChoicePoint::Flow {
        round: 0,
        eligible: &[],
        new_round: false,
    };
    assert!(empty.is_empty());
    let point = ChoicePoint::Flow {
        round: 0,
        eligible: &[0, 1, 2],
        new_round: false,
    };
    assert!(!point.is_empty());
    assert_eq!(PluginOrder.choose(&point), Pick::Index(0));
    assert_eq!(
        <&mut Last as Scheduler>::choose(&mut &mut Last, &point),
        Pick::Index(2)
    );
}

#[test]
fn under_plugin_order_the_witness_never_hears_a_choice() {
    let run = busy(PluginOrder, 2, [3, 2, 1, 4]);
    assert!(run.rec.delivered.len() > 100, "{}", run.rec.delivered.len());
    assert_eq!(run.rec.chose, 0);
    // The same application, asked at every choice point, offers choices.
    assert!(busy(First, 2, [3, 2, 1, 4]).rec.chose > 0);
}

proptest! {
    #[test]
    fn option_zero_at_every_choice_is_plugin_order(
        q in 1_u32..=4,
        said in proptest::array::uniform4(0_u8..6),
    ) {
        let fast = busy(PluginOrder, q, said);
        let asked = busy(First, q, said);
        prop_assert_eq!(&asked.rec.delivered, &fast.rec.delivered);
        prop_assert_eq!(&asked.rec.ids, &fast.rec.ids);
    }
}

#[test]
fn halting_at_a_recipient_choice_skips_the_remaining_handlers() {
    #[derive(Default)]
    struct HaltAtSecondRecipient(usize);

    impl Scheduler for HaltAtSecondRecipient {
        fn choose(&mut self, point: &ChoicePoint<'_>) -> Pick {
            if matches!(point, ChoicePoint::Recipient { .. }) {
                self.0 += 1;
                if self.0 == 2 {
                    return Pick::Halt;
                }
            }
            Pick::Index(0)
        }
    }

    let mut run = Run::with(
        App::builder()
            .add_plugin(talker::<Tick0>())
            .add_plugin(talker::<Tick1>())
            .add_plugin(talker::<Tick2>()),
        settings(),
        HaltAtSecondRecipient::default(),
    );
    for _ in 0..3 {
        assert_eq!(run.step(Vec::new()), Progress::Exited(ExitReason::Halted));
    }

    assert_eq!(run.scheduler.0, 2);
    assert_eq!(run.rec.chose, 1);
    assert_eq!(Some(run.rec.ids.as_slice()), run.rec.roster.get(..1));
    assert!(matches!(run.rec.delivered.as_slice(), [env] if matches!(env.msg, Msg::Starting(_))));
}

#[test]
fn halting_at_a_command_choice_skips_the_remaining_adapters() {
    #[derive(Default)]
    struct HaltAtSecondCommand(usize);

    impl Scheduler for HaltAtSecondCommand {
        fn choose(&mut self, point: &ChoicePoint<'_>) -> Pick {
            if matches!(point, ChoicePoint::Command { .. }) {
                self.0 += 1;
                if self.0 == 2 {
                    return Pick::Halt;
                }
            }
            Pick::Index(0)
        }
    }

    struct Reports<T>(T);

    impl<T: Tick + Clone> Adapter for Reports<T> {
        type Ecosystem = Here;
        type Command = ();
        type Outcome = T;

        fn execute(&mut self, _: (), cx: &mut Vec<T>) {
            cx.push(self.0.clone());
        }
    }

    let mut run = Run::with(
        App::builder()
            .add_plugin((Talker(PhantomData), Reports(Tick0(0))))
            .add_plugin((Talker(PhantomData), Reports(Tick1(0))))
            .add_plugin((Talker(PhantomData), Reports(Tick2(0)))),
        settings(),
        HaltAtSecondCommand::default(),
    );

    assert!(matches!(run.step(Vec::new()), Progress::Delivered { .. }));
    for _ in 0..3 {
        assert_eq!(run.step(Vec::new()), Progress::Exited(ExitReason::Halted));
    }

    assert_eq!(run.scheduler.0, 2);
    assert_eq!(run.rec.chose, 3);
    assert_eq!(run.rec.ids, run.rec.roster);
    assert!(matches!(run.rec.delivered.as_slice(), [env] if matches!(env.msg, Msg::Starting(_))));
    assert!(
        matches!(run.hub.as_slice(), [(id, Msg::Tick0(Tick0(0)))] if Some(id) == run.rec.roster.first())
    );
}
