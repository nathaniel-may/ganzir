//! Message types and the application's closed set of them.
// Vocabulary the trusted declarations in verification/ name (`--no-cheating`).
#![cfg_attr(verus_only, verus::trusted)]

use core::convert::Infallible;
use core::fmt::Debug;

/// What a Message type is, which decides how the driver routes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(verus_only, vstd::prelude::verus_verify)]
pub enum Kind {
    /// "This happened": delivered to every handler for its type, or, as a
    /// confirmation on [`Route::Confirmation`](crate::Route::Confirmation),
    /// only to the plugin that named it.
    Fact,
    /// "Do this": delivered to its one handler, with a [`Reply`](crate::Reply).
    Request,
    /// The answer to a Request, delivered only to the plugin that sent it.
    Response,
    /// Reported by one plugin's adapter, delivered only to that plugin.
    // design-basis:outcomes-re-enter
    Outcome,
}

/// A type that can travel on the queue.
///
/// Implement it with `ganzir_macros::fact!`, `ganzir_macros::request!` or
/// `ganzir_macros::outcome!`, or write it only as the macros would. The
/// kernel declares `ShutdownRequested` that way. Preflight's
/// exactly-one-handler check is computed from what each plugin wires, not
/// from how a Message was declared, so it holds for a hand-written impl too.
///
/// Every Message is a plain value: `Debug`, `Clone` and `Eq`. Witnesses
/// record what they see and replay compares it with what it recorded,
/// so a Message must be copyable and comparable, and it must
/// never hold anything that cannot be, such as a secret or a live resource.
/// A payload missing one of them fails where it is declared:
///
/// ```compile_fail,E0277
/// #[derive(Debug, PartialEq, Eq)] // no `Clone`
/// pub struct Ping;
/// ganzir_macros::fact!(Ping); // "the trait bound `Ping: Clone` is not satisfied"
/// ```
// design-basis:outcomes-re-enter, design-basis:plugins-are-trusted
pub trait Message: Sized + 'static + Debug + Clone + Eq {
    /// The type's name, for diagnostics only: Preflight reports, exits and
    /// logs.
    const NAME: &'static str;
    /// Which kind of Message it is, which decides its routing.
    const KIND: Kind;
    /// For a Request, its Response type; for a Response, its Request type;
    /// for anything else, itself. Lets the driver find the Response a
    /// Request's sender must handle, and Preflight find the Request a
    /// Response's handler sends, each with one lookup.
    type Paired: Message;
}

/// A Message that says "this happened", delivered to every handler for its
/// type, except as a confirmation: a Fact named in
/// [`Out::send_then`](crate::Out::send_then) reaches only the plugin that
/// named it, on [`Route::Confirmation`](crate::Route::Confirmation).
///
/// The only kind [`Out::send`](crate::Out::send) accepts. The kernel's
/// [`Starting`](crate::Starting), [`Started`](crate::Started) and
/// [`Stopping`](crate::Stopping) are Facts by [`Kind`] but do not implement
/// this trait, so no plugin can send one. Implement it with
/// `ganzir_macros::fact!`.
pub trait Fact: Message {}

/// A Message an adapter reports back to its own plugin's logic.
///
/// Bounds [`Adapter::Outcome`](crate::Adapter::Outcome), so an adapter
/// cannot report a Fact, Request or Response. Implement it with
/// `ganzir_macros::outcome!`, or write it only as the macro would.
///
/// A Fact as an adapter's Outcome does not compile:
///
/// ```compile_fail,E0277
/// use ganzir::Adapter;
/// # pub enum Here {}
/// # impl ganzir::Ecosystem for Here {
/// #     type Cx<O> = ();
/// #     type Hub<M> = ();
/// #     type Instant = u64; type Duration = u64;
/// #     fn after(at: u64, d: u64) -> u64 { at.saturating_add(d) }
/// # }
/// # impl<M: 'static> ganzir::Executes<M> for Here {
/// #     fn execute<A: Adapter<Ecosystem = Self>>(_: &mut (), _: ganzir::PluginId, _: &mut A, _: A::Command) where M: ganzir::Contains<A::Outcome> {}
/// # }
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// pub struct Ping;
/// ganzir_macros::fact!(Ping); // `outcome!(Ping)` compiles
/// pub struct PingAdapter;
/// impl Adapter for PingAdapter {
///     type Ecosystem = Here;
///     type Command = ();
///     type Outcome = Ping;
///     fn execute(&mut self, _: (), _: &mut ()) {}
/// }
/// ```
// design-basis:outcomes-re-enter
pub trait Outcome: Message {}

/// The Outcome of a logic with no adapter, which can never be reported.
impl Message for Infallible {
    const NAME: &'static str = "Infallible";
    const KIND: Kind = Kind::Outcome;
    type Paired = Self;
}
impl Outcome for Infallible {}

/// A Message that says "do this", delivered to exactly one handler, whose
/// Response goes back only to the requester.
///
/// Implement it with `ganzir_macros::request!`.
///
/// A handwritten Request must name its Response in both associated types.
///
/// ```compile_fail,E0271
/// use ganzir::{Kind, Message, Request, Response, Starting};
/// #[derive(Debug, Clone, Eq, PartialEq)]
/// struct Ping;
/// #[derive(Debug, Clone, Eq, PartialEq)]
/// struct Pong;
/// impl Message for Ping {
///     const NAME: &'static str = "Ping";
///     const KIND: Kind = Kind::Request;
///     type Paired = Starting; // Must be Pong.
/// }
/// impl Message for Pong {
///     const NAME: &'static str = "Pong";
///     const KIND: Kind = Kind::Response;
///     type Paired = Ping;
/// }
/// impl Request for Ping { type Response = Pong; }
/// impl Response for Pong { type Request = Ping; }
/// ```
pub trait Request: Message<Paired = <Self as Request>::Response> {
    /// The one Response type that answers this Request.
    type Response: Response<Request = Self>;
}

/// A Message that answers a Request, delivered only to the plugin that sent
/// it.
///
/// Its handler receives the [`RequestId`](crate::RequestId) of the Request
/// it answers. Implement it with `ganzir_macros::request!`.
/// A handwritten Response must name the same Request in `Message::Paired`
/// and `Response::Request`.
pub trait Response: Message<Paired = <Self as Response>::Request> {
    /// The one Request type this answers.
    type Request: Request<Response = Self>;
}

/// The application's closed set of Message types, Lifecycle Messages included.
///
/// Implemented by the enum `ganzir_macros::messages!` declares. Each
/// variant's position is its index; the slices below are indexed by it.
///
/// A hand-written implementation, such as a code generator's, is supported
/// if it keeps the contract `messages!` keeps:
///
/// - Each Message type has its own variant and its own index, and a value
///   injected as one type projects only as that type.
/// - `NAMES`, `KINDS` and `PAIRED` have one entry per variant, in index
///   order, and describe it consistently.
/// - Each Request is paired with its Response, and that Response with it.
/// - [`index`](Self::index) is a function of the value, and agrees with
///   [`Contains::INDEX`] for the variant holding each type.
/// - Each [`Contains`] impl's `inject(t)` depends only on `t`, and its
///   `inject` and `project` agree.
///
/// Breaking the contract is a logic error, as for a `HashMap` key whose
/// hash changes: the driver may misroute a Message or stop the instance,
/// but it never causes undefined behavior. Ganzir does not check a
/// hand-written implementation, and does not diagnose a broken one.
// design-basis:messages-contract
pub trait Messages:
    Sized
    + 'static
    + Clone
    + Contains<crate::Starting>
    + Contains<crate::Started>
    + Contains<crate::ShutdownRequested>
    + Contains<crate::Stopping>
    + Contains<crate::Cancel>
    + Contains<crate::Cancellation>
{
    /// Each variant's [`Message::NAME`].
    const NAMES: &'static [&'static str];
    /// Each variant's [`Message::KIND`].
    const KINDS: &'static [Kind];
    /// For each variant, the index of its [`Message::Paired`] type: a
    /// Request's Response, a Response's Request, and otherwise itself.
    const PAIRED: &'static [usize];
    /// The index of this value's variant. It depends on the value alone:
    /// the same value always gives the same index.
    fn index(&self) -> usize;
}

/// The application's message enum `Self` has a variant for the Message type `T`.
///
/// Implemented by `ganzir_macros::messages!`. A plugin generic over the
/// application's enum names the types it needs as one bound with
/// `ganzir_macros::uses!`.
///
/// A hand-written impl keeps the [`Messages`] contract: `INDEX` is the
/// index of `T`'s own variant, which holds no other Message type,
/// `inject(t)` depends only on `t`, and `project` finds a `T` in exactly
/// the values `inject` builds from one.
///
/// The diagnostic names the fix. A plugin that sends a type missing from
/// its `uses!` list does not compile, and the error says "add `Pong` to
/// the application's `ganzir_macros::messages!` (or, in a plugin, to its
/// `ganzir_macros::uses!` list)":
///
/// ```compile_fail,E0277
/// use core::convert::Infallible;
/// use ganzir::{Logic, LogicDefinition, Out, Wiring};
///
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// pub struct Ping;
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// pub struct Pong;
/// ganzir_macros::fact!(Ping, Pong);
/// ganzir_macros::uses!(
///     /// Every message enum a `PingReader` can join.
///     pub trait PingReaderMessages: Ping // `Ping, Pong` compiles
/// );
///
/// pub struct PingReader;
/// impl LogicDefinition for PingReader {
///     type Command = Infallible;
///     type Outcome = Infallible;
///     fn name() -> std::borrow::Cow<'static, str> {
///         "ping-reader".into()
///     }
/// }
/// impl<M: PingReaderMessages> Logic<M> for PingReader {
///     fn wire(w: &mut Wiring<Self, M>) {
///         w.on(|_: &mut Self, _: &Ping, out: &mut Out<M, Self>| out.send(Pong));
///     }
/// }
/// ```
#[diagnostic::on_unimplemented(
    message = "the application's message enum `{Self}` has no variant for `{T}`",
    label = "add `{T}` to the application's `ganzir_macros::messages!` (or, in a plugin, to its `ganzir_macros::uses!` list)",
    note = "every Message type a plugin handles or emits, and every Outcome its adapter reports, must be in both"
)]
pub trait Contains<T: Message> {
    /// The index of `T`'s variant.
    const INDEX: usize;
    /// Wraps `t` in its variant.
    fn inject(t: T) -> Self;
    /// The `T` inside, or `None` if this value is another variant.
    fn project(&self) -> Option<&T>;
}
