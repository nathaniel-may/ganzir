//! First-party helpers for plugin authors, built only on the kernel's
//! public API.
//!
//! - [`OpenRequests`]: a provider's own table of the Requests it has
//!   received and not yet answered or stopped, each with the provider's
//!   state for it. Answering through the table answers each Request once,
//!   [`OpenRequests::respond_all`] answers everything still open, and
//!   [`OpenRequests::stopped_all`] reports it all stopped, as on
//!   [`Stopping`](ganzir::Stopping).
//! - [`SentRequests`]: a requester's own table of the Requests it has sent
//!   and not yet had answered, the mirror of `OpenRequests`. Sending through
//!   the table records each Request, its `Answer` handler removes it with
//!   [`SentRequests::answered`], and [`SentRequests::cancel_all`] cancels
//!   everything still in it.
//!
//! Nothing here needs anything the kernel keeps private, so an application can replace any
//! of it with its own code, or not use it at all.
//!
//! # Sessions: the latest from each sender
//!
//! A plugin that keeps the latest value from each of several senders, such
//! as one status per worker, keys them by a **session**: an open Request
//! that both ends key their state by, through its
//! [`RequestId`](ganzir::RequestId). Each sender opens one with a Request
//! the collector holds open by withholding its answer. Each update is a
//! Request naming that session, so it replaces that sender's entry and no
//! other. The sender ends it with a Cancel, and the collector's cancel
//! handler drops the entry. Two senders running one logic stay apart, with
//! no name or id field of their own.
//!
//! Keep a session's id out of Facts: every handler of a Fact's type sees
//! it, and anyone holding the id can update under it. An update or a Cancel
//! goes only to its provider. An open session does not keep a phase open;
//! close it on [`Stopping`](ganzir::Stopping).
//!
//! The collector keeps its sessions in an [`OpenRequests`], with the latest
//! value as each one's state:
//!
//! ```
//! use ganzir::{Answer, App, Logic, LogicDefinition, Out, Reply, RequestId, Started, Stopping, Wiring};
//! use ganzir_ecosystem_sim::{Sim, VirtualTime};
//! use ganzir_requests::OpenRequests;
//! use ganzir_sim::{Recorder, SimConfig, run};
//! # use core::convert::Infallible;
//!
//! /// Opens a session; answered only when the sender cancels it.
//! #[derive(Debug, Clone, PartialEq, Eq)]
//! pub struct Open;
//! #[derive(Debug, Clone, PartialEq, Eq)]
//! pub struct Closed;
//! /// Replaces the session's value.
//! #[derive(Debug, Clone, PartialEq, Eq)]
//! pub struct Set { pub session: RequestId<Open>, pub value: u8 }
//! #[derive(Debug, Clone, PartialEq, Eq)]
//! pub struct Accepted(pub bool);
//! ganzir_macros::request!(Open => Closed, Set => Accepted);
//! /// The collector's view: the latest value from each open session.
//! #[derive(Debug, Clone, PartialEq, Eq)]
//! pub struct Latest(pub Vec<u8>);
//! ganzir_macros::fact!(Latest);
//! # ganzir_macros::messages! {
//! #     pub enum Msg { Open(Open), Closed(Closed), Set(Set), Accepted(Accepted), Latest(Latest) }
//! # }
//!
//! #[derive(Default)]
//! pub struct Collector {
//!     sessions: OpenRequests<Open, Option<u8>>,
//! }
//! impl Collector {
//!     fn open(&mut self, _: &Open, reply: Reply<Open>, _: &mut Out<Msg, Self>) {
//!         self.sessions.insert(reply, None);
//!     }
//!     fn set(&mut self, set: &Set, reply: Reply<Set>, out: &mut Out<Msg, Self>) {
//!         let slot = self.sessions.get_mut(set.session);
//!         let accepted = slot.is_some();
//!         if let Some((_, value)) = slot {
//!             *value = Some(set.value);
//!             out.send(Latest(self.sessions.iter().filter_map(|(_, v)| *v).collect()));
//!         }
//!         out.respond(reply, Accepted(accepted));
//!     }
//!     fn close(&mut self, reply: Reply<Open>, out: &mut Out<Msg, Self>) {
//!         self.sessions.stopped(out, reply.id());
//!     }
//! }
//! impl Logic<Msg> for Collector {
//!     fn wire(w: &mut Wiring<Self, Msg>) {
//!         w.on(Self::open).on(Self::set).on(Self::close);
//!     }
//! }
//!
//! /// Opens a session on `Started`, sends its values, and closes it on
//! /// `Stopping`.
//! pub struct Sender {
//!     values: [u8; 2],
//!     session: Option<RequestId<Open>>,
//! }
//! impl Sender {
//!     fn started(&mut self, _: &Started, out: &mut Out<Msg, Self>) {
//!         let session = out.request(Open);
//!         self.session = Some(session);
//!         for value in self.values {
//!             let _ = out.request(Set { session, value });
//!         }
//!     }
//!     fn stopping(&mut self, _: &Stopping, out: &mut Out<Msg, Self>) {
//!         if let Some(session) = self.session.take() {
//!             out.cancel(session);
//!         }
//!     }
//! }
//! impl Logic<Msg> for Sender {
//!     fn wire(w: &mut Wiring<Self, Msg>) {
//!         w.on(Self::started)
//!             .on(Self::stopping)
//!             .on(|_: &mut Self, _: Answer<'_, Open>, _: RequestId<Open>, _: &mut Out<Msg, Self>| {})
//!             .on(|_: &mut Self, _: Answer<'_, Set>, _: RequestId<Set>, _: &mut Out<Msg, Self>| {});
//!     }
//! }
//! # impl LogicDefinition for Collector {
//! #     type Command = Infallible;
//! #     type Outcome = Infallible;
//! #     fn name() -> std::borrow::Cow<'static, str> { "collector".into() }
//! # }
//! # impl LogicDefinition for Sender {
//! #     type Command = Infallible;
//! #     type Outcome = Infallible;
//! #     fn name() -> std::borrow::Cow<'static, str> { "sender".into() }
//! # }
//!
//! // Two senders with one logic: each one's later value replaces its earlier.
//! let app = App::<Sim, Msg>::builder()
//!     .add_plugin(Collector::default())
//!     .add_plugin(Sender { values: [10, 11], session: None })
//!     .add_plugin(Sender { values: [20, 21], session: None })
//!     .build()?;
//! let mut rec = Recorder::new();
//! let config = SimConfig { shutdown_at: Some(VirtualTime(1)), ..SimConfig::default() };
//! let _ = run(app, config, &mut rec);
//! let last = rec.delivered().filter_map(|e| match &e.msg {
//!     Msg::Latest(Latest(values)) => Some(values.clone()),
//!     _ => None,
//! });
//! assert_eq!(last.last(), Some(vec![11, 21]));
//! # Ok::<(), ganzir::PreflightReport>(())
//! ```
//!
//! ```toml
//! [dependencies]
//! ganzir-requests = { git = "https://github.com/nathaniel-may/ganzir", tag = "v0.4.0" }
//! ```
// design-basis:admission
#![no_std]
#![forbid(unsafe_code)]
#![warn(missing_docs)]
#![deny(dead_code)]

extern crate alloc;

mod open;
mod sent;

pub use open::OpenRequests;
pub use sent::SentRequests;
