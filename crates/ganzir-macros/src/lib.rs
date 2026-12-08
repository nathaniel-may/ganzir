//! The macros that declare an application's Messages, implementing the
//! kernel's [`Message`](ganzir::Message) traits for you.
//!
//! **This crate is user-facing.** Despite the `-macros` suffix, it is not
//! an implementation detail of another crate: an application, a plugin or a
//! protocol crate depends on `ganzir` for the traits and on
//! `ganzir-macros` for these macros, and calls them as
//! `ganzir_macros::messages!` and so on. The kernel is not re-exported
//! from here.
//!
//! - [`fact!`](crate::fact): a Fact, "this happened".
//! - [`request!`](crate::request): a Request and its one Response.
//! - [`outcome!`](crate::outcome): an Outcome an adapter reports to its
//!   own logic.
//! - [`uses!`](crate::uses): the one bound a plugin puts on the application's
//!   message enum.
//! - [`messages!`](crate::messages): the application's message enum itself.
//!
//! Each macro is a local rewrite: it writes the same trait impls a person
//! could write by hand, so another macro, or a hand-written
//! impl, can stand in for any of them.
//!
//! # The kernel version is part of the contract
//!
//! Every expansion names the kernel's traits, through this crate's own
//! dependency on `ganzir`. Use the `ganzir` this crate was
//! released with (the same version): with any other, the expansions
//! implement the traits of a kernel your application does not use, and nothing
//! you declare is a Message to it.
//!
//! # Example
//!
//! ```
//! use ganzir::Messages;
//!
//! #[derive(Debug, Clone, PartialEq, Eq)]
//! pub struct Ready;
//! ganzir_macros::fact!(Ready);
//! ganzir_macros::messages! { pub enum Msg { Ready(Ready) } }
//!
//! assert_eq!(Msg::NAMES.last(), Some(&"Ready"));
//! ```
// design-basis:admission
#![no_std]
#![forbid(unsafe_code)]
#![warn(missing_docs)]

/// What the expansions reach the kernel through. Not part of the API.
///
/// `$crate::__private::kernel` follows this crate's own dependency, so the
/// macros work in a crate that names the kernel differently, or does not
/// name it at all.
#[doc(hidden)]
pub mod __private {
    pub use ganzir as kernel;
}

/// Implements [`Message`](ganzir::Message) and [`Fact`](ganzir::Fact) for each listed type.
///
/// ```
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// pub struct Ready;
/// ganzir_macros::fact!(Ready);
/// assert_eq!(<Ready as ganzir::Message>::NAME, "Ready");
/// ```
#[macro_export]
macro_rules! fact {
    ($($t:ty),+ $(,)?) => {$(
        impl $crate::__private::kernel::Message for $t {
            const NAME: &'static str = stringify!($t);
            const KIND: $crate::__private::kernel::Kind = $crate::__private::kernel::Kind::Fact;
            type Paired = Self;
        }
        impl $crate::__private::kernel::Fact for $t {}
    )+};
}

/// Implements [`Request`](ganzir::Request) for each `Request => Response` pair, and
/// [`Message`](ganzir::Message) for both.
///
/// Each names the other as its [`Message::Paired`](ganzir::Message::Paired), so an application that lists
/// a Response in [`messages!`](crate::messages) must list its Request too.
/// A Response type answers exactly one Request: pairing it twice is a
/// conflicting impl. See [`messages!`](crate::messages) for an example.
#[macro_export]
macro_rules! request {
    ($($req:ty => $resp:ty),+ $(,)?) => {$(
        impl $crate::__private::kernel::Message for $req {
            const NAME: &'static str = stringify!($req);
            const KIND: $crate::__private::kernel::Kind = $crate::__private::kernel::Kind::Request;
            type Paired = $resp;
        }
        impl $crate::__private::kernel::Request for $req {
            type Response = $resp;
        }
        impl $crate::__private::kernel::Message for $resp {
            const NAME: &'static str = stringify!($resp);
            const KIND: $crate::__private::kernel::Kind = $crate::__private::kernel::Kind::Response;
            type Paired = $req;
        }
        impl $crate::__private::kernel::Response for $resp { type Request = $req; }
    )+};
}

/// Implements [`Message`](ganzir::Message) and [`Outcome`](ganzir::Outcome) for each listed adapter Outcome
/// type.
///
/// An Outcome is not a [`Fact`](ganzir::Fact), so no handler can send one. See
/// [`Adapter`](ganzir::Adapter) for an example.
#[macro_export]
macro_rules! outcome {
    ($($t:ty),+ $(,)?) => {$(
        impl $crate::__private::kernel::Message for $t {
            const NAME: &'static str = stringify!($t);
            const KIND: $crate::__private::kernel::Kind = $crate::__private::kernel::Kind::Outcome;
            type Paired = Self;
        }
        impl $crate::__private::kernel::Outcome for $t {}
    )+};
}

/// Declares a bound on the application's enum for the Message types a plugin uses.
///
/// The trait is implemented by every message enum that has all of them, and
/// the kernel's own Messages, Lifecycle and cancellation, which every enum
/// has. Attributes, including doc comments, are passed on to the trait.
///
/// Adding a Message type to a published plugin's bound is a breaking change
/// for applications that must add it to their [`messages!`] declaration.
///
/// # Examples
///
/// When a plugin that uses `Ping` adds `Reset`, its application's Message
/// enum must contain both types to satisfy the new bound.
///
/// ```
/// use core::convert::Infallible;
/// use ganzir::{Logic, LogicDefinition, Out, Wiring};
///
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// pub struct Ping;
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// pub struct Reset;
/// ganzir_macros::fact!(Ping, Reset);
/// ganzir_macros::uses!(
///     /// Every message enum a `PingReader` can join.
///     pub trait PingReaderMessages: Ping, Reset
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
///         w.on(|_: &mut Self, _: &Ping, _: &mut Out<M, Self>| {})
///             .on(|_: &mut Self, _: &Reset, _: &mut Out<M, Self>| {});
///     }
/// }
///
/// ganzir_macros::messages! { pub enum Msg { Ping(Ping), Reset(Reset) } }
/// # fn accepts_reader<L: Logic<Msg>>(_: L) {}
/// # accepts_reader(PingReader);
/// ```
#[macro_export]
macro_rules! uses {
    ($(#[$meta:meta])* $vis:vis trait $name:ident: $($t:ty),+ $(,)?) => {
        $(#[$meta])*
        $vis trait $name: $crate::__private::kernel::Messages $(+ $crate::__private::kernel::Contains<$t>)+ {}
        impl<M: $crate::__private::kernel::Messages $(+ $crate::__private::kernel::Contains<$t>)+> $name for M {}
    };
}

/// Declares the application's message enum, the closed set of every Message
/// type its plugins use.
///
/// List every Fact, Request, Response and adapter Outcome. Each is already
/// `Debug`, `Clone` and `Eq`, as every [`Message`](ganzir::Message) is, and the enum derives
/// the same. The kernel's Lifecycle Messages are
/// added first, automatically, and then its two cancellation Messages,
/// `Cancel` and `Cancellation`, so no application lists anything to make a
/// Request cancelable. Routing by type without `Any` or `TypeId`
/// needs this closed set: each variant's position is a `const` index the
/// driver routes on.
///
/// ```
/// use ganzir::{Kind, Messages};
///
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// pub struct Ping;
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// pub struct Pong;
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// pub struct Done;
/// ganzir_macros::request!(Ping => Pong);
/// ganzir_macros::outcome!(Done);
///
/// ganzir_macros::messages! {
///     pub enum Msg {
///         Ping(Ping),
///         Pong(Pong),
///         Done(Done),
///     }
/// }
///
/// // The Lifecycle Messages come first, then the cancellation ones.
/// assert_eq!(
///     Msg::NAMES,
///     ["Starting", "Started", "ShutdownRequested", "Stopping", "Cancel", "Cancellation", "Ping", "Pong", "Done"]
/// );
/// assert_eq!(Msg::KINDS.get(8), Some(&Kind::Outcome));
/// // A Request and its Response name each other.
/// assert_eq!(Msg::PAIRED.get(6), Some(&7));
/// assert_eq!(Msg::PAIRED.get(7), Some(&6));
/// assert_eq!(Msg::Pong(Pong).index(), 7);
/// ```
///
/// To serialize the Message enum, enable `ganzir`'s `serde` feature
/// and the `serde` feature of each plugin whose protocol types you list.
/// Every other variant payload must also implement `serde::Serialize`.
///
/// ```
/// #[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
/// pub struct Ready;
/// ganzir_macros::fact!(Ready);
///
/// ganzir_macros::messages! {
///     #[derive(serde::Serialize)]
///     pub enum Msg { Ready(Ready) }
/// }
///
/// fn recordable(_: &impl serde::Serialize) {}
/// recordable(&Msg::Ready(Ready));
/// ```
// design-basis:request-lifecycle
#[macro_export]
macro_rules! messages {
    ($(#[$meta:meta])* $vis:vis enum $name:ident { $($var:ident($ty:ty)),* $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq)]
        $vis enum $name {
            Starting($crate::__private::kernel::Starting),
            Started($crate::__private::kernel::Started),
            ShutdownRequested($crate::__private::kernel::ShutdownRequested),
            Stopping($crate::__private::kernel::Stopping),
            Cancel($crate::__private::kernel::Cancel),
            Cancellation($crate::__private::kernel::Cancellation),
            $($var($ty)),*
        }

        const _: () = {
            #[allow(non_camel_case_types, dead_code, clippy::enum_variant_names)]
            #[repr(usize)]
            enum __Index { Starting, Started, ShutdownRequested, Stopping, Cancel, Cancellation, $($var),* }

            impl $crate::__private::kernel::Messages for $name {
                const NAMES: &'static [&'static str] = &[
                    "Starting", "Started", "ShutdownRequested", "Stopping", "Cancel", "Cancellation",
                    $(<$ty as $crate::__private::kernel::Message>::NAME),*
                ];
                const KINDS: &'static [$crate::__private::kernel::Kind] = &[
                    $crate::__private::kernel::Kind::Fact, $crate::__private::kernel::Kind::Fact, $crate::__private::kernel::Kind::Fact, $crate::__private::kernel::Kind::Fact,
                    $crate::__private::kernel::Kind::Fact, $crate::__private::kernel::Kind::Fact,
                    $(<$ty as $crate::__private::kernel::Message>::KIND),*
                ];
                const PAIRED: &'static [usize] = &[
                    __Index::Starting as usize, __Index::Started as usize,
                    __Index::ShutdownRequested as usize, __Index::Stopping as usize,
                    __Index::Cancel as usize, __Index::Cancellation as usize,
                    $(<Self as $crate::__private::kernel::Contains<<$ty as $crate::__private::kernel::Message>::Paired>>::INDEX),*
                ];
                fn index(&self) -> usize {
                    match self {
                        Self::Starting(_) => __Index::Starting as usize,
                        Self::Started(_) => __Index::Started as usize,
                        Self::ShutdownRequested(_) => __Index::ShutdownRequested as usize,
                        Self::Stopping(_) => __Index::Stopping as usize,
                        Self::Cancel(_) => __Index::Cancel as usize,
                        Self::Cancellation(_) => __Index::Cancellation as usize,
                        $(Self::$var(_) => __Index::$var as usize),*
                    }
                }
            }

            $crate::messages!(@contains $name, __Index,
                Starting($crate::__private::kernel::Starting),
                Started($crate::__private::kernel::Started),
                ShutdownRequested($crate::__private::kernel::ShutdownRequested),
                Stopping($crate::__private::kernel::Stopping),
                Cancel($crate::__private::kernel::Cancel),
                Cancellation($crate::__private::kernel::Cancellation),
                $($var($ty)),*);
        };
    };
    (@contains $name:ident, $idx:ident, $($var:ident($ty:ty)),* $(,)?) => {$(
        impl $crate::__private::kernel::Contains<$ty> for $name {
            const INDEX: usize = $idx::$var as usize;
            fn inject(t: $ty) -> Self { Self::$var(t) }
            fn project(&self) -> Option<&$ty> {
                match self { Self::$var(t) => Some(t), _ => None }
            }
        }
    )*};
}
