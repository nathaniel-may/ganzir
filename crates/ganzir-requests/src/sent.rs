//! `SentRequests`: a requester's own table of the Requests it has sent and
//! not yet had answered.

use alloc::collections::BTreeMap;
use core::fmt;

use ganzir::{Contains, LogicDefinition, Messages, Out, Request, RequestId};

/// A requester's table of the Requests of type `R` it has sent and not yet
/// had answered, each with the requester's own state `T` for it, in id
/// order. The requester-side mirror of [`OpenRequests`](crate::OpenRequests).
///
/// The rule: **a requester records every Request it sends, and removes each
/// one in its `Answer` handler.** The kernel keeps no list of a plugin's
/// open Requests: the requester sees every Request it sends
/// and every answer it gets, since each Request gets exactly one terminal
/// answer, so it can keep the list itself. Erlang works the same
/// way: [`gen_server:send_request`](https://www.erlang.org/doc/apps/stdlib/gen_server.html#send_request/2)
/// returns a request id the caller keeps, and a caller with several in
/// flight keeps them in a request-id collection (`reqids_new`,
/// `reqids_add`, then `receive_response/3`, which can delete each entry as
/// its answer arrives): the caller's own table, not the server's or the
/// runtime's.
///
/// Send through the table with [`send`](Self::send), which calls
/// [`Out::request`] and records the id in one step, so the id cannot be
/// forgotten; [`insert`](Self::insert) records an id got another way. Call
/// [`answered`](Self::answered) from the `Answer` handler for either arm,
/// the Response or `Canceled`, which removes the entry and hands back its
/// state. [`cancel_all`](Self::cancel_all) cancels everything still in the
/// table, as on [`Stopping`](ganzir::Stopping).
///
/// An entry ends only when its answer arrives. A Request this plugin
/// canceled stays in the table until its `Canceled` (or a Response that
/// won the race) is delivered, so a requester that waits for them all, say
/// under a Hold on Stopping, waits until the table is empty. Canceling a
/// Request whose answer is already on its way does nothing.
///
/// Backed by a `BTreeMap`, so iteration is deterministic. Ids
/// count up in the order the kernel issued them, so id order is the order
/// the Requests were sent.
///
/// # Examples
///
/// A requester that cancels every Job it still waits for when the application
/// stops, and holds Stopping until each has its answer.
///
/// ```
/// use core::convert::Infallible;
/// use ganzir::{
///     Answer, Canceled, HoldKey, Logic, LogicDefinition, Out, RequestId, Started, Stopping,
///     Wiring,
/// };
/// use ganzir_test::Seed;
/// use ganzir_requests::SentRequests;
///
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// pub struct Job;
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// pub struct JobDone;
/// ganzir_macros::request!(Job => JobDone);
/// ganzir_macros::messages! { pub enum Msg { Job(Job), JobDone(JobDone) } }
///
/// #[derive(Default)]
/// pub struct Client {
///     jobs: SentRequests<Job>,
///     cleanup: Option<HoldKey>,
/// }
/// impl LogicDefinition for Client {
///     type Command = Infallible;
///     type Outcome = Infallible;
///     fn name() -> std::borrow::Cow<'static, str> {
///         "client".into()
///     }
/// }
/// impl Logic<Msg> for Client {
///     fn wire(w: &mut Wiring<Self, Msg>) {
///         w.on(Self::on_started).on(Self::on_answer).on(Self::on_stopping);
///     }
/// }
/// impl Client {
///     fn on_started(&mut self, _: &Started, out: &mut Out<Msg, Self>) {
///         self.jobs.send(out, Job, ());
///         self.jobs.send(out, Job, ());
///     }
///     fn on_answer(&mut self, _: Answer<'_, Job>, id: RequestId<Job>, out: &mut Out<Msg, Self>) {
///         // Either arm ends the Job.
///         self.jobs.answered(id);
///         if self.jobs.is_empty() {
///             if let Some(key) = self.cleanup.take() {
///                 out.release(key);
///             }
///         }
///     }
///     fn on_stopping(&mut self, _: &Stopping, out: &mut Out<Msg, Self>) {
///         if !self.jobs.is_empty() {
///             self.jobs.cancel_all(out);
///             self.cleanup = out.hold("cancel jobs");
///         }
///     }
/// }
///
/// let mut seed = Seed::<Msg>::new();
/// let mut client = Client::default();
/// let out = seed.deliver(&mut client, Msg::Started(Started)).expect("wired");
/// assert_eq!(out.sent().count(), 2);
/// let [a, b] = [0, 1].map(|i| client.jobs.iter().nth(i).expect("sent").0);
///
/// // Stopping cancels both and holds; the entries stay until answered.
/// let out = seed.deliver(&mut client, Msg::Stopping(Stopping)).expect("wired");
/// assert_eq!(out.cancels::<Job>().collect::<Vec<_>>(), [a, b]);
/// assert_eq!(client.jobs.len(), 2);
///
/// // One Response won the race, the other ended `Stopped`: the Hold goes.
/// seed.respond(&mut client, a, JobDone).expect("wired");
/// let out = seed.canceled(&mut client, b, Canceled::Stopped).expect("wired");
/// assert_eq!(out.released().count(), 1);
/// assert!(client.jobs.is_empty());
/// ```
// design-basis:admission, design-basis:request-lifecycle, design-basis:pure-logic
pub struct SentRequests<R: Request, T = ()> {
    map: BTreeMap<RequestId<R>, T>,
}

impl<R: Request, T> SentRequests<R, T> {
    /// An empty table.
    #[must_use]
    pub fn new() -> Self {
        Self {
            map: BTreeMap::new(),
        }
    }

    /// Sends `request` with [`Out::request`] and records its id with the
    /// requester's `state` for it, returning the id.
    ///
    /// Prefer this to `out.request`: a Request sent through the table is
    /// always in it, so its answer always has an entry to end.
    pub fn send<M, L>(&mut self, out: &mut Out<M, L>, request: R, state: T) -> RequestId<R>
    where
        M: Messages + Contains<R>,
        L: LogicDefinition,
    {
        let id = out.request(request);
        self.map.insert(id, state);
        id
    }

    /// Records the Request `id` as sent and unanswered, with the
    /// requester's `state` for it, for an id got another way than
    /// [`send`](Self::send), such as from [`Out::request`].
    ///
    /// Returns the previous state if `id` was already in the table. That is
    /// a bug in the caller, since the kernel issues each id once: the old
    /// state is replaced, and handed back so the caller sees it.
    pub fn insert(&mut self, id: RequestId<R>, state: T) -> Option<T> {
        self.map.insert(id, state)
    }

    /// The state of the Request `id`, or `None` if it is not in the table.
    #[must_use]
    pub fn get(&self, id: RequestId<R>) -> Option<&T> {
        self.map.get(&id)
    }

    /// The state of the Request `id` to change, or `None` if it is not in
    /// the table.
    pub fn get_mut(&mut self, id: RequestId<R>) -> Option<&mut T> {
        self.map.get_mut(&id)
    }

    /// Whether the Request `id` is in the table: sent and not yet answered.
    #[must_use]
    pub fn contains(&self, id: RequestId<R>) -> bool {
        self.map.contains_key(&id)
    }

    /// How many Requests are in the table.
    #[must_use]
    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// Whether the table is empty: every Request sent through it has had
    /// its answer.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// Every Request in the table with its state, oldest first (in id
    /// order).
    pub fn iter(&self) -> impl Iterator<Item = (RequestId<R>, &T)> + '_ {
        self.map.iter().map(|(id, state)| (*id, state))
    }

    /// Removes the Request `id`, returning its state, or `None` if it is
    /// not in the table.
    ///
    /// Call it from the requester's `Answer` handler for either arm, the
    /// Response or `Canceled`: each is the Request's one terminal answer,
    /// so the Request is over either way.
    // design-basis:request-lifecycle
    pub fn answered(&mut self, id: RequestId<R>) -> Option<T> {
        self.map.remove(&id)
    }

    /// Cancels every Request in the table with [`Out::cancel`], oldest
    /// first, and keeps their entries.
    ///
    /// The entries stay because a canceled Request still gets its one
    /// terminal answer, the `Canceled` or a Response that won the race,
    /// and [`answered`](Self::answered) ends each entry as it arrives.
    /// Calling it again cancels them again, which does nothing: a second
    /// Cancel of one Request is ignored.
    // design-basis:request-lifecycle
    pub fn cancel_all<M, L>(&self, out: &mut Out<M, L>)
    where
        M: Messages + Contains<R>,
        L: LogicDefinition,
    {
        for &id in self.map.keys() {
            out.cancel(id);
        }
    }
}

// Written out rather than derived: a derive would require `R` to implement
// each trait too, though the table holds only `RequestId<R>`s and `T`s.
impl<R: Request, T> Default for SentRequests<R, T> {
    fn default() -> Self {
        Self::new()
    }
}
impl<R: Request, T: Clone> Clone for SentRequests<R, T> {
    fn clone(&self) -> Self {
        Self {
            map: self.map.clone(),
        }
    }
}
impl<R: Request, T: PartialEq> PartialEq for SentRequests<R, T> {
    fn eq(&self, other: &Self) -> bool {
        self.map == other.map
    }
}
impl<R: Request, T: Eq> Eq for SentRequests<R, T> {}
impl<R: Request, T: fmt::Debug> fmt::Debug for SentRequests<R, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self.map.iter()).finish()
    }
}
