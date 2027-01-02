//! Connect simulation adapters and runtimes through the [`Sim`] Ecosystem.
//!
//! Every simulation adapter and runtime shares this Ecosystem. Adapters
//! schedule Outcomes on a virtual timeline through [`SimCx`].
//! Runtimes hold the [`SimHub`] and decide when those Outcomes arrive. The
//! adapter span tags tracing events with the plugin's order. The crate is
//! `no_std`.
//!
//! # Simulated adapters have no effects
//!
//! A simulated adapter is a deterministic function of its Command, the
//! virtual time from [`SimCx::now`], and its own state. It reports Outcomes
//! only through [`SimCx`]. It must never access files, sockets, threads, the
//! real clock, randomness, or the environment.
//!
//! So it is repeatable: the same Commands give the same Outcomes at the same
//! virtual times. Take the time from [`SimCx::now`]. Take random numbers from a
//! generator with a fixed seed, kept in the adapter's state. Keep anything
//! whose order can show in a `BTreeMap`, a `BTreeSet` or a `Vec`: a `HashMap`
//! iterates in another order each time. An adapter around something real, such
//! as a database server or a subprocess, isn't a simulated adapter. Test it on
//! the Tokio runtime.
//!
//! There is one more thing an adapter may use: the world of a
//! `ganzir-explore` test, which several adapters and instances share. That
//! doesn't weaken replay, because an exploration never replays a recorded
//! trace over it. Each of its runs builds the world anew and carries out every
//! Command again.
//!
//! Put simulated adapters in a `#![no_std]` crate with `no_std` dependencies,
//! as Ganzir does, to keep standard-library effect APIs out of their reach.
//! Running replay on adapters with effects is unsupported and could lead
//! to failed or malformed replay results.
//!
//! # Examples
//!
//! An adapter can report the same Outcome immediately or at a chosen
//! virtual time. The runtime advances its clock to deliver scheduled Outcomes.
//!
//! ```
//! use ganzir::Adapter;
//! use ganzir_ecosystem_sim::{Sim, SimCx, VirtualTime};
//!
//! #[derive(Debug, Clone, PartialEq, Eq)]
//! struct Finished;
//! ganzir_macros::outcome!(Finished);
//!
//! struct SimWork;
//!
//! impl Adapter for SimWork {
//!     type Ecosystem = Sim;
//!     type Command = Option<VirtualTime>;
//!     type Outcome = Finished;
//!
//!     fn execute(&mut self, at: Self::Command, cx: &mut SimCx<Finished>) {
//!         match at {
//!             Some(at) => cx.schedule_at(at, Finished),
//!             None => cx.submit_now(Finished),
//!         }
//!     }
//! }
//!
//! # use std::borrow::Cow;
//! # use ganzir::{App, ExitReason, Logic, LogicDefinition, Out, ShutdownRequested, Started, Wiring};
//! # use ganzir_run::NoWitness;
//! #
//! # ganzir_macros::messages! { enum Msg { Finished(Finished) } }
//! #
//! # struct Work(Option<VirtualTime>);
//! #
//! # impl LogicDefinition for Work {
//! #     type Command = Option<VirtualTime>;
//! #     type Outcome = Finished;
//! #     fn name() -> Cow<'static, str> { "work".into() }
//! # }
//! #
//! # impl Logic<Msg> for Work {
//! #     fn wire(w: &mut Wiring<Self, Msg>) {
//! #         w.on(Self::on_started).on(Self::on_finished);
//! #     }
//! # }
//! #
//! # impl Work {
//! #     fn on_started(&mut self, _: &Started, out: &mut Out<Msg, Self>) {
//! #         out.command(self.0);
//! #     }
//! #
//! #     fn on_finished(&mut self, _: &Finished, out: &mut Out<Msg, Self>) {
//! #         out.send(ShutdownRequested);
//! #     }
//! # }
//!
//! # fn main() -> Result<(), ganzir::PreflightReport> {
//! #     use ganzir_sim::{SimConfig, SimExit};
//! #     for (at, expected) in [(None, VirtualTime(0)), (Some(VirtualTime(25)), VirtualTime(25))] {
//! #         let app = App::builder().add_plugin((Work(at), SimWork)).build()?;
//! #         let run = ganzir_sim::run(app, SimConfig::default(), &mut NoWitness);
//! #         assert_eq!(run.now, expected);
//! #         assert_eq!(run.exit, SimExit::Exited(ExitReason::Clean));
//! #     }
//! #     Ok(())
//! # }
//! ```
#![no_std]
#![forbid(unsafe_code)]
#![warn(missing_docs)]

extern crate alloc;

use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use core::num::NonZeroU32;

use ganzir::{Adapter, Contains, Ecosystem, Executes, PluginId};
use ganzir_run::DriverDefaults;

/// The Ecosystem of adapters written for deterministic simulation.
///
/// An adapter for it gets a [`SimCx`]; a runtime for it holds a [`SimHub`].
pub enum Sim {}
impl Ecosystem for Sim {
    type Cx<O> = SimCx<O>;
    type Hub<M> = SimHub<M>;
    type Instant = VirtualTime;
    type Duration = VirtualDuration;

    fn after(at: VirtualTime, d: VirtualDuration) -> VirtualTime {
        VirtualTime(at.0.saturating_add(d.0))
    }
}

impl<M: 'static> Executes<M> for Sim {
    fn execute<A>(hub: &mut SimHub<M>, owner: PluginId, adapter: &mut A, cmd: A::Command)
    where
        A: Adapter<Ecosystem = Self>,
        M: Contains<A::Outcome>,
    {
        if hub.power_is_cut() {
            return;
        }
        let command = hub.carried_out;
        let mut cx = SimCx {
            now: hub.now,
            command,
            scheduled: Vec::new(),
        };
        tracing::trace_span!(target: "ganzir::ecosystem", "adapter", plugin = owner.index() as u64)
            .in_scope(|| adapter.execute(cmd, &mut cx));
        hub.carried_out = command.saturating_add(1);
        hub.thaw();
        for (at, o) in cx.scheduled {
            let due = DueOutcome {
                owner,
                command,
                outcome: M::inject(o),
            };
            hub.timeline.insert((at, hub.next), due);
            hub.next = hub.next.wrapping_add(1);
        }
    }
}

/// The simulation's defaults: a quantum of 1, and ten virtual seconds for
/// each of Starting and Stopping, so a test whose Hold is never released
/// ends quickly in virtual time rather than waiting forever.
impl DriverDefaults for Sim {
    const QUANTUM: NonZeroU32 = NonZeroU32::MIN;
    /// Ten virtual seconds.
    const STARTING_DEADLINE_MS: Option<u64> = Some(10_000);
    /// Ten virtual seconds.
    const STOPPING_DEADLINE_MS: Option<u64> = Some(10_000);
    fn from_millis(ms: u64) -> VirtualDuration {
        VirtualDuration(ms)
    }
}

/// A point on the simulation's virtual clock, in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct VirtualTime(pub u64);

/// A length of virtual time, in milliseconds: the [`Sim`] Ecosystem's
/// [`Duration`](Ecosystem::Duration).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct VirtualDuration(pub u64);

/// What a simulation adapter gets for one Command: the virtual clock, and a
/// timeline for its own Outcomes `O`.
///
/// The clock does not move while the adapter runs, so every Outcome it
/// schedules is measured from the same `now`.
///
/// # Examples
///
/// See the [crate example](crate#examples) for reporting an Outcome from an adapter.
pub struct SimCx<O> {
    now: VirtualTime,
    command: u64,
    scheduled: Vec<(VirtualTime, O)>,
}
impl<O> SimCx<O> {
    /// The virtual time the Command runs at.
    #[must_use]
    pub fn now(&self) -> VirtualTime {
        self.now
    }
    /// The number of this Command among those the instance's adapters have
    /// carried out, counted from 0.
    ///
    /// It lets a test kit tell which Command did what, as `ganzir-explore`
    /// does for a world that several adapters share. An adapter's own
    /// behavior has no use for it. [`DueOutcome::command`] is the same number.
    #[must_use]
    pub fn command(&self) -> u64 {
        self.command
    }
    /// Schedules `o` to arrive at `at`, or now if `at` has passed.
    pub fn schedule_at(&mut self, at: VirtualTime, o: O) {
        self.scheduled
            .push((if at < self.now { self.now } else { at }, o));
    }
    /// Schedules `o` to arrive now.
    pub fn submit_now(&mut self, o: O) {
        self.scheduled.push((self.now, o));
    }
}

/// An Outcome with where it came from: one that is due, from
/// [`SimHub::take_due_outcomes`], or one still on its way, from
/// [`SimHub::scheduled`].
///
/// `#[non_exhaustive]`: only the Hub builds one, so a later release may add a
/// field.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct DueOutcome<M> {
    /// The plugin whose adapter reported it.
    pub owner: PluginId,
    /// The number of the Command it was reported for, as
    /// [`SimCx::command`] gave it.
    pub command: u64,
    /// The Outcome, in the application's enum.
    pub outcome: M,
}

/// The simulation runtime's side: the virtual clock, and one timeline of
/// every adapter's Outcomes.
///
/// Outcomes are already in the application's enum `M`, each with the plugin that
/// owns it. Outcomes due at the same time leave in the order they were
/// scheduled. The clock never moves backwards.
///
/// # Simulating a fault
///
/// A runtime that tests what happens when an instance is cut short uses
/// [`cut_power_after`](Self::cut_power_after), one that lets it stand still
/// uses [`freeze_after`](Self::freeze_after), and one that delays an Outcome
/// takes them with [`take_due_outcomes`](Self::take_due_outcomes). Only the
/// holder of the Hub can do any of these, so no fault reaches a run whose
/// runtime didn't ask for one: an adapter never sees the Hub, and `ganzir-sim`
/// calls none of them.
///
/// ```
/// use ganzir_ecosystem_sim::{SimHub, VirtualTime};
///
/// let mut hub = SimHub::<()>::new(VirtualTime(0));
/// assert!(!hub.power_is_cut());
/// hub.cut_power_after(0);
/// assert!(hub.power_is_cut());
/// assert_eq!(hub.carried_out(), 0);
/// ```
pub struct SimHub<M> {
    now: VirtualTime,
    timeline: BTreeMap<(VirtualTime, u64), DueOutcome<M>>,
    next: u64,
    carried_out: u64,
    /// The value of `carried_out` at which the power goes, if it does.
    power_until: Option<u64>,
    /// How far the clock moves on at each value of `carried_out`.
    freezes: BTreeMap<u64, VirtualDuration>,
}
impl<M> SimHub<M> {
    /// An empty timeline with the clock at `start`.
    #[must_use]
    pub fn new(start: VirtualTime) -> Self {
        Self {
            now: start,
            timeline: BTreeMap::new(),
            next: 0,
            carried_out: 0,
            power_until: None,
            freezes: BTreeMap::new(),
        }
    }
    /// How many Commands the adapters have carried out.
    #[must_use]
    pub fn carried_out(&self) -> u64 {
        self.carried_out
    }
    /// Cuts the power once the adapters have carried out `commands` more
    /// Commands.
    ///
    /// From then on [`Driver::execute`](ganzir::Driver::execute) drops each
    /// Command without running its adapter, even in the middle of a batch.
    /// The runtime checks [`power_is_cut`](Self::power_is_cut) after each
    /// `execute` and ends the instance: nothing else stops. A second call
    /// replaces the first.
    pub fn cut_power_after(&mut self, commands: u64) {
        self.power_until = Some(self.carried_out.saturating_add(commands));
    }
    /// Whether the power that [`cut_power_after`](Self::cut_power_after) cuts
    /// has gone.
    #[must_use]
    pub fn power_is_cut(&self) -> bool {
        self.power_until
            .is_some_and(|until| self.carried_out >= until)
    }
    /// Lets the instance stand still for `lasts` once the adapters have carried
    /// out `commands` more Commands: the clock moves on by that much.
    ///
    /// It moves even in the middle of a batch, so
    /// [`Driver::execute`](ganzir::Driver::execute) carries out the rest of the
    /// batch at the later time. Outcomes that are due meanwhile wait on the
    /// timeline. With 0 the clock moves at once. Each call adds a freeze, and two
    /// after the same Command last as long as both together. The clock stops at
    /// the largest [`VirtualTime`].
    ///
    /// It doesn't depend on [`cut_power_after`](Self::cut_power_after). If the
    /// power goes after the same Command, the clock moves as well.
    ///
    /// # Examples
    ///
    /// ```
    /// use ganzir_ecosystem_sim::{SimHub, VirtualDuration, VirtualTime};
    ///
    /// let mut hub = SimHub::<()>::new(VirtualTime(5));
    /// hub.freeze_after(1, VirtualDuration(60_000));
    /// // No Command was carried out yet.
    /// assert_eq!(hub.now(), VirtualTime(5));
    /// hub.freeze_after(0, VirtualDuration(10));
    /// assert_eq!(hub.now(), VirtualTime(15));
    /// ```
    pub fn freeze_after(&mut self, commands: u64, lasts: VirtualDuration) {
        let at = self.carried_out.saturating_add(commands);
        let freeze = self.freezes.entry(at).or_default();
        freeze.0 = freeze.0.saturating_add(lasts.0);
        self.thaw();
    }
    /// Moves the clock on by the freeze that is planned for now, if one is.
    fn thaw(&mut self) {
        if let Some(lasts) = self.freezes.remove(&self.carried_out) {
            self.now = Sim::after(self.now, lasts);
        }
    }
    /// The current virtual time.
    #[must_use]
    pub fn now(&self) -> VirtualTime {
        self.now
    }
    /// When the next scheduled Outcome arrives, or `None` if none is
    /// scheduled.
    #[must_use]
    pub fn next_at(&self) -> Option<VirtualTime> {
        self.timeline.keys().next().map(|(t, _)| *t)
    }
    /// Takes every Outcome due at or before the current virtual time, with
    /// its owner, in the order they arrive: the `arrived` a runtime passes
    /// to [`Driver::step`](ganzir::Driver::step).
    pub fn take_due(&mut self) -> Vec<(PluginId, M)> {
        self.take_due_outcomes()
            .into_iter()
            .map(|due| (due.owner, due.outcome))
            .collect()
    }
    /// [`take_due`](Self::take_due), with the Command each Outcome was
    /// reported for.
    pub fn take_due_outcomes(&mut self) -> Vec<DueOutcome<M>> {
        let mut due = Vec::new();
        while let Some(entry) = self.timeline.first_entry() {
            if entry.key().0 > self.now {
                break;
            }
            due.push(entry.remove());
        }
        due
    }
    /// Takes the next Outcome with its owner, advancing the clock to when
    /// it arrives.
    ///
    /// An Outcome already overdue leaves the clock where it is. Returns
    /// `None` if none is scheduled.
    pub fn pop_next(&mut self) -> Option<(PluginId, M)> {
        let ((at, _), next) = self.timeline.pop_first()?;
        self.advance_to(at);
        Some((next.owner, next.outcome))
    }
    /// The Outcomes that wait on the timeline, each with the time it is due,
    /// in the order they arrive.
    ///
    /// It takes none of them. It lets a test kit tell what an adapter reported
    /// for a Command before any of it is due.
    pub fn scheduled(&self) -> impl Iterator<Item = (VirtualTime, &DueOutcome<M>)> {
        self.timeline.iter().map(|((at, _), due)| (*at, due))
    }
    /// Moves the clock to `t`, or leaves it if `t` has passed.
    pub fn advance_to(&mut self, t: VirtualTime) {
        self.now = self.now.max(t);
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, reason = "tests")]
mod tests {
    use ganzir::{
        App, ChoicePoint, DriverSettings, Envelope, Logic, LogicDefinition, Out, PluginOrder,
        Progress, Start, Starting, Wiring, Witness,
    };

    use super::*;

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Rang;
    ganzir_macros::outcome!(Rang);
    ganzir_macros::messages! { enum Msg { Rang(Rang) } }

    /// On Starting, asks its adapter to ring at virtual time 5.
    struct Bell;
    impl LogicDefinition for Bell {
        type Command = ();
        type Outcome = Rang;
        fn name() -> alloc::borrow::Cow<'static, str> {
            "bell".into()
        }
    }
    impl Logic<Msg> for Bell {
        fn wire(w: &mut Wiring<Self, Msg>) {
            w.on(|_: &mut Self, _: &Starting, out: &mut Out<Msg, Self>| out.command(()))
                .on(|_: &mut Self, _: &Rang, _: &mut Out<Msg, Self>| {});
        }
    }
    /// The Witness that sees nothing.
    struct NoWitness;
    impl<M> Witness<M> for NoWitness {
        fn started(&mut self, _: &Start<'_>) {}
        fn delivered(&mut self, _: &Envelope<M>) {}
        fn commanded<C: core::fmt::Debug>(&mut self, _: PluginId, _: &C) {}
        fn chose(&mut self, _: &ChoicePoint<'_>, _: usize) {}
    }

    struct RingAtFive;
    impl Adapter for RingAtFive {
        type Ecosystem = Sim;
        type Command = ();
        type Outcome = Rang;
        fn execute(&mut self, _: (), cx: &mut SimCx<Rang>) {
            cx.schedule_at(VirtualTime(5), Rang);
        }
    }

    #[test]
    fn the_clock_never_moves_backwards() {
        let mut driver = App::<Sim, Msg>::builder()
            .add_plugin((Bell, RingAtFive))
            .build()
            .expect("Bell passes Preflight")
            .into_driver();
        let mut hub = SimHub::new(VirtualTime(0));
        driver.start(&mut NoWitness, Sim::default_settings());
        assert!(matches!(
            driver.step(hub.now(), hub.take_due(), &mut NoWitness, &mut PluginOrder),
            Progress::Delivered { .. }
        ));
        driver.execute(&mut hub, &mut NoWitness, &mut PluginOrder);
        assert_eq!(hub.next_at(), Some(VirtualTime(5)));

        hub.advance_to(VirtualTime(10));
        let popped = hub.pop_next();
        assert_eq!(hub.now(), VirtualTime(10));
        assert!(matches!(popped, Some((owner, Msg::Rang(Rang))) if owner.index() == 0));
    }

    /// A driver whose Bell has just been given its Command, and the Hub.
    fn rung(hub: &mut SimHub<Msg>) {
        let mut driver = App::<Sim, Msg>::builder()
            .add_plugin((Bell, RingAtFive))
            .add_plugin((Bell, RingAtFive))
            .build()
            .expect("two Bells pass Preflight")
            .into_driver();
        driver.start(&mut NoWitness, Sim::default_settings());
        driver.step(hub.now(), hub.take_due(), &mut NoWitness, &mut PluginOrder);
        driver.execute(hub, &mut NoWitness, &mut PluginOrder);
    }

    #[test]
    fn a_power_cut_drops_the_rest_of_the_batch() {
        let mut hub = SimHub::new(VirtualTime(0));
        hub.cut_power_after(1);
        assert!(!hub.power_is_cut());
        rung(&mut hub);
        assert!(hub.power_is_cut());
        assert_eq!(hub.carried_out(), 1);
        hub.advance_to(VirtualTime(5));
        assert_eq!(hub.take_due().len(), 1);
    }

    #[test]
    fn a_freeze_moves_the_clock_between_two_commands_of_a_batch() {
        let mut hub = SimHub::new(VirtualTime(0));
        hub.freeze_after(1, VirtualDuration(100));
        hub.freeze_after(2, VirtualDuration(20));
        hub.freeze_after(2, VirtualDuration(3));
        assert_eq!(hub.now(), VirtualTime(0));
        rung(&mut hub);
        assert_eq!(hub.now(), VirtualTime(123));
        // The second Bell is asked at 100, so its time to ring has passed.
        let scheduled: Vec<_> = hub.scheduled().map(|(at, due)| (at, due.command)).collect();
        assert_eq!(scheduled, [(VirtualTime(5), 0), (VirtualTime(100), 1)]);
        assert_eq!(hub.take_due().len(), 2);

        // With a power cut after the same Command, the rest is dropped.
        let mut hub = SimHub::new(VirtualTime(0));
        hub.freeze_after(1, VirtualDuration(100));
        hub.cut_power_after(1);
        rung(&mut hub);
        assert!(hub.power_is_cut());
        assert_eq!((hub.carried_out(), hub.now()), (1, VirtualTime(100)));
    }

    #[test]
    fn a_due_outcome_names_its_command() {
        let mut hub = SimHub::new(VirtualTime(0));
        rung(&mut hub);
        assert!(!hub.power_is_cut());
        let scheduled: Vec<_> = hub
            .scheduled()
            .map(|(at, due)| (at, due.owner.index(), due.command))
            .collect();
        assert_eq!(scheduled, [(VirtualTime(5), 0, 0), (VirtualTime(5), 1, 1)]);
        hub.advance_to(VirtualTime(5));
        let due: Vec<_> = hub
            .take_due_outcomes()
            .iter()
            .map(|due| (due.owner.index(), due.command))
            .collect();
        assert_eq!(due, [(0, 0), (1, 1)]);
    }

    #[test]
    fn scheduling_in_the_past_uses_the_current_time() {
        let mut cx = SimCx {
            now: VirtualTime(10),
            command: 0,
            scheduled: Vec::new(),
        };
        for at in [5, 10, 15] {
            cx.schedule_at(VirtualTime(at), Rang);
        }
        assert_eq!(
            cx.scheduled,
            [
                (VirtualTime(10), Rang),
                (VirtualTime(10), Rang),
                (VirtualTime(15), Rang)
            ]
        );
    }

    #[test]
    fn the_default_settings_are_unchanged() {
        let s: DriverSettings<Sim> = Sim::default_settings();
        assert_eq!(s.quantum, NonZeroU32::MIN);
        assert_eq!(s.starting_deadline, Some(VirtualDuration(10_000)));
        assert_eq!(s.stopping_deadline, Some(VirtualDuration(10_000)));
    }
}
