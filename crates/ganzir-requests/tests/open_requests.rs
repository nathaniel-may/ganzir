//! `OpenRequests`: each method alone through `Seed`, and whole applications
//! under simulation, so the kernel's own checks see what the table sends.
#![allow(clippy::expect_used, clippy::panic, reason = "tests")]

extern crate alloc;

use core::convert::Infallible;

use ganzir::{
    Answer, App, Canceled, ExitReason, Handled, Logic, LogicDefinition, Miswired, Out, Reply,
    RequestId, Route, Started, Wiring,
};
use ganzir_ecosystem_sim::{Sim, VirtualTime};
use ganzir_requests::OpenRequests;
use ganzir_sim::{Recorder, SimConfig, SimExit, run};
use ganzir_test::Seed;

/// Request: some work, numbered by its requester.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job(u32);
/// Response to [`Job`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobDone {
    Finished,
    Abandoned,
}
ganzir_macros::request!(Job => JobDone);

/// Fact: the requester has sent every Job; time to answer them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Go;
ganzir_macros::fact!(Go);

/// Fact: the requester's record of each answer it got.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Got(RequestId<Job>, JobDone);
ganzir_macros::fact!(Got);

ganzir_macros::messages! {
    pub enum Msg {
        Job(Job),
        JobDone(JobDone),
        Go(Go),
        Got(Got),
    }
}

/// Declares each test logic pure, with its plugin name.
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

// ------------------------------------------------- each method, through Seed

/// What a test does with the table, and the outbox, when [`Go`] arrives.
type OnGo = Box<dyn FnMut(&mut OpenRequests<Job, u32>, &mut Out<Msg, Keeper>)>;

/// Puts every Job it is given in its table, with the Job's number. On
/// [`Go`] it runs the test's `on_go`, if any: a table answers only through
/// the outbox a handler is given.
#[derive(Default)]
struct Keeper {
    jobs: OpenRequests<Job, u32>,
    on_go: Option<OnGo>,
}
pure!(Keeper = "keeper");
impl Logic<Msg> for Keeper {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(
            |me: &mut Self, j: &Job, reply: Reply<Job>, _: &mut Out<Msg, Self>| {
                me.jobs.insert(reply, j.0);
            },
        )
        .on(|me: &mut Self, _: &Go, out: &mut Out<Msg, Self>| {
            if let Some(f) = me.on_go.as_mut() {
                f(&mut me.jobs, out);
            }
        });
    }
}

/// A keeper given the Jobs numbered `ns`, in order, by one `Seed`, with
/// their Replies and the `Seed` to deliver to it again.
fn keeper(ns: &[u32]) -> (Keeper, Vec<Reply<Job>>, Seed<Msg>) {
    let mut seed = Seed::<Msg>::new();
    let mut k = Keeper::default();
    for &n in ns {
        seed.deliver(&mut k, Msg::Job(Job(n))).expect("wired");
    }
    let replies = k.jobs.iter().map(|(r, _)| r).collect();
    (k, replies, seed)
}

/// Delivers [`Go`] to `k`, whose handler runs `on_go` with the table and
/// its outbox, and returns what it emitted.
fn go(
    k: &mut Keeper,
    seed: &mut Seed<Msg>,
    on_go: impl FnMut(&mut OpenRequests<Job, u32>, &mut Out<Msg, Keeper>) + 'static,
) -> Handled<Msg, Keeper> {
    k.on_go = Some(Box::new(on_go));
    seed.deliver(k, Msg::Go(Go)).expect("wired")
}

fn answers(out: &Out<Msg, Keeper>) -> Vec<&JobDone> {
    out.sent()
        .filter_map(|m| match m {
            Msg::JobDone(d) => Some(d),
            _ => None,
        })
        .collect()
}

#[test]
fn a_new_table_is_empty() {
    let t = OpenRequests::<Job>::new();
    assert!(t.is_empty());
    assert_eq!(t.len(), 0);
    assert_eq!(t.iter().count(), 0);
    assert_eq!(t, OpenRequests::default());
}

#[test]
fn lookups_find_each_open_request_with_its_state() {
    let (mut k, replies, _) = keeper(&[7, 8]);
    let [a, b] = replies[..] else {
        panic!("{replies:?}")
    };
    assert_eq!(k.jobs.len(), 2);
    assert!(!k.jobs.is_empty());
    assert!(k.jobs.contains(a.id()) && k.jobs.contains(b.id()));
    assert_eq!(k.jobs.get(a.id()), Some((a, &7)));
    if let Some((reply, n)) = k.jobs.get_mut(b.id()) {
        assert_eq!(reply, b);
        *n = 9;
    }
    assert_eq!(k.jobs.get(b.id()), Some((b, &9)));
    assert_eq!(format!("{:?}", k.jobs), "{Reply(0): 7, Reply(1): 9}");
}

#[test]
fn cloning_an_open_table_preserves_entries() {
    let (mut k, replies, _) = keeper(&[7, 8]);
    let [a, b] = replies[..] else {
        panic!("{replies:?}")
    };
    let snapshot = k.jobs.clone();
    assert_eq!(snapshot, k.jobs);
    assert_eq!(snapshot.get(a.id()), Some((a, &7)));
    assert_eq!(snapshot.get(b.id()), Some((b, &8)));
    assert_eq!(k.jobs.remove(a.id()), Some((a, 7)));
    assert_ne!(snapshot, k.jobs);
}

#[test]
fn iter_is_oldest_first() {
    let (k, replies, _) = keeper(&[3, 1, 2]);
    assert_eq!(
        k.jobs.iter().map(|(_, &n)| n).collect::<Vec<_>>(),
        [3, 1, 2]
    );
    assert!(replies.windows(2).all(|w| match w {
        [x, y] => x.id() < y.id(),
        _ => false,
    }));
}

#[test]
fn inserting_an_id_already_open_returns_the_old_entry() {
    // Two separate `deliver` calls both start from id 0, so the second Job
    // has the first one's id: the kind of bug `insert` makes visible.
    let mut k = Keeper::default();
    ganzir_test::deliver(&mut k, Msg::Job(Job(1))).expect("wired");
    let (first, _) = k.jobs.iter().next().expect("one open");
    let mut again = Keeper::default();
    ganzir_test::deliver(&mut again, Msg::Job(Job(2))).expect("wired");
    let (second, _) = again.jobs.iter().next().expect("one open");
    assert_eq!(k.jobs.insert(second, 2), Some((first, 1)));
    assert_eq!(k.jobs.len(), 1);
    assert_eq!(k.jobs.get(first.id()), Some((second, &2)));
}

#[test]
fn remove_takes_the_entry_without_answering_it() {
    let (mut k, replies, mut seed) = keeper(&[5]);
    let [a] = replies[..] else {
        panic!("{replies:?}")
    };
    let out = go(&mut k, &mut seed, move |jobs, _| {
        assert_eq!(jobs.remove(a.id()), Some((a, 5)));
        assert_eq!(jobs.remove(a.id()), None);
    });
    assert!(k.jobs.is_empty());
    assert_eq!(out.sent().count(), 0);
}

#[test]
fn respond_answers_and_removes_once() {
    let (mut k, replies, mut seed) = keeper(&[5, 6]);
    let [a, b] = replies[..] else {
        panic!("{replies:?}")
    };
    let out = go(&mut k, &mut seed, move |jobs, out| {
        assert_eq!(jobs.respond(out, a.id(), JobDone::Finished), Some(5));
        // Already answered: nothing is sent.
        assert_eq!(jobs.respond(out, a.id(), JobDone::Finished), None);
    });
    assert_eq!(answers(&out), [&JobDone::Finished]);
    assert!(!k.jobs.contains(a.id()) && k.jobs.contains(b.id()));
}

#[test]
fn cancellation_reports_and_removes_once() {
    for how in [Canceled::Stopped, Canceled::Detached] {
        let (mut k, replies, mut seed) = keeper(&[5, 6]);
        let [a, b] = replies[..] else {
            panic!("{replies:?}")
        };
        let out = go(&mut k, &mut seed, move |jobs, out| {
            let end = match how {
                Canceled::Stopped => OpenRequests::stopped,
                Canceled::Detached => OpenRequests::detached,
            };
            assert_eq!(end(jobs, out, b.id()), Some(6));
            assert_eq!(end(jobs, out, b.id()), None);
        });
        assert_eq!(out.stops::<Job>().collect::<Vec<_>>(), [(b, how)]);
        assert_eq!(out.sent().count(), 0);
        assert_eq!(k.jobs.get(a.id()), Some((a, &5)));
        assert!(!k.jobs.contains(b.id()));
    }
}

#[test]
fn respond_all_answers_every_open_request_and_empties_the_table() {
    let (mut k, replies, mut seed) = keeper(&[1, 2, 3]);
    let [_, b, _] = replies[..] else {
        panic!("{replies:?}")
    };
    let out = go(&mut k, &mut seed, move |jobs, out| {
        jobs.respond(out, b.id(), JobDone::Finished);
        jobs.respond_all(out, JobDone::Abandoned);
        assert!(jobs.is_empty());
        // With nothing open, it answers nothing.
        jobs.respond_all(out, JobDone::Abandoned);
    });
    // The order and the Replies are checked under the sim below, where the
    // requester sees which Response answers which Request.
    assert_eq!(
        answers(&out),
        [&JobDone::Finished, &JobDone::Abandoned, &JobDone::Abandoned]
    );
}

#[test]
fn stopped_all_reports_every_open_request_and_empties_the_table() {
    let (mut k, replies, mut seed) = keeper(&[1, 2, 3]);
    let [a, b, c] = replies[..] else {
        panic!("{replies:?}")
    };
    let out = go(&mut k, &mut seed, move |jobs, out| {
        jobs.respond(out, b.id(), JobDone::Finished);
        jobs.stopped_all(out);
        assert!(jobs.is_empty());
        // With nothing open, it reports nothing.
        jobs.stopped_all(out);
    });
    // Oldest first, and not the one already answered.
    assert_eq!(
        out.stops::<Job>().collect::<Vec<_>>(),
        [(a, Canceled::Stopped), (c, Canceled::Stopped)]
    );
    assert_eq!(answers(&out), [&JobDone::Finished]);
    assert!(k.jobs.is_empty());
}

// ------------------------------------------ whole applications under the sim

/// Sends three Jobs on Started, then [`Go`], and records every answer.
struct Requester;
pure!(Requester = "requester");
impl Logic<Msg> for Requester {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
            for n in 0..3 {
                let _ = out.request(Job(n));
            }
            // From the same flow, so it reaches the provider after the Jobs.
            out.send(Go);
        })
        .on(
            |_: &mut Self, a: Answer<'_, Job>, id: RequestId<Job>, out: &mut Out<Msg, Self>| {
                if let Answer::Response(d) = a {
                    out.send(Got(id, d.clone()));
                }
            },
        );
    }
}

/// Keeps every Job in its table. On [`Go`] it answers the oldest one
/// `Finished`, through the table, or directly with `out.respond` when
/// `DIRECT`, then answers the rest with `respond_all`.
#[derive(Default)]
struct Provider<const DIRECT: bool> {
    jobs: OpenRequests<Job>,
}
impl<const DIRECT: bool> LogicDefinition for Provider<DIRECT> {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> alloc::borrow::Cow<'static, str> {
        "provider".into()
    }
}
impl<const DIRECT: bool> Logic<Msg> for Provider<DIRECT> {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(
            |me: &mut Self, _: &Job, reply: Reply<Job>, _: &mut Out<Msg, Self>| {
                me.jobs.insert(reply, ());
            },
        )
        .on(|me: &mut Self, _: &Go, out: &mut Out<Msg, Self>| {
            let Some((oldest, _)) = me.jobs.iter().next() else {
                return;
            };
            if DIRECT {
                // The mistake: the answer skips the table, so the Job stays
                // in it.
                out.respond(oldest, JobDone::Finished);
            } else {
                me.jobs.respond(out, oldest.id(), JobDone::Finished);
            }
            me.jobs.respond_all(out, JobDone::Abandoned);
        });
    }
}

/// Seeds every application below runs under: the order may change which valid
/// answer a plugin gets, never whether it gets one.
// design-basis:order-independence
const SEEDS: [u64; 8] = [0, 1, 2, 3, 4, 5, 6, 7];

fn run_with<const DIRECT: bool>(seed: u64) -> (ExitReason, Recorder<Msg>) {
    let app = App::<Sim, Msg>::builder()
        .add_plugin(Provider::<DIRECT>::default())
        .add_plugin(Requester)
        .build()
        .expect("preflight");
    let cfg = SimConfig {
        seed,
        shutdown_at: Some(VirtualTime(1_000)),
        ..SimConfig::default()
    };
    let mut rec = Recorder::new();
    let out = run(app, cfg, &mut rec);
    match out.exit {
        SimExit::Exited(reason) => (reason, rec),
        other => panic!("seed {seed}: expected an exit, got {other:?}"),
    }
}

/// A handler answers one Request through the table and then calls
/// `respond_all`. That Request is answered exactly
/// once, and the others get the `respond_all` value, oldest first.
#[test]
fn respond_then_respond_all_answers_each_request_exactly_once() {
    for seed in SEEDS {
        let (exit, rec) = run_with::<false>(seed);
        assert_eq!(exit, ExitReason::Clean, "seed {seed}: {exit}");
        // The Jobs' ids, in the order the requester sent them.
        let sent: Vec<u64> = rec
            .delivered()
            .filter_map(|e| match (&e.msg, e.route) {
                (Msg::Job(_), Route::Request { id, .. }) => Some(id),
                _ => None,
            })
            .collect();
        let got: Vec<(u64, &JobDone)> = rec
            .delivered()
            .filter_map(|e| match &e.msg {
                Msg::Got(Got(id, done)) => Some((id.as_u64(), done)),
                _ => None,
            })
            .collect();
        // One answer per Job, in the order sent: the oldest `Finished`,
        // through the table, and the rest `Abandoned` by `respond_all`.
        let [a, b, c] = sent[..] else {
            panic!("seed {seed}: {sent:?}")
        };
        assert_eq!(
            got,
            [
                (a, &JobDone::Finished),
                (b, &JobDone::Abandoned),
                (c, &JobDone::Abandoned)
            ],
            "seed {seed}"
        );
    }
}

/// Answering directly and then through `respond_all` answers the Request
/// twice, and the kernel stops the instance: the loud failure the rustdoc
/// warns of.
#[test]
fn respond_directly_then_respond_all_is_miswired() {
    for seed in SEEDS {
        let (exit, rec) = run_with::<true>(seed);
        assert!(
            matches!(
                &exit,
                ExitReason::Miswired(Miswired::AnsweredTwice { plugin, request: "Job" })
                    if plugin.name == "provider"
            ),
            "seed {seed}: {exit}"
        );
        // Nothing the handler emitted was enqueued.
        assert!(!rec.delivered().any(|e| matches!(e.msg, Msg::JobDone(_))));
    }
}
