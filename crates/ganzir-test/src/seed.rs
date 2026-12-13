//! `Seed` and `deliver`: unit tests for a logic's private handlers, built
//! on the kernel's [`Outside`].

use ganzir::{
    Cancel, Canceled, Cancellation, Contains, Handled, Logic, Messages, Outside, Reply, Request,
    RequestId, Starting, Stopping,
};

/// Delivers one Message to a logic through its wiring, as the driver would,
/// and returns what the handler emitted, or `None` if no wired handler takes
/// it.
///
/// For unit tests: no application, runtime or other plugin needed. A Request
/// arrives with a [`Reply`](ganzir::Reply), a Response with a
/// [`RequestId`], and an Outcome as if from the logic's own adapter. The
/// driver's checks do not run, so a [`Miswired`](ganzir::Miswired)
/// emission comes back in the `Out` like any other.
///
/// Each call starts afresh, as if the instance had just started:
///
/// - ids start at 0: the Request or Response it delivers gets id 0, so two
///   Replies from separate calls compare equal;
/// - [`Out::hold`](ganzir::Out::hold) returns a key only when the Message is
///   [`Starting`] or [`Stopping`], as under a real driver, and keys start
///   at 0, so two keys from separate calls compare equal.
///
/// To test a handler that answers Requests the logic sent earlier, one
/// that keeps several live Requests or Holds apart, or one that holds on
/// another Message while Starting or Stopping, use a [`Seed`].
///
/// # Examples
///
/// ```
/// use core::convert::Infallible;
/// use ganzir::{Logic, LogicDefinition, Out, ShutdownRequested, Wiring};
/// use ganzir_test::deliver;
///
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// pub enum SignalOutcome { Interrupted }
/// ganzir_macros::outcome!(SignalOutcome);
/// ganzir_macros::messages! { pub enum Msg { SignalOutcome(SignalOutcome) } }
///
/// pub struct SignalLogic;
/// impl LogicDefinition for SignalLogic {
///     type Command = ();
///     type Outcome = SignalOutcome;
///     fn name() -> std::borrow::Cow<'static, str> {
///         "signal".into()
///     }
/// }
/// impl Logic<Msg> for SignalLogic {
///     fn wire(w: &mut Wiring<Self, Msg>) {
///         w.on(|_: &mut Self, _: &SignalOutcome, out: &mut Out<Msg, Self>| out.send(ShutdownRequested));
///     }
/// }
///
/// let out = deliver(&mut SignalLogic, Msg::SignalOutcome(SignalOutcome::Interrupted));
/// assert_eq!(
///     out.map(|o| o.sent().cloned().collect::<Vec<_>>()),
///     Some(vec![Msg::ShutdownRequested(ShutdownRequested)])
/// );
/// // Nothing is wired for `Stopping`.
/// assert!(deliver(&mut SignalLogic, Msg::Stopping(ganzir::Stopping)).is_none());
/// ```
///
/// A Fact sent with [`Out::send_then`](ganzir::Out::send_then) shows in
/// [`confirmations`](ganzir::Out::confirmations) with the confirmation it
/// named, and in [`sent`](ganzir::Out::sent). No driver runs, so the
/// confirmation never arrives: a test delivers it to the handler itself.
///
/// ```
/// use core::convert::Infallible;
/// use ganzir::{Logic, LogicDefinition, Out, ShutdownRequested, Started, Wiring};
/// use ganzir_test::deliver;
///
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// pub struct Flush;
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// pub struct Flushed;
/// ganzir_macros::fact!(Flush, Flushed);
/// ganzir_macros::messages! { pub enum Msg { Flush(Flush), Flushed(Flushed) } }
///
/// /// Asks every plugin to flush, and stops once they all have.
/// pub struct Flusher;
/// impl LogicDefinition for Flusher {
///     type Command = Infallible;
///     type Outcome = Infallible;
///     fn name() -> std::borrow::Cow<'static, str> {
///         "flusher".into()
///     }
/// }
/// impl Logic<Msg> for Flusher {
///     fn wire(w: &mut Wiring<Self, Msg>) {
///         w.on(|_: &mut Self, _: &Started, out: &mut Out<Msg, Self>| out.send_then(Flush, Flushed))
///             .on(|_: &mut Self, _: &Flushed, out: &mut Out<Msg, Self>| out.send(ShutdownRequested))
///             .confirmation::<Flushed>();
///     }
/// }
///
/// let out = deliver(&mut Flusher, Msg::Started(Started)).expect("wired");
/// assert_eq!(
///     out.confirmations().collect::<Vec<_>>(),
///     [(&Msg::Flush(Flush), &Msg::Flushed(Flushed))]
/// );
/// let out = deliver(&mut Flusher, Msg::Flushed(Flushed)).expect("wired");
/// assert_eq!(out.sent().collect::<Vec<_>>(), [&Msg::ShutdownRequested(ShutdownRequested)]);
/// ```
pub fn deliver<M: Messages, L: Logic<M>>(logic: &mut L, msg: M) -> Option<Handled<M, L>> {
    Seed::new().deliver(logic, msg)
}

/// A run of deliveries to one logic: [`deliver`] with ids and Hold keys
/// that count up across deliveries.
///
/// It mints [`RequestId`]s and [`Reply`](ganzir::Reply)s as the
/// driver would, counting up from 0. A Request the handler sends, and one
/// minted with [`pending`](Self::pending), can then be answered with a
/// Response delivered with [`respond`](Self::respond) or a `Canceled`
/// delivered with [`canceled`](Self::canceled), its terminal answer.
/// Like the driver, it keeps no list of the logic's open
/// Requests: a requester keeps its own, such as a
/// `ganzir_requests::SentRequests`, and a test puts a minted id there itself.
/// Each Request delivered to the logic gets a fresh id, so a logic that
/// keeps the Replies it is given, such as in a `ganzir_requests::OpenRequests`,
/// can tell them apart. Hold keys also count up across deliveries. No other
/// driver check runs.
///
/// [`Out::hold`](ganzir::Out::hold) places a Hold only in a delivery of [`Starting`] or
/// [`Stopping`], the gated phases, and returns `None` on any other Message,
/// as under a real driver. A test whose handler holds on another Message
/// delivered while Starting or Stopping, such as an Outcome, says so with
/// [`gated`](Self::gated).
///
/// Everything it mints names a plugin no application has, so a real driver
/// rejects it ([`Miswired::ForeignReply`](ganzir::Miswired::ForeignReply),
/// [`Miswired::NotItsCancel`](ganzir::Miswired::NotItsCancel)).
///
/// # Examples
///
/// ```
/// use core::convert::Infallible;
/// use ganzir::{Answer, Canceled, Logic, LogicDefinition, Out, RequestId, Stopping, Wiring};
/// use ganzir_test::Seed;
///
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// pub struct Job;
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// pub struct JobDone;
/// ganzir_macros::request!(Job => JobDone);
/// ganzir_macros::messages! { pub enum Msg { Job(Job), JobDone(JobDone) } }
///
/// /// Withdraws every Job it still waits for when Stopping.
/// #[derive(Default)]
/// pub struct Client {
///     /// The Jobs it sent and has not had answered.
///     waiting: Vec<RequestId<Job>>,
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
///         w.on(Self::on_job).on(|me: &mut Self, _: &Stopping, out: &mut Out<Msg, Self>| {
///             for &id in &me.waiting {
///                 out.cancel(id);
///             }
///         });
///     }
/// }
/// impl Client {
///     fn on_job(&mut self, _: Answer<'_, Job>, id: RequestId<Job>, _: &mut Out<Msg, Self>) {
///         self.waiting.retain(|w| *w != id);
///     }
/// }
///
/// let mut seed = Seed::<Msg>::new();
/// let a = seed.pending::<Job>();
/// let b = seed.pending::<Job>();
/// let c = seed.pending::<Job>();
/// // As if the client had sent all three.
/// let mut client = Client { waiting: vec![a, b, c] };
/// // `a` is answered and `b` ended `Stopped`, so it waits only for `c` on
/// // Stopping.
/// seed.respond(&mut client, a, JobDone).expect("wired");
/// seed.canceled(&mut client, b, Canceled::Stopped).expect("wired");
/// let out = seed.deliver(&mut client, Msg::Stopping(Stopping)).expect("wired");
/// assert_eq!(out.cancels::<Job>().collect::<Vec<_>>(), [c]);
/// ```
// design-basis:request-lifecycle
pub struct Seed<M> {
    outside: Outside<M>,
    gated: bool,
}

impl<M: Messages> Seed<M> {
    /// Ids and Hold keys starting at 0, and Holds only on [`Starting`] and
    /// [`Stopping`].
    #[must_use]
    pub fn new() -> Self {
        Self {
            outside: Outside::new(),
            gated: false,
        }
    }
    /// Delivers every later Message as if the phase were Starting or
    /// Stopping (`true`), so [`Out::hold`](ganzir::Out::hold) places a Hold whatever the
    /// Message, or only [`Starting`] and [`Stopping`] themselves that way
    /// (`false`, the default).
    pub fn gated(&mut self, gated: bool) -> &mut Self {
        self.gated = gated;
        self
    }
    /// Mints the id of an `R` as if the logic had sent it in an earlier
    /// delivery and it were still unanswered, for the test to answer or the
    /// logic to cancel. A logic that keeps a table of its Requests, such as
    /// a `ganzir_requests::SentRequests`, learns of it only if the test puts it
    /// there.
    pub fn pending<R: Request>(&mut self) -> RequestId<R>
    where
        M: Contains<R>,
    {
        self.outside.pending()
    }
    /// Delivers `msg` like [`deliver`], with ids and Hold keys continuing
    /// from earlier deliveries. A Request gets a fresh id; a Response gets
    /// id 0 (use [`respond`](Self::respond) to choose).
    pub fn deliver<L: Logic<M>>(&mut self, logic: &mut L, msg: M) -> Option<Handled<M, L>> {
        let gated = self.gated || lifecycle_gated(&msg);
        self.outside.deliver(logic, msg, None, gated)
    }
    /// Delivers `resp` as the Response to the Request `id`:
    /// [`Answer::Response`](ganzir::Answer::Response) to the logic's
    /// `Answer` handler.
    pub fn respond<L: Logic<M>, R: Request>(
        &mut self,
        logic: &mut L,
        id: RequestId<R>,
        resp: R::Response,
    ) -> Option<Handled<M, L>>
    where
        M: Contains<R::Response>,
    {
        let msg = M::inject(resp);
        let gated = self.gated || lifecycle_gated(&msg);
        self.outside.deliver(logic, msg, Some(id.as_u64()), gated)
    }
}

impl<M: Messages> Seed<M> {
    /// Delivers a Cancel of the Request `reply` answers to a provider's
    /// cancel handler, `fn(&mut self, Reply<R>, &mut Out<M, Self>)`, as the
    /// driver does for the first Cancel it absorbs while the Request is open.
    /// The handler gets `reply` back.
    // design-basis:request-lifecycle
    pub fn cancel<L: Logic<M>, R: Request>(
        &mut self,
        logic: &mut L,
        reply: Reply<R>,
    ) -> Option<Handled<M, L>>
    where
        M: Contains<R>,
    {
        let msg = M::inject(Cancel {
            request: <M as Contains<R>>::INDEX,
        });
        self.outside
            .deliver(logic, msg, Some(reply.id().as_u64()), self.gated)
    }
    /// Delivers `how` to a requester's [`Answer`](ganzir::Answer)
    /// handler as the terminal answer to its Request `id`:
    /// [`Answer::Canceled`](ganzir::Answer::Canceled) in place of a
    /// Response.
    pub fn canceled<L: Logic<M>, R: Request>(
        &mut self,
        logic: &mut L,
        id: RequestId<R>,
        how: Canceled,
    ) -> Option<Handled<M, L>>
    where
        M: Contains<R>,
    {
        let msg = M::inject(Cancellation {
            request: <M as Contains<R>>::INDEX,
            how,
        });
        self.outside
            .deliver(logic, msg, Some(id.as_u64()), self.gated)
    }
}

impl<M: Messages> Default for Seed<M> {
    fn default() -> Self {
        Self::new()
    }
}

/// Whether `msg` begins a gated phase, Starting or Stopping, in whose
/// delivery a Hold is allowed.
fn lifecycle_gated<M: Messages>(msg: &M) -> bool {
    let i = msg.index();
    i == <M as Contains<Starting>>::INDEX || i == <M as Contains<Stopping>>::INDEX
}
