//! Test-only proofs that a Witness may learn a Command's type, and
//! a trait outside the kernel may range over the plugin list. This crate
//! has no library code: its integration tests (`tests/registry.rs`) hold
//! the registry Witness and the run-time proofs, and the doctests below are
//! the compile-time ones.
//!
//! Each doctest declares the same compile-time trait as the integration
//! tests, reduced to what the compiler checks: `AllCommandsSerialize` over
//! `ganzir::Nil` and `ganzir::Cons`, which
//! requires `serde::Serialize` of every adapted plugin's Command and skips
//! pure plugins, and a `log` function that accepts only an application passing
//! it, as the registry Witness's constructor does.
//!
//! # An application whose adapted Commands are all `Serialize` compiles
//!
//! ```
//! # use std::borrow::Cow;
//! # use std::convert::Infallible;
//! # use ganzir_ecosystem_sim::{Sim, SimCx};
//! # use ganzir::{Adapted, Adapter, App, AppBuilder, Cons, Logic, LogicDefinition, Nil, Out, Plugins, Wiring};
//! # #[diagnostic::on_unimplemented(message = "a plugin's Command in `{Self}` is not `serde::Serialize`, so the registry Witness cannot render it")]
//! # pub trait AllCommandsSerialize {}
//! # impl AllCommandsSerialize for Nil {}
//! # impl<X, C, T: AllCommandsSerialize> AllCommandsSerialize for Cons<X, (), C, T> {}
//! # impl<X, A, C: serde::Serialize, T: AllCommandsSerialize> AllCommandsSerialize for Cons<X, Adapted<A>, C, T> {}
//! # pub fn log<P: AllCommandsSerialize>(_: &App<Sim, Msg, P>) {}
//! # #[derive(Debug, Clone, PartialEq, Eq)]
//! # pub struct Done;
//! # ganzir_macros::outcome!(Done);
//! # ganzir_macros::messages! { pub enum Msg { Done(Done) } }
//! # pub struct Quiet;
//! # impl LogicDefinition for Quiet {
//! #     type Command = Infallible;
//! #     type Outcome = Infallible;
//! #     fn name() -> Cow<'static, str> { "quiet".into() }
//! # }
//! # impl Logic<Msg> for Quiet { fn wire(_: &mut Wiring<Self, Msg>) {} }
//! # pub struct Clock;
//! # impl LogicDefinition for Clock {
//! #     type Command = Sleep;
//! #     type Outcome = Done;
//! #     fn name() -> Cow<'static, str> { "clock".into() }
//! # }
//! # impl Logic<Msg> for Clock {
//! #     fn wire(w: &mut Wiring<Self, Msg>) { w.on(|_: &mut Self, _: &Done, _: &mut Out<Msg, Self>| {}); }
//! # }
//! # pub struct SimClock;
//! # impl Adapter for SimClock {
//! #     type Ecosystem = Sim;
//! #     type Command = Sleep;
//! #     type Outcome = Done;
//! #     fn execute(&mut self, _: Sleep, _: &mut SimCx<Done>) {}
//! # }
//! #[derive(Debug, serde::Serialize)]
//! pub struct Sleep {
//!     ms: u64,
//! }
//!
//! // A pure plugin (`Command = Infallible`) and an adapted one.
//! let app = App::<Sim, Msg>::builder().add_plugin(Quiet).add_plugin((Clock, SimClock)).build()?;
//! log(&app);
//!
//! // An opaque application passes when it names the trait.
//! fn base() -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg> + AllCommandsSerialize> {
//!     App::builder().add_plugin((Clock, SimClock))
//! }
//! log(&base().build()?);
//! # Ok::<(), ganzir::PreflightReport>(())
//! ```
//!
//! # An adapted plugin whose Command isn't `Serialize` fails the trait
//!
//! ```compile_fail,E0277
//! # use std::borrow::Cow;
//! # use ganzir_ecosystem_sim::{Sim, SimCx};
//! # use ganzir::{Adapted, Adapter, App, Cons, Logic, LogicDefinition, Nil, Out, Wiring};
//! # #[diagnostic::on_unimplemented(message = "a plugin's Command in `{Self}` is not `serde::Serialize`, so the registry Witness cannot render it")]
//! # pub trait AllCommandsSerialize {}
//! # impl AllCommandsSerialize for Nil {}
//! # impl<X, C, T: AllCommandsSerialize> AllCommandsSerialize for Cons<X, (), C, T> {}
//! # impl<X, A, C: serde::Serialize, T: AllCommandsSerialize> AllCommandsSerialize for Cons<X, Adapted<A>, C, T> {}
//! # pub fn log<P: AllCommandsSerialize>(_: &App<Sim, Msg, P>) {}
//! # #[derive(Debug, Clone, PartialEq, Eq)]
//! # pub struct Done;
//! # ganzir_macros::outcome!(Done);
//! # ganzir_macros::messages! { pub enum Msg { Done(Done) } }
//! # pub struct Secretive;
//! # impl LogicDefinition for Secretive {
//! #     type Command = Opaque;
//! #     type Outcome = Done;
//! #     fn name() -> Cow<'static, str> { "secretive".into() }
//! # }
//! # impl Logic<Msg> for Secretive {
//! #     fn wire(w: &mut Wiring<Self, Msg>) { w.on(|_: &mut Self, _: &Done, _: &mut Out<Msg, Self>| {}); }
//! # }
//! # pub struct SimSecretive;
//! # impl Adapter for SimSecretive {
//! #     type Ecosystem = Sim;
//! #     type Command = Opaque;
//! #     type Outcome = Done;
//! #     fn execute(&mut self, _: Opaque, _: &mut SimCx<Done>) {}
//! # }
//! /// Not `Serialize`.
//! #[derive(Debug)]
//! pub struct Opaque;
//!
//! let app = App::<Sim, Msg>::builder().add_plugin((Secretive, SimSecretive)).build()?;
//! log(&app);
//! # Ok::<(), ganzir::PreflightReport>(())
//! ```
//!
//! # An opaque application missing the bound fails with the trait's message
//!
//! ```compile_fail,E0277
//! # use std::borrow::Cow;
//! # use ganzir_ecosystem_sim::{Sim, SimCx};
//! # use ganzir::{Adapted, Adapter, App, AppBuilder, Cons, Logic, LogicDefinition, Nil, Out, Plugins, Wiring};
//! # #[diagnostic::on_unimplemented(message = "a plugin's Command in `{Self}` is not `serde::Serialize`, so the registry Witness cannot render it")]
//! # pub trait AllCommandsSerialize {}
//! # impl AllCommandsSerialize for Nil {}
//! # impl<X, C, T: AllCommandsSerialize> AllCommandsSerialize for Cons<X, (), C, T> {}
//! # impl<X, A, C: serde::Serialize, T: AllCommandsSerialize> AllCommandsSerialize for Cons<X, Adapted<A>, C, T> {}
//! # pub fn log<P: AllCommandsSerialize>(_: &App<Sim, Msg, P>) {}
//! # #[derive(Debug, Clone, PartialEq, Eq)]
//! # pub struct Done;
//! # ganzir_macros::outcome!(Done);
//! # ganzir_macros::messages! { pub enum Msg { Done(Done) } }
//! # pub struct Clock;
//! # impl LogicDefinition for Clock {
//! #     type Command = Sleep;
//! #     type Outcome = Done;
//! #     fn name() -> Cow<'static, str> { "clock".into() }
//! # }
//! # impl Logic<Msg> for Clock {
//! #     fn wire(w: &mut Wiring<Self, Msg>) { w.on(|_: &mut Self, _: &Done, _: &mut Out<Msg, Self>| {}); }
//! # }
//! # pub struct SimClock;
//! # impl Adapter for SimClock {
//! #     type Ecosystem = Sim;
//! #     type Command = Sleep;
//! #     type Outcome = Done;
//! #     fn execute(&mut self, _: Sleep, _: &mut SimCx<Done>) {}
//! # }
//! #[derive(Debug, serde::Serialize)]
//! pub struct Sleep {
//!     ms: u64,
//! }
//!
//! // Every Command is `Serialize`, but the return type hides it.
//! fn base() -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>> {
//!     App::builder().add_plugin((Clock, SimClock))
//! }
//! log(&base().build()?);
//! # Ok::<(), ganzir::PreflightReport>(())
//! ```
//!
//! # A Command that borrows fails where it's declared
//!
//! ```compile_fail,E0477
//! # use std::borrow::Cow;
//! # use ganzir::LogicDefinition;
//! # #[derive(Debug, Clone, PartialEq, Eq)]
//! # pub struct Done;
//! # ganzir_macros::outcome!(Done);
//! pub struct Borrows<'a>(&'a str);
//! impl<'a> LogicDefinition for Borrows<'a> {
//!     // Commands are `'static`, so a Witness can learn their type.
//!     type Command = &'a str;
//!     type Outcome = Done;
//!     fn name() -> Cow<'static, str> {
//!         "borrows".into()
//!     }
//! }
//! ```
// design-basis:witness-command-type
