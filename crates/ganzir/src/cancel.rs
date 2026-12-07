//! Cancellation: each Request gets exactly one terminal answer, and a
//! Cancel gets none of its own.
//!
//! A requester cancels with [`Out::cancel`](crate::Out::cancel). Its
//! Response handler takes an [`Answer<'_, R>`](Answer), the only Response
//! handler shape, and receives exactly one of the Response or a
//! [`Canceled`]. Which one is decided by what the driver *absorbs* first,
//! from the output of the handler that emitted it:
//!
//! - the provider's `respond` absorbed before the Cancel: the requester gets
//!   the Response, and the Cancel does nothing;
//! - the Cancel absorbed first and the provider has no cancel handler: the
//!   requester gets [`Canceled::Detached`] at once. The provider's later
//!   `respond` or `stopped` goes to nobody, on
//!   [`Route::Late`](crate::Route::Late), so Witnesses still see it;
//! - the Cancel absorbed first and the provider has a cancel handler
//!   (`fn(&mut self, Reply<R>, &mut Out<M, Self>)`): the handler runs at
//!   most once, while the Request is still open, and the provider ends the
//!   Request with `respond`, [`Out::stopped`](crate::Out::stopped) or
//!   [`Out::detached`](crate::Out::detached).
//!
//! A requester that never cancels can still get [`Canceled::Stopped`]: a
//! provider may report `stopped` during Stopping, without a Cancel, once its
//! cleanup is confirmed. So the `Canceled` arm is every requester's
//! shutdown path.
//!
//! Duplicate Cancels do nothing. Every `out.cancel` is one
//! [`Route::Cancel`](crate::Route::Cancel) Envelope, so Witnesses see them
//! all.
// design-basis:request-lifecycle
// Vocabulary the trusted declarations in verification/ name (`--no-cheating`).
#![cfg_attr(verus_only, verus::trusted)]

use core::fmt;

use crate::message::{Kind, Message, Request};

/// How a Request ended without its Response.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum Canceled {
    /// The work stopped before it finished, and the provider confirmed it
    /// with [`Out::stopped`](crate::Out::stopped): after a Cancel, or during
    /// Stopping.
    Stopped,
    /// Nobody stopped the work: the provider has no cancel handler, so the
    /// driver answered at once, or it reported
    /// [`Out::detached`](crate::Out::detached). The work may run on. Only a
    /// requester that canceled gets it.
    Detached,
}

/// A Request's one terminal answer, as the requester's Response handler
/// receives it: the Response, or how the Request ended without one.
///
/// A requester wires `fn(&mut self, Answer<'_, R>, RequestId<R>, &mut Out<M,
/// Self>)`, and it is the only shape a Response handler has. It handles both
/// arms: `Canceled` is also how a requester that never cancels hears that
/// its provider stopped the work during Stopping.
///
/// # Lifetimes
///
/// `Answer` borrows the Response, so its handler must accept any lifetime.
/// A method or other fn item does, as does a closure whose parameters are
/// all annotated. A closure that leaves `Answer`'s type to inference does
/// not compile, so write the handler as a method:
///
/// ```compile_fail,E0277
/// use core::convert::Infallible;
/// use ganzir::{Logic, LogicDefinition, Wiring};
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// pub struct Job;
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// pub struct JobDone;
/// ganzir_macros::request!(Job => JobDone);
/// ganzir_macros::messages! { pub enum Msg { Job(Job), JobDone(JobDone) } }
/// pub struct Client;
/// impl LogicDefinition for Client {
///     type Command = Infallible;
///     type Outcome = Infallible;
///     fn name() -> std::borrow::Cow<'static, str> {
///         "client".into()
///     }
/// }
/// impl Logic<Msg> for Client {
///     fn wire(w: &mut Wiring<Self, Msg>) {
///         w.on(|_: &mut Self, _answer, _id, _out| {}); // the types are left to inference
///     }
/// }
/// ```
///
/// The same handler as a method compiles:
///
/// ```
/// use core::convert::Infallible;
/// use ganzir::{Answer, Canceled, Logic, LogicDefinition, Out, RequestId, Wiring};
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// pub struct Job;
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// pub struct JobDone;
/// ganzir_macros::request!(Job => JobDone);
/// ganzir_macros::messages! { pub enum Msg { Job(Job), JobDone(JobDone) } }
/// pub struct Client;
/// impl LogicDefinition for Client {
///     type Command = Infallible;
///     type Outcome = Infallible;
///     fn name() -> std::borrow::Cow<'static, str> {
///         "client".into()
///     }
/// }
/// impl Logic<Msg> for Client {
///     fn wire(w: &mut Wiring<Self, Msg>) {
///         w.on(Self::on_job);
///     }
/// }
/// impl Client {
///     fn on_job(&mut self, answer: Answer<'_, Job>, _: RequestId<Job>, _: &mut Out<Msg, Self>) {
///         match answer {
///             Answer::Response(JobDone) => {}
///             // The shutdown path: release any Hold placed while waiting.
///             Answer::Canceled(Canceled::Stopped | Canceled::Detached) => {}
///         }
///     }
/// }
/// ```
pub enum Answer<'a, R: Request> {
    /// The provider answered first.
    Response(&'a R::Response),
    /// The Request ended without a Response.
    Canceled(Canceled),
}

#[allow(
    clippy::expl_impl_clone_on_copy,
    reason = "Deriving Clone would add an unnecessary R: Clone bound"
)]
impl<R: Request> Clone for Answer<'_, R> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<R: Request> Copy for Answer<'_, R> {}
impl<R: Request> PartialEq for Answer<'_, R> {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Response(a), Self::Response(b)) => a == b,
            (Self::Canceled(a), Self::Canceled(b)) => a == b,
            _ => false,
        }
    }
}
impl<R: Request> Eq for Answer<'_, R> {}
impl<R: Request> fmt::Debug for Answer<'_, R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Response(r) => f.debug_tuple("Response").field(r).finish(),
            Self::Canceled(c) => f.debug_tuple("Canceled").field(c).finish(),
        }
    }
}

/// The kernel's Message on a [`Route::Cancel`](crate::Route::Cancel): a
/// requester withdrew a Request.
///
/// `ganzir_macros::messages!` adds it to every application's enum, as it does
/// the Lifecycle Messages. The driver builds it, and it never reaches a
/// plugin as itself: the provider's cancel handler takes the Request's
/// [`Reply`](crate::Reply). Preflight rejects a `&Cancel` handler.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Cancel {
    /// The withdrawn Request type's message index.
    pub request: usize,
}

/// The kernel's Message that ends a Request without its Response.
///
/// On a [`Route::Response`](crate::Route::Response) it is the Request's one
/// terminal answer, and the requester reads it through
/// [`Answer::Canceled`]. On a [`Route::Late`](crate::Route::Late) it is a
/// provider's `stopped` after the driver had already answered `Detached`.
///
/// `ganzir_macros::messages!` adds it to every application's enum, as it does
/// the Lifecycle Messages. The driver builds it. Preflight rejects a
/// `&Cancellation` handler.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Cancellation {
    /// The Request type's message index.
    pub request: usize,
    /// How it ended.
    pub how: Canceled,
}

impl Message for Cancel {
    const NAME: &'static str = "Cancel";
    const KIND: Kind = Kind::Fact;
    type Paired = Self;
}
impl Message for Cancellation {
    const NAME: &'static str = "Cancellation";
    const KIND: Kind = Kind::Fact;
    type Paired = Self;
}
