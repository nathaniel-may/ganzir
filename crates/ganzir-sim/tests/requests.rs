//! `RequestId`s, a requester's own `SentRequests`, and cancellation,
//! driven
//! under simulation with small job providers whose adapter finishes each job
//! after the delay it asks for. Each Request gets one terminal answer, its
//! Response or a `Canceled`, decided by whichever of the Response and the
//! Cancel the driver absorbs first. Every sim case runs under several seeds.
// design-basis:request-lifecycle#request-correlation, design-basis:request-lifecycle#one-terminal-answer, design-basis:order-independence
#![allow(clippy::expect_used, clippy::panic, reason = "tests")]

extern crate alloc;

use core::convert::Infallible;

use ganzir::{
    Adapter, Answer, App, AppBuilder, Cancel, Canceled, Cancellation, ExitReason, HoldKey, Logic,
    LogicDefinition, Miswired, Out, Plugins, PreflightError, Reply, RequestId, Route, Started,
    Stopping, Wiring,
};
use ganzir_ecosystem_sim::{Sim, SimCx, VirtualTime};
use ganzir_requests::{OpenRequests, SentRequests};
use ganzir_sim::{Recorder, SimConfig, SimExit, SimRun, run};

/// Request: finish after `ms` virtual milliseconds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    ms: u64,
}
/// Response to [`Job`]: the virtual time it finished.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobDone {
    at: u64,
}
ganzir_macros::request!(Job => JobDone);

/// A second protocol: the inner Request a forwarder sends on, and a second
/// type for a provider that handles two.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ping;
/// Response to [`Ping`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pong;
ganzir_macros::request!(Ping => Pong);

/// The providers' adapter Outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finished {
    reply: Reply<Job>,
    at: u64,
}
ganzir_macros::outcome!(Finished);

/// Fact: what requesters heard and providers did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Got {
    /// A requester got its Job's Response.
    Done(RequestId<Job>, u64),
    /// A requester's Job ended without a Response.
    Canceled(RequestId<Job>, Canceled),
    /// The Jobs in a requester's own table.
    Pending(Vec<RequestId<Job>>),
    /// A provider has the Job open.
    Open,
    /// A provider's cancel handler ran.
    CancelHandled(RequestId<Job>),
    /// A provider released its Stopping Hold.
    Released,
    /// A requester's note to itself, on its own flow.
    Probe,
}
ganzir_macros::fact!(Got);

ganzir_macros::messages! {
    pub enum Msg {
        Job(Job),
        JobDone(JobDone),
        Got(Got),
        Ping(Ping),
        Pong(Pong),
        Finished(Finished),
    }
}

/// Finishes each Job `ms` after it runs.
struct Clock;
impl Adapter for Clock {
    type Ecosystem = Sim;
    type Command = (u64, Reply<Job>);
    type Outcome = Finished;
    fn execute(&mut self, (ms, reply): (u64, Reply<Job>), cx: &mut SimCx<Finished>) {
        let at = cx.now().0.saturating_add(ms);
        cx.schedule_at(VirtualTime(at), Finished { reply, at });
    }
}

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

/// Declares a logic with the [`Clock`] adapter's Command and Outcome.
macro_rules! clocked {
    ($($logic:ty = $name:literal),+ $(,)?) => {$(
        impl LogicDefinition for $logic {
            type Command = (u64, Reply<Job>);
            type Outcome = Finished;
            fn name() -> alloc::borrow::Cow<'static, str> {
                $name.into()
            }
        }
    )+};
}

/// Does Jobs, with no cancel handler.
#[derive(Default)]
struct Plain {
    jobs: OpenRequests<Job>,
}
clocked!(Plain = "plain");
impl Logic<Msg> for Plain {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(Self::on_job).on(Self::on_finished);
    }
}
impl Plain {
    fn on_job(&mut self, j: &Job, reply: Reply<Job>, out: &mut Out<Msg, Self>) {
        self.jobs.insert(reply, ());
        out.command((j.ms, reply));
    }
    fn on_finished(&mut self, f: &Finished, out: &mut Out<Msg, Self>) {
        self.jobs.respond(out, f.reply.id(), JobDone { at: f.at });
    }
}
fn plain() -> (Plain, Clock) {
    (Plain::default(), Clock)
}

/// Does Jobs, and on a Cancel asks its adapter to stop the Job, which
/// takes 5 ms; a stop during Stopping places a Hold until it is done. With
/// `STOPS` false it lets the Job finish instead.
struct Stopper<const STOPS: bool> {
    /// Each open Job, and whether it is being stopped.
    jobs: OpenRequests<Job, bool>,
    hold: Option<HoldKey>,
}
fn stopper<const STOPS: bool>() -> (Stopper<STOPS>, Clock) {
    (
        Stopper {
            jobs: OpenRequests::new(),
            hold: None,
        },
        Clock,
    )
}
impl<const STOPS: bool> LogicDefinition for Stopper<STOPS> {
    type Command = (u64, Reply<Job>);
    type Outcome = Finished;
    fn name() -> alloc::borrow::Cow<'static, str> {
        "stopper".into()
    }
}
impl<const STOPS: bool> Logic<Msg> for Stopper<STOPS> {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(Self::on_job).on(Self::on_finished).on(Self::on_cancel);
    }
}
impl<const STOPS: bool> Stopper<STOPS> {
    fn on_job(&mut self, j: &Job, reply: Reply<Job>, out: &mut Out<Msg, Self>) {
        self.jobs.insert(reply, false);
        out.command((j.ms, reply));
    }
    fn on_cancel(&mut self, reply: Reply<Job>, out: &mut Out<Msg, Self>) {
        out.send(Got::CancelHandled(reply.id()));
        if let (true, Some((job, stopping))) = (STOPS, self.jobs.get_mut(reply.id())) {
            *stopping = true;
            self.hold = out.hold("stopping a Job");
            out.command((5, job));
        }
    }
    fn on_finished(&mut self, f: &Finished, out: &mut Out<Msg, Self>) {
        // The first Outcome for a Job ends it; adapters straggle.
        let Some((_, &stopping)) = self.jobs.get(f.reply.id()) else {
            return;
        };
        if stopping {
            self.jobs.stopped(out, f.reply.id());
            if let Some(k) = self.hold.take() {
                out.release(k);
            }
        } else {
            self.jobs.respond(out, f.reply.id(), JobDone { at: f.at });
        }
    }
}

/// When a [`Client`] cancels its one Job.
#[derive(Clone, Copy, PartialEq, Eq)]
enum When {
    /// In the handler that sent it.
    AtOnce,
    /// On Stopping.
    OnStopping,
}

/// Sends one Job of `ms` once Started, cancels it `CANCELS` times at once,
/// `when` says, and records its one answer.
struct Client<const CANCELS: u8> {
    ms: u64,
    when: When,
    job: Option<RequestId<Job>>,
}
fn client<const CANCELS: u8>(ms: u64) -> Client<CANCELS> {
    Client {
        ms,
        when: When::AtOnce,
        job: None,
    }
}
impl<const CANCELS: u8> LogicDefinition for Client<CANCELS> {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> alloc::borrow::Cow<'static, str> {
        "client".into()
    }
}
impl<const CANCELS: u8> Logic<Msg> for Client<CANCELS> {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(Self::on_started)
            .on(Self::on_stopping)
            .on(Self::on_answer);
    }
}
impl<const CANCELS: u8> Client<CANCELS> {
    fn on_started(&mut self, _: &Started, out: &mut Out<Msg, Self>) {
        let id = out.request(Job { ms: self.ms });
        self.job = Some(id);
        if self.when == When::AtOnce {
            for _ in 0..CANCELS {
                out.cancel(id);
            }
        }
    }
    fn on_stopping(&mut self, _: &Stopping, out: &mut Out<Msg, Self>) {
        if let (When::OnStopping, Some(id)) = (self.when, self.job) {
            for _ in 0..CANCELS {
                out.cancel(id);
            }
        }
    }
    fn on_answer(&mut self, a: Answer<'_, Job>, id: RequestId<Job>, out: &mut Out<Msg, Self>) {
        self.job = None;
        out.send(answer_got(a, id));
    }
}

/// What a requester records for its Job's one answer.
fn answer_got(a: Answer<'_, Job>, id: RequestId<Job>) -> Got {
    match a {
        Answer::Response(d) => Got::Done(id, d.at),
        Answer::Canceled(how) => Got::Canceled(id, how),
    }
}

/// The seeds every sim case runs under.
const SEEDS: core::ops::Range<u64> = 0..16;

/// Run under simulation with `seed` until a shutdown at 1 s, recording
/// everything a Witness sees. Every Request has at most one terminal answer
/// on `Route::Response`, whatever the order.
fn record<P: Plugins<Sim, Msg>>(
    app: AppBuilder<Sim, Msg, P>,
    seed: u64,
) -> (SimRun, Recorder<Msg>) {
    let cfg = SimConfig {
        seed,
        shutdown_at: Some(VirtualTime(1_000)),
        ..SimConfig::default()
    };
    let mut rec = Recorder::new();
    let out = run(app.build().expect("preflight"), cfg, &mut rec);
    for id in request_ids(&rec) {
        let answers = rec
            .delivered()
            .filter(|e| matches!(e.route, Route::Response { id: a, .. } if a == id))
            .count();
        assert!(
            answers <= 1,
            "seed {seed}: Request {id} answered {answers} times"
        );
    }
    (out, rec)
}

fn exit(out: &SimRun) -> &ExitReason {
    match &out.exit {
        SimExit::Exited(reason) => reason,
        other => panic!("expected an exit, got {other:?}"),
    }
}

/// Every `Got` emitted, in delivery order.
fn got(rec: &Recorder<Msg>) -> Vec<Got> {
    rec.delivered()
        .filter_map(|e| match &e.msg {
            Msg::Got(g) => Some(g.clone()),
            _ => None,
        })
        .collect()
}

/// The ids of every Request sent, from the Witness's view.
fn request_ids(rec: &Recorder<Msg>) -> Vec<u64> {
    rec.delivered()
        .filter_map(|e| match e.route {
            Route::Request { id, .. } => Some(id),
            _ => None,
        })
        .collect()
}

/// The requester-side answers in `g`, and how many cancel handler runs.
fn answers(g: &[Got]) -> (Vec<Got>, usize) {
    let a = g
        .iter()
        .filter(|g| matches!(g, Got::Done(..) | Got::Canceled(..)))
        .cloned()
        .collect();
    let h = g
        .iter()
        .filter(|g| matches!(g, Got::CancelHandled(_)))
        .count();
    (a, h)
}

/// How many Envelopes on `Route::Cancel`, and how many Cancellations, the
/// Witness saw.
fn witnessed(rec: &Recorder<Msg>) -> (usize, usize) {
    let cancels = rec
        .delivered()
        .filter(|e| matches!(e.route, Route::Cancel { .. }))
        .count();
    let cancellations = rec
        .delivered()
        .filter(|e| matches!(e.msg, Msg::Cancellation(_)))
        .count();
    (cancels, cancellations)
}

/// How many `JobDone`s the Witness saw on `Route::Response` and on
/// `Route::Late`.
fn job_dones(rec: &Recorder<Msg>) -> (usize, usize) {
    let on = |late: bool| {
        rec.delivered()
            .filter(|e| matches!(e.msg, Msg::JobDone(_)))
            .filter(|e| matches!(e.route, Route::Late { .. }) == late)
            .count()
    };
    (on(false), on(true))
}

// ----------------------------------------------------------- RequestIds

#[test]
fn overlapping_requests_are_told_apart_by_id() {
    /// Two Jobs, the slower first; records its table after each answer.
    #[derive(Default)]
    struct Overlap {
        jobs: SentRequests<Job>,
    }
    pure!(Overlap = "overlap");
    impl Logic<Msg> for Overlap {
        fn wire(w: &mut Wiring<Self, Msg>) {
            w.on(|me: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
                me.jobs.send(out, Job { ms: 20 }, ());
                me.jobs.send(out, Job { ms: 10 }, ());
            })
            .on(Self::on_answer);
        }
    }
    impl Overlap {
        fn on_answer(&mut self, a: Answer<'_, Job>, id: RequestId<Job>, out: &mut Out<Msg, Self>) {
            self.jobs.answered(id);
            out.send(answer_got(a, id));
            out.send(Got::Pending(self.jobs.iter().map(|(id, _)| id).collect()));
        }
    }
    for seed in SEEDS {
        let (out, rec) = record(
            App::<Sim, Msg>::builder()
                .add_plugin(plain())
                .add_plugin(Overlap::default()),
            seed,
        );
        assert_eq!(*exit(&out), ExitReason::Clean);
        // IDs count up from 0 within the instance.
        assert_eq!(request_ids(&rec), [0, 1]);
        let g = got(&rec);
        // The second Job finishes first, and each Response names its Request.
        let (Some(&Got::Done(fast, 10)), Some(&Got::Done(slow, 20))) = (g.first(), g.get(2)) else {
            panic!("{g:?}")
        };
        assert!(slow < fast, "the slow Job was sent first");
        assert_eq!(
            g,
            [
                Got::Done(fast, 10),
                Got::Pending(vec![slow]),
                Got::Done(slow, 20),
                Got::Pending(vec![]),
            ]
        );
    }
}

// ------------------------------------------------------ The acceptance cases

#[test]
fn two_cancels_then_a_response_give_the_response_after_one_handler_run() {
    for seed in SEEDS {
        let (out, rec) = record(
            App::<Sim, Msg>::builder()
                .add_plugin(stopper::<false>())
                .add_plugin(client::<2>(20)),
            seed,
        );
        assert_eq!(*exit(&out), ExitReason::Clean, "{}", exit(&out));
        let (a, handled) = answers(&got(&rec));
        assert_eq!(handled, 1);
        assert!(matches!(a.as_slice(), [Got::Done(_, 20)]), "{a:?}");
        // Both Cancels are on record; neither got an answer of its own.
        assert_eq!(witnessed(&rec), (2, 0));
    }
}

#[test]
fn two_cancels_then_stopped_give_one_stopped() {
    for seed in SEEDS {
        let (out, rec) = record(
            App::<Sim, Msg>::builder()
                .add_plugin(stopper::<true>())
                .add_plugin(client::<2>(20)),
            seed,
        );
        assert_eq!(*exit(&out), ExitReason::Clean, "{}", exit(&out));
        let (a, handled) = answers(&got(&rec));
        assert_eq!(handled, 1);
        assert!(
            matches!(a.as_slice(), [Got::Canceled(_, Canceled::Stopped)]),
            "{a:?}"
        );
        assert_eq!(job_dones(&rec), (0, 0));
        assert_eq!(witnessed(&rec), (2, 1));
    }
}

#[test]
fn a_response_absorbed_before_the_cancel_wins_and_the_handler_never_runs() {
    // The Cancel is sent after the Job is answered but before that answer
    // is delivered: the Response was absorbed first, so it is the answer.
    struct Racer {
        id: Option<RequestId<Job>>,
    }
    pure!(Racer = "racer");
    impl Logic<Msg> for Racer {
        fn wire(w: &mut Wiring<Self, Msg>) {
            w.on(|me: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
                me.id = Some(out.request(Job { ms: 0 }));
            })
            .on(|me: &mut Self, g: &Got, out: &mut Out<Msg, Self>| {
                if let (Got::Open, Some(id)) = (g, me.id) {
                    out.cancel(id);
                }
            })
            .on(
                |_: &mut Self, a: Answer<'_, Job>, id: RequestId<Job>, out: &mut Out<Msg, Self>| {
                    out.send(answer_got(a, id));
                },
            );
        }
    }
    /// Says it has the Job open, then answers, in one handler: the Fact is
    /// queued ahead of the Response. It has a cancel handler, which must not
    /// run.
    struct Prompt;
    pure!(Prompt = "prompt");
    impl Logic<Msg> for Prompt {
        fn wire(w: &mut Wiring<Self, Msg>) {
            w.on(
                |_: &mut Self, _: &Job, reply: Reply<Job>, out: &mut Out<Msg, Self>| {
                    out.send(Got::Open);
                    out.respond(reply, JobDone { at: 0 });
                },
            )
            .on(
                |_: &mut Self, reply: Reply<Job>, out: &mut Out<Msg, Self>| {
                    out.send(Got::CancelHandled(reply.id()));
                },
            );
        }
    }
    for seed in SEEDS {
        let (out, rec) = record(
            App::<Sim, Msg>::builder()
                .add_plugin(Prompt)
                .add_plugin(Racer { id: None }),
            seed,
        );
        assert_eq!(*exit(&out), ExitReason::Clean, "{}", exit(&out));
        let (a, handled) = answers(&got(&rec));
        assert_eq!(handled, 0);
        assert!(matches!(a.as_slice(), [Got::Done(_, 0)]), "{a:?}");
        // The Witness has the Cancel and no Cancellation.
        assert_eq!(witnessed(&rec), (1, 0));
    }
}

#[test]
fn an_unhandled_cancel_detaches_and_routes_the_late_response() {
    for seed in SEEDS {
        let (out, rec) = record(
            App::<Sim, Msg>::builder()
                .add_plugin(plain())
                .add_plugin(client::<1>(20)),
            seed,
        );
        assert_eq!(*exit(&out), ExitReason::Clean, "{}", exit(&out));
        let (a, _) = answers(&got(&rec));
        assert!(
            matches!(a.as_slice(), [Got::Canceled(_, Canceled::Detached)]),
            "{a:?}"
        );
        // The provider's later Response reaches the Witness, on `Route::Late`
        // only, and so reaches nobody.
        assert_eq!(job_dones(&rec), (0, 1));
        assert_eq!(witnessed(&rec), (1, 1));
        // `Detached` rides the requester's own flow, caused by its Cancel.
        let cancel = rec
            .delivered()
            .find(|e| matches!(e.route, Route::Cancel { .. }))
            .expect("the Cancel");
        let detached = rec
            .delivered()
            .find(|e| matches!(e.msg, Msg::Cancellation(_)))
            .expect("Detached");
        assert_eq!(detached.cause, Some(cancel.seq), "seed {seed}");
        assert!(detached.seq > cancel.seq);
    }
}

#[test]
fn a_detached_request_stays_open_so_a_second_late_answer_is_answering_twice() {
    /// No cancel handler. Answers each Job twice, directly, from two
    /// Outcomes 5 ms apart.
    struct Twice;
    clocked!(Twice = "twice");
    impl Logic<Msg> for Twice {
        fn wire(w: &mut Wiring<Self, Msg>) {
            w.on(
                |_: &mut Self, j: &Job, reply: Reply<Job>, out: &mut Out<Msg, Self>| {
                    out.command((j.ms, reply));
                    out.command((j.ms.saturating_add(5), reply));
                },
            )
            .on(|_: &mut Self, f: &Finished, out: &mut Out<Msg, Self>| {
                out.respond(f.reply, JobDone { at: f.at });
            });
        }
    }
    for seed in SEEDS {
        let (out, rec) = record(
            App::<Sim, Msg>::builder()
                .add_plugin((Twice, Clock))
                .add_plugin(client::<1>(20)),
            seed,
        );
        let e = exit(&out);
        assert!(
            matches!(e, ExitReason::Miswired(Miswired::AnsweredTwice { plugin, request: "Job" }) if plugin.name == "twice"),
            "seed {seed}: {e}"
        );
        // The first answer was valid, and went to `Route::Late`.
        assert_eq!(job_dones(&rec), (0, 1), "seed {seed}");
    }
}

#[test]
fn a_stopped_after_detached_goes_to_route_late_during_stopping() {
    /// No cancel handler. Holds each Job open, and reports them all
    /// `stopped` on Stopping.
    #[derive(Default)]
    struct Quits {
        jobs: OpenRequests<Job>,
    }
    pure!(Quits = "quits");
    impl Logic<Msg> for Quits {
        fn wire(w: &mut Wiring<Self, Msg>) {
            w.on(
                |me: &mut Self, _: &Job, reply: Reply<Job>, _: &mut Out<Msg, Self>| {
                    me.jobs.insert(reply, ());
                },
            )
            .on(|me: &mut Self, _: &Stopping, out: &mut Out<Msg, Self>| {
                let open: Vec<_> = me.jobs.iter().map(|(r, _)| r.id()).collect();
                for id in open {
                    me.jobs.stopped(out, id);
                }
            });
        }
    }
    for seed in SEEDS {
        let (out, rec) = record(
            App::<Sim, Msg>::builder()
                .add_plugin(Quits::default())
                .add_plugin(client::<1>(20)),
            seed,
        );
        assert_eq!(*exit(&out), ExitReason::Clean, "{}", exit(&out));
        let (a, _) = answers(&got(&rec));
        assert!(
            matches!(a.as_slice(), [Got::Canceled(_, Canceled::Detached)]),
            "{a:?}"
        );
        let late: Vec<_> = rec
            .delivered()
            .filter(|e| matches!(e.route, Route::Late { .. }))
            .map(|e| e.msg.clone())
            .collect();
        assert!(
            matches!(
                late.as_slice(),
                [Msg::Cancellation(Cancellation {
                    how: Canceled::Stopped,
                    ..
                })]
            ),
            "seed {seed}: {late:?}"
        );
    }
}

/// A provider with two open Jobs, from two requesters, that cleans them up
/// on Stopping: one Hold, one cleanup Command each, and each Job reported
/// `stopped` as its own cleanup is confirmed. It releases the Hold after
/// the second.
// design-basis:request-lifecycle#one-terminal-answer
#[derive(Default)]
struct Cleaner {
    /// The Jobs it has open.
    jobs: OpenRequests<Job>,
    hold: Option<HoldKey>,
}
clocked!(Cleaner = "cleaner");
impl Logic<Msg> for Cleaner {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(Self::on_job)
            .on(Self::on_stopping)
            .on(Self::on_finished);
    }
}
impl Cleaner {
    /// Keeps the Job open: its work never finishes by itself.
    fn on_job(&mut self, _: &Job, reply: Reply<Job>, _: &mut Out<Msg, Self>) {
        self.jobs.insert(reply, ());
    }
    fn on_stopping(&mut self, _: &Stopping, out: &mut Out<Msg, Self>) {
        if self.jobs.is_empty() {
            return;
        }
        self.hold = out.hold("clean up open jobs");
        for (reply, _) in self.jobs.iter() {
            out.command((0, reply));
        }
    }
    fn on_finished(&mut self, f: &Finished, out: &mut Out<Msg, Self>) {
        self.jobs.stopped(out, f.reply.id());
        if self.jobs.is_empty()
            && let Some(k) = self.hold.take()
        {
            out.release(k);
            out.send(Got::Released);
        }
    }
}

/// Cleans up the first Job sent in 10 ms, as a database query's
/// cancellation might be, and any later one in 30 ms, as a third-party
/// lock's release might be.
struct Cleanup;
impl Adapter for Cleanup {
    type Ecosystem = Sim;
    type Command = (u64, Reply<Job>);
    type Outcome = Finished;
    fn execute(&mut self, (_, reply): (u64, Reply<Job>), cx: &mut SimCx<Finished>) {
        let ms = if reply.id().as_u64() == 0 { 10 } else { 30 };
        let at = cx.now().0.saturating_add(ms);
        cx.schedule_at(VirtualTime(at), Finished { reply, at });
    }
}

/// Sends one Job once Started and never cancels it; records its answer.
struct Asker;
pure!(Asker = "asker");
impl Logic<Msg> for Asker {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
            let _ = out.request(Job { ms: 0 });
        })
        .on(
            |_: &mut Self, a: Answer<'_, Job>, id: RequestId<Job>, out: &mut Out<Msg, Self>| {
                out.send(answer_got(a, id));
            },
        );
    }
}

#[test]
fn on_stopping_one_hold_covers_two_requests_each_answered_stopped_as_confirmed() {
    for seed in SEEDS {
        let (out, rec) = record(
            App::<Sim, Msg>::builder()
                .add_plugin((Cleaner::default(), Cleanup))
                .add_plugin_as("x", Asker)
                .add_plugin_as("y", Asker),
            seed,
        );
        assert_eq!(*exit(&out), ExitReason::Clean, "{}", exit(&out));
        // Neither requester canceled; each gets `Stopped`.
        let (a, _) = answers(&got(&rec));
        let [
            Got::Canceled(first, Canceled::Stopped),
            Got::Canceled(second, Canceled::Stopped),
        ] = a[..]
        else {
            panic!("seed {seed}: {a:?}")
        };
        assert_eq!((first.as_u64(), second.as_u64()), (0, 1), "seed {seed}");
        let delivered: Vec<_> = rec.delivered().collect();
        let at = |is: &dyn Fn(&ganzir::Envelope<Msg>) -> bool| {
            delivered
                .iter()
                .position(|e| is(e))
                .unwrap_or_else(|| panic!("seed {seed}: not delivered"))
        };
        let first_answer = at(&|e| {
            matches!(e.route, Route::Response { id: 0, .. })
                && matches!(e.msg, Msg::Cancellation(_))
        });
        let second_cleanup =
            at(&|e| matches!(&e.msg, Msg::Finished(f) if f.reply.id().as_u64() == 1));
        let released = at(&|e| matches!(e.msg, Msg::Got(Got::Released)));
        // The first requester has its answer as soon as its own cleanup is
        // confirmed, before the second's cleanup is.
        assert!(first_answer < second_cleanup, "seed {seed}");
        // The Hold goes with the second: in the handler for its cleanup.
        let second = delivered.get(second_cleanup).expect("delivered");
        assert_eq!(
            delivered.get(released).and_then(|e| e.cause),
            Some(second.seq),
            "seed {seed}"
        );
        // Nothing was canceled.
        assert_eq!(witnessed(&rec), (0, 2));
    }
}

#[test]
fn a_forwarder_passes_detached_back_and_the_late_answer_is_on_route_late() {
    /// F: takes Jobs and forwards each as a Ping to B; forwards a Cancel
    /// the same way, and passes whatever ends the Ping back as itself.
    #[derive(Default)]
    struct Forwarder {
        /// Each open Job's Reply, by the Ping it forwarded.
        by_ping: alloc::collections::BTreeMap<RequestId<Ping>, Reply<Job>>,
    }
    pure!(Forwarder = "forwarder");
    impl Logic<Msg> for Forwarder {
        fn wire(w: &mut Wiring<Self, Msg>) {
            w.on(Self::on_job)
                .on(Self::on_cancel)
                .on(Self::on_ping_answer);
        }
    }
    impl Forwarder {
        fn on_job(&mut self, _: &Job, reply: Reply<Job>, out: &mut Out<Msg, Self>) {
            let ping = out.request(Ping);
            self.by_ping.insert(ping, reply);
        }
        fn on_cancel(&mut self, reply: Reply<Job>, out: &mut Out<Msg, Self>) {
            let ping = self
                .by_ping
                .iter()
                .find(|(_, r)| **r == reply)
                .map(|(p, _)| *p);
            if let Some(ping) = ping {
                out.cancel(ping);
            }
        }
        fn on_ping_answer(
            &mut self,
            a: Answer<'_, Ping>,
            ping: RequestId<Ping>,
            out: &mut Out<Msg, Self>,
        ) {
            let Some(job) = self.by_ping.remove(&ping) else {
                return;
            };
            match a {
                Answer::Response(Pong) => out.respond(job, JobDone { at: 0 }),
                Answer::Canceled(Canceled::Stopped) => out.stopped(job),
                Answer::Canceled(Canceled::Detached) => out.detached(job),
            }
        }
    }
    /// B: holds every Ping open with no cancel handler, and answers them
    /// all on Stopping.
    #[derive(Default)]
    struct Holder {
        pings: OpenRequests<Ping>,
    }
    pure!(Holder = "holder");
    impl Logic<Msg> for Holder {
        fn wire(w: &mut Wiring<Self, Msg>) {
            w.on(
                |me: &mut Self, _: &Ping, reply: Reply<Ping>, _: &mut Out<Msg, Self>| {
                    me.pings.insert(reply, ());
                },
            )
            .on(|me: &mut Self, _: &Stopping, out: &mut Out<Msg, Self>| {
                me.pings.respond_all(out, Pong);
            });
        }
    }
    for seed in SEEDS {
        let (out, rec) = record(
            App::<Sim, Msg>::builder()
                .add_plugin(Holder::default())
                .add_plugin(Forwarder::default())
                .add_plugin(client::<1>(0)),
            seed,
        );
        assert_eq!(*exit(&out), ExitReason::Clean, "{}", exit(&out));
        let (a, _) = answers(&got(&rec));
        assert!(
            matches!(a.as_slice(), [Got::Canceled(_, Canceled::Detached)]),
            "{a:?}"
        );
        // B's late Pong reached the Witness on `Route::Late`, and nobody.
        let pongs: Vec<_> = rec
            .delivered()
            .filter(|e| matches!(e.msg, Msg::Pong(_)))
            .map(|e| e.route)
            .collect();
        assert!(
            matches!(pongs.as_slice(), [Route::Late { .. }]),
            "seed {seed}: {pongs:?}"
        );
    }
}

#[test]
fn stopped_outside_stopping_with_no_cancel_stops_the_instance() {
    struct Quitter;
    pure!(Quitter = "quitter");
    impl Logic<Msg> for Quitter {
        fn wire(w: &mut Wiring<Self, Msg>) {
            w.on(
                |_: &mut Self, _: &Job, reply: Reply<Job>, out: &mut Out<Msg, Self>| {
                    out.stopped(reply)
                },
            )
            .on(|_: &mut Self, _: Reply<Job>, _: &mut Out<Msg, Self>| {});
        }
    }
    for seed in SEEDS {
        let (out, _) = record(
            App::<Sim, Msg>::builder()
                .add_plugin(Quitter)
                .add_plugin(client::<0>(0)),
            seed,
        );
        let e = exit(&out);
        assert!(
            matches!(e, ExitReason::Miswired(Miswired::NotCanceled { plugin, request: "Job" }) if plugin.name == "quitter"),
            "{e}"
        );
        // The message says when `stopped` is valid.
        assert!(e.to_string().contains("during Stopping"), "{e}");
    }
}

#[test]
fn detached_without_a_cancel_stops_the_instance_even_during_stopping() {
    /// Holds each Job, and on Stopping reports it `detached`, which needs
    /// its cancel handler to have run.
    #[derive(Default)]
    struct Detacher {
        jobs: OpenRequests<Job>,
    }
    pure!(Detacher = "detacher");
    impl Logic<Msg> for Detacher {
        fn wire(w: &mut Wiring<Self, Msg>) {
            w.on(
                |me: &mut Self, _: &Job, reply: Reply<Job>, _: &mut Out<Msg, Self>| {
                    me.jobs.insert(reply, ());
                },
            )
            .on(|me: &mut Self, _: &Stopping, out: &mut Out<Msg, Self>| {
                let open: Vec<_> = me.jobs.iter().map(|(r, _)| r.id()).collect();
                for id in open {
                    me.jobs.detached(out, id);
                }
            })
            .on(|_: &mut Self, _: Reply<Job>, _: &mut Out<Msg, Self>| {});
        }
    }
    for seed in SEEDS {
        let (out, _) = record(
            App::<Sim, Msg>::builder()
                .add_plugin(Detacher::default())
                .add_plugin(client::<0>(0)),
            seed,
        );
        let e = exit(&out);
        assert!(
            matches!(e, ExitReason::Miswired(Miswired::NotCanceled { plugin, request: "Job" }) if plugin.name == "detacher"),
            "seed {seed}: {e}"
        );
    }
}

#[test]
fn a_cancel_during_stopping_is_stopped_under_the_providers_hold() {
    for seed in SEEDS {
        let mut c = client::<2>(5_000);
        c.when = When::OnStopping;
        let (out, rec) = record(
            App::<Sim, Msg>::builder()
                .add_plugin(stopper::<true>())
                .add_plugin(c),
            seed,
        );
        assert_eq!(*exit(&out), ExitReason::Clean, "{}", exit(&out));
        let (a, handled) = answers(&got(&rec));
        assert_eq!(handled, 1);
        assert!(
            matches!(a.as_slice(), [Got::Canceled(_, Canceled::Stopped)]),
            "{a:?}"
        );
    }
}

// ------------------------------------------------------ `SentRequests`

#[test]
fn cancel_all_cancels_every_pending_request() {
    /// Two Jobs; on the first answer, cancels every Job still in its table.
    #[derive(Default)]
    struct All {
        jobs: SentRequests<Job>,
    }
    pure!(All = "all");
    impl Logic<Msg> for All {
        fn wire(w: &mut Wiring<Self, Msg>) {
            w.on(|me: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
                me.jobs.send(out, Job { ms: 20 }, ());
                me.jobs.send(out, Job { ms: 30 }, ());
                // Recorded as they are sent.
                out.send(Got::Pending(me.ids()));
            })
            .on(Self::on_answer);
        }
    }
    impl All {
        fn ids(&self) -> Vec<RequestId<Job>> {
            self.jobs.iter().map(|(id, _)| id).collect()
        }
        fn on_answer(&mut self, a: Answer<'_, Job>, id: RequestId<Job>, out: &mut Out<Msg, Self>) {
            self.jobs.answered(id);
            out.send(answer_got(a, id));
            out.send(Got::Pending(self.ids()));
            self.jobs.cancel_all(out);
        }
    }
    for seed in SEEDS {
        let (out, rec) = record(
            App::<Sim, Msg>::builder()
                .add_plugin(plain())
                .add_plugin(All::default()),
            seed,
        );
        assert_eq!(*exit(&out), ExitReason::Clean, "{}", exit(&out));
        let g = got(&rec);
        // Both were in the table once sent. The 20 ms Job finished,
        // `cancel_all` withdrew the 30 ms one, and its late answer went to
        // `Route::Late`; its `Detached` emptied the table.
        let [
            Got::Pending(sent),
            Got::Done(done, 20),
            Got::Pending(left),
            Got::Canceled(canceled, Canceled::Detached),
            Got::Pending(after),
        ] = g.as_slice()
        else {
            panic!("{g:?}")
        };
        assert_eq!(sent.as_slice(), [*done, *canceled], "{g:?}");
        assert!(after.is_empty(), "{g:?}");
        assert_eq!(left.as_slice(), [*canceled]);
        assert_eq!(job_dones(&rec), (1, 1));
    }
}

// ----------------------------------------------------------- Miswired

#[test]
fn a_response_and_stopped_in_one_delivery_are_answering_twice() {
    struct Both {
        response_first: bool,
    }
    pure!(Both = "both");
    impl Logic<Msg> for Both {
        fn wire(w: &mut Wiring<Self, Msg>) {
            w.on(|_: &mut Self, _: &Job, _: Reply<Job>, _: &mut Out<Msg, Self>| {})
                .on(|me: &mut Self, job: Reply<Job>, out: &mut Out<Msg, Self>| {
                    if me.response_first {
                        out.respond(job, JobDone { at: 0 });
                        out.stopped(job);
                    } else {
                        out.stopped(job);
                        out.respond(job, JobDone { at: 0 });
                    }
                });
        }
    }
    for response_first in [false, true] {
        for seed in SEEDS {
            let (out, _) = record(
                App::<Sim, Msg>::builder()
                    .add_plugin(Both { response_first })
                    .add_plugin(client::<1>(0)),
                seed,
            );
            let e = exit(&out);
            assert!(
                matches!(e, ExitReason::Miswired(Miswired::AnsweredTwice { plugin, request: "Job" }) if plugin.name == "both"),
                "{e}"
            );
        }
    }
}

/// Cancels every Job id it hears of in a `Got::Pending`.
struct Meddler;
pure!(Meddler = "meddler");
impl Logic<Msg> for Meddler {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, g: &Got, out: &mut Out<Msg, Self>| {
            if let Got::Pending(ids) = g {
                for id in ids {
                    out.cancel(*id);
                }
            }
        });
    }
}

#[test]
fn canceling_another_plugins_request_stops_the_instance() {
    /// Broadcasts the id of the Job it sends.
    struct Sender;
    pure!(Sender = "sender");
    impl Logic<Msg> for Sender {
        fn wire(w: &mut Wiring<Self, Msg>) {
            w.on(|_: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
                let id = out.request(Job { ms: 50 });
                out.send(Got::Pending(vec![id]));
            })
            .on(|_: &mut Self, _: Answer<'_, Job>, _: RequestId<Job>, _: &mut Out<Msg, Self>| {});
        }
    }
    for seed in SEEDS {
        let (out, _) = record(
            App::<Sim, Msg>::builder()
                .add_plugin(plain())
                .add_plugin(Sender)
                .add_plugin(Meddler),
            seed,
        );
        let e = exit(&out);
        assert!(
            matches!(e, ExitReason::Miswired(Miswired::NotItsCancel { plugin, request: "Job" }) if plugin.name == "meddler"),
            "{e}"
        );
    }
}

#[test]
fn canceling_another_plugins_answered_request_still_stops_the_instance() {
    /// Publishes the id of its Job only once it has the answer.
    struct Boaster;
    pure!(Boaster = "boaster");
    impl Logic<Msg> for Boaster {
        fn wire(w: &mut Wiring<Self, Msg>) {
            w.on(|_: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
                let _ = out.request(Job { ms: 5 });
            })
            .on(
                |_: &mut Self, _: Answer<'_, Job>, id: RequestId<Job>, out: &mut Out<Msg, Self>| {
                    out.send(Got::Pending(vec![id]))
                },
            );
        }
    }
    for seed in SEEDS {
        let (out, rec) = record(
            App::<Sim, Msg>::builder()
                .add_plugin(plain())
                .add_plugin(Boaster)
                .add_plugin(Meddler),
            seed,
        );
        let e = exit(&out);
        assert!(
            matches!(e, ExitReason::Miswired(Miswired::NotItsCancel { plugin, request: "Job" }) if plugin.name == "meddler"),
            "{e}"
        );
        // The Job was answered and delivered before the Cancel was sent.
        assert_eq!(job_dones(&rec), (1, 0));
    }
}

#[test]
fn a_request_id_minted_by_a_test_helper_cannot_cancel_a_real_request() {
    /// Sends a Job, the first Request of the instance, and says its id.
    struct Sender;
    pure!(Sender = "sender");
    impl Logic<Msg> for Sender {
        fn wire(w: &mut Wiring<Self, Msg>) {
            w.on(|_: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
                let id = out.request(Job { ms: 50 });
                out.send(Got::Pending(vec![id]));
            })
            .on(|_: &mut Self, _: Answer<'_, Job>, _: RequestId<Job>, _: &mut Out<Msg, Self>| {});
        }
    }
    /// Mints an id equal to the Sender's with `Outside` and cancels it.
    struct Forger;
    pure!(Forger = "forger");
    impl Logic<Msg> for Forger {
        fn wire(w: &mut Wiring<Self, Msg>) {
            w.on(|_: &mut Self, _: &Got, out: &mut Out<Msg, Self>| {
                let forged = ganzir::Outside::<Msg>::new().pending::<Job>();
                out.cancel(forged);
            });
        }
    }
    for seed in SEEDS {
        let (out, _) = record(
            App::<Sim, Msg>::builder()
                .add_plugin(Forger)
                .add_plugin(plain())
                .add_plugin(Sender),
            seed,
        );
        let e = exit(&out);
        assert!(
            matches!(e, ExitReason::Miswired(Miswired::NotItsCancel { plugin, request: "Job" }) if plugin.name == "forger"),
            "{e}"
        );
    }
}

#[test]
fn a_test_reply_cannot_answer_a_live_request_with_the_same_id() {
    #[derive(Default)]
    struct Catch {
        job: Option<Reply<Job>>,
        ping: Option<Reply<Ping>>,
    }
    pure!(Catch = "catch");
    impl Logic<Msg> for Catch {
        fn wire(w: &mut Wiring<Self, Msg>) {
            w.on(
                |me: &mut Self, _: &Job, reply: Reply<Job>, _: &mut Out<Msg, Self>| {
                    me.job = Some(reply);
                },
            )
            .on(
                |me: &mut Self, _: &Ping, reply: Reply<Ping>, _: &mut Out<Msg, Self>| {
                    me.ping = Some(reply);
                },
            );
        }
    }

    struct Both {
        wrong_type: bool,
        stopped: bool,
    }
    pure!(Both = "both");
    impl Logic<Msg> for Both {
        fn wire(w: &mut Wiring<Self, Msg>) {
            w.on(
                |me: &mut Self, job: &Job, live: Reply<Job>, out: &mut Out<Msg, Self>| {
                    let mut catch = Catch::default();
                    let mut outside = ganzir::Outside::new();
                    if me.wrong_type {
                        outside
                            .deliver(&mut catch, Msg::Ping(Ping), None, false)
                            .expect("wired");
                        let forged = catch.ping.expect("caught");
                        assert_eq!(forged.id().as_u64(), live.id().as_u64());
                        if me.stopped {
                            out.stopped(forged);
                        } else {
                            out.respond(forged, Pong);
                        }
                    } else {
                        outside
                            .deliver(&mut catch, Msg::Job(job.clone()), None, false)
                            .expect("wired");
                        let forged = catch.job.expect("caught");
                        assert_eq!(forged.id().as_u64(), live.id().as_u64());
                        if me.stopped {
                            out.stopped(forged);
                        } else {
                            out.respond(forged, JobDone { at: 0 });
                        }
                    }
                },
            )
            .on(
                |_: &mut Self, _: &Ping, reply: Reply<Ping>, out: &mut Out<Msg, Self>| {
                    out.respond(reply, Pong);
                },
            );
        }
    }
    for (wrong_type, request) in [(false, "Job"), (true, "Ping")] {
        for stopped in [false, true] {
            let (out, rec) = record(
                App::<Sim, Msg>::builder()
                    .add_plugin(Both {
                        wrong_type,
                        stopped,
                    })
                    .add_plugin(client::<0>(1)),
                SEEDS.start,
            );
            let e = exit(&out);
            assert!(
                matches!(e, ExitReason::Miswired(Miswired::ForeignReply { plugin, request: actual })
                    if plugin.name == "both" && *actual == request),
                "{e}"
            );
            assert!(
                !rec.delivered()
                    .any(|e| matches!(e.route, Route::Response { .. }))
            );
        }
    }
}

// ------------------------------------------------------------ Preflight

#[test]
fn a_response_wired_as_a_plain_input_fails_preflight_naming_answer() {
    struct Blind;
    pure!(Blind = "blind");
    impl Logic<Msg> for Blind {
        fn wire(w: &mut Wiring<Self, Msg>) {
            w.on(|_: &mut Self, _: &JobDone, _: &mut Out<Msg, Self>| {});
        }
    }
    let report = App::<Sim, Msg>::builder()
        .add_plugin(plain())
        .add_plugin(Blind)
        .build()
        .expect_err("JobDone wired as `&JobDone`");
    let e = report
        .errors
        .iter()
        .find(|e| matches!(e, PreflightError::ResponseWithoutId { plugin, response: "JobDone" } if plugin.name == "blind"))
        .unwrap_or_else(|| panic!("{report}"));
    assert!(e.to_string().contains("Answer<'_, R>"), "{e}");
}

#[test]
fn preflight_rejects_a_request_table_with_a_one_way_pair() {
    // The enum derives its table from Message::Paired. Pong points back to
    // Ping, so the second entry pointing at Pong cannot be a Request pair.
    #[derive(Clone, Debug, Eq, PartialEq)]
    struct Other;
    impl ganzir::Message for Other {
        const NAME: &'static str = "Other";
        const KIND: ganzir::Kind = ganzir::Kind::Request;
        type Paired = Pong;
    }
    ganzir_macros::messages! { enum Invalid { Ping(Ping), Pong(Pong), Other(Other) } }
    let report = App::<Sim, Invalid>::builder()
        .build()
        .expect_err("one-way pair");
    assert!(matches!(report.errors.as_slice(),
        [PreflightError::InvalidMessageTable { reason }] if reason.contains("Other")
    ));
}

#[test]
fn preflight_rejects_a_table_that_swaps_two_requests_responses() {
    // A handwritten table can pair its entries with each other and still
    // disagree with the types: here Job points to Pong and Ping to JobDone.
    // The structural check accepts it; the pairs the handlers' types name
    // reject it, before a requester's Ping could be answered as a JobDone.
    use ganzir::{Contains, Kind, Message, Messages, ShutdownRequested, Starting};
    #[derive(Clone)]
    enum Swapped {
        Starting(Starting),
        Started(Started),
        ShutdownRequested(ShutdownRequested),
        Stopping(Stopping),
        Cancel(Cancel),
        Cancellation(Cancellation),
        Job(Job),
        JobDone(JobDone),
        Ping(Ping),
        Pong(Pong),
    }
    macro_rules! swapped {
        ($($var:ident = $index:literal => $paired:literal),+ $(,)?) => {
            impl Messages for Swapped {
                const NAMES: &'static [&'static str] = &[$(<$var as Message>::NAME),+];
                const KINDS: &'static [Kind] = &[$(<$var as Message>::KIND),+];
                const PAIRED: &'static [usize] = &[$($paired),+];
                fn index(&self) -> usize {
                    match self {
                        $(Self::$var(_) => $index,)+
                    }
                }
            }
            $(
                impl Contains<$var> for Swapped {
                    const INDEX: usize = $index;
                    fn inject(message: $var) -> Self {
                        Self::$var(message)
                    }
                    fn project(&self) -> Option<&$var> {
                        match self {
                            Self::$var(message) => Some(message),
                            _ => None,
                        }
                    }
                }
            )+
        };
    }
    swapped! {
        Starting = 0 => 0,
        Started = 1 => 1,
        ShutdownRequested = 2 => 2,
        Stopping = 3 => 3,
        Cancel = 4 => 4,
        Cancellation = 5 => 5,
        Job = 6 => 9,
        JobDone = 7 => 8,
        Ping = 8 => 7,
        Pong = 9 => 6,
    }

    struct Asker;
    pure!(Asker = "asker");
    impl Logic<Swapped> for Asker {
        fn wire(w: &mut Wiring<Self, Swapped>) {
            w.on(
                |_: &mut Self,
                 _: Answer<'_, Ping>,
                 _: RequestId<Ping>,
                 _: &mut Out<Swapped, Self>| {},
            );
        }
    }
    struct Provider;
    pure!(Provider = "provider");
    impl Logic<Swapped> for Provider {
        fn wire(w: &mut Wiring<Self, Swapped>) {
            w.on(|_: &mut Self, _: &Ping, _: Reply<Ping>, _: &mut Out<Swapped, Self>| {})
                .on(|_: &mut Self, _: &Job, _: Reply<Job>, _: &mut Out<Swapped, Self>| {});
        }
    }
    let report = App::<Sim, Swapped>::builder()
        .add_plugin(Asker)
        .add_plugin(Provider)
        .build()
        .expect_err("the table disagrees with Ping's Response type");
    assert!(
        matches!(report.errors.as_slice(),
            [PreflightError::InvalidMessageTable { reason }] if reason.contains("`Ping`") && reason.contains("`Pong`")),
        "{report}"
    );
}

#[test]
fn an_answer_handler_registers_as_sending_its_request() {
    // A requester with an `Answer<'_, Job>` handler and no provider: Preflight
    // takes it to send Job, which nobody handles.
    let report = App::<Sim, Msg>::builder()
        .add_plugin(client::<0>(0))
        .build()
        .expect_err("nobody handles Job");
    assert!(
        report.errors.iter().any(|e| matches!(e, PreflightError::MissingRequestHandler { request: "Job", senders } if senders.iter().any(|s| s.name == "client"))),
        "{report}"
    );
}

#[test]
fn only_the_requests_handler_may_wire_its_cancel_handler() {
    struct Interloper;
    pure!(Interloper = "interloper");
    impl Logic<Msg> for Interloper {
        fn wire(w: &mut Wiring<Self, Msg>) {
            w.on(|_: &mut Self, _: Reply<Job>, _: &mut Out<Msg, Self>| {});
        }
    }
    let report = App::<Sim, Msg>::builder()
        .add_plugin(plain())
        .add_plugin(Interloper)
        .build()
        .expect_err("Interloper does not handle Job");
    assert!(
        report
            .errors
            .iter().any(|e| matches!(e, PreflightError::CancelWithoutRequest { plugin, request: "Job" } if plugin.name == "interloper")),
        "{report}"
    );
}

#[test]
fn kernel_cancel_messages_require_typed_handlers() {
    struct Listener<const CANCELLATION: bool>;
    impl<const CANCELLATION: bool> LogicDefinition for Listener<CANCELLATION> {
        type Command = Infallible;
        type Outcome = Infallible;
        fn name() -> alloc::borrow::Cow<'static, str> {
            "listener".into()
        }
    }
    impl<const CANCELLATION: bool> Logic<Msg> for Listener<CANCELLATION> {
        fn wire(w: &mut Wiring<Self, Msg>) {
            if CANCELLATION {
                w.on(|_: &mut Self, _: &Cancellation, _: &mut Out<Msg, Self>| {});
            } else {
                w.on(|_: &mut Self, _: &Cancel, _: &mut Out<Msg, Self>| {});
            }
        }
    }
    let cancel = App::<Sim, Msg>::builder()
        .add_plugin(Listener::<false>)
        .build()
        .expect_err("Cancel needs a typed handler");
    let cancellation = App::<Sim, Msg>::builder()
        .add_plugin(Listener::<true>)
        .build()
        .expect_err("Cancellation needs a typed handler");
    for (report, is_cancellation, advice) in [
        (cancel, false, "Reply<R>"),
        (cancellation, true, "Answer::Canceled"),
    ] {
        let plugin = match (report.errors.as_slice(), is_cancellation) {
            ([PreflightError::CancelHandler { plugin }], false)
            | ([PreflightError::CancellationHandler { plugin }], true) => plugin,
            _ => panic!("{report}"),
        };
        assert_eq!(plugin.name, "listener");
        let message = report.to_string();
        assert!(
            message.starts_with("Preflight found 1 problem(s):\n  - "),
            "{message}"
        );
        assert!(message.contains(advice), "{message}");
    }
}

#[test]
fn two_cancel_handlers_for_one_request_fail_preflight() {
    struct Twice;
    pure!(Twice = "twice");
    impl Logic<Msg> for Twice {
        fn wire(w: &mut Wiring<Self, Msg>) {
            w.on(|_: &mut Self, _: &Job, _: Reply<Job>, _: &mut Out<Msg, Self>| {})
                .on(|_: &mut Self, _: Reply<Job>, _: &mut Out<Msg, Self>| {})
                .on(|_: &mut Self, _: Reply<Job>, _: &mut Out<Msg, Self>| {});
        }
    }
    let report = App::<Sim, Msg>::builder()
        .add_plugin(Twice)
        .build()
        .expect_err("two cancel handlers");
    assert!(
        matches!(
            report.errors.as_slice(),
            [PreflightError::WiredTwice { plugin, message: "Job" }] if plugin.name == "twice"
        ),
        "{report}"
    );
}

#[test]
fn a_provider_needs_no_cancel_handler() {
    let _ = App::<Sim, Msg>::builder()
        .add_plugin(plain())
        .add_plugin(client::<1>(0))
        .build()
        .expect("the driver detaches a Cancel nobody handles");
}
