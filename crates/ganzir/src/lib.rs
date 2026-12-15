//! Compose an application from plugins at compile time, and drive it as
//! a pure, replayable state machine.
//!
//! An application is a message enum declared with
//! `ganzir_macros::messages!`, and plugins added to an [`AppBuilder`] with
//! [`AppBuilder::add_plugin`]. [`AppBuilder::build`] checks that they fit
//! together and gives an [`App`].
//! A plugin is a pure [`Logic`], optionally paired with an [`Adapter`] that
//! does its IO. They talk only
//! through the single queue: handlers emit Facts, Requests and Responses
//! through [`Out`] and give their adapter Commands, and the adapter answers
//! with Outcomes that re-enter the queue for that plugin alone.
//! A logic declares its Command and Outcome types once, in its
//! [`LogicDefinition`], and any adapter with those types is an
//! [`AdapterFor`] it, so no plugin crate defines an adapter trait of its own.
//! A runtime turns the `App` into a [`Driver`] and steps it.
//!
//! The kernel holds no domain concepts. It is `no_std`, forbids
//! `unsafe`, and its own code never panics, so the same logic runs under
//! simulation and in production.
//!
//! # Example
//!
//! A plugin that answers every `Ping`, checked when the application is built, without running:
//!
//! ```
//! use core::convert::Infallible;
//! use ganzir::{App, Logic, LogicDefinition, Out, Reply, Wiring};
//! # use ganzir::{Adapter, Contains, Ecosystem, PluginId};
//! # pub enum AnyEco {}
//! # impl Ecosystem for AnyEco {
//! #     type Cx<O> = ();
//! #     type Hub<M> = ();
//! #     type Instant = u64; type Duration = u64;
//! #     fn after(at: u64, d: u64) -> u64 { at.saturating_add(d) }
//! # }
//! # impl<M: 'static> ganzir::Executes<M> for AnyEco {
//! #     fn execute<A: Adapter<Ecosystem = Self>>(_: &mut (), _: PluginId, _: &mut A, _: A::Command) where M: Contains<A::Outcome> {}
//! # }
//!
//! #[derive(Debug, Clone, PartialEq, Eq)]
//! pub struct Ping;
//! #[derive(Debug, Clone, PartialEq, Eq)]
//! pub struct Pong;
//! ganzir_macros::request!(Ping => Pong);
//! ganzir_macros::messages! { pub enum Msg { Ping(Ping), Pong(Pong) } }
//!
//! pub struct PongLogic;
//! impl LogicDefinition for PongLogic {
//!     type Command = Infallible;
//!     type Outcome = Infallible;
//!     fn name() -> std::borrow::Cow<'static, str> {
//!         "pong-logic".into()
//!     }
//! }
//! impl Logic<Msg> for PongLogic {
//!     fn wire(w: &mut Wiring<Self, Msg>) {
//!         w.on(Self::on_ping);
//!     }
//! }
//! impl PongLogic {
//!     fn on_ping(&mut self, _: &Ping, reply: Reply<Ping>, out: &mut Out<Msg, Self>) {
//!         out.respond(reply, Pong);
//!     }
//! }
//!
//! let app = App::<AnyEco, Msg>::builder().add_plugin(PongLogic).build()?;
//! # let _ = app;
//! # Ok::<(), ganzir::PreflightReport>(())
//! ```
//!
//! # Wiring mistakes
//!
//! The type system checks only the application's message enum, the Ecosystem
//! match, and that each adapter takes its logic's Command and reports its
//! Outcome. Everything else about wiring is checked by
//! [Preflight](AppBuilder::build) before anything runs, or stops the instance
//! with [`ExitReason::Miswired`] the first time it happens.
//!
//! # Macros and the test kit
//!
//! The kernel has the traits and no exported macros. The macros
//! that implement the [`Message`] traits and declare the application's enum
//! (`fact!`, `request!`, `outcome!`, `uses!` and `messages!`) are in the
//! first-party crate `ganzir-macros`. The one-line test that checks an
//! application's logic is deterministic (`determinism_test!`) is in
//! `ganzir-test`, and so are `Seed` and `deliver`, which unit-test a plugin's private handlers. They are built
//! on [`Outside`], the one test item the kernel keeps, because only the
//! kernel mints `RequestId`s and `Reply`s.
//!
//! # Witnesses and Command types
//!
//! A [`Witness`] sees every Command through
//! [`commanded<C: Debug + Any>`](Witness::commanded), so it can learn each
//! Command's type and keep its own table from type to renderer: the kernel
//! names `Any` only as a bound, and the table belongs to the Witness. The
//! plugin list's types, [`Cons`] and [`Nil`], are public, and so is the
//! marker [`Adapted`] that tells adapted plugins from pure ones, so a crate
//! outside the kernel can write a trait over the list, such as "every
//! adapted plugin's Command can be rendered", and an application that fails it
//! does not compile.
//!
//! # Features
//!
//! The optional `serde` feature adds encode-only `serde::Serialize` derives
//! for [`PluginId`], [`Reply`], [`RequestId`], the four Lifecycle Messages,
//! [`Cancel`], [`Cancellation`], and [`Canceled`]. A serializer can
//! identify a Reply by the newtype name `REPLY_TOKEN`. Formats with
//! transparent newtypes encode it as the Request's number. The kernel
//! stays `no_std` and has no dependencies when the feature is off.
// design-basis:outcomes-re-enter, design-basis:adapters-keyed-on-ecosystem, design-basis:one-queue, design-basis:pure-logic, design-basis:admission, design-basis:request-lifecycle#request-correlation, design-basis:witness-command-type
#![no_std]
#![cfg_attr(verus_only, feature(proc_macro_hygiene, allocator_ext))]
#![forbid(unsafe_code)]
#![warn(missing_docs)]
#![deny(dead_code)]

extern crate alloc;

mod adapter;
mod app;
mod cancel;
mod driver;
mod envelope;
mod lifecycle;
mod message;
mod ordering;
mod plugin;
mod preflight;
mod roster;
mod schedule;

pub use adapter::{Adapter, AdapterFor, Ecosystem, Executes};
pub use app::{Adapted, App, AppBuilder, Cons, Nil, Plugin, Plugins};
pub use cancel::{Answer, Cancel, Canceled, Cancellation};
pub use driver::{Driver, DriverSettings, Progress, Witness};
pub use envelope::{Envelope, PluginId, Reply, RequestId, Route};
pub use lifecycle::{
    ExitReason, HoldKey, Miswired, OutstandingHold, ShutdownRequested, Started, Starting, Stopping,
};
pub use message::{Contains, Fact, Kind, Message, Messages, Outcome, Request, Response};
pub use ordering::OrderingLevel;
pub use plugin::{Handled, Handler, Logic, LogicDefinition, Out, Outside, Wiring};
pub use preflight::{PreflightError, PreflightReport};
pub use roster::{PluginLabel, Roster, Start};
pub use schedule::{ChoicePoint, Pick, PluginOrder, Scheduler};

/// The stable serde newtype name that identifies a [`Reply`] to a Witness.
///
/// A serializer receives this name in `serialize_newtype_struct` and
/// receives the Request number as its value.
#[cfg(feature = "serde")]
pub const REPLY_TOKEN: &str = "$ganzir::Reply";
