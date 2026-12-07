//! `OpenRequests`: a provider's own table of the Requests it has not yet
//! answered.

use alloc::collections::BTreeMap;
use core::fmt;

use ganzir::{Contains, LogicDefinition, Messages, Out, Reply, Request, RequestId};

/// A provider's table of the Requests of type `R` it has received and not
/// yet answered or [stopped](Out::stopped), each with the provider's own
/// state `T` for it, in id order.
///
/// The kernel keeps no list of a provider's open Requests: the provider
/// sees every Request it receives and every answer it sends, so it can keep
/// the list itself. Erlang's `gen_server` works the same way: a server that
/// answers later keeps the caller's
/// [`From`](https://www.erlang.org/doc/apps/stdlib/gen_server.html#c:handle_call/3)
/// tag and calls `reply(From, Reply)`, and Akka actors keep the
/// [`sender`](https://doc.akka.io/libraries/akka-core/current/actors.html#reply-to-messages)
/// to answer. Neither runtime tracks open requests for the server.
///
/// Insert each Request in its handler with [`insert`](Self::insert), and
/// answer it with [`respond`](Self::respond) or report it stopped with
/// [`stopped`](Self::stopped). Both remove the entry as they answer it, so
/// a Request answered through the table is answered once, and
/// [`respond_all`](Self::respond_all) and [`stopped_all`](Self::stopped_all)
/// answer only what is still open.
///
/// **For a Request you put in the table, answer through the table, never
/// with [`Out::respond`] or [`Out::stopped`] directly.** A Request answered
/// directly stays in the table, so a later `respond_all` answers it a second
/// time, and the kernel stops the instance with
/// [`Miswired::AnsweredTwice`](ganzir::Miswired::AnsweredTwice). The
/// mistake is loud, never silent. A Request answered at once, without ever
/// being inserted, is answered with `Out::respond` as usual.
///
/// Backed by a `BTreeMap`, so iteration is deterministic. Ids
/// count up in the order the kernel issued them, so id order is the order
/// the Requests were sent.
///
/// # Examples
///
/// A provider that keeps each Job open until its adapter reports back, and
/// reports the ones still open stopped on Stopping, which is valid without a
/// Cancel. Its adapter here has nothing to clean up; one that
/// must confirm a stop places a Hold and reports each Job as it is
/// confirmed.
///
/// ```
/// use ganzir::{Canceled, Logic, LogicDefinition, Out, Reply, Stopping, Wiring};
/// use ganzir_test::Seed;
/// use ganzir_requests::OpenRequests;
///
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// pub struct Job { pub steps: u32 }
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// pub struct JobDone;
/// ganzir_macros::request!(Job => JobDone);
/// /// What the adapter reports: the Job it ran.
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// pub struct Ran(pub Reply<Job>);
/// ganzir_macros::outcome!(Ran);
/// ganzir_macros::messages! { pub enum Msg { Job(Job), JobDone(JobDone), Ran(Ran) } }
///
/// #[derive(Default)]
/// pub struct Worker {
///     /// Each open Job, with how many steps it takes.
///     jobs: OpenRequests<Job, u32>,
/// }
/// impl LogicDefinition for Worker {
///     type Command = Reply<Job>;
///     type Outcome = Ran;
///     fn name() -> std::borrow::Cow<'static, str> {
///         "worker".into()
///     }
/// }
/// impl Logic<Msg> for Worker {
///     fn wire(w: &mut Wiring<Self, Msg>) {
///         w.on(Self::on_job).on(Self::on_ran).on(Self::on_stopping);
///     }
/// }
/// impl Worker {
///     fn on_job(&mut self, j: &Job, reply: Reply<Job>, out: &mut Out<Msg, Self>) {
///         self.jobs.insert(reply, j.steps);
///         out.command(reply);
///     }
///     fn on_ran(&mut self, r: &Ran, out: &mut Out<Msg, Self>) {
///         // Through the table: a Job already answered is not answered again.
///         self.jobs.respond(out, r.0.id(), JobDone);
///     }
///     fn on_stopping(&mut self, _: &Stopping, out: &mut Out<Msg, Self>) {
///         self.jobs.stopped_all(out);
///     }
/// }
///
/// let mut seed = Seed::<Msg>::new();
/// let mut worker = Worker::default();
/// let first = seed.deliver(&mut worker, Msg::Job(Job { steps: 2 })).expect("wired");
/// let [a] = *first.commands() else { panic!() };
/// let second = seed.deliver(&mut worker, Msg::Job(Job { steps: 3 })).expect("wired");
/// let [b] = *second.commands() else { panic!() };
/// assert_eq!(worker.jobs.len(), 2);
///
/// // The first Job finishes, then the application stops: each Job is answered once.
/// let out = seed.deliver(&mut worker, Msg::Ran(Ran(a))).expect("wired");
/// assert_eq!(out.sent().collect::<Vec<_>>(), [&Msg::JobDone(JobDone)]);
/// let out = seed.deliver(&mut worker, Msg::Stopping(Stopping)).expect("wired");
/// assert_eq!(out.stops::<Job>().collect::<Vec<_>>(), [(b, Canceled::Stopped)]);
/// assert!(worker.jobs.is_empty());
/// ```
// design-basis:pure-logic, design-basis:request-lifecycle
pub struct OpenRequests<R: Request, T = ()> {
    map: BTreeMap<RequestId<R>, (Reply<R>, T)>,
}

impl<R: Request, T> OpenRequests<R, T> {
    /// An empty table.
    #[must_use]
    pub fn new() -> Self {
        Self {
            map: BTreeMap::new(),
        }
    }

    /// Records the Request `reply` answers as open, with the provider's
    /// `state` for it.
    ///
    /// Returns the previous entry if a Request with the same id was already
    /// open. That is a bug in the caller, since the kernel delivers each
    /// Request once: the old entry is replaced, and handed back so the
    /// caller sees it.
    pub fn insert(&mut self, reply: Reply<R>, state: T) -> Option<(Reply<R>, T)> {
        self.map.insert(reply.id(), (reply, state))
    }

    /// The open Request `id`, with its state, or `None` if it is not open.
    #[must_use]
    pub fn get(&self, id: RequestId<R>) -> Option<(Reply<R>, &T)> {
        self.map.get(&id).map(|(reply, state)| (*reply, state))
    }

    /// The open Request `id`, with its state to change, or `None` if it is
    /// not open.
    pub fn get_mut(&mut self, id: RequestId<R>) -> Option<(Reply<R>, &mut T)> {
        self.map.get_mut(&id).map(|(reply, state)| (*reply, state))
    }

    /// Whether the Request `id` is open.
    #[must_use]
    pub fn contains(&self, id: RequestId<R>) -> bool {
        self.map.contains_key(&id)
    }

    /// How many Requests are open.
    #[must_use]
    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// Whether no Request is open.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// Every open Request with its state, oldest first (in id order).
    pub fn iter(&self) -> impl Iterator<Item = (Reply<R>, &T)> + '_ {
        self.map.values().map(|(reply, state)| (*reply, state))
    }

    /// Removes the Request `id` without answering it, returning it with its
    /// state, or `None` if it is not open.
    ///
    /// The Request is still owed an answer: answer it with the returned
    /// `Reply` through [`Out::respond`] or [`Out::stopped`]. Prefer
    /// [`respond`](Self::respond) and [`stopped`](Self::stopped), which
    /// remove and answer in one step.
    pub fn remove(&mut self, id: RequestId<R>) -> Option<(Reply<R>, T)> {
        self.map.remove(&id)
    }

    /// Removes the Request `id` and answers it with `resp`, returning its
    /// state, or does nothing and returns `None` if it is not open.
    ///
    /// A Request not in the table was never inserted, or was already
    /// answered through it, so doing nothing never answers twice.
    pub fn respond<M, L>(
        &mut self,
        out: &mut Out<M, L>,
        id: RequestId<R>,
        resp: R::Response,
    ) -> Option<T>
    where
        M: Messages + Contains<R::Response>,
        L: LogicDefinition,
    {
        let (reply, state) = self.map.remove(&id)?;
        out.respond(reply, resp);
        Some(state)
    }

    /// Removes the Request `id` and reports it [stopped](Out::stopped),
    /// returning its state, or does nothing and returns `None` if it is not
    /// open.
    ///
    /// As with `Out::stopped`, call it only once this plugin's cancel
    /// handler has run for the Request, or during
    /// [`Stopping`](ganzir::Stopping), for a provider that reports
    /// each Request stopped once its cleanup is confirmed.
    /// Anywhere else the kernel stops the instance with
    /// [`Miswired::NotCanceled`](ganzir::Miswired::NotCanceled).
    // design-basis:request-lifecycle#one-terminal-answer
    pub fn stopped<M, L>(&mut self, out: &mut Out<M, L>, id: RequestId<R>) -> Option<T>
    where
        M: Messages + Contains<R>,
        L: LogicDefinition,
    {
        let (reply, state) = self.map.remove(&id)?;
        out.stopped(reply);
        Some(state)
    }

    /// Removes the Request `id` and reports it [detached](Out::detached),
    /// returning its state, or does nothing and returns `None` if it is not
    /// open.
    ///
    /// For a provider that forwarded the Request's Cancel downstream and
    /// heard `Detached` back. As with `Out::detached`, call it only
    /// once this plugin's cancel handler has run for the Request, during
    /// Stopping too; otherwise the kernel stops the instance with
    /// [`Miswired::NotCanceled`](ganzir::Miswired::NotCanceled).
    pub fn detached<M, L>(&mut self, out: &mut Out<M, L>, id: RequestId<R>) -> Option<T>
    where
        M: Messages + Contains<R>,
        L: LogicDefinition,
    {
        let (reply, state) = self.map.remove(&id)?;
        out.detached(reply);
        Some(state)
    }

    /// Empties the table, answering every open Request with a clone of
    /// `resp`, oldest first.
    ///
    /// For a provider that answers everything it is still working on with
    /// one Response. A provider that stops its work on
    /// [`Stopping`](ganzir::Stopping) reports each Request
    /// [`stopped`](Self::stopped) instead, once its cleanup is confirmed, so
    /// its protocol needs no `Abandoned` Response. It answers only what is in
    /// the table, so a Request this handler already answered through the
    /// table is not answered again. One answered directly with
    /// [`Out::respond`] is still in the table, and answering it again stops
    /// the instance with
    /// [`Miswired::AnsweredTwice`](ganzir::Miswired::AnsweredTwice).
    // design-basis:request-lifecycle#one-terminal-answer
    pub fn respond_all<M, L>(&mut self, out: &mut Out<M, L>, resp: R::Response)
    where
        M: Messages + Contains<R::Response>,
        L: LogicDefinition,
        R::Response: Clone,
    {
        for (reply, _) in core::mem::take(&mut self.map).into_values() {
            out.respond(reply, resp.clone());
        }
    }

    /// Empties the table, reporting every open Request
    /// [stopped](Out::stopped), oldest first.
    ///
    /// For a provider that ends everything it is still working on during
    /// [`Stopping`](ganzir::Stopping). As with [`stopped`](Self::stopped),
    /// call it only once this plugin's cancel handler has run for each
    /// Request, or during Stopping;
    /// anywhere else the kernel stops the instance with
    /// [`Miswired::NotCanceled`](ganzir::Miswired::NotCanceled). It reports
    /// only what is in the table, so a Request already answered through the
    /// table is not answered again.
    // design-basis:request-lifecycle#one-terminal-answer
    pub fn stopped_all<M, L>(&mut self, out: &mut Out<M, L>)
    where
        M: Messages + Contains<R>,
        L: LogicDefinition,
    {
        for (reply, _) in core::mem::take(&mut self.map).into_values() {
            out.stopped(reply);
        }
    }
}

// Written out rather than derived: a derive would require `R` to implement
// each trait too, though the table holds only `Reply<R>`s and `T`s.
impl<R: Request, T> Default for OpenRequests<R, T> {
    fn default() -> Self {
        Self::new()
    }
}
impl<R: Request, T: Clone> Clone for OpenRequests<R, T> {
    fn clone(&self) -> Self {
        Self {
            map: self.map.clone(),
        }
    }
}
impl<R: Request, T: PartialEq> PartialEq for OpenRequests<R, T> {
    fn eq(&self, other: &Self) -> bool {
        self.map == other.map
    }
}
impl<R: Request, T: Eq> Eq for OpenRequests<R, T> {}
impl<R: Request, T: fmt::Debug> fmt::Debug for OpenRequests<R, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map()
            .entries(self.map.values().map(|(r, t)| (r, t)))
            .finish()
    }
}
