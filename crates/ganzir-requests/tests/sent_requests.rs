//! `SentRequests`, a requester's own table of the Requests it has sent:
//! `send` records each one, `answered` ends it on either arm of its one
//! terminal answer, and `cancel_all` cancels what is left without ending it.
//! The sim's `tests/requests.rs` (`cancel_all_cancels_every_pending_request`)
//! and the example application cover it under a running application.
#![allow(clippy::expect_used, clippy::panic, reason = "tests")]

extern crate alloc;

use ganzir::{Answer, Canceled, Logic, LogicDefinition, Out, RequestId, Started, Stopping, Wiring};
use ganzir_requests::SentRequests;
use ganzir_test::Seed;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Ask(u32);
#[derive(Debug, Clone, PartialEq, Eq)]
struct Answered;
ganzir_macros::request!(Ask => Answered);
#[derive(Debug, Clone, PartialEq, Eq)]
struct Other;
#[derive(Debug, Clone, PartialEq, Eq)]
struct OtherDone;
ganzir_macros::request!(Other => OtherDone);
ganzir_macros::messages! {
    enum Msg {
        Ask(Ask),
        Answered(Answered),
        Other(Other),
        OtherDone(OtherDone),
    }
}

/// Sends two Asks on Started, keeping each one's number as its state, and
/// cancels every Ask still in its table on Stopping. Records how each Ask
/// ended, with the state `answered` handed back.
#[derive(Default)]
struct Asker {
    asks: SentRequests<Ask, u32>,
    ended: Vec<(RequestId<Ask>, Option<u32>, Option<Canceled>)>,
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
        w.on(Self::on_started)
            .on(Self::on_stopping)
            .on(Self::on_answer)
            .on(
                |_: &mut Self,
                 _: Answer<'_, Other>,
                 _: RequestId<Other>,
                 _: &mut Out<Msg, Self>| {},
            );
    }
}
impl Asker {
    fn on_started(&mut self, _: &Started, out: &mut Out<Msg, Self>) {
        for n in [1, 2] {
            self.asks.send(out, Ask(n), n);
        }
    }
    fn on_stopping(&mut self, _: &Stopping, out: &mut Out<Msg, Self>) {
        self.asks.cancel_all(out);
    }
    fn on_answer(&mut self, a: Answer<'_, Ask>, id: RequestId<Ask>, _: &mut Out<Msg, Self>) {
        let how = match a {
            Answer::Response(_) => None,
            Answer::Canceled(how) => Some(how),
        };
        let state = self.asks.answered(id);
        self.ended.push((id, state, how));
    }
}

/// The ids in `asker`'s table, oldest first.
fn ids(asker: &Asker) -> Vec<RequestId<Ask>> {
    asker.asks.iter().map(|(id, _)| id).collect()
}

#[test]
fn send_cancel_all_then_answered_empties_the_table() {
    let mut seed = Seed::<Msg>::new();
    let mut asker = Asker::default();

    // `send` sends each Ask and records it with its state.
    let out = seed
        .deliver(&mut asker, Msg::Started(Started))
        .expect("wired");
    assert_eq!(
        out.sent().collect::<Vec<_>>(),
        [&Msg::Ask(Ask(1)), &Msg::Ask(Ask(2))]
    );
    let [a, b] = *ids(&asker) else {
        panic!("{:?}", asker.asks)
    };
    assert!(a < b, "id order is the order sent");
    assert_eq!((asker.asks.get(a), asker.asks.get(b)), (Some(&1), Some(&2)));
    assert_eq!(asker.asks.len(), 2);

    // `cancel_all` cancels both, oldest first, and keeps their entries.
    let out = seed
        .deliver(&mut asker, Msg::Stopping(Stopping))
        .expect("wired");
    assert_eq!(out.cancels::<Ask>().collect::<Vec<_>>(), [a, b]);
    assert_eq!(ids(&asker), [a, b]);

    // A Response that won the race removes its entry, as does a `Canceled`.
    seed.respond(&mut asker, a, Answered).expect("wired");
    assert_eq!(ids(&asker), [b]);
    seed.canceled(&mut asker, b, Canceled::Stopped)
        .expect("wired");
    assert!(asker.asks.is_empty());
    assert_eq!(
        asker.ended,
        [(a, Some(1), None), (b, Some(2), Some(Canceled::Stopped))]
    );
}

#[test]
fn cancel_all_cancels_only_its_own_requests_and_nothing_when_empty() {
    let mut seed = Seed::<Msg>::new();
    let mut asker = Asker::default();
    // An `Other` the logic has open is not in an `Ask` table.
    let other = seed.pending::<Other>();
    let out = seed
        .deliver(&mut asker, Msg::Stopping(Stopping))
        .expect("wired");
    assert_eq!(out.cancels::<Ask>().count(), 0);
    assert!(!out.cancels::<Other>().any(|c| c == other));
}

#[test]
fn cloning_a_sent_table_preserves_entries() {
    let mut seed = Seed::<Msg>::new();
    let mut asks = SentRequests::<Ask, _>::new();
    let first = seed.pending::<Ask>();
    let second = seed.pending::<Ask>();
    assert_eq!(asks.insert(first, 7), None);
    assert_eq!(asks.insert(second, 9), None);
    let snapshot = asks.clone();
    assert_eq!(snapshot, asks);
    assert_eq!(snapshot.get(first), Some(&7));
    assert_eq!(snapshot.get(second), Some(&9));
    assert_eq!(
        format!("{snapshot:?}"),
        "{RequestId(0): 7, RequestId(1): 9}"
    );
    assert_eq!(asks.answered(first), Some(7));
    assert!(!asks.contains(first));
    assert!(asks.contains(second));
    assert_ne!(snapshot, asks);
}

#[test]
fn an_id_got_another_way_is_inserted_and_an_unknown_answer_ends_nothing() {
    let mut seed = Seed::<Msg>::new();
    let mut asker = Asker::default();
    let id = seed.pending::<Ask>();
    assert_eq!(asker.asks.insert(id, 7), None);
    assert!(asker.asks.contains(id));
    if let Some(n) = asker.asks.get_mut(id) {
        *n = 8;
    }
    // Inserting the same id again is a caller bug, handed back.
    assert_eq!(asker.asks.insert(id, 9), Some(8));

    // An answer to an id that is not in the table removes nothing.
    let stranger = seed.pending::<Ask>();
    seed.respond(&mut asker, stranger, Answered).expect("wired");
    assert_eq!(asker.ended, [(stranger, None, None)]);
    assert_eq!(ids(&asker), [id]);
    assert_eq!(asker.asks.answered(id), Some(9));
    assert!(asker.asks.is_empty());
}
