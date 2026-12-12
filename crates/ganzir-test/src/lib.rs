//! The test kit: a one-line test that an application's logic is deterministic,
//! and the helpers that unit-test a plugin's private handlers.
//!
//! - [`determinism_test!`](crate::determinism_test), and
//!   [`check_determinism`] under it: the application's logic gives the same run
//!   every time under `ganzir-sim`, so replay and a Witness's
//!   record are true. A failure is a [`DeterminismReport`],
//!   printed under a [`DeterminismHeader`] that says how to recreate it.
//!   [`DETERMINISM_SEEDS`] and [`DEFAULT_RUNS_PER_SEED`] say how hard it
//!   looks. The record includes every delivered confirmation a plugin
//!   named with [`Out::send_then`](ganzir::Out::send_then), on its route.
//! - [`deliver`] and [`Seed`]: run one Message through a logic's wiring
//!   without an application, so its handlers can stay private and still be
//!   unit-tested. They are built on the kernel's
//!   [`Outside`](ganzir::Outside), which mints every id under a
//!   plugin no application has, so only the kernel ever mints one.
//!
//! A plugin's integration tests should use [`determinism_test!`](crate::determinism_test),
//! so every application built from it is checked for a deterministic run, and
//! its unit tests use `deliver` or `Seed`.
//!
//! That an application fits together needs no macro: an ordinary test builds
//! it. Share the setup in a function that returns an
//! [`AppBuilder`](ganzir::AppBuilder), so each test can add a plugin before it
//! calls [`build`](ganzir::AppBuilder::build):
//!
//! ```
//! use ganzir::{App, AppBuilder, Plugins, PreflightReport};
//! use ganzir_ecosystem_sim::{Sim, VirtualTime};
//! use ganzir_signal::SignalOutcome;
//! use ganzir_signal_sim::SimSignal;
//! use ganzir_sim::SimConfig;
//!
//! ganzir_macros::messages! {
//!     pub enum Msg { SignalOutcome(SignalOutcome) }
//! }
//!
//! fn application() -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>> {
//!     App::builder().add_plugin(ganzir_signal::plugin(SimSignal::at(VirtualTime(1_000))))
//! }
//!
//! # /*
//! #[test]
//! # */
//! fn the_application_fits_together() -> Result<(), PreflightReport> {
//!     let _ = application().build()?;
//!     Ok(())
//! }
//!
//! ganzir_test::determinism_test!(the_application_is_deterministic, application(), SimConfig::default());
//! # fn main() -> Result<(), PreflightReport> { the_application_fits_together() }
//! ```
//!
//! Any test that runs the application in simulation shows the same, since a
//! runtime takes only a built [`App`](ganzir::App). `determinism_test!` is one.
//!
//! Depend on this crate as a dev-dependency:
//!
//! ```toml
//! [dev-dependencies]
//! ganzir-test = { git = "https://github.com/nathaniel-may/ganzir", tag = "v0.4.0" }
//! ```
//!
//! Neither the kernel nor the simulation runtime depends on it. Its macro
//! expands only to items of this crate, through `$crate`, and to whatever
//! the caller passes in, so it works under any name the caller gives the
//! kernel.
//!
//! The panics in its macro are test assertions: they expand in the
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
