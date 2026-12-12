//! Two protocols for collecting the latest snapshot from each participant.

#![deny(dead_code)]
#![allow(clippy::expect_used, clippy::panic, reason = "test assertions")]

extern crate alloc;

use alloc::borrow::Cow;
use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use core::convert::Infallible;

use ganzir::{
    Adapter, Answer, App, AppBuilder, ExitReason, Logic, LogicDefinition, Origin, Out, Outside,
    Plugins, Reply, RequestId, Started, Stopping, Wiring,
};
use ganzir_ecosystem_sim::{Sim, SimCx, VirtualTime};
use ganzir_sim::{Record, Recorder, Replay, SimConfig, SimExit, run, run_replay};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Probe,
    Retire,
    AfterRetire,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Advance(Stage);

#[derive(Clone, Debug, PartialEq, Eq)]
struct Shown(Vec<u8>);

#[derive(Clone, Debug, PartialEq, Eq)]
struct OpenSession;

#[derive(Clone, Debug, PartialEq, Eq)]
struct SessionEnded;

#[derive(Clone, Debug, PartialEq, Eq)]
struct SetSnapshot {
    session: RequestId<OpenSession>,
    value: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SetResult {
    accepted: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Snapshot(Option<u8>);

#[derive(Clone, Debug, PartialEq, Eq)]
struct DisclosedForTest(RequestId<OpenSession>);

ganzir_macros::fact!(Stage, Shown, Snapshot, DisclosedForTest);
ganzir_macros::outcome!(Advance);
ganzir_macros::request!(OpenSession => SessionEnded, SetSnapshot => SetResult);
ganzir_macros::uses!(trait Sessions: Stage, Shown, OpenSession, SessionEnded, SetSnapshot, SetResult, DisclosedForTest);
ganzir_macros::uses!(trait Origins: Stage, Shown, Snapshot);

ganzir_macros::messages! {
    enum Msg {
        Stage(Stage),
        Advance(Advance),
        Shown(Shown),
        OpenSession(OpenSession),
        SessionEnded(SessionEnded),
        SetSnapshot(SetSnapshot),
        SetResult(SetResult),
        Snapshot(Snapshot),
        DisclosedForTest(DisclosedForTest),
    }
}

#[derive(Clone, Copy)]
struct Work {
    snapshots: [u8; 3],
    retires: bool,
}

const FIRST: Work = Work {
    snapshots: [10, 11, 12],
    retires: true,
};
const SECOND: Work = Work {
    snapshots: [20, 21, 22],
    retires: false,
};

fn shown(values: impl Iterator<Item = u8>) -> Shown {
    let mut values: Vec<_> = values.collect();
    values.sort_unstable();
    Shown(values)
}

#[derive(Default)]
struct SessionCollector(BTreeMap<RequestId<OpenSession>, Option<u8>>);

impl LogicDefinition for SessionCollector {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> Cow<'static, str> {
        "session collector".into()
    }
}

impl<M: Sessions> Logic<M> for SessionCollector {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(Self::open).on(Self::set).on(Self::cancel);
    }
}

impl SessionCollector {
    fn open<M: Sessions>(
        &mut self,
        _: &OpenSession,
        reply: Reply<OpenSession>,
        _: &mut Out<M, Self>,
    ) {
        self.0.insert(reply.id(), None);
    }

    fn set<M: Sessions>(
        &mut self,
        update: &SetSnapshot,
        reply: Reply<SetSnapshot>,
        out: &mut Out<M, Self>,
    ) {
        let accepted = if let Some(slot) = self.0.get_mut(&update.session) {
            *slot = Some(update.value);
            out.send(shown(self.0.values().filter_map(|value| *value)));
            true
        } else {
            false
        };
        out.respond(reply, SetResult { accepted });
    }

    fn cancel<M: Sessions>(&mut self, reply: Reply<OpenSession>, out: &mut Out<M, Self>) {
        self.0.remove(&reply.id());
        out.send(shown(self.0.values().filter_map(|value| *value)));
        out.stopped(reply);
    }
}

struct SessionParticipant {
    work: Work,
    session: Option<RequestId<OpenSession>>,
    disclose_for_test: bool,
}

impl LogicDefinition for SessionParticipant {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> Cow<'static, str> {
        "session participant".into()
    }
}

impl<M: Sessions> Logic<M> for SessionParticipant {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(Self::started)
            .on(Self::stage)
            .on(Self::stopping)
            .on(Self::session_ended)
            .on(Self::snapshot_answered);
    }
}

impl SessionParticipant {
    fn new(work: Work) -> Self {
        Self {
            work,
            session: None,
            disclose_for_test: false,
        }
    }

    fn started<M: Sessions>(&mut self, _: &Started, out: &mut Out<M, Self>) {
        // Only the requester and collector need the session ID. A Fact
        // discloses it to every handler of that type, and possession suffices
        // for SetSnapshot. The kernel checks ownership only when canceling.
        let session = out.request(OpenSession);
        self.session = Some(session);
        for value in self.work.snapshots {
            let _ = out.request(SetSnapshot { session, value });
        }
    }

    fn stage<M: Sessions>(&mut self, stage: &Stage, out: &mut Out<M, Self>) {
        if *stage == Stage::Retire && self.work.retires {
            self.close(out);
        }
        if let (Stage::Probe, true, Some(session)) = (*stage, self.disclose_for_test, self.session)
        {
            out.send(DisclosedForTest(session));
        }
    }

    fn stopping<M: Sessions>(&mut self, _: &Stopping, out: &mut Out<M, Self>) {
        self.close(out);
    }

    fn close<M: Sessions>(&mut self, out: &mut Out<M, Self>) {
        if let Some(session) = self.session.take() {
            out.cancel(session);
        }
    }

    fn session_ended<M: Sessions>(
        &mut self,
        _: Answer<'_, OpenSession>,
        id: RequestId<OpenSession>,
        _: &mut Out<M, Self>,
    ) {
        if self.session == Some(id) {
            self.session = None;
        }
    }

    fn snapshot_answered<M: Sessions>(
        &mut self,
        _: Answer<'_, SetSnapshot>,
        _: RequestId<SetSnapshot>,
        _: &mut Out<M, Self>,
    ) {
    }
}

#[derive(Default)]
struct OriginCollector(BTreeMap<Origin, u8>);

impl LogicDefinition for OriginCollector {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> Cow<'static, str> {
        "origin collector".into()
    }
}

impl<M: Origins> Logic<M> for OriginCollector {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on_with_origin(Self::snapshot);
    }
}

impl OriginCollector {
    fn snapshot<M: Origins>(
        &mut self,
        snapshot: &Snapshot,
        origin: Option<Origin>,
        out: &mut Out<M, Self>,
    ) {
        let Some(origin) = origin else { return };
        if let Some(value) = snapshot.0 {
            self.0.insert(origin, value);
        } else {
            self.0.remove(&origin);
        }
        out.send(shown(self.0.values().copied()));
    }
}

struct OriginParticipant {
    work: Work,
    active: bool,
}

impl LogicDefinition for OriginParticipant {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> Cow<'static, str> {
        "origin participant".into()
    }
}

impl<M: Origins> Logic<M> for OriginParticipant {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(Self::started).on(Self::stage).on(Self::stopping);
    }
}

impl OriginParticipant {
    fn new(work: Work) -> Self {
        Self {
            work,
            active: false,
        }
    }

    fn started<M: Origins>(&mut self, _: &Started, out: &mut Out<M, Self>) {
        self.active = true;
        for value in self.work.snapshots {
            out.send(Snapshot(Some(value)));
        }
    }

    fn stage<M: Origins>(&mut self, stage: &Stage, out: &mut Out<M, Self>) {
        if *stage == Stage::Retire && self.work.retires {
            self.close(out);
        }
    }

    fn stopping<M: Origins>(&mut self, _: &Stopping, out: &mut Out<M, Self>) {
        self.close(out);
    }

    fn close<M: Origins>(&mut self, out: &mut Out<M, Self>) {
        if self.active {
            self.active = false;
            out.send(Snapshot(None));
        }
    }
}

// The clock gives each step a quiescent boundary. Scheduler choices still
// interleave the participants' initial reports and the collector's replies.
struct Script;

impl LogicDefinition for Script {
    type Command = ();
    type Outcome = Advance;
    fn name() -> Cow<'static, str> {
        "script".into()
    }
}

impl Logic<Msg> for Script {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(Self::started).on(Self::advance);
    }
}

impl Script {
    fn started(&mut self, _: &Started, out: &mut Out<Msg, Self>) {
        out.command(());
    }

    fn advance(&mut self, advance: &Advance, out: &mut Out<Msg, Self>) {
        out.send(advance.0);
    }
}

struct Clock;
impl Adapter for Clock {
    type Ecosystem = Sim;
    type Command = ();
    type Outcome = Advance;

    fn execute(&mut self, (): (), cx: &mut SimCx<Advance>) {
        cx.schedule_at(VirtualTime(1), Advance(Stage::Probe));
        cx.schedule_at(VirtualTime(2), Advance(Stage::Retire));
        cx.schedule_at(VirtualTime(3), Advance(Stage::AfterRetire));
    }
}

// Test whether a disclosed session accepts a write from another plugin.
// Use the same value as the current snapshot so the probe leaves it intact.
#[derive(Default)]
struct SessionProbe(Option<RequestId<OpenSession>>);

impl LogicDefinition for SessionProbe {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> Cow<'static, str> {
        "session probe".into()
    }
}

impl Logic<Msg> for SessionProbe {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(Self::remember).on(Self::stage).on(Self::answered);
    }
}

impl SessionProbe {
    fn remember(&mut self, disclosed: &DisclosedForTest, out: &mut Out<Msg, Self>) {
        self.0 = Some(disclosed.0);
        self.submit(out);
    }

    fn stage(&mut self, stage: &Stage, out: &mut Out<Msg, Self>) {
        if *stage == Stage::AfterRetire {
            self.submit(out);
        }
    }

    fn submit(&self, out: &mut Out<Msg, Self>) {
        if let Some(session) = self.0 {
            let _ = out.request(SetSnapshot { session, value: 12 });
        }
    }

    fn answered(
        &mut self,
        _: Answer<'_, SetSnapshot>,
        _: RequestId<SetSnapshot>,
        _: &mut Out<Msg, Self>,
    ) {
    }
}

#[derive(Default)]
struct OriginProbe {
    enabled: bool,
    observed: Option<Origin>,
}

impl LogicDefinition for OriginProbe {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> Cow<'static, str> {
        "origin probe".into()
    }
}

impl Logic<Msg> for OriginProbe {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on_with_origin(Self::started)
            .on_with_origin(Self::snapshot)
            .on(Self::stage);
    }
}

impl OriginProbe {
    fn started(&mut self, _: &Started, origin: Option<Origin>, _: &mut Out<Msg, Self>) {
        assert!(origin.is_none());
    }

    fn snapshot(&mut self, snapshot: &Snapshot, origin: Option<Origin>, _: &mut Out<Msg, Self>) {
        if snapshot.0 == Some(12) && self.observed.is_none() {
            self.observed = origin;
        }
    }

    fn stage(&mut self, stage: &Stage, out: &mut Out<Msg, Self>) {
        if *stage == Stage::Probe && self.enabled && self.observed.is_some() {
            // Rebroadcast the same value, then withdraw. Both Facts arrive
            // under this probe's own origin.
            out.send(Snapshot(Some(12)));
            out.send(Snapshot(None));
        }
    }
}

fn sessions(probe: bool) -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>> {
    App::builder()
        .add_plugin(SessionCollector::default())
        .add_plugin(SessionParticipant {
            disclose_for_test: probe,
            ..SessionParticipant::new(FIRST)
        })
        .add_plugin(SessionParticipant::new(SECOND))
        .add_plugin(SessionProbe::default())
        .add_plugin((Script, Clock))
}

fn origins(probe: bool) -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>> {
    App::builder()
        .add_plugin(OriginCollector::default())
        .add_plugin(OriginParticipant::new(FIRST))
        .add_plugin(OriginParticipant::new(SECOND))
        .add_plugin(OriginProbe {
            enabled: probe,
            observed: None,
        })
        .add_plugin((Script, Clock))
}

fn config(seed: u64) -> SimConfig {
    SimConfig {
        seed,
        shutdown_at: Some(VirtualTime(4)),
        ..SimConfig::default()
    }
}

ganzir_test::determinism_test!(session_example_is_deterministic, sessions(false), config(0));
ganzir_test::determinism_test!(origin_example_is_deterministic, origins(false), config(0));

fn recorded<P: Plugins<Sim, Msg>>(
    app: impl Fn() -> AppBuilder<Sim, Msg, P>,
    seed: u64,
) -> Vec<Msg> {
    let mut rec = Recorder::new();
    let exit = run(app().build().expect("preflight"), config(seed), &mut rec);
    assert_eq!(exit.exit, SimExit::Exited(ExitReason::Clean), "seed {seed}");
    let runs = rec.runs().expect("a sim recording");
    let mut replay = Replay::from(runs.first().expect("the recorded run"));
    let mut again = Recorder::new();
    let exit = run_replay(
        app().build().expect("preflight"),
        &mut replay,
        &(),
        &mut again,
    );
    assert_eq!(exit.exit, SimExit::Exited(ExitReason::Clean), "seed {seed}");
    assert_eq!(again.records, rec.records, "seed {seed}");
    rec.records
        .into_iter()
        .filter_map(|record| match record {
            Record::Delivered(env) => Some(env.msg),
            _ => None,
        })
        .collect()
}

fn views(messages: &[Msg]) -> Vec<&[u8]> {
    messages
        .iter()
        .filter_map(|msg| match msg {
            Msg::Shown(Shown(values)) => Some(values.as_slice()),
            _ => None,
        })
        .collect()
}

fn results(messages: &[Msg]) -> Vec<bool> {
    messages
        .iter()
        .filter_map(|msg| match msg {
            Msg::SetResult(result) => Some(result.accepted),
            _ => None,
        })
        .collect()
}

fn windows(messages: &[Msg]) -> (&[Msg], &[Msg], &[Msg], &[Msg]) {
    let mut windows = messages.split(|msg| matches!(msg, Msg::Stage(_)));
    let initial = windows.next().expect("initial reports");
    let probe = windows.next().expect("probe stage");
    let retire = windows.next().expect("retirement stage");
    let after = windows.next().expect("after retirement");
    assert!(windows.next().is_none());
    (initial, probe, retire, after)
}

fn assert_latest_and_retired(initial: &[Msg], retire: &[Msg], after: &[Msg], seed: u64) {
    let mut first = None;
    let mut second = None;
    let expected: Vec<_> = initial
        .iter()
        .filter_map(|msg| {
            match msg {
                Msg::SetSnapshot(SetSnapshot { value, .. })
                | Msg::Snapshot(Snapshot(Some(value)))
                    if FIRST.snapshots.contains(value) =>
                {
                    first = Some(*value)
                }
                Msg::SetSnapshot(SetSnapshot { value, .. })
                | Msg::Snapshot(Snapshot(Some(value))) => {
                    second = Some(*value);
                }
                _ => return None,
            }
            Some(shown([first, second].into_iter().flatten()).0)
        })
        .collect();
    assert_eq!(expected.len(), 6, "seed {seed}");
    assert_eq!(
        expected.last().map(Vec::as_slice),
        Some([12, 22].as_slice()),
        "seed {seed}"
    );
    assert_eq!(views(initial), expected, "seed {seed}");
    assert_eq!(views(retire), [&[22]], "seed {seed}");
    assert_eq!(views(after), [&[]], "seed {seed}");
}

#[test]
fn sessions_keep_the_latest_snapshot_and_remove_it_on_cancel() {
    for seed in 0..64 {
        let messages = recorded(|| sessions(false), seed);
        let (initial, probe, retire, after) = windows(&messages);
        assert_latest_and_retired(initial, retire, after, seed);
        assert_eq!(results(initial), [true; 6], "seed {seed}");
        assert!(views(probe).is_empty(), "seed {seed}");
        assert!(
            messages
                .iter()
                .all(|msg| !matches!(msg, Msg::DisclosedForTest(_)))
        );
    }
}

#[test]
fn sessions_accept_a_disclosed_id_only_while_it_is_open() {
    for seed in 0..64 {
        let messages = recorded(|| sessions(true), seed);
        let (initial, probe, retire, after) = windows(&messages);
        assert_latest_and_retired(initial, retire, after, seed);
        assert_eq!(results(probe), [true], "seed {seed}");
        assert_eq!(views(probe), [&[12, 22]], "seed {seed}");
        assert_eq!(results(after), [false], "seed {seed}");
    }
}

#[test]
fn origins_keep_the_latest_snapshot_and_remove_it_on_withdrawal() {
    for seed in 0..64 {
        let messages = recorded(|| origins(false), seed);
        let (initial, probe, retire, after) = windows(&messages);
        assert_latest_and_retired(initial, retire, after, seed);
        assert!(views(probe).is_empty(), "seed {seed}");
    }
}

#[test]
fn copying_and_withdrawing_a_fact_only_changes_the_probes_row() {
    for seed in 0..64 {
        let messages = recorded(|| origins(true), seed);
        let (initial, probe, retire, after) = windows(&messages);
        assert_latest_and_retired(initial, retire, after, seed);
        assert_eq!(views(probe), [&[12, 12, 22][..], &[12, 22]], "seed {seed}");
    }
}

#[test]
fn a_fact_delivered_outside_an_application_has_no_origin() {
    let mut collector = OriginCollector::default();
    let handled = Outside::new()
        .deliver(
            &mut collector,
            Msg::Snapshot(Snapshot(Some(12))),
            None,
            false,
        )
        .expect("the collector handles snapshots");
    assert_eq!(handled.sent().count(), 0);
    assert!(collector.0.is_empty());
}
