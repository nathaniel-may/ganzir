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
//! | The application freezes: it stands still while time passes, and then goes on. | after each Command | `ThawsWithin(VirtualDuration(0))`, `TimeDoesNotMatter` |
//! | An Outcome arrives late. | each Outcome, once it is due | `OutcomesOnTime` |
//! | The operator stops the instance. | after each delivery, until a shutdown has begun | `NeverStopped` |
//! | A second instance works on the same world. | before each batch of Commands | `OneInstance` |
//!
//! - **Power loss.** The power is back at once, and in another run
//!   [ten years](TEN_YEARS) later. `PowerBackWithin(longest)` lowers the ten
//!   years.
//! - **Freeze.** The same instance goes on [ten years](TEN_YEARS) later, with
//!   everything it had in memory. The rest of the batch is carried out then, and
//!   all that came due meanwhile is due at once. So a lease that the application
//!   still believes in has run out, and [the store](Fault::Freeze) has to refuse
//!   the write. `ThawsWithin(longest)` lowers the ten years. Shorter freezes
//!   aren't tried, and that leaves bugs out. A store that refuses a write because
//!   a login of a week has run out hides that it doesn't check a lease of a
//!   minute. While the application is Starting, ten years also pass the phase's
//!   deadline, unless the test sets none or a longer one. To try a shorter
//!   freeze, name its length with `ThawsWithin` in a second test.
//! - **Late Outcome.** It waits until the virtual clock has moved k more times
//!   and the work of that moment is done. In another run it is
//!   [as late as it can be](Fault::LateOutcome): until nothing else is left to
//!   do, and [ten years](TEN_YEARS) more. With `assume(TimeDoesNotMatter)` it
//!   comes without the ten years. Later Outcomes of the same adapter wait
//!   behind it. If the instance ends first, a late Outcome never arrives.
//! - **Second instance.** It works to its end, or until its power goes after k
//!   Commands. The first instance stands still meanwhile. So a program that
//!   polls for a lock with no end to it never sees the lock come free, and fails
//!   at the step limit. Give the lock an end, or say `assume(OneInstance)` if
//!   [that holds](#when-each-assumption-holds).
//!
//! An application that works on by itself while an Outcome is late, such as one
//! that polls or sends heartbeats, gets it after
//! [the largest count of clock moves](Fault::LateOutcome). A later arrival isn't
//! tried on it, and the coverage says so. A freeze finds a lease that runs out
//! there. A bug that also needs this one Outcome to come last can stay unseen.
//!
//! If it works on until the Outcome arrives, without any virtual time passing,
//! it never gets the Outcome, and the test fails at the step limit, also if the
//! application is right. That is a limit of the simulation. Let virtual time
//! pass between two polls, for example with a timer, and the Outcome arrives.
//! The report names `assume(OutcomesOnTime)`. Use it only if
//! [it holds](#when-each-assumption-holds) for every adapter of the application,
//! not just for the one that polls. It has a cost: late Outcomes aren't tested
//! then.
//!
//! An application that makes up for every beat it missed has ten years of them
//! to make up for after a freeze, and can reach the step limit. Let it skip the
//! ones that it missed. Name a shorter time with `ThawsWithin` only if
//! [it holds](#when-each-assumption-holds), because a longer freeze isn't tried
//! then.
//!
//! After a power loss, a stop, or a phase deadline that a fault made an
//! instance miss, a fresh instance is built on the same world. It has an
//! instance id of its own, and the clock never goes back. That repeats until
//! an instance ends by itself. A second instance is different: no fresh one
//! follows it, however it ends, and the one that stood still goes on.
//!
//! # When each assumption holds
//!
//! A test has failed, and its report names an assume statement that rules the
//! fault out. Use it only if the fault can't happen to you, not because it is
//! unlikely. Each one holds under these conditions:
//!
//! | Assume statement | It holds when | It looks true, but isn't |
//! | --- | --- | --- |
//! | `PowerStaysOn` | The world ends with the process, so nothing is left that could be half done. | A server with a backup battery. The process can still be killed, or crash. |
//! | `PowerBackWithin` | Something outside the application refuses to start it after a longer outage. | It has always come back quickly so far. |
//! | `ThawsWithin` | Every pause is sure to end within the time that you give. The machine never sleeps, hard real-time scheduling guarantees that the application runs again within that time, and nothing in the process, such as a garbage collection, pauses it for longer. Or a hardware watchdog, which counts on whatever the machine does, resets it when the application's own loop has been silent for that long. | A language without garbage collection. The machine can still sleep, and a virtual machine can be moved. |
//! | `OutcomesOnTime` | No adapter of the application asks anything outside the process, and nothing can overtake an answer. | The service is usually fast. Or the adapter that the report names stays inside the process, but another one asks a service. |
//! | `NeverStopped` | Nothing can ask the application to shut down. It only ends by itself or by a power loss. | Nobody has pressed Ctrl-C yet. Every new deployment stops the old one. |
//! | `OneInstance` | Every instance that can reach the world takes the same lock first, and holds it for as long as it lives. | A deployment with one replica. The old one can still run while the new one starts. Or a file lock, when two machines or containers share one database. Or a lease, which can run out while its holder lives. |
//! | `TimeDoesNotMatter` | No lease, login, deadline or timeout changes the result when it runs out, in the application or in what it talks to, and nothing else depends on the time or the date. | The application never reads the clock, but a service that it uses ends a session. |
//!
//! What an assume statement rules out stays untested:
//!
//! | Assume statement | Not tested with it |
//! | --- | --- |
//! | `PowerStaysOn` | A power loss after any Command, and what a fresh instance makes of the world it finds after a power loss. Also a second instance that loses its power halfway. |
//! | `PowerBackWithin` | Whatever runs out only during a longer outage. With 0 the power is always back at once. |
//! | `ThawsWithin` | Whatever runs out only during a longer freeze. A freeze of that length is still tried, or one of ten years if that is shorter. With 0 none is. |
//! | `OutcomesOnTime` | An Outcome that is late by itself, and so is overtaken by another one, comes after a timeout or a lease has run out, or never comes. That is also so for an application that uses the assume statement because it polls without virtual time passing. |
//! | `NeverStopped` | A shutdown in the middle of the work, and the start after it. |
//! | `OneInstance` | Two instances at work on one world, and one that stands still while another works. |
//! | `TimeDoesNotMatter` | Every freeze, and the ten years of a power loss and of a late Outcome. Also a restart that differs from an earlier one only in its time. |
//!
//! `ThawsWithin` bounds only the freeze. The first instance can stand still for
//! longer while a second one works, and only `OneInstance` rules that out.
//!
//! # Settings
//!
//! The attribute takes these, separated by commas. [`Settings`] has a method
//! for each.
//!
//! | Setting | Default | Meaning |
//! | --- | --- | --- |
//! | `faults = 2` | 1 | Every combination of up to so many faults. A fault with a count k above 1 [weighs](Fault::weight) two. |
//! | `orders = 4` | 1 | How many orders of Ganzir's own choices to try, at least 1. |
//! | `max_runs = 1_000_000` | 100,000 | The test fails rather than do more runs. It estimates them before it starts each number of faults. |
//! | `over_limit = run_all` | | Does every run, whatever the limit. |
//! | `over_limit = sample(1_000, seed = 1)` | | Draws so many runs from the first number of faults that goes over the limit. |
//! | `assume(..)` | | Rules faults out, with the names in the table above. `PowerBackWithin(longest)` and `ThawsWithin(longest)` bound one. `TimeDoesNotMatter` also skips a restart that differs from an earlier one only in its time, and drops the ten years of a [late Outcome](Fault::LateOutcome). That hides bugs with leases and deadlines, and with whatever else depends on the time or the date. See [when each holds](#when-each-assumption-holds). |
//! | `thorough` | | Skips nothing. |
//! | `start = VirtualTime(5)` | 0 ms | When the first instance starts. The test fails if the clock of a run [reaches the end of virtual time](Settings::start). |
//! | `starting_deadline = ..`, `stopping_deadline = ..` | as in [`ganzir_sim`] | A `VirtualDuration`, or `None`. |
//! | `max_steps = 1_000` | as in [`ganzir_sim`] | The most driver steps [one instance may take](Settings::max_steps), at least 1. If an instance misses a phase deadline and no new fault happened while it ran, the next one has only those that are left. |
//!
//! One order doesn't replace `ganzir_test::determinism_test!`, which covers
//! several. Keep both.
//!
//! # What fails a test
//!
//! - The body panics, or an instance does.
//! - An instance needs more driver steps than [the limit](Settings::max_steps),
//!   or ends with an error that the application reports.
//! - An adapter catches a panic of the world's `Hash` or `Debug`, so the world
//!   can't be compared.
//! - The clock of a run would reach the end of virtual time.
//! - After a fault, an instance waits with nothing left to do, although it
//!   exits without one, or although it was stopped.
//! - A run differs from an earlier one before its new fault. See
//!   [below](#simulated-adapters-must-be-repeatable).
//!
//! An instance that misses a phase deadline after a fault doesn't fail the
//! test. Neither does a service that waits for a signal and wasn't stopped, if
//! it also waits in the run without a fault.
//!
//! Nothing limits memory. An application that never ends while its world grows
//! can fill it before the step limit, and the test process then
//! [ends without a report](Trial::run).
//!
//! The report of a failure under a fault tells in numbered lines how to
//! reproduce it, and which assume statement rules each fault out. It calls an
//! Outcome an answer, and a second instance a second copy of the application:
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
