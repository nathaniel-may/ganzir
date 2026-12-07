//! The test kit: one-line tests that check an application's component
//! contracts through its public API, and the helpers that unit-test a
//! plugin's private handlers.
//!
//! - [`preflight_test!`](crate::preflight_test): the application's wiring
//!   passes the kernel's [Preflight](ganzir::App::preflight).
//! - [`determinism_test!`](crate::determinism_test), and
//!   [`check_determinism`] under it: the application's logic gives the same run
//!   every time under `ganzir-sim`, so replay and a Witness's
//!   record are true. A failure is a [`DeterminismReport`],
//!   printed under a [`DeterminismHeader`] that says how to recreate it.
//!   [`DETERMINISM_SEEDS`] and [`DEFAULT_RUNS_PER_SEED`] say how hard it
//!   looks.
//! - [`deliver`] and [`Seed`]: run one Message through a logic's wiring
//!   without an application, so its handlers can stay private and still be
//!   unit-tested. They are built on the kernel's
//!   [`Outside`](ganzir::Outside), which mints every id under a
//!   plugin no application has, so only the kernel ever mints one.
//!
//! A plugin's integration tests should use both macros, so every
//! application built from it is checked for sound wiring and a deterministic
//! run, and its unit tests use `deliver` or `Seed`. Depend on this crate as
//! a dev-dependency:
//!
//! ```toml
//! [dev-dependencies]
//! ganzir-test = "0.1"
//! ```
//!
//! Neither the kernel nor the simulation runtime depends on it. Its macros
//! expand only to items of this crate, through `$crate`, and to whatever
//! the caller passes in, so they work under any name the caller gives the
//! kernel.
//!
//! The panics in its macros are test assertions: they expand in the
//! caller's test crate, never in this one, whose own code never panics.
// design-basis:pure-logic, design-basis:request-lifecycle#request-correlation
#![no_std]
#![forbid(unsafe_code)]
#![warn(missing_docs)]

extern crate alloc;

mod determinism;
mod seed;

pub use determinism::{
    DEFAULT_RUNS_PER_SEED, DETERMINISM_SEEDS, DeterminismHeader, DeterminismReport,
    check_determinism,
};
pub use seed::{Seed, deliver};

/// Generates a `#[test]` named `$name` that runs Preflight on `$app`.
///
/// `$app` is an expression evaluating to an [`App`](ganzir::App); it is
/// evaluated inside the test.
///
/// # Panics
///
/// The generated test panics with the [`PreflightReport`](ganzir::PreflightReport) when Preflight
/// fails, so `cargo test` prints every mistake. The `panic!` expands in the
/// caller's test crate, never in this one.
///
/// # Examples
///
/// ```
/// use core::convert::Infallible;
/// use ganzir::{App, Ecosystem, Logic, LogicDefinition, Out, Plugins, Wiring};
///
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// pub struct Ping;
/// ganzir_macros::fact!(Ping);
/// ganzir_macros::messages! { pub enum Msg { Ping(Ping) } }
///
/// pub struct PingReader;
/// impl LogicDefinition for PingReader {
///     type Command = Infallible;
///     type Outcome = Infallible;
///     fn name() -> std::borrow::Cow<'static, str> {
///         "ping-reader".into()
///     }
/// }
/// impl Logic<Msg> for PingReader {
///     fn wire(w: &mut Wiring<Self, Msg>) {
///         w.on(|_: &mut Self, _: &Ping, _: &mut Out<Msg, Self>| {});
///     }
/// }
///
/// fn application<E: Ecosystem>() -> App<E, Msg, impl Plugins<E, Msg>> {
///     App::new().add_plugin(PingReader)
/// }
///
/// # pub enum AnyEco {}
/// # impl Ecosystem for AnyEco {
/// #     type Cx<O> = ();
/// #     type Hub<M> = ();
/// #     type Instant = u64; type Duration = u64;
/// #     fn after(at: u64, d: u64) -> u64 { at.saturating_add(d) }
/// #     fn execute<A: ganzir::Adapter<Ecosystem = Self>, M: ganzir::Contains<A::Outcome> + Send + 'static>(_: &mut (), _: ganzir::PluginId, _: &mut A, _: A::Command) {}
/// # }
/// ganzir_test::preflight_test!(application_passes_preflight, application::<AnyEco>());
/// # fn main() {
/// // The generated test passes exactly when this does.
/// assert_eq!(application::<AnyEco>().preflight(), Ok(()));
/// # }
/// ```
#[macro_export]
macro_rules! preflight_test {
    ($name:ident, $app:expr) => {
        #[test]
        fn $name() {
            if let Err(report) = $app.preflight() {
                panic!("{report}");
            }
        }
    };
}
