//! Runs an ordinary example test again under every fault.
//!
//! A simulation test tries the one story that its author thought of. Bugs hide
//! where a run is cut short, an Outcome comes late or a second instance is at
//! work. Write the test once with [`macro@test`]. It runs without a fault
//! first, then again with each fault in each place, until the body panics or
//! nothing is left to try.
//!
//! This crate is for tests, so make it a dev-dependency. It runs on the
//! simulation Ecosystem, [`ganzir_ecosystem_sim`], and it uses `std` to catch
//! panics.
//!
//! # Examples
//!
//! A release gate tells an outside service to release a candidate. The world
//! holds everything outside the application, and the simulated adapter changes
//! it while it carries out a Command:
//!
//! ```
//! use ganzir::{Adapter, App, AppBuilder, Plugins};
//! use ganzir_ecosystem_sim::{Sim, SimCx};
//! use ganzir_explore::{Shared, Trial};
//!
//! #[derive(Debug, Hash)]
//! struct World {
//!     released: Vec<&'static str>,
//! }
//!
//! struct SimService {
//!     world: Shared<World>,
//! }
//!
//! impl Adapter for SimService {
//!     type Ecosystem = Sim;
//!     type Command = Release;
//!     type Outcome = Released;
//!     fn execute(&mut self, Release(candidate): Release, cx: &mut SimCx<Released>) {
//!         self.world.change(cx, |w| {
//!             // Without this check the test fails, and names the fault.
//!             if !w.released.contains(&candidate) {
//!                 w.released.push(candidate);
//!             }
//!         });
//!         cx.submit_now(Released);
//!     }
//! }
//!
//! fn application(world: Shared<World>) -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>> {
//!     App::builder().add_plugin((ReleaseGate, SimService { world }))
//! }
//!
//! #[ganzir_explore::test]
//! fn the_candidate_is_released_once(trial: Trial) {
//!     let end = trial.run(World { released: vec![] }, application);
//!     assert_eq!(end.released, ["b2c4e6f"]);
//! }
//! # // A doctest doesn't run `#[test]` functions, so do what the attribute does.
//! # ganzir_explore::explore("the_candidate_is_released_once", &ganzir_explore::Settings::default(), |trial| {
//! #     let end = trial.run(World { released: vec![] }, application);
//! #     assert_eq!(end.released, ["b2c4e6f"]);
//! # })?;
//! # use std::borrow::Cow;
//! # use ganzir::{Logic, LogicDefinition, Out, ShutdownRequested, Started, Wiring};
//! # #[derive(Debug, Clone)]
//! # struct Release(&'static str);
//! # #[derive(Debug, Clone, PartialEq, Eq)]
//! # pub struct Released;
//! # ganzir_macros::outcome!(Released);
//! # ganzir_macros::messages! { pub enum Msg { Released(Released) } }
//! # struct ReleaseGate;
//! # impl LogicDefinition for ReleaseGate {
//! #     type Command = Release;
//! #     type Outcome = Released;
//! #     fn name() -> Cow<'static, str> { "release-gate".into() }
//! # }
//! # impl Logic<Msg> for ReleaseGate {
//! #     fn wire(w: &mut Wiring<Self, Msg>) {
//! #         w.on(|_: &mut Self, _: &Started, out: &mut Out<Msg, Self>| out.command(Release("b2c4e6f")))
//! #             .on(|_: &mut Self, _: &Released, out: &mut Out<Msg, Self>| out.send(ShutdownRequested));
//! #     }
//! # }
//! # Ok::<(), ganzir_explore::Failure>(())
//! ```
//!
//! Assert how things ended, not what happened on the way: a correct retry
//! changes that. The `release-check` example in Ganzir's repository has this
//! test in full, and the reports of a service that forgets.
//!
//! # Faults
//!
//! At one place they are tried in this order. A fault that can't happen to
//! your application is ruled out in words, as in
//! `#[ganzir_explore::test(assume(OneInstance))]`.
//!
//! | Fault | Where | Ruled out by |
//! | --- | --- | --- |
//! | The power goes after a Command was carried out, before its Outcome arrives. | after each Command | `PowerStaysOn` |
//! | An Outcome arrives late. | each Outcome, once it is due | `OutcomesOnTime` |
//! | The operator stops the instance. | after each delivery, until a shutdown has begun | `NeverStopped` |
//! | A second instance works on the same world. | before each batch of Commands | `OneInstance` |
//!
//! - **Power loss.** The power is back at once, and in another run
//!   [ten years](TEN_YEARS) later. `BackWithin(longest)` lowers the ten years.
//! - **Late Outcome.** It waits until the virtual clock has moved k more times
//!   and the work of that moment is done. In another run it is
//!   [as late as it can be](Fault::LateOutcome): until nothing else is left to
//!   do, and [ten years](TEN_YEARS) more. With `assume(TimeDoesNotMatter)` it
//!   comes without the ten years. Later Outcomes of the same adapter wait
//!   behind it. If the instance ends first, a late Outcome never arrives.
//! - **Second instance.** It works to its end, or until its power goes after k
//!   Commands. The first instance stands still meanwhile. So a program that
//!   polls for a lock with no end to it never sees the lock come free, and fails
//!   at the step limit. Give the lock an end, or say `assume(OneInstance)`.
//!
//! An application that works on by itself while an Outcome is late, such as one
//! that polls or sends heartbeats, gets it after
//! [the largest count of clock moves](Fault::LateOutcome). A later arrival isn't
//! tried on it, and the coverage says so. So a bug that needs a longer wait
//! there, such as a heartbeat that outlives a lease, can stay unseen. If it works
//! on without any virtual time passing, it never gets the Outcome, and the test
//! fails at the step limit, also if the application is right. The report names
//! `assume(OutcomesOnTime)`.
//!
//! After a power loss, a stop, or a phase deadline that a fault made an
//! instance miss, a fresh instance is built on the same world. It has an
//! instance id of its own, and the clock never goes back. That repeats until
//! an instance ends by itself. A second instance is different: no fresh one
//! follows it, however it ends, and the one that stood still goes on.
//!
//! # Settings
//!
//! The attribute takes these, separated by commas. [`Settings`] has a method
//! for each.
//!
//! | Setting | Default | Meaning |
//! | --- | --- | --- |
//! | `faults = 2` | 1 | Every combination of up to so many faults. A fault with a count k above 1 [weighs](Fault::weight) two. |
//! | `orders = 4` | 1 | How many orders of Ganzir's own choices to try. |
//! | `max_runs = 1_000_000` | 100,000 | The test fails rather than do more runs. It estimates them before it starts each number of faults. |
//! | `over_limit = run_all` | | Does every run, whatever the limit. |
//! | `over_limit = sample(1_000, seed = 1)` | | Draws so many runs from the first number of faults that goes over the limit. |
//! | `assume(..)` | | Rules faults out, with the names in the table above. `TimeDoesNotMatter` also skips a restart that differs from an earlier one only in its time, and drops the ten years of a [late Outcome](Fault::LateOutcome). That hides bugs with leases and deadlines. |
//! | `thorough` | | Skips nothing. |
//! | `start = VirtualTime(5)` | 0 ms | When the first instance starts. The test fails if the clock of a run [reaches the end of virtual time](Settings::start). |
//! | `starting_deadline = ..`, `stopping_deadline = ..` | as in [`ganzir_sim`] | A `VirtualDuration`, or `None`. |
//! | `max_steps = 1_000` | as in [`ganzir_sim`] | The most driver steps [one instance may take](Settings::max_steps). One that follows a missed phase deadline with no new fault has only those that are left. |
//!
//! One order doesn't replace `ganzir_test::determinism_test!`, which covers
//! several. Keep both.
//!
//! # What fails a test
//!
//! - The body panics, or an instance does.
//! - An instance reaches the [limit of driver steps](Settings::max_steps), or
//!   ends with an error that the application reports.
//! - An adapter catches a panic of the world's `Hash` or `Debug`, so the world
//!   can't be compared.
//! - The clock of a run would reach the end of virtual time.
//! - After a fault, an instance waits with nothing left to do, although it
//!   exits without one, or although it was stopped.
//! - A run differs from an earlier one before its new fault. See
//!   [below](#simulated-adapters-must-be-repeatable).
//!
//! An instance that misses a phase deadline after a fault doesn't fail the
//! test, and neither does a service that waits for a signal and wasn't stopped.
//!
//! Nothing limits memory. An application that never ends while its world grows
//! can fill it before the step limit, and the test process then
//! [ends without a report](Trial::run).
//!
//! The report of a failure under a fault tells how to reproduce it, step by
//! step, and which statement rules each fault out. It calls an Outcome an
//! answer, and a second instance a second copy of the application:
//!
//! ```text
//! To reproduce:
//!   1. Start the application.
//!   2. Stop it right after `ReadCheck` from `release-gate` is carried out.
//!   3. Start it again on the same World, and let it finish.
//!
//! If this can't happen, use `assume(NeverStopped)`.
//! ```
//!
//! # Simulated adapters must be repeatable
//!
//! Each run builds the world anew and carries out every Command again, so the
//! same Commands must give the same world. In a simulated adapter:
//!
//! - take the time from [`SimCx::now`](ganzir_ecosystem_sim::SimCx::now),
//!   never from a real clock;
//! - take random numbers from a seeded generator in the adapter's state or in
//!   the world;
//! - use ordered collections such as `BTreeMap` and `BTreeSet`. `HashMap` and
//!   `HashSet` have another order in each run, and don't implement the
//!   [`Hash`] that a world needs.
//!
//! The same goes for Messages and Commands. Runs are compared by their `Debug`
//! text, so it must show every field that matters, in the same order in each
//! run. A derived one does, unless a field is a `HashSet` or a `HashMap`. A
//! difference that `Debug` doesn't show goes unnoticed. One inside the logic or
//! an adapter is noticed once it shows in a Command, an Outcome, a delivery or
//! the world.
//!
//! An adapter around something real, such as a database server or a
//! subprocess, isn't a simulated adapter. Test it on the Tokio runtime.
//!
//! # What a passing test means
//!
//! It says what was tried, against your model of the outside world. It doesn't
//! say that the program is right. In particular, an adapter carries out a
//! Command whole, so work that is half done inside one Command isn't tried.
//! A passing test prints what it covered; `cargo test -- --nocapture` shows
//! it.
// design-basis:fault-exploration
#![forbid(unsafe_code)]
#![deny(dead_code)]
#![warn(missing_docs)]

extern crate alloc;

mod explore;
mod fault;
mod report;
mod run;
mod settings;
mod story;
mod world;

pub use explore::explore;
pub use fault::{Fault, Plan, PlannedFault, TEN_YEARS};
pub use ganzir_explore_macros::test;
pub use report::{Coverage, Failure, FailureKind};
pub use run::Trial;
pub use settings::Settings;
pub use world::Shared;

/// What the expansion of [`test`](macro@crate::test) calls. It reaches these through
/// the type the test wrote, so it needs no name for this crate.
impl Trial<'_> {
    #[doc(hidden)]
    #[must_use]
    pub fn settings() -> Settings {
        Settings::default()
    }

    #[doc(hidden)]
    #[track_caller]
    #[expect(
        clippy::panic,
        clippy::print_stdout,
        reason = "it is the test: it fails by a panic, and says on stdout what it covered"
    )]
    pub fn check(test: &str, settings: Settings, body: impl Fn(Trial<'_>)) {
        match explore(test, &settings, body) {
            Ok(coverage) => std::println!("{coverage}"),
            Err(failure) => panic!("{failure}"),
        }
    }
}
