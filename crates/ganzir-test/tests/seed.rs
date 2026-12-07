//! `Seed` and `deliver` run a logic's handlers without an application.

#![allow(clippy::expect_used, clippy::panic, reason = "tests")]

extern crate alloc;

use ganzir::{
    Answer, Canceled, HoldKey, Logic, LogicDefinition, Out, Reply, RequestId, ShutdownRequested,
    Started, Starting, Stopping, Wiring,
};
use ganzir_test::{Seed, deliver};

#[derive(Debug, Clone, PartialEq, Eq)]
struct Ask;
#[derive(Debug, Clone, PartialEq, Eq)]
struct Answered;
ganzir_macros::request!(Ask => Answered);
ganzir_macros::messages! {
    enum Msg { Ask(Ask), Answered(Answered) }
}

/// Asks on Started, and on an Answered drops the answered Ask from its own
/// table and cancels the rest, recording the ids it sees in `seen`.
#[derive(Default)]
struct Asker {
    seen: Vec<RequestId<Ask>>,
    /// The Asks it sent and has not had answered, kept by the logic itself.
    sent: Vec<RequestId<Ask>>,
}
impl LogicDefinition for Asker {
    type Command = core::convert::Infallible;
    type Outcome = core::convert::Infallible;
    fn name() -> alloc::borrow::Cow<'static, str> {
        "asker".into()
    }
}
impl Logic<Msg> for Asker {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|me: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
            me.sent.push(out.request(Ask));
        })
        .on(
            |me: &mut Self, _: Answer<'_, Ask>, id: RequestId<Ask>, out: &mut Out<Msg, Self>| {
                me.seen.push(id);
                me.sent.retain(|s| *s != id);
                for &id in &me.sent {
                    out.cancel(id);
                }
            },
        );
    }
}

#[test]
fn a_seed_shares_request_ids_across_delivery_methods() {
    #[derive(Default)]
    struct Provider(Vec<Reply<Ask>>);
    impl LogicDefinition for Provider {
        type Command = core::convert::Infallible;
        type Outcome = core::convert::Infallible;
        fn name() -> alloc::borrow::Cow<'static, str> {
            "provider".into()
        }
    }
    impl Logic<Msg> for Provider {
        fn wire(w: &mut Wiring<Self, Msg>) {
            w.on(|me: &mut Self, _: &Ask, reply, _: &mut Out<Msg, Self>| me.0.push(reply))
                .on(|_: &mut Self, reply: Reply<Ask>, out: &mut Out<Msg, Self>| out.stopped(reply));
        }
    }

    let mut seed = Seed::new();
    let pending = seed.pending::<Ask>();
    let mut asker = Asker {
        sent: vec![pending],
        ..Asker::default()
    };
    seed.deliver(&mut asker, Msg::Started(Started))
        .expect("wired");
    let out = seed.respond(&mut asker, pending, Answered).expect("wired");
    let [sent] = asker.sent[..] else {
        panic!("expected one remaining Request")
    };
    assert_eq!(asker.seen, [pending]);
    assert_eq!(out.cancels::<Ask>().collect::<Vec<_>>(), [sent]);

    let mut provider = Provider::default();
    for _ in 0..2 {
        seed.deliver(&mut provider, Msg::Ask(Ask)).expect("wired");
    }
    let [first, second] = provider.0[..] else {
        panic!("expected two Requests")
    };
    assert!(pending < sent && sent < first.id() && first.id() < second.id());
    let out = seed.cancel(&mut provider, second).expect("wired");
    assert_eq!(
        out.stops::<Ask>().collect::<Vec<_>>(),
        [(second, Canceled::Stopped)]
    );
}

#[test]
fn deliver_starts_from_nothing_each_time() {
    let mut asker = Asker::default();
    // Each call mints from 0, so the Asks sent in two calls get the same id.
    deliver(&mut asker, Msg::Started(Started)).expect("wired");
    deliver(&mut asker, Msg::Started(Started)).expect("wired");
    let [a, b] = *asker.sent else {
        panic!("{:?}", asker.sent)
    };
    assert_eq!((a.as_u64(), b.as_u64()), (0, 0));
    let out = deliver(&mut Asker::default(), Msg::Answered(Answered)).expect("wired");
    // An empty table, so nothing to cancel.
    assert_eq!(out.sent().count(), 0);
}

/// Tries to place a Hold on every Lifecycle Message and on an Answered, and
/// keeps what `hold` returned.
#[derive(Default)]
struct Holder {
    held: Vec<Option<HoldKey>>,
}
impl LogicDefinition for Holder {
    type Command = core::convert::Infallible;
    type Outcome = core::convert::Infallible;
    fn name() -> alloc::borrow::Cow<'static, str> {
        "holder".into()
    }
}
impl Logic<Msg> for Holder {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|me: &mut Self, _: &Starting, out: &mut Out<Msg, Self>| {
            me.held.push(out.hold("setup"));
        })
        .on(|me: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
            me.held.push(out.hold("too late"));
        })
        .on(
            |me: &mut Self, _: &ShutdownRequested, out: &mut Out<Msg, Self>| {
                me.held.push(out.hold("too early"));
            },
        )
        .on(|me: &mut Self, _: &Stopping, out: &mut Out<Msg, Self>| {
            me.held.push(out.hold("cleanup"));
        })
        .on(
            |me: &mut Self, _: Answer<'_, Ask>, _: RequestId<Ask>, out: &mut Out<Msg, Self>| {
                me.held.push(out.hold("the answer"));
            },
        );
    }
}

#[test]
fn hold_returns_none_when_started_is_delivered() {
    let mut holder = Holder::default();
    let out = deliver(&mut holder, Msg::Started(Started)).expect("wired");
    assert_eq!(holder.held, [None]);
    assert_eq!(out.placed().count(), 0);
    // A Seed agrees, even after a gated phase.
    let mut seed = Seed::<Msg>::new();
    let mut holder = Holder::default();
    seed.deliver(&mut holder, Msg::Starting(Starting))
        .expect("wired");
    seed.deliver(&mut holder, Msg::Started(Started))
        .expect("wired");
    let [Some(_), None] = holder.held.as_slice() else {
        panic!("{:?}", holder.held)
    };
}

#[test]
fn holds_are_placed_only_while_starting_or_stopping() {
    let mut seed = Seed::<Msg>::new();
    let mut holder = Holder::default();
    for msg in [
        Msg::Starting(Starting),
        Msg::Started(Started),
        Msg::ShutdownRequested(ShutdownRequested),
        Msg::Stopping(Stopping),
        Msg::Answered(Answered),
    ] {
        seed.deliver(&mut holder, msg).expect("wired");
    }
    let [Some(setup), None, None, Some(cleanup), None] = holder.held.as_slice() else {
        panic!("{:?}", holder.held)
    };
    // Keys count up across deliveries.
    assert_ne!(setup, cleanup);
}

#[test]
fn a_test_can_choose_to_deliver_in_a_gated_phase() {
    let mut seed = Seed::<Msg>::new();
    let id = seed.pending::<Ask>();
    let mut holder = Holder::default();
    seed.gated(true);
    seed.respond(&mut holder, id, Answered).expect("wired");
    seed.deliver(&mut holder, Msg::Started(Started))
        .expect("wired");
    seed.gated(false);
    seed.deliver(&mut holder, Msg::Answered(Answered))
        .expect("wired");
    let [Some(_), Some(_), None] = holder.held.as_slice() else {
        panic!("{:?}", holder.held)
    };
}
