//! `Outside` runs a logic's handlers without an application, minting every id
//! under a plugin no application has. `ganzir-test`'s `Seed` and `deliver` are
//! built on it; these tests check only what the kernel itself promises.

#![allow(clippy::expect_used, clippy::panic, reason = "tests")]

extern crate alloc;

use ganzir::{
    Answer, Cancel, Canceled, Logic, LogicDefinition, Out, Outside, Reply, RequestId, Started,
    Wiring,
};

#[derive(Debug, Clone, PartialEq, Eq)]
struct Ask;
#[derive(Debug, Clone, PartialEq, Eq)]
struct Answered(u32);
ganzir_macros::request!(Ask => Answered);

#[derive(Debug, Clone, PartialEq, Eq)]
struct Other;
#[derive(Debug, Clone, PartialEq, Eq)]
struct OtherDone;
ganzir_macros::request!(Other => OtherDone);
ganzir_macros::messages! {
    enum Msg { Ask(Ask), Answered(Answered), Other(Other), OtherDone(OtherDone) }
}

/// Asks on Started, holds and keeps the Replies it is given on an Ask, and
/// on an Answered drops the answered Ask from its own table and cancels the
/// rest, recording the ids it sees.
#[derive(Default)]
struct Asker {
    seen: Vec<RequestId<Ask>>,
    /// The Asks it sent and has not had answered, kept by the logic itself.
    sent: Vec<RequestId<Ask>>,
    replies: Vec<Reply<Ask>>,
    held: Vec<Option<ganzir::HoldKey>>,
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
            |me: &mut Self, _: &Ask, reply: Reply<Ask>, out: &mut Out<Msg, Self>| {
                me.replies.push(reply);
                me.held.push(out.hold("the Ask"));
            },
        )
        .on(
            |me: &mut Self, _: Answer<'_, Ask>, id: RequestId<Ask>, out: &mut Out<Msg, Self>| {
                me.seen.push(id);
                me.sent.retain(|s| *s != id);
                for &id in &me.sent {
                    out.cancel(id);
                }
            },
        )
        .on(|_: &mut Self, id: Reply<Other>, out: &mut Out<Msg, Self>| out.stopped(id))
        .on(|_: &mut Self, _: Answer<'_, Other>, _: RequestId<Other>, _: &mut Out<Msg, Self>| {})
        .on(|_: &mut Self, id: Reply<Ask>, out: &mut Out<Msg, Self>| out.detached(id));
    }
}

#[test]
fn an_outside_mints_ids_counting_up_and_delivers_answers_to_them() {
    let mut outside = Outside::<Msg>::new();
    let earlier = outside.pending::<Ask>();
    let mut asker = Asker {
        sent: vec![earlier],
        ..Asker::default()
    };
    let out = outside
        .deliver(&mut asker, Msg::Started(Started), None, false)
        .expect("wired");
    // The Ask it sent got the next id.
    assert_eq!(out.sent().count(), 1);
    let [first, sent] = *asker.sent else {
        panic!("{:?}", asker.sent)
    };
    assert_eq!(first, earlier);
    assert!(earlier < sent);
    let out = outside
        .deliver(
            &mut asker,
            Msg::Answered(Answered(5)),
            Some(earlier.as_u64()),
            false,
        )
        .expect("wired");
    assert_eq!(asker.seen, [earlier]);
    // `earlier` is answered, so only the new one is canceled.
    assert_eq!(out.cancels::<Ask>().collect::<Vec<_>>(), [sent]);
}

#[test]
fn answers_compare_by_variant_and_payload() {
    let response = Answer::<Ask>::Response(&Answered(7));
    let stopped = Answer::<Ask>::Canceled(Canceled::Stopped);
    let detached = Answer::<Ask>::Canceled(Canceled::Detached);
    assert_eq!(response, Answer::Response(&Answered(7)));
    assert_ne!(response, Answer::Response(&Answered(8)));
    assert_eq!(stopped, Answer::Canceled(Canceled::Stopped));
    assert_ne!(stopped, detached);
    assert_ne!(response, stopped);
    assert_eq!(format!("{response:?}"), "Response(Answered(7))");
    assert_eq!(format!("{stopped:?}"), "Canceled(Stopped)");
}

#[test]
fn each_request_delivered_gets_a_fresh_id() {
    let mut outside = Outside::<Msg>::new();
    let mut asker = Asker::default();
    outside.deliver(&mut asker, Msg::Ask(Ask), None, false);
    outside.deliver(&mut asker, Msg::Ask(Ask), None, false);
    let [a, b] = asker.replies.as_slice() else {
        panic!("{:?}", asker.replies)
    };
    assert_ne!(a.id(), b.id());
    assert_ne!(a, b);
    assert_eq!(a, a);
    assert_eq!(format!("{b:?}"), "Reply(1)");
    assert_eq!(format!("{:?}", b.id()), "RequestId(1)");
}

#[test]
fn gated_decides_whether_a_hold_is_placed_and_keys_count_up() {
    let mut outside = Outside::<Msg>::new();
    let mut asker = Asker::default();
    let out = outside
        .deliver(&mut asker, Msg::Ask(Ask), None, false)
        .expect("wired");
    assert_eq!(out.placed().count(), 0);
    outside.deliver(&mut asker, Msg::Ask(Ask), None, true);
    outside.deliver(&mut asker, Msg::Ask(Ask), None, true);
    let [None, Some(first), Some(second)] = asker.held.as_slice() else {
        panic!("{:?}", asker.held)
    };
    assert_ne!(first, second);
}

#[test]
fn an_unwired_message_is_not_delivered() {
    assert!(
        Outside::new()
            .deliver(&mut Asker::default(), Msg::Other(Other), None, false)
            .is_none()
    );
}

#[test]
fn a_cancel_delivers_only_to_the_matching_request_type() {
    let mut outside = Outside::<Msg>::new();
    let mut asker = Asker::default();
    let id = outside.pending::<Ask>();
    let cancel = Msg::Cancel(Cancel {
        request: <Msg as ganzir::Contains<Ask>>::INDEX,
    });
    let out = outside
        .deliver(&mut asker, cancel, Some(id.as_u64()), false)
        .expect("wired");
    assert_eq!(
        out.stops::<Ask>()
            .map(|(reply, how)| (reply.id(), how))
            .collect::<Vec<_>>(),
        [(id, Canceled::Detached)]
    );
    assert_eq!(out.stops::<Other>().count(), 0);
}

#[test]
fn a_cancellation_delivers_only_to_the_matching_answer_handler() {
    use ganzir::{Cancellation, Contains};

    let mut outside = Outside::<Msg>::new();
    let other = outside.pending::<Other>();
    let ask = outside.pending::<Ask>();
    let mut asker = Asker {
        sent: vec![ask],
        ..Asker::default()
    };
    let cancellation = Msg::Cancellation(Cancellation {
        request: <Msg as Contains<Other>>::INDEX,
        how: Canceled::Stopped,
    });
    let out = outside
        .deliver(&mut asker, cancellation, Some(other.as_u64()), false)
        .expect("wired");
    assert!(asker.seen.is_empty());
    assert_eq!(out.cancels::<Ask>().count(), 0);
}

#[test]
fn answering_a_number_it_never_minted_is_delivered_as_that_number() {
    let mut outside = Outside::<Msg>::new();
    let real = outside.pending::<Ask>();
    let stranger = real.as_u64().wrapping_add(100);
    let mut asker = Asker {
        sent: vec![real],
        ..Asker::default()
    };
    let out = outside
        .deliver(
            &mut asker,
            Msg::Answered(Answered(5)),
            Some(stranger),
            false,
        )
        .expect("wired");
    // The Response is still delivered, carrying the number it was given.
    let [seen] = asker.seen.as_slice() else {
        panic!("{:?}", asker.seen)
    };
    assert_eq!(seen.as_u64(), stranger);
    // `real` is still in the logic's table, so the handler cancels it.
    assert_eq!(out.cancels::<Ask>().collect::<Vec<_>>(), [real]);
    assert_eq!(out.cancels::<Other>().count(), 0);
}
