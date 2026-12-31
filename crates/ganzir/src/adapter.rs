//! Adapters and the open Ecosystem they are written for.
// design-basis:adapters-keyed-on-ecosystem
// Vocabulary the trusted declarations in verification/ name (`--no-cheating`).
#![cfg_attr(verus_only, verus::trusted)]

use core::fmt::Debug;

use crate::envelope::PluginId;
use crate::message::{Contains, Outcome};
use crate::plugin::LogicDefinition;

/// The effectful half of a plugin: carries out its logic's Commands and
/// reports Outcomes back to that logic alone.
///
/// An adapter never sees the application's message enum, so one adapter serves
/// every application its plugin is in. Constructors take plain values and do
/// no IO; an adapter's IO happens in [`execute`](Self::execute), which runs
/// only once the instance is Starting. A plugin pairs its logic with an
/// adapter as `(logic, adapter)` in [`AppBuilder::add_plugin`](crate::AppBuilder::add_plugin),
/// and its Command and Outcome must be the ones the logic declares
/// ([`AdapterFor`]).
///
/// An adapter for simulation must be repeatable: the same Commands give the
/// same Outcomes at the same virtual times. Take the time from the simulation's
/// `cx.now()`, take random numbers from a seeded generator in the adapter's
/// state, and use ordered collections such as `BTreeMap`. An adapter around
/// something real, such as a database server or a subprocess, isn't a simulated
/// adapter: test it on the Tokio runtime.
///
/// # Examples
///
/// ```
/// # use std::collections::VecDeque;
/// # use ganzir::{Contains, Ecosystem, PluginId};
/// # pub enum Immediate {}
/// # impl Ecosystem for Immediate {
/// #     type Cx<O> = Vec<O>;
/// #     type Hub<M> = VecDeque<(PluginId, M)>;
/// #     type Instant = u64; type Duration = u64;
/// #     fn after(at: u64, d: u64) -> u64 { at.saturating_add(d) }
/// # }
/// # impl<M: 'static> ganzir::Executes<M> for Immediate {
/// #     fn execute<A>(hub: &mut Self::Hub<M>, owner: PluginId, adapter: &mut A, cmd: A::Command)
/// #     where A: Adapter<Ecosystem = Self>, M: Contains<A::Outcome> {
/// #         let mut cx = Vec::new();
/// #         adapter.execute(cmd, &mut cx);
/// #         hub.extend(cx.into_iter().map(|o| (owner, M::inject(o))));
/// #     }
/// # }
/// use ganzir::Adapter;
///
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// pub enum BellOutcome {
///     Rang,
/// }
/// ganzir_macros::outcome!(BellOutcome);
///
/// /// Rings once per Command.
/// pub struct Bell;
/// impl Adapter for Bell {
///     type Ecosystem = Immediate;
///     type Command = ();
///     type Outcome = BellOutcome;
///     fn execute(&mut self, _: (), cx: &mut Vec<BellOutcome>) {
///         cx.push(BellOutcome::Rang);
///     }
/// }
/// ```
pub trait Adapter {
    /// The Ecosystem this adapter is written for; an application accepts only
    /// adapters of its own.
    type Ecosystem: Ecosystem;
    /// What the plugin's logic asks this adapter to do: its
    /// [`LogicDefinition::Command`]. `Debug` because Witnesses see every
    /// Command.
    type Command: Debug;
    /// What this adapter reports back to its own plugin's logic: its
    /// [`LogicDefinition::Outcome`]. Declared with
    /// `ganzir_macros::outcome!` and listed in the application's
    /// `ganzir_macros::messages!`, but delivered only to this plugin.
    type Outcome: Outcome;
    /// Carries out one Command, reporting any Outcomes through `cx`.
    fn execute(
        &mut self,
        cmd: Self::Command,
        cx: &mut <Self::Ecosystem as Ecosystem>::Cx<Self::Outcome>,
    );
}

/// The family of runtimes and libraries an adapter is written for.
///
/// Ecosystems are open: each marker lives in its own crate (simulation's is
/// `ganzir_ecosystem_sim::Sim`), and any crate can define another.
///
/// # Examples
///
/// An Ecosystem whose adapters run each Command at once, whose Outcomes
/// wait in a queue for the runtime, and whose clock counts milliseconds:
///
/// ```
/// use std::collections::VecDeque;
/// use ganzir::{Adapter, Contains, Ecosystem, Executes, PluginId};
///
/// pub enum Immediate {}
/// impl Ecosystem for Immediate {
///     type Cx<O> = Vec<O>;
///     type Hub<M> = VecDeque<(PluginId, M)>;
///     type Instant = u64;
///     type Duration = u64;
///     fn after(at: u64, d: u64) -> u64 {
///         at.saturating_add(d)
///     }
/// }
/// impl<M: 'static> Executes<M> for Immediate {
///     fn execute<A>(hub: &mut Self::Hub<M>, owner: PluginId, adapter: &mut A, cmd: A::Command)
///     where
///         A: Adapter<Ecosystem = Self>,
///         M: Contains<A::Outcome>,
///     {
///         let mut cx = Vec::new();
///         adapter.execute(cmd, &mut cx);
///         hub.extend(cx.into_iter().map(|o| (owner, M::inject(o))));
///     }
/// }
/// ```
pub trait Ecosystem: 'static {
    /// What an adapter gets for one Command, typed by its own Outcome `O`
    /// so it can report nothing else. For simulation, a virtual timeline.
    type Cx<O>;
    /// What a runtime holds, collecting every adapter's Outcomes as the
    /// application's message enum `M`, each with the plugin that owns it.
    type Hub<M>;
    /// A point in time on this Ecosystem's clock, which the runtime passes
    /// to every [`Driver::step`](crate::Driver::step). The driver reads no
    /// clock.
    // design-basis:flows-served-in-turn
    type Instant: Ord + Copy + Debug;
    /// A length of time on this Ecosystem's clock, such as a deadline's.
    type Duration: Copy + Debug;
    /// The instant `d` after `at`. Total: an implementation saturates at its
    /// latest instant rather than overflowing.
    fn after(at: Self::Instant, d: Self::Duration) -> Self::Instant;
}

/// Runs adapter Commands for application Message enum `M`.
///
/// Implement this alongside [`Ecosystem`], with any bounds that the
/// Ecosystem needs on `M`. For an example, see [`Ecosystem`].
pub trait Executes<M>: Ecosystem {
    /// Runs the Command and reports Outcomes to `hub` tagged with `owner`.
    ///
    /// The runtime later hands each back in the `arrived` of a
    /// [`Driver::step`](crate::Driver::step).
    // design-basis:outcomes-re-enter, design-basis:flows-served-in-turn
    fn execute<A>(hub: &mut Self::Hub<M>, owner: PluginId, adapter: &mut A, cmd: A::Command)
    where
        A: Adapter<Ecosystem = Self>,
        M: Contains<A::Outcome>;
}

/// An adapter that fits logic `L`: one whose Command and Outcome are the
/// ones `L`'s [`LogicDefinition`] declares.
///
/// Implemented for every such [`Adapter`], so no plugin crate defines an
/// adapter trait of its own, and any crate can write an adapter for any
/// plugin. A plugin's constructor bounds its argument with it, so an adapter
/// with the wrong types is a compile error where the plugin is built, before
/// any application's message enum is involved.
///
/// # Examples
///
/// ```
/// # use ganzir::{Adapter, Contains, Ecosystem, LogicDefinition, PluginId};
/// # pub enum Here {}
/// # impl Ecosystem for Here {
/// #     type Cx<O> = ();
/// #     type Hub<M> = ();
/// #     type Instant = u64; type Duration = u64;
/// #     fn after(at: u64, d: u64) -> u64 { at.saturating_add(d) }
/// # }
/// # impl<M: 'static> ganzir::Executes<M> for Here {
/// #     fn execute<A: Adapter<Ecosystem = Self>>(_: &mut (), _: PluginId, _: &mut A, _: A::Command) where M: Contains<A::Outcome> {}
/// # }
/// # #[derive(Debug, Clone, PartialEq, Eq)]
/// # pub struct TimeOutcome;
/// # #[derive(Debug, Clone, PartialEq, Eq)]
/// # pub struct SignalOutcome;
/// # ganzir_macros::outcome!(TimeOutcome, SignalOutcome);
/// # #[derive(Debug)]
/// # pub enum TimeCommand { ReadClock }
/// # #[derive(Debug)]
/// # pub enum SignalCommand { Listen }
/// # pub struct TimeLogic;
/// # impl LogicDefinition for TimeLogic {
/// #     type Command = TimeCommand;
/// #     type Outcome = TimeOutcome;
/// #     fn name() -> std::borrow::Cow<'static, str> { "time".into() }
/// # }
/// use ganzir::AdapterFor;
///
/// /// The time plugin, as its crate's constructor builds it.
/// pub fn plugin<A: AdapterFor<TimeLogic>>(adapter: A) -> (TimeLogic, A) {
///     (TimeLogic, adapter)
/// }
/// pub struct ClockAdapter;
/// impl Adapter for ClockAdapter {
///     type Ecosystem = Here;
///     type Command = TimeCommand;
///     type Outcome = TimeOutcome;
///     fn execute(&mut self, _: TimeCommand, _: &mut ()) {}
/// }
/// let _ = plugin(ClockAdapter);
/// ```
///
/// An adapter that takes another logic's Command does not compile:
///
/// ```compile_fail,E0271
/// # use ganzir::{Adapter, Contains, Ecosystem, LogicDefinition, PluginId};
/// # pub enum Here {}
/// # impl Ecosystem for Here {
/// #     type Cx<O> = ();
/// #     type Hub<M> = ();
/// #     type Instant = u64; type Duration = u64;
/// #     fn after(at: u64, d: u64) -> u64 { at.saturating_add(d) }
/// # }
/// # impl<M: 'static> ganzir::Executes<M> for Here {
/// #     fn execute<A: Adapter<Ecosystem = Self>>(_: &mut (), _: PluginId, _: &mut A, _: A::Command) where M: Contains<A::Outcome> {}
/// # }
/// # #[derive(Debug, Clone, PartialEq, Eq)]
/// # pub struct TimeOutcome;
/// # #[derive(Debug, Clone, PartialEq, Eq)]
/// # pub struct SignalOutcome;
/// # ganzir_macros::outcome!(TimeOutcome, SignalOutcome);
/// # #[derive(Debug)]
/// # pub enum TimeCommand { ReadClock }
/// # #[derive(Debug)]
/// # pub enum SignalCommand { Listen }
/// # pub struct TimeLogic;
/// # impl LogicDefinition for TimeLogic {
/// #     type Command = TimeCommand;
/// #     type Outcome = TimeOutcome;
/// #     fn name() -> std::borrow::Cow<'static, str> { "time".into() }
/// # }
/// use ganzir::AdapterFor;
///
/// /// The time plugin, as its crate's constructor builds it.
/// pub fn plugin<A: AdapterFor<TimeLogic>>(adapter: A) -> (TimeLogic, A) {
///     (TimeLogic, adapter)
/// }
/// pub struct ClockAdapter;
/// impl Adapter for ClockAdapter {
///     type Ecosystem = Here;
///     type Command = SignalCommand;
///     type Outcome = TimeOutcome;
///     fn execute(&mut self, _: SignalCommand, _: &mut ()) {}
/// }
/// // "type mismatch resolving `<ClockAdapter as Adapter>::Command == TimeCommand`"
/// let _ = plugin(ClockAdapter);
/// ```
///
/// Nor does one that reports another logic's Outcome:
///
/// ```compile_fail,E0271
/// # use ganzir::{Adapter, Contains, Ecosystem, LogicDefinition, PluginId};
/// # pub enum Here {}
/// # impl Ecosystem for Here {
/// #     type Cx<O> = ();
/// #     type Hub<M> = ();
/// #     type Instant = u64; type Duration = u64;
/// #     fn after(at: u64, d: u64) -> u64 { at.saturating_add(d) }
/// # }
/// # impl<M: 'static> ganzir::Executes<M> for Here {
/// #     fn execute<A: Adapter<Ecosystem = Self>>(_: &mut (), _: PluginId, _: &mut A, _: A::Command) where M: Contains<A::Outcome> {}
/// # }
/// # #[derive(Debug, Clone, PartialEq, Eq)]
/// # pub struct TimeOutcome;
/// # #[derive(Debug, Clone, PartialEq, Eq)]
/// # pub struct SignalOutcome;
/// # ganzir_macros::outcome!(TimeOutcome, SignalOutcome);
/// # #[derive(Debug)]
/// # pub enum TimeCommand { ReadClock }
/// # #[derive(Debug)]
/// # pub enum SignalCommand { Listen }
/// # pub struct TimeLogic;
/// # impl LogicDefinition for TimeLogic {
/// #     type Command = TimeCommand;
/// #     type Outcome = TimeOutcome;
/// #     fn name() -> std::borrow::Cow<'static, str> { "time".into() }
/// # }
/// use ganzir::AdapterFor;
///
/// /// The time plugin, as its crate's constructor builds it.
/// pub fn plugin<A: AdapterFor<TimeLogic>>(adapter: A) -> (TimeLogic, A) {
///     (TimeLogic, adapter)
/// }
/// pub struct ClockAdapter;
/// impl Adapter for ClockAdapter {
///     type Ecosystem = Here;
///     type Command = TimeCommand;
///     type Outcome = SignalOutcome;
///     fn execute(&mut self, _: TimeCommand, _: &mut ()) {}
/// }
/// // "type mismatch resolving `<ClockAdapter as Adapter>::Outcome == TimeOutcome`"
/// let _ = plugin(ClockAdapter);
/// ```
// design-basis:adapters-keyed-on-ecosystem
// Not vocabulary the proofs name.
#[cfg_attr(verus_only, verus::untrusted)]
pub trait AdapterFor<L: LogicDefinition>:
    Adapter<Command = L::Command, Outcome = L::Outcome>
{
}
#[cfg_attr(verus_only, verus::untrusted)]
impl<L: LogicDefinition, A: Adapter<Command = L::Command, Outcome = L::Outcome>> AdapterFor<L>
    for A
{
}
