//! The driver: the pure state machine a runtime steps.

use alloc::collections::{BTreeMap, BTreeSet, VecDeque};
use alloc::vec::Vec;
use core::any::Any;
use core::fmt::{self, Debug};
use core::marker::PhantomData;
use core::num::NonZeroU32;

use crate::adapter::Ecosystem;
use crate::app::{Delivery, Emitted, Plugins};
use crate::cancel::{Cancel, Canceled, Cancellation};
use crate::envelope::{Envelope, PluginId, Route};
use crate::lifecycle::{
    ExitReason, HoldKey, Miswired, OutstandingHold, Phase, ShutdownRequested, Started, Starting,
    Stopping,
};
use crate::message::{Contains, Message, Messages};
use crate::ordering::OrderingLevel;
use crate::plugin::{Decl, HoldOp, Sent, View};
use crate::preflight::Routes;
use crate::roster::{PluginLabel, Roster, Start};
use crate::schedule::{ChoicePoint, Pick, Scheduler};
// The Verus specs and proofs for this module (`verification/driver.rs`): a
// child module so they can read the driver's private fields. Only Verus
// compiles it.
#[cfg(verus_only)]
#[path = "../../../verification/driver.rs"]
mod verification;
#[cfg(verus_only)]
use vstd::prelude::*;
// `crate::plugin::View` shadows the prelude's `View` trait, which `@` needs.
#[cfg(verus_only)]
use vstd::view::View as _;

/// A receiver of every Envelope in delivery order, every Command as it is
/// given, every choice a [`Scheduler`] made, and the Plugin roster an
/// instance started with.
///
/// It has no outbox, so it can never emit anything. The kernel has no
/// Witness that sees nothing: a runtime that wants one uses `ganzir-run`'s
/// `NoWitness`.
///
/// Every hook is required, with no default body, so a Witness states each
/// one, writing `{}` for a hook it ignores. That is what makes a Witness
/// that wraps another, such as a tee, a redactor or a filter, forward every
/// hook: the compiler asks its author for each one, so it cannot silently
/// drop the roster, every Envelope, every Command or every choice.
/// `ganzir-run`'s `RunWitness::run_started` is required for the same reason.
///
/// [`Driver::start`] calls [`started`](Self::started) first, with a
/// [`Start`]: what the kernel gives every Witness when an instance starts. Its
/// [`roster`](Start::roster) is the [`Roster`], each [`PluginId`] with
/// its plugin's name and type path, so a Witness that sees a
/// `PluginId` in a [`Route`] or [`commanded`](Self::commanded) can print the
/// plugin's [`PluginLabel`], as the kernel's own reports do. The roster is
/// fixed once Building ends, so it is given once
/// and never again. Then comes every delivery.
///
/// What a runtime resolved, such as its settings, its own config, `main`'s
/// config and the instance id, is not the kernel's to give: a first-party
/// runtime gives it through `ganzir-run`'s `RunWitness`, which extends this
/// trait, after `started` and before the first delivery.
// design-basis:choice-points, design-basis:instance-id, design-basis:plugin-names
#[cfg_attr(verus_only, verus::trusted)]
pub trait Witness<M> {
    /// Called once by [`Driver::start`], before the first delivery,
    /// with what the kernel gives every Witness at start: the [`Roster`]. Not
    /// called when `start` returns `false`.
    ///
    /// Required: a wrapper that dropped it would lose the roster.
    fn started(&mut self, start: &Start<'_>);
    /// Called just before `env` is delivered.
    ///
    /// Required: a wrapper that dropped it would lose every Envelope.
    fn delivered(&mut self, env: &Envelope<M>);
    /// Called for each Command a logic gave its adapter while handling the
    /// Envelope last passed to [`delivered`](Self::delivered). Generic, so
    /// Commands need no common type.
    ///
    /// `C` is [`Any`] so a Witness can learn a Command's type, not only
    /// print it: with [`TypeId::of::<C>()`](core::any::TypeId::of) it can
    /// look up a renderer of its own and pass it `cmd as &dyn Any`, which
    /// is how a Witness records a Command's fields rather than its `Debug`
    /// output. The kernel only names the bound. The table, the
    /// `dyn Any` and the downcast belong to the Witness, which is not
    /// logic. Every Command type is `'static` for this reason
    /// ([`LogicDefinition::Command`](crate::LogicDefinition::Command)).
    ///
    /// An impl that only prints may keep the weaker `commanded<C: Debug>`,
    /// which is legal against this trait. A Witness that forwards to
    /// another, such as a tee, must keep the full `C: Debug + Any` bound,
    /// or the call it forwards fails to compile (E0310).
    ///
    /// Required: a wrapper that dropped it would lose every Command.
    // design-basis:witness-command-type
    fn commanded<C: Debug + Any>(&mut self, plugin: PluginId, cmd: &C);
    /// Called each time a [`Scheduler`] picked option `picked` at `point`,
    /// just after it picked and before the driver acts on it.
    ///
    /// The driver asks only a scheduler that
    /// [explores](Scheduler::EXPLORES), and only where there are at least
    /// two options, so under [`PluginOrder`](crate::PluginOrder) this is
    /// never called. `picked` is always in range: an out-of-range answer has
    /// already become 0. The recorded sequence of these replays the run.
    ///
    /// It has no default body, so a Witness that wraps another must pass it
    /// on: dropping it silently would break replay.
    // design-basis:choice-points
    fn chose(&mut self, point: &ChoicePoint<'_>, picked: usize);
}

/// The driver's settings, given once at [`Driver::start`].
///
/// `E` is the Ecosystem whose durations the deadlines are in. The kernel
/// requires every field and supplies none: defaults are policy, so they
/// belong to the Ecosystem or the runtime. A first-party
/// Ecosystem states its own through `ganzir-run`'s `DriverDefaults`.
///
/// Exhaustive, so it is built with a struct literal, or one that ends
/// `..defaults` from those; a field added later is a breaking change.
// design-basis:flows-served-in-turn, design-basis:instance-id, design-basis:admission
pub struct DriverSettings<E: Ecosystem> {
    /// How long Starting may last, from the first step in it. `None`:
    /// Starting waits as long as Holds remain.
    // design-basis:holds-gate-phases#startup-gate
    pub starting_deadline: Option<E::Duration>,
    /// How long Stopping may last, from the first step in it. `None`:
    /// Stopping waits as long as Holds remain.
    // design-basis:holds-gate-phases#stopping-drain
    pub stopping_deadline: Option<E::Duration>,
    /// How many Messages a flow delivers in a round.
    pub quantum: NonZeroU32,
}
impl<E: Ecosystem> Clone for DriverSettings<E> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<E: Ecosystem> Copy for DriverSettings<E> {}
impl<E: Ecosystem> PartialEq for DriverSettings<E>
where
    E::Duration: PartialEq,
{
    fn eq(&self, other: &Self) -> bool {
        self.starting_deadline == other.starting_deadline
            && self.stopping_deadline == other.stopping_deadline
            && self.quantum == other.quantum
    }
}
impl<E: Ecosystem> Eq for DriverSettings<E> where E::Duration: Eq {}
impl<E: Ecosystem> Debug for DriverSettings<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DriverSettings")
            .field("starting_deadline", &self.starting_deadline)
            .field("stopping_deadline", &self.stopping_deadline)
            .field("quantum", &self.quantum)
            .finish()
    }
}

/// What one call to [`Driver::step`] did. `I` is the Ecosystem's
/// [`Instant`](Ecosystem::Instant).
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(verus_only, vstd::prelude::verus_verify)]
pub enum Progress<I> {
    /// An Envelope was delivered. Commands may be waiting for
    /// [`Driver::execute`].
    Delivered {
        /// The delivered Envelope's [`seq`](Envelope::seq).
        seq: u64,
    },
    /// Nothing to deliver: every flow is empty, and the phase cannot
    /// advance yet because a Hold remains or a Command is waiting for its
    /// adapter. Also returned while Building, before [`Driver::start`].
    Idle {
        /// When the current phase's deadline passes, if it has one. A
        /// runtime waits until then or until an Outcome arrives in its Hub,
        /// whichever comes first, and steps again.
        wake_at: Option<I>,
    },
    /// The instance has exited; every later step returns this again.
    Exited(ExitReason),
}

/// An open Request: who asked, who may answer, and where it is in
/// cancellation.
///
/// It stays here until its provider answers it, even once detached, so a
/// second answer is still [`Miswired::AnsweredTwice`].
// design-basis:request-lifecycle
#[derive(Debug, Clone, Copy)]
struct Open {
    /// Its type's message index.
    index: usize,
    from: PluginId,
    handler: Option<PluginId>,
    cancel: CancelState,
}

impl Open {
    /// The Route the provider's answer to Request `id` travels on: back to
    /// the requester, or, once the driver has answered it `Detached`, to
    /// nobody on [`Route::Late`], so a Witness still sees it.
    #[cfg_attr(verus_only, verus_spec(r => ensures r is Response || r is Late))]
    fn answer_route(&self, id: u64) -> Route {
        match self.cancel {
            CancelState::Detached => Route::Late { to: self.from, id },
            _ => Route::Response { to: self.from, id },
        }
    }
}

/// Where an open Request is in cancellation: one byte on each [`Open`],
/// which is all the state cancellation needs.
// design-basis:request-lifecycle
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    verus_only,
    vstd::prelude::verus_verify,
    derive(vstd::prelude::Structural)
)]
enum CancelState {
    /// Not canceled.
    None,
    /// Canceled, and the provider wires a cancel handler: the first Cancel
    /// is on its way to it.
    Queued,
    /// The provider's cancel handler has run, so it may end the Request
    /// with `respond`, `stopped` or `detached`.
    Ran,
    /// Canceled, and the provider has no cancel handler, so the driver
    /// answered the requester `Detached`. The provider's answer, when it
    /// comes, goes to [`Route::Late`].
    Detached,
}

/// The pure state machine a runtime steps: it owns the queue and its flows,
/// routing, the Lifecycle, Holds, open Requests and the phase deadlines.
///
/// A runtime builds one with [`App::into_driver`](crate::App::into_driver)
/// and supplies concurrency, time and IO around it. It chooses when
/// Commands run and how it waits, and passes the time and the Outcomes that
/// had arrived in its Hub when the step began to every
/// [`step`](Self::step). The driver reads no clock.
///
/// The driver guarantees:
///
/// - each Request reaches its single handler, and exactly one terminal
///   answer, its Response or a [`Cancellation`](crate::Cancellation),
///   reaches only the requester, once, on [`Route::Response`]
///   ([`Answer`](crate::Answer));
/// - each Outcome reaches only the plugin the runtime names as its owner,
///   and only if it is that plugin's adapter's Outcome type;
/// - Lifecycle phases come in order;
/// - Holds, a waiting Message, and Commands not yet taken by
///   [`execute`](Self::execute) delay Starting → Running and
///   Stopping → exit, so a runtime that batches Commands never loses one to
///   a phase change, though such a Command does not wait for its Outcome;
/// - a `ShutdownRequested` delivered while Starting does not interrupt it:
///   Starting keeps its Holds and then goes to Stopping instead of Running,
///   within its own deadline or, without one, the Stopping deadline counted
///   from the request;
/// - Hold keys count up per plugin and are never reused, so releasing a
///   stale key does nothing;
/// - every step checks the phase's deadline before anything else, so a
///   passed deadline is seen however busy the queue is, and exits at once,
///   dropping any Commands still waiting;
/// - every step takes in every Outcome that had arrived when it began,
///   before it delivers;
/// - a plugin that breaks its wiring stops the instance with
///   [`ExitReason::Miswired`].
///
/// Delivery is serial. Messages wait in flows: one per plugin,
/// holding what its handlers emit and its Outcomes, and one for the kernel's own
/// Messages. In a round, each flow with something waiting delivers up to the
/// [quantum](DriverSettings::quantum), and the round ends only once every
/// flow that was waiting when it began has delivered. So a Message at the
/// front of its flow waits fewer than 2 × flows × quantum deliveries,
/// however much waits in other flows. Each sender's own order holds, and a
/// Message delivered before another was enqueued comes first, whatever the
/// application's [`OrderingLevel`]; Messages that waited together in different
/// flows are delivered in the order the rounds give, not the order they
/// arrived. A Fact reaches its handlers one after another.
///
/// Which flow delivers next, which of a Fact's handlers sees it next, and
/// which plugin's Command runs next are each a [`Scheduler`]'s choice among
/// the options valid under fair flows, so the bound and each sender's order
/// hold whatever it picks. No plugin may depend on the choices.
/// Option 0 is plugin order: under
/// [`PluginOrder`](crate::PluginOrder), the flows take turns in plugin order
/// and then the kernel's, and a Message at the front of its flow is
/// delivered within one round, which is at most (flows waiting) × quantum
/// deliveries. A runtime passes the same
/// scheduler type to every `step` and `execute`; the driver keeps separate
/// round state for schedulers that explore and for those that do not.
///
/// # Examples
///
/// A minimal runtime loop, with a plugin that rings its adapter's bell on
/// Starting and asks to stop when it hears it:
///
/// ```
/// # use std::collections::VecDeque;
/// # use ganzir::{Adapter, Contains, Ecosystem, PluginId};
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
/// # #[derive(Debug, Clone, PartialEq, Eq)]
/// # pub enum BellOutcome { Rang }
/// # ganzir_macros::outcome!(BellOutcome);
/// # pub struct Bell;
/// # impl Adapter for Bell {
/// #     type Ecosystem = Immediate;
/// #     type Command = ();
/// #     type Outcome = BellOutcome;
/// #     fn execute(&mut self, _: (), cx: &mut Vec<BellOutcome>) { cx.push(BellOutcome::Rang); }
/// # }
/// use std::num::NonZeroU32;
///
/// use ganzir::{
///     App, DriverSettings, ExitReason, Logic, LogicDefinition, Out, PluginOrder, Progress,
///     ShutdownRequested, Starting, Wiring,
/// };
/// # // A runtime passes `ganzir-run`'s `NoWitness`; the kernel can't depend on it.
/// # struct NoWitness;
/// # impl<M> ganzir::Witness<M> for NoWitness {
/// #     fn started(&mut self, _: &ganzir::Start<'_>) {}
/// #     fn delivered(&mut self, _: &ganzir::Envelope<M>) {}
/// #     fn commanded<C: core::fmt::Debug>(&mut self, _: ganzir::PluginId, _: &C) {}
/// #     fn chose(&mut self, _: &ganzir::ChoicePoint<'_>, _: usize) {}
/// # }
///
/// ganzir_macros::messages! { pub enum Msg { BellOutcome(BellOutcome) } }
///
/// pub struct Ringer;
/// impl LogicDefinition for Ringer {
///     type Command = ();
///     type Outcome = BellOutcome;
///     fn name() -> std::borrow::Cow<'static, str> {
///         "ringer".into()
///     }
/// }
/// impl Logic<Msg> for Ringer {
///     fn wire(w: &mut Wiring<Self, Msg>) {
///         w.on(|_: &mut Self, _: &Starting, out: &mut Out<Msg, Self>| out.command(()))
///             .on(|_: &mut Self, _: &BellOutcome, out: &mut Out<Msg, Self>| {
///                 out.send(ShutdownRequested)
///             });
///     }
/// }
///
/// let mut driver = App::<Immediate, Msg>::builder()
///     .add_plugin((Ringer, Bell))
///     .build()?
///     .into_driver();
/// let mut hub = VecDeque::new();
/// let mut now = 0;
/// // No Witness. The kernel has no default settings: the runtime states
/// // every one.
/// let settings = DriverSettings {
///     starting_deadline: None,
///     stopping_deadline: Some(25_000),
///     quantum: NonZeroU32::MIN,
/// };
/// driver.start(&mut NoWitness, settings);
/// let exit = loop {
///     // Everything that has arrived in the Hub goes in with the step.
///     // Production keeps plugin order.
///     match driver.step(now, hub.drain(..), &mut NoWitness, &mut PluginOrder) {
///         // Run Commands now, or batch them for later.
///         Progress::Delivered { .. } => driver.execute(&mut hub, &mut NoWitness, &mut PluginOrder),
///         Progress::Idle { wake_at } => {
///             // Commands still waiting must run before a phase can change.
///             driver.execute(&mut hub, &mut NoWitness, &mut PluginOrder);
///             if hub.is_empty() {
///                 // A real runtime sleeps here until the first of: an
///                 // Outcome in its Hub, a signal or its own policy
///                 // (`request_shutdown`), or `wake_at`.
///                 match wake_at {
///                     Some(at) => now = at,
///                     None => driver.request_shutdown(),
///                 }
///             }
///         }
///         Progress::Exited(reason) => break reason,
///     }
/// };
/// assert_eq!(exit, ExitReason::Clean, "{exit}");
/// # Ok::<(), ganzir::PreflightReport>(())
/// ```
// design-basis:request-lifecycle, design-basis:flows-served-in-turn, design-basis:choice-points, design-basis:order-independence
#[cfg_attr(
    verus_only,
    vstd::prelude::verus_verify,
    verifier::reject_recursive_types(E),
    verifier::reject_recursive_types(M)
)]
#[must_use = "a Driver does nothing until a runtime calls `start` and `step`"]
pub struct Driver<E: Ecosystem, M, P> {
    plugins: P,
    decls: Vec<Decl>,
    /// Each plugin's label, given to Witnesses at start and printed in
    /// every report the driver builds.
    roster: Roster,
    routes: Routes,
    /// One flow per plugin, indexed by [`PluginId`], then the kernel's flow.
    flows: Vec<VecDeque<Envelope<M>>>,
    /// The flow whose turn it is: in plugin order the one delivering, and
    /// for a scheduler that explores the one that delivered last, where
    /// rotation order starts.
    turn: usize,
    /// The number of the current round, counted from 0 at start. In plugin
    /// order it goes up each time the turn passes the kernel's flow, which
    /// only happens while some flow has something waiting, so every round
    /// it counts delivers at least one Message. For a scheduler that
    /// explores it goes up when a round ends.
    round: u64,
    /// In plugin order, how many Messages the flow whose turn it is has
    /// delivered in this turn.
    served: u32,
    /// For a scheduler that explores, how many Messages each flow has
    /// delivered this round. This and the fields below it stay empty, and
    /// allocate nothing, until a scheduler explores.
    // design-basis:choice-points
    delivered: Vec<u32>,
    /// For a scheduler that explores, the flows that had something waiting
    /// when this round began and have not delivered in it yet. The round may
    /// not end while one of them still has something waiting.
    owed: Vec<bool>,
    /// The application's ordering level, which the options offered must keep.
    // design-basis:admission
    ordering: OrderingLevel,
    /// Scratch for a scheduler that explores, so offering a choice does not
    /// allocate on every step: the eligible flows, a Fact's remaining
    /// handlers, and the plugins with Commands waiting.
    eligible: Vec<usize>,
    remaining: Vec<PluginId>,
    commanding: Vec<PluginId>,
    /// The settings [`start`](Self::start) was given: `None` exactly while
    /// Building, so nothing reads a setting before the runtime has given
    /// one.
    // design-basis:admission
    settings: Option<DriverSettings<E>>,
    phase: Phase,
    /// When the current phase began: the `now` of its first step. `None`
    /// until that step.
    phase_began: Option<E::Instant>,
    /// The `now` of the step that delivered the first `ShutdownRequested`,
    /// in any phase, and that Envelope's seq. In Starting it makes Starting
    /// go to Stopping instead of Running, and bounds its wait; it is set
    /// whenever Stopping is entered, so Stopping always follows a request.
    shutdown: Option<(E::Instant, u64)>,
    exit: Option<ExitReason>,
    /// Each placed Hold's label, by owner and key.
    holds: BTreeMap<(PluginId, HoldKey), (PluginLabel, &'static str)>,
    /// For each plugin, the key its next Hold gets.
    next_hold: Vec<u64>,
    open: BTreeMap<u64, Open>,
    /// Broadcasts sent with [`Out::send_then`](crate::Out::send_then) that
    /// are not yet confirmed, by the `seq` of their Fact.
    // design-basis:fact-confirmation
    broadcasts: BTreeMap<u64, Broadcast<M>>,
    /// The reverse index of `broadcasts`' waiting sets: each Message a
    /// handler sent while handling an unconfirmed broadcast, not yet
    /// delivered, by its `seq`, to the broadcast's `seq`.
    answers: BTreeMap<u64, u64>,
    next_seq: u64,
    next_request: u64,
    _e: EcoMarker<E>,
}

/// Ties `Driver` to its Ecosystem without owning one. Verus has no function
/// pointer types (<https://github.com/verus-lang/verus/issues/3641>), so it
/// sees a plain `PhantomData<E>`, which differs only in variance.
#[cfg(not(verus_only))]
type EcoMarker<E> = PhantomData<fn() -> E>;
#[cfg(verus_only)]
type EcoMarker<E> = PhantomData<E>;

// The whole impl is marked for Verus: on an unmarked impl, a contract naming
// the result of a function without `self` (`new`) does not compile
// (<https://github.com/verus-lang/verus/issues/2384>).
#[cfg_attr(verus_only, vstd::prelude::verus_verify)]
impl<E: Ecosystem, M: Messages, P: Plugins<E, M>> Driver<E, M, P> {
    // `decls` is a Vec of non-zero-sized `Decl`s, so it is far shorter than
    // `usize::MAX`: there is room for the kernel's flow after them.
    #[cfg_attr(verus_only, verus_spec(d =>
        requires decls@.len() < usize::MAX,
        ensures
            #[verifier::proof_note("design-basis:holds-gate-phases: a new instance keeps the driver invariant (Holds below their counters, only in Starting and Stopping)")]
            verification::inv(&d),
            #[verifier::proof_note("design-basis:fact-confirmation: construction stores the supplied routing table")]
            verification::routed_by(&d, routes),
            #[verifier::proof_note("design-basis:fact-confirmation: a new instance tracks no broadcast or answer")]
            verification::confirmation::cleared(verification::cf(&d)),
            #[verifier::proof_note("design-basis:one-queue: a new instance starts with every flow empty")]
            verification::queue_empty(&d),
            #[verifier::proof_note("design-basis:holds-gate-phases: a new instance begins in Building with no recorded shutdown request")]
            verification::built(&d),
    ))]
    pub(crate) fn new(
        plugins: P,
        decls: Vec<Decl>,
        routes: Routes,
        ordering: OrderingLevel,
    ) -> Self {
        let next_hold = alloc::vec![0; decls.len()];
        // One flow per plugin, and the kernel's.
        let flows = decls.len().saturating_add(1);
        let roster = Roster::new(&decls);
        Self {
            plugins,
            decls,
            roster,
            routes,
            flows: alloc::vec![VecDeque::new(); flows],
            turn: 0,
            round: 0,
            served: 0,
            // Empty, so allocating nothing until a scheduler explores.
            delivered: Vec::new(),
            owed: Vec::new(),
            ordering,
            eligible: Vec::new(),
            remaining: Vec::new(),
            commanding: Vec::new(),
            settings: None,
            phase: Phase::Building,
            phase_began: None,
            shutdown: None,
            exit: None,
            holds: BTreeMap::new(),
            next_hold,
            open: BTreeMap::new(),
            broadcasts: BTreeMap::new(),
            answers: BTreeMap::new(),
            next_seq: 0,
            next_request: 0,
            _e: PhantomData,
        }
    }

    /// Moves Building → Starting with `settings`, and enqueues
    /// [`Starting`].
    ///
    /// Before anything is delivered, `witness` gets the [`Roster`] through
    /// [`Witness::started`]. Returns `false`, changing nothing, if already
    /// started. The runtime, not the kernel, tells its Witnesses which
    /// settings and config it ran with.
    // design-basis:instance-id
    #[cfg_attr(verus_only, verus_spec(r =>
        requires verification::inv(old(self)),
        ensures
            #[verifier::proof_note("design-basis:holds-gate-phases: start keeps the driver invariant")]
            verification::inv(final(self)),
            #[verifier::proof_note("design-basis:holds-gate-phases: start leaves Building for Starting, and only from Building")]
            verification::start_step(old(self), final(self), r),
            #[verifier::proof_note("design-basis:holds-gate-phases: start installs the settings and initializes the phase clock once")]
            verification::start_state(old(self), final(self), settings, r),
            #[verifier::proof_note("design-basis:holds-gate-phases: start preserves the shutdown record")]
            verification::same_record(old(self), final(self)),
            #[verifier::proof_note("design-basis:fact-confirmation: start preserves the confirmation tracking")]
            verification::same_tracking(old(self), final(self)),
            #[verifier::proof_note("design-basis:fact-confirmation: start enqueues no confirmation")]
            verification::no_confirmations(old(self), final(self)),
            #[verifier::proof_note("design-basis:holds-gate-phases: a Hold key is never issued twice")]
            verification::keys_fresh(old(self), final(self)),
            #[verifier::proof_note("design-basis:fact-confirmation: this call preserves the supplied routing table")]
            verification::same_routes(old(self), final(self)),
    ))]
    pub fn start<W: Witness<M>>(&mut self, witness: &mut W, settings: DriverSettings<E>) -> bool {
        if self.phase != Phase::Building {
            return false;
        }
        witness.started(&Start::new(&self.roster));
        self.settings = Some(settings);
        self.phase = Phase::Starting;
        self.phase_began = None;
        self.enqueue_fact(None, Starting);
        true
    }

    /// Enqueues [`ShutdownRequested`] on the kernel's flow, as a runtime does for
    /// a signal or its own policy. Does nothing after exit.
    #[cfg_attr(verus_only, verus_spec(
        ensures
            #[verifier::proof_note("design-basis:holds-gate-phases: requesting shutdown changes no phase, Hold, counter or record")]
            verification::same_lifecycle(old(self), final(self)),
            #[verifier::proof_note("design-basis:holds-gate-phases: requesting shutdown enqueues a ShutdownRequested on the kernel flow unless the instance has exited")]
            verification::shutdown_enqueued(old(self), final(self)),
            #[verifier::proof_note("design-basis:fact-confirmation: requesting shutdown preserves the confirmation tracking")]
            verification::same_tracking(old(self), final(self)),
    ))]
    pub fn request_shutdown(&mut self) {
        if self.phase != Phase::Exited {
            self.enqueue_fact(None, ShutdownRequested);
        }
    }

    /// Returns the reason once the instance has exited.
    ///
    /// A runtime can read this after [`execute`](Self::execute) to detect a
    /// scheduler halt without taking another [`step`](Self::step).
    #[must_use]
    pub fn exit_reason(&self) -> Option<&ExitReason> {
        self.exit.as_ref()
    }

    /// Gives each adapter the Commands its logic gave since the last call.
    ///
    /// Each plugin's Commands go in the order its logic gave them. Which
    /// plugin's oldest waiting Command goes next is `scheduler`'s choice
    /// ([`ChoicePoint::Command`]), and `witness` hears each choice. Under
    /// [`PluginOrder`](crate::PluginOrder) that is plugin order, with no
    /// choice made. A scheduler halt discards the remaining Commands and
    /// sets [`exit_reason`](Self::exit_reason) to [`ExitReason::Halted`]. The
    /// next [`step`](Self::step) also reports that reason.
    ///
    /// Until this runs, a waiting Command delays Starting → Running and
    /// Stopping → exit, but nothing else.
    // Verus cannot type `E::Hub` (a generic associated type), so this one
    // method of the marked impl is left out (see the impl, and
    // <https://github.com/verus-lang/verus/issues/2384>). Its body,
    // `execute_commands` borrows the plugin list and Command scratch space.
    #[cfg_attr(verus_only, verus_verify(external))]
    pub fn execute<W: Witness<M>, S: Scheduler>(
        &mut self,
        hub: &mut E::Hub<M>,
        witness: &mut W,
        scheduler: &mut S,
    ) {
        if let Err(reason) = execute_commands::<E, M, P, W, S>(
            &mut self.plugins,
            &mut self.commanding,
            hub,
            witness,
            scheduler,
        ) {
            self.exit_with(reason);
        }
    }

    /// Advances the instance by one step at time `now`, taking in the
    /// Outcomes in `arrived`.
    ///
    /// In order, it:
    ///
    /// 1. records `now` as when the phase began, if this is the first step
    ///    since it changed, and exits if the phase's deadline has passed
    ///    (in Starting after a shutdown request, the bound that sets),
    ///    naming the Holds still outstanding and dropping any Commands
    ///    still waiting;
    /// 2. puts every Outcome in `arrived` on its owner's flow, dropping one
    ///    whose type is not the one its owner's adapter declares, which only
    ///    a runtime bug can cause;
    /// 3. delivers the next Message the rounds give, or, if every flow is
    ///    empty, advances the phase when nothing holds it.
    ///
    /// `arrived` is each Outcome with the plugin that owns it, as
    /// [`Executes::execute`](crate::Executes::execute) tagged it. Include every
    /// Outcome that had arrived in the runtime's Hub when the step began.
    /// The input must be finite, so a runtime
    /// whose adapters report from other threads takes only what was there
    /// at the start, not until the Hub is empty, which under a flood it never
    /// is. It is not taken while Building or after exit.
    /// `witness` sees the Envelope before it is delivered, and each Command
    /// its handlers give.
    ///
    /// `scheduler` picks which eligible flow delivers and the order a Fact
    /// reaches its handlers in ([`ChoicePoint::Flow`] and
    /// [`ChoicePoint::Recipient`]), and `witness` hears each selection.
    /// A scheduler halt returns [`Progress::Exited`] with [`ExitReason::Halted`]
    /// before the choice takes effect.
    // design-basis:holds-gate-phases, design-basis:outcomes-re-enter, design-basis:flows-served-in-turn
    #[cfg_attr(verus_only, verus_spec(r =>
        requires verification::inv(old(self)),
        ensures
            #[verifier::proof_note("design-basis:holds-gate-phases: every step keeps the driver invariant (Holds below their counters, only in Starting and Stopping, Stopping only after a request)")]
            verification::inv(final(self)),
            #[verifier::proof_note("design-basis:holds-gate-phases: phases only move forward, along the Lifecycle edges")]
            verification::phase_step(old(self), final(self), &r),
            #[verifier::proof_note("design-basis:choice-points: only an exploring scheduler can cause a new halt")]
            verification::halts_only_exploring(old(self), &r, verification::scheduler_explores::<S>()),
            #[verifier::proof_note("design-basis:holds-gate-phases: an exit returned to the runtime agrees with the driver's phase")]
            verification::reports_exit(final(self), &r),
            #[verifier::proof_note("design-basis:holds-gate-phases: subsequent steps preserve the first recorded shutdown request")]
            verification::keeps_shutdown(old(self), final(self)),
            #[verifier::proof_note("design-basis:holds-gate-phases: Starting with a recorded shutdown request cannot end the step in Running")]
            verification::requested_start_never_runs(old(self), final(self)),
            #[verifier::proof_note("design-basis:holds-gate-phases: report the checked deadline when idle and exit when it is reached")]
            verification::acts_on_deadline(old(self), now, &r),
            #[verifier::proof_note("design-basis:holds-gate-phases: Starting ends only once no Hold, queued Message or pending Command remains, or by exiting")]
            verification::starting_gate(old(self), final(self), &r),
            #[verifier::proof_note("design-basis:holds-gate-phases: Stopping ends only once no Hold, queued Message or pending Command remains, past its deadline, on Miswired or on a scheduler halt")]
            verification::stopping_gate(old(self), final(self), &r),
            #[verifier::proof_note("design-basis:holds-gate-phases: a deadline exit happens only once now reaches that phase deadline")]
            verification::deadline_reached(old(self), now, &r),
            #[verifier::proof_note("design-basis:holds-gate-phases: a phase's start is recorded on its first step and kept until the phase ends, so its deadline does not move")]
            verification::phase_clock(old(self), final(self), now),
            #[verifier::proof_note("design-basis:holds-gate-phases: a step preserves the configured deadlines and quantum")]
            verification::same_settings(old(self), final(self)),
            #[verifier::proof_note("design-basis:holds-gate-phases: the shutdown record changes only by delivering a waiting ShutdownRequested")]
            verification::shutdown_recorded(old(self), final(self), now, &r),
            #[verifier::proof_note("design-basis:holds-gate-phases: a Hold key is never issued twice")]
            verification::keys_fresh(old(self), final(self)),
            #[verifier::proof_note("design-basis:holds-gate-phases: a step that finds Starting's or Stopping's gate holding, with no deadline due, ends that phase or delivers what arrived")]
            verification::leaves_or_delivers(old(self), final(self), now, &r, verification::scheduler_explores::<S>()),
            #[verifier::proof_note("design-basis:flows-served-in-turn: a step that finds a Message waiting, with no deadline due, delivers one")]
            verification::delivers(old(self), now, &r, verification::scheduler_explores::<S>()),
            #[verifier::proof_note("design-basis:fact-confirmation: a tracked Message leaves the tracking only in the step that reports its seq delivered, a broadcast keeps its sender and confirmation, and an exit clears the tracking")]
            verification::tracking_step(old(self), final(self), &r),
            #[verifier::proof_note("design-basis:fact-confirmation: this call preserves the supplied routing table")]
            verification::same_routes(old(self), final(self)),
    ))]
    // Termination is not verified: `arrived` must be finite (see above), and
    // Verus cannot see that.
    #[cfg_attr(verus_only, verifier::exec_allows_no_decreases_clause)]
    pub fn step<W: Witness<M>, S: Scheduler>(
        &mut self,
        now: E::Instant,
        arrived: impl IntoIterator<Item = (PluginId, M)>,
        witness: &mut W,
        scheduler: &mut S,
    ) -> Progress<E::Instant> {
        if self.phase == Phase::Exited {
            return Progress::Exited(self.exit.clone().unwrap_or(ExitReason::Clean));
        }
        // Only `start` leaves Building, and it sets the settings.
        let Some(settings) = self.settings else {
            return Progress::Idle { wake_at: None };
        };
        let began = *self.phase_began.get_or_insert(now);
        let deadline = self.deadline(&settings, began);
        // A `match`, not `is_some_and(|at| now >= at)`, so Verus sees the
        // comparison `reached` makes.
        match deadline {
            Some(at) if reached::<E>(now, at) => return self.exit_past_deadline(),
            _ => {}
        }
        // Not a `for`: Verus cannot check a `for` over a generic
        // `impl IntoIterator`, whose iterator it has no laws for.
        let mut arrived = arrived.into_iter();
        #[cfg(verus_only)]
        proof! { verification::lemma_outcomes_none(old(self), self); }
        #[expect(clippy::while_let_on_iterator, reason = "see above")]
        #[cfg_attr(verus_only, verus_spec(
            invariant
                verification::clock_started(old(self), self, now),
                verification::well_shaped(self),
                verification::flows_grew(old(self), self),
                verification::fronts_kept(old(self), self),
                verification::new_fronts(old(self), self, |r: Route| r is Outcome),
                verification::outcomes_added(old(self), self),
                verification::keeps_routed(old(self), self),
        ))]
        while let Some((owner, outcome)) = arrived.next() {
            #[cfg(verus_only)]
            proof_decl! {
                let ghost pre: Self = *self;
            }
            self.take_in(owner, outcome);
            #[cfg(verus_only)]
            proof! { verification::lemma_outcomes_trans(old(self), &pre, self); }
        }
        #[cfg(verus_only)]
        proof_decl! {
            let ghost p0: Self = *self;
        }
        let r = self.advance(now, deadline, settings.quantum.get(), witness, scheduler);
        #[cfg(verus_only)]
        proof! {
            if let Progress::Delivered { seq } = r {
                verification::lemma_intake_sends(old(self), &p0, self, seq);
            }
        }
        r
    }

    /// The rest of a step, once the Outcomes that arrived are queued (step 3
    /// of [`step`](Self::step)): with every flow empty, advances the phase
    /// when nothing holds it, or else idles until `deadline`; otherwise
    /// delivers the next Message the rounds give, `quantum` per flow. A
    /// delivered [`ShutdownRequested`] is recorded at `now`, and stops a
    /// Running instance.
    #[cfg_attr(verus_only, verus_spec(r =>
        requires
            verification::inv(old(self)),
            verification::live(old(self)),
            quantum > 0,
        ensures
            verification::advanced(old(self), final(self), now, deadline, &r, verification::scheduler_explores::<S>()),
            verification::same_routes(old(self), final(self)),
            #[verifier::proof_note("design-basis:holds-gate-phases: Starting ends only once no Hold, queued Message or pending Command remains, or by exiting")]
            verification::starting_gate(old(self), final(self), &r),
            #[verifier::proof_note("design-basis:holds-gate-phases: Stopping ends only once no Hold, queued Message or pending Command remains, past its deadline, on Miswired or on a scheduler halt")]
            verification::stopping_gate(old(self), final(self), &r),
            #[verifier::proof_note("design-basis:holds-gate-phases: a step that finds Starting's or Stopping's gate holding once what arrived is queued ends that phase")]
            verification::settles(old(self), final(self), &r),
            #[verifier::proof_note("design-basis:holds-gate-phases: a Running instance that delivers a ShutdownRequested enters Stopping")]
            verification::stops_on_request(old(self), final(self), &r),
            #[verifier::proof_note("design-basis:holds-gate-phases: the first identified shutdown request is recorded in the delivering advance")]
            verification::records_first_request(old(self), final(self), now, &r),
    ))]
    fn advance<W: Witness<M>, S: Scheduler>(
        &mut self,
        now: E::Instant,
        deadline: Option<E::Instant>,
        quantum: u32,
        witness: &mut W,
        scheduler: &mut S,
    ) -> Progress<E::Instant> {
        if self.queue_empty() {
            // Nothing waiting: no Hold, and no Command its adapter has not
            // taken (design-basis:holds-gate-phases).
            let settled = self.holds.is_empty() && !self.plugins.has_pending();
            match (self.phase, self.shutdown) {
                (Phase::Starting, None) if settled => self.enter(Phase::Running, None),
                // Shutdown was requested while setup ran: setup has now
                // finished, so stop instead of running (design-basis:holds-gate-phases#startup-gate).
                (Phase::Starting, Some((_, seq))) if settled => {
                    self.enter(Phase::Stopping, Some(seq));
                }
                (Phase::Stopping, _) if settled => {
                    return self.exit_with(ExitReason::Clean);
                }
                _ => return Progress::Idle { wake_at: deadline },
            }
        }
        #[cfg(verus_only)]
        proof_decl! {
            let ghost q: Self = *self;
        }
        let next = if explores::<S>() {
            self.next_explored(quantum, scheduler, witness)
        } else {
            Ok(self.next(quantum))
        };
        #[cfg(verus_only)]
        proof_decl! {
            let ghost p1: Self = *self;
        }
        let env = match next {
            Ok(Some(env)) => env,
            Ok(None) => {
                #[cfg(verus_only)]
                proof! { verification::lemma_routed_same(&q, self); }
                return Progress::Idle { wake_at: deadline };
            }
            Err(reason) => return self.exit_with(reason),
        };
        witness.delivered(&env);
        let seq = env.seq;
        #[cfg(verus_only)]
        proof_decl! {
            let ghost f: int = choose|f: int| verification::popped_at(&q, &p1, f) && q.flows@[f]@[0] == env;
            verification::lemma_routed_popped(&q, &p1, f);
        }
        if let Err(reason) = self.deliver(&env, witness, scheduler) {
            return self.exit_with(reason);
        }
        // What was delivered is the Envelope popped above, with the
        // provider it was queued with.
        #[cfg(verus_only)]
        proof! { assert(env == q.flows@[f]@[0]); }
        #[cfg(verus_only)]
        proof_decl! {
            let ghost mid: Self = *self;
        }
        self.settle(seq);
        #[cfg(verus_only)]
        proof_decl! {
            verification::lemma_tracking_delivered(old(self), mid, self, seq);
            verification::lemma_confirms_delivered(old(self), &mid, self, seq);
            let ghost settled: Self = *self;
        }
        #[cfg(verus_only)]
        proof! { verification::spec::assumptions::axiom_started_is_not_shutdown::<M>(); }
        if matches!(env.route, Route::Fact { .. })
            && <M as Contains<ShutdownRequested>>::project(&env.msg).is_some()
        {
            // Record the first request, in any phase. Setup is never
            // interrupted: Starting keeps its Holds and goes to Stopping once
            // they are released (design-basis:holds-gate-phases#startup-gate). Running stops now.
            if self.shutdown.is_none() {
                self.shutdown = Some((now, seq));
            }
            if self.phase == Phase::Running {
                #[cfg(verus_only)]
                proof_decl! {
                    let ghost before: Self = *self;
                }
                self.enter(Phase::Stopping, Some(seq));
                #[cfg(verus_only)]
                proof! { verification::lemma_kernel_frame(&settled, &before, self); }
            }
        }
        #[cfg(verus_only)]
        proof! {
            verification::lemma_confirms_kept(old(self), &settled, self, seq);
            verification::lemma_step_sends(old(self), &q, &p1, &mid, &settled, self, seq, f);
        }
        Progress::Delivered { seq }
    }

    /// When the current phase, which began at `began`, must end, if ever.
    ///
    /// Starting is bounded by its own deadline. Without one, a shutdown
    /// request bounds it by the Stopping deadline counted from the request,
    /// so a stuck setup cannot block shutdown forever.
    // design-basis:holds-gate-phases#startup-gate
    #[cfg_attr(verus_only, verus_spec(r =>
        requires verification::own_settings(self, *settings),
        ensures verification::deadline_found(self, began, r),
    ))]
    fn deadline(&self, settings: &DriverSettings<E>, began: E::Instant) -> Option<E::Instant> {
        // One table, no closures, so Verus sees each `after` it calls.
        match (
            self.phase,
            settings.starting_deadline,
            settings.stopping_deadline,
            self.shutdown,
        ) {
            (Phase::Starting, Some(d), _, _) | (Phase::Stopping, _, Some(d), _) => {
                Some(E::after(began, d))
            }
            (Phase::Starting, None, Some(d), Some((asked, _))) => Some(E::after(asked, d)),
            _ => None,
        }
    }

    /// Exits because the current phase's deadline passed. In Starting, that
    /// includes the bound a shutdown request sets, and Stopping is skipped.
    #[cfg_attr(verus_only, verus_spec(r =>
        ensures
            verification::exited_past_deadline(old(self), final(self), &r),
            verification::keeps_routed(old(self), final(self)),
    ))]
    fn exit_past_deadline(&mut self) -> Progress<E::Instant> {
        let outstanding = self.outstanding_holds();
        let reason = match self.phase {
            Phase::Starting => ExitReason::StartupDeadlineExceeded { outstanding },
            _ => ExitReason::ShutdownDeadlineExceeded { outstanding },
        };
        self.exit_with(reason)
    }

    /// Puts an Outcome from plugin `owner`'s adapter on `owner`'s flow, for
    /// that plugin alone, unless it is not the type `owner`'s
    /// adapter declares.
    // design-basis:outcomes-re-enter
    #[cfg_attr(verus_only, verus_spec(
        requires verification::well_shaped(old(self)),
        ensures
            verification::same_lifecycle(old(self), final(self)),
            verification::flows_grew(old(self), final(self)),
            verification::fronts_kept(old(self), final(self)),
            verification::new_fronts(old(self), final(self), |r: Route| r is Outcome),
            verification::same_tracking(old(self), final(self)),
            verification::outcomes_added(old(self), final(self)),
            verification::keeps_routed(old(self), final(self)),
    ))]
    fn take_in(&mut self, owner: PluginId, outcome: M) {
        // A `match`, not `and_then`: Verus sees which `Decl` it reads.
        let declared = match self.decls.get(owner.0) {
            Some(d) => d.adapter_outcome,
            None => None,
        };
        if declared == Some(outcome.index()) {
            #[cfg(verus_only)]
            proof_decl! {
                let ghost env = Envelope { seq: self.next_seq, cause: None, route: Route::Outcome { to: owner }, msg: outcome, provider: None };
            }
            let _ = self.enqueue(
                Some(owner),
                None,
                Route::Outcome { to: owner },
                outcome,
                None,
            );
            #[cfg(verus_only)]
            proof! { verification::lemma_outcome_pushed(old(self), self, owner.0 as int, env, true); }
        } else {
            #[cfg(verus_only)]
            proof! { verification::lemma_outcomes_none(old(self), self); }
        }
    }

    /// The next Envelope in plugin order, the fast path for a scheduler that
    /// does not explore: the flow whose turn it is delivers until it is
    /// empty or has delivered the quantum, then the turn passes to the next
    /// flow, the plugins' in plugin order and then the kernel's. After the
    /// last, the next round begins.
    #[cfg_attr(verus_only, verus_spec(r =>
        ensures
            verification::same_lifecycle(old(self), final(self)),
            verification::popped(old(self), &r),
            verification::next_found(old(self), quantum, &r),
            verification::same_tracking(old(self), final(self)),
            r matches Some(env) ==> exists|f: int| verification::popped_at(old(self), final(self), f)
                && old(self).flows@[f]@[0] == env,
            r is None ==> verification::flows_same(old(self), final(self)),
    ))]
    fn next(&mut self, quantum: u32) -> Option<Envelope<M>> {
        // The rest of this round, then every flow of the next: enough to
        // reach every flow, back to a fresh turn.
        let flows = self.flows.len();
        #[cfg_attr(verus_only, verus_spec(it =>
            invariant
                verification::same_lifecycle(old(self), self),
                verification::flows_same(old(self), self),
                flows == old(self).flows@.len(),
                verification::scanning(old(self), self, quantum, it.index()),
                verification::same_tracking(old(self), self),
        ))]
        for _ in 0..=flows.saturating_mul(2) {
            // Not a let-chain: Verus does not support `let` in conditions.
            // Not `.and_then(VecDeque::pop_front)`: through it, Verus loses
            // that an empty flow is what made the pop fail.
            #[cfg(verus_only)]
            proof_decl! {
                let ghost before: Self = *self;
            }
            let front = if self.served < quantum {
                match self.flows.get_mut(self.turn) {
                    Some(q) => q.pop_front(),
                    None => None,
                }
            } else {
                None
            };
            if let Some(env) = front {
                #[cfg(verus_only)]
                proof_decl! {
                    let ghost f: int = self.turn as int;
                }
                self.served = self.served.saturating_add(1);
                #[cfg(verus_only)]
                proof! {
                    assert(verification::popped_at(old(self), self, f));
                    assert(old(self).flows@[f]@[0] == env);
                }
                return Some(env);
            }
            self.served = 0;
            self.turn = self.turn.saturating_add(1);
            if self.turn >= flows {
                self.turn = 0;
                self.round = self.round.wrapping_add(1);
            }
        }
        None
    }

    /// Sets `out` to the flows that may deliver next, in rotation order from
    /// the turn: each has something waiting and has delivered fewer than
    /// `quantum` this round.
    ///
    /// Every option must keep the application's ordering `level`. Every
    /// level gets the same set, which keeps the strictest, strict
    /// serializable, and so all of them: each flow is one sender's, served
    /// front first. A weaker level may get a larger set in a later release.
    // design-basis:admission, design-basis:flows-served-in-turn, design-basis:fair-delivery
    #[cfg_attr(verus_only, verus_verify)]
    fn flow_options(&self, level: OrderingLevel, quantum: u32, out: &mut Vec<usize>) {
        let _ = level;
        out.clear();
        let flows = self.flows.len();
        for k in 0..flows {
            let f = self.turn.wrapping_add(k).checked_rem(flows).unwrap_or(0);
            if self.eligible(f, quantum) {
                out.push(f);
            }
        }
    }

    /// Whether flow `f` may deliver in this round: it has something waiting
    /// and has delivered fewer than `quantum` in it.
    #[cfg_attr(verus_only, verus_verify)]
    fn eligible(&self, f: usize, quantum: u32) -> bool {
        self.flows.get(f).is_some_and(|q| !q.is_empty())
            && self.delivered.get(f).is_some_and(|&d| d < quantum)
    }

    /// Whether the round may end: no flow it owes a turn still has
    /// something waiting.
    #[cfg_attr(verus_only, verus_verify)]
    fn may_end_round(&self) -> bool {
        !self
            .owed
            .iter()
            .zip(&self.flows)
            .any(|(o, q)| *o && !q.is_empty())
    }

    /// Begins the next round, which owes a turn to every flow with
    /// something waiting, and whose turn starts at the first flow.
    #[cfg_attr(verus_only, verus_spec(
        ensures
            verification::same_lifecycle(old(self), final(self)),
            verification::flows_same(old(self), final(self)),
            verification::same_tracking(old(self), final(self)),
    ))]
    fn begin_round(&mut self) {
        self.round = self.round.wrapping_add(1);
        self.turn = 0;
        self.delivered.iter_mut().for_each(|d| *d = 0);
        for (o, q) in self.owed.iter_mut().zip(&self.flows) {
            *o = !q.is_empty();
        }
    }

    /// The next Envelope for a scheduler that explores: from the flow it
    /// picks among the eligible ones ([`flow_options`](Self::flow_options)).
    ///
    /// A round ends in one of two ways, and only once no flow it owes a
    /// turn still has something waiting. It ends by itself when no flow at
    /// or after the turn is eligible, as plugin order's turn passing the
    /// last flow does. Before that, ending it is one more option, the last.
    /// A new round owes a turn to every flow with something waiting. So a
    /// round delivers at most flows × quantum Messages, and a Message at the
    /// front of its flow is delivered in the current round or the next:
    /// fewer than 2 × flows × quantum deliveries later.
    ///
    /// The turn is the flow that delivered last, so option 0 is that flow
    /// again until it has delivered the quantum or is empty, then the next
    /// one. So option 0, every time, delivers exactly what
    /// [`next`](Self::next) does.
    // design-basis:flows-served-in-turn
    #[cfg_attr(verus_only, verus_spec(r =>
        ensures
            verification::same_lifecycle(old(self), final(self)),
            r matches Ok(next) ==> verification::popped(old(self), &next),
            r matches Err(reason) ==> (reason is Halted && verification::flows_same(old(self), final(self))),
            verification::same_tracking(old(self), final(self)),
            r matches Ok(Some(env)) ==> exists|f: int| verification::popped_at(old(self), final(self), f)
                && old(self).flows@[f]@[0] == env,
            r matches Ok(None) ==> verification::flows_same(old(self), final(self)),
    ))]
    fn next_explored<S: Scheduler, W: Witness<M>>(
        &mut self,
        quantum: u32,
        scheduler: &mut S,
        witness: &mut W,
    ) -> Result<Option<Envelope<M>>, ExitReason> {
        if self.flows.iter().all(VecDeque::is_empty) {
            return Ok(None);
        }
        let flows = self.flows.len();
        if self.delivered.len() != flows {
            // The first step that explores begins its round: nothing
            // delivered in it yet, and a turn owed to every waiting flow.
            self.delivered = alloc::vec![0; flows];
            self.owed = self.flows.iter().map(|q| !q.is_empty()).collect();
        }
        let ahead = (self.turn..flows).any(|f| self.eligible(f, quantum));
        if !ahead && self.may_end_round() {
            self.begin_round();
        }
        let mut eligible = core::mem::take(&mut self.eligible);
        let mut picked = None;
        // Picking the new round owes every waiting flow a turn, so it cannot
        // be offered twice in a row: two passes always pick a flow.
        #[cfg_attr(verus_only, verus_spec(
            invariant
                verification::same_lifecycle(old(self), self),
                verification::flows_same(old(self), self),
                verification::same_tracking(old(self), self),
        ))]
        for _ in 0..2 {
            self.flow_options(self.ordering, quantum, &mut eligible);
            let point = ChoicePoint::Flow {
                round: self.round,
                eligible: &eligible,
                new_round: eligible.is_empty() || self.may_end_round(),
            };
            let Pick::Index(i) = pick(scheduler, witness, &point) else {
                self.eligible = eligible;
                return Err(ExitReason::Halted);
            };
            picked = eligible.get(i).copied();
            if picked.is_some() {
                break;
            }
            self.begin_round();
        }
        self.eligible = eligible;
        let Some(f) = picked else {
            return Ok(None);
        };
        if let Some(o) = self.owed.get_mut(f) {
            *o = false;
        }
        #[cfg(verus_only)]
        proof_decl! {
            let ghost before: Self = *self;
        }
        let Some(env) = self.flows.get_mut(f).and_then(VecDeque::pop_front) else {
            return Ok(None);
        };

        if let Some(d) = self.delivered.get_mut(f) {
            *d = d.saturating_add(1);
        }
        // The turn stays here: the flow goes on delivering next time if its
        // handlers refill it and it is still under the quantum, as in plugin
        // order, and otherwise rotation moves on from it.
        self.turn = f;
        #[cfg(verus_only)]
        proof! {
            assert(verification::popped_at(old(self), self, f as int));
            assert(old(self).flows@[f as int]@[0] == env);
        }
        Ok(Some(env))
    }

    #[cfg_attr(verus_only, verus_verify)]
    fn outstanding_holds(&self) -> Vec<OutstandingHold> {
        self.holds
            .values()
            .map(|(plugin, label)| OutstandingHold {
                plugin: plugin.clone(),
                label,
            })
            .collect()
    }

    /// Plugin `p`'s label, as the roster has it, or `None` if `p` is not one
    /// of this application's plugins.
    #[cfg_attr(verus_only, verus_verify)]
    fn label(&self, p: PluginId) -> Option<PluginLabel> {
        self.roster.label(p)
    }

    /// Whether every flow is empty. A loop over lengths, not
    /// `iter().all(VecDeque::is_empty)`: Verus has specifications for
    /// neither `VecDeque::is_empty` nor `Iterator::all`.
    #[cfg_attr(verus_only, verus_spec(r => ensures r == verification::queue_empty(self)))]
    #[expect(clippy::len_zero, reason = "see above")]
    fn queue_empty(&self) -> bool {
        let mut i = 0;
        #[cfg_attr(verus_only, verus_spec(
            invariant
                i <= self.flows@.len(),
                forall|j: int| 0 <= j < i ==> #[trigger] self.flows@[j]@.len() == 0,
            decreases self.flows@.len() - i,
        ))]
        while i < self.flows.len() {
            match self.flows.get(i) {
                Some(q) if q.len() != 0 => return false,
                _ => {}
            }
            i += 1;
        }
        true
    }

    /// Enqueues `msg` on its sender's flow: plugin `from`'s, or the kernel's for
    /// `None`, and returns the `seq` it got. `provider` is a Request's
    /// provider, and `None` on any other route.
    #[cfg_attr(verus_only, verus_spec(r =>
        ensures
            r == old(self).next_seq,
            final(self).next_seq as int == (old(self).next_seq as int + 1) % 0x1_0000_0000_0000_0000,
            verification::same_lifecycle(old(self), final(self)),
            verification::flows_grew(old(self), final(self)),
            verification::fronts_kept(old(self), final(self)),
            verification::new_fronts(old(self), final(self), |r: Route| r == route),
            verification::fronts_are(old(self), final(self), msg),
            verification::pushed(old(self), final(self), verification::flow_of(old(self), from),
                Envelope { seq: old(self).next_seq, cause, route, msg, provider }),
            verification::same_tracking(old(self), final(self)),
            #[verifier::proof_note("design-basis:request-lifecycle: enqueuing a Request that carries its provider keeps every queued Request carrying one")]
            verification::routed(Envelope { seq: old(self).next_seq, cause, route, msg, provider })
                ==> verification::keeps_routed(old(self), final(self)),
    ))]
    fn enqueue(
        &mut self,
        from: Option<PluginId>,
        cause: Option<u64>,
        route: Route,
        msg: M,
        provider: Option<PluginId>,
    ) -> u64 {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);
        // A `match`, not `map_or`: Verus sees which flow it picks.
        let flow = match from {
            Some(p) => p.0,
            None => self.decls.len(),
        };
        if let Some(flow) = self.flows.get_mut(flow) {
            flow.push_back(Envelope {
                seq,
                cause,
                route,
                msg,
                provider,
            });
        }
        #[cfg(verus_only)]
        proof! {
            let env = Envelope { seq: old(self).next_seq, cause, route, msg, provider };
            if verification::routed(env) {
                verification::lemma_routed_pushed(old(self), self, verification::flow_of(old(self), from), env);
            }
        }
        seq
    }

    /// The kernel's own Facts, including the Lifecycle ones no plugin may send,
    /// on the kernel's flow.
    #[cfg_attr(verus_only, verus_spec(
        ensures
            verification::same_lifecycle(old(self), final(self)),
            verification::fronts_are(old(self), final(self), verification::injected::<M, F>(f)),
            #[verifier::proof_note("design-basis:one-queue: enqueuing a kernel Fact advances the sequence counter once, modulo 2^64")]
            verification::allocated_once(old(self), final(self)),
            verification::pushed(old(self), final(self), old(self).decls@.len() as int,
                Envelope {
                    seq: old(self).next_seq,
                    cause,
                    route: Route::Fact { from: None },
                    msg: verification::injected::<M, F>(f),
                    provider: None,
                }),
            #[verifier::proof_note("design-basis:fact-confirmation: enqueuing a kernel Fact preserves the confirmation tracking")]
            verification::same_tracking(old(self), final(self)),
            verification::keeps_routed(old(self), final(self)),
    ))]
    fn enqueue_fact<F: Message>(&mut self, cause: Option<u64>, f: F)
    where
        M: Contains<F>,
    {
        let _ = self.enqueue(None, cause, Route::Fact { from: None }, M::inject(f), None);
    }

    #[cfg_attr(verus_only, verus_spec(
        ensures
            verification::entered(old(self), final(self), phase),
            verification::kernel_facts(old(self), final(self)),
            phase == Phase::Running ==> verification::fronts_are(
                old(self),
                final(self),
                verification::injected::<M, Started>(Started),
            ),
            verification::keeps_routed(old(self), final(self)),
    ))]
    fn enter(&mut self, phase: Phase, cause: Option<u64>) {
        self.holds.clear();
        self.phase = phase;
        self.phase_began = None;
        #[cfg(verus_only)]
        proof_decl! {
            let ghost pre: Self = *self;
        }
        match phase {
            Phase::Running => self.enqueue_fact(cause, Started),
            _ => self.enqueue_fact(cause, Stopping),
        }
        #[cfg(verus_only)]
        proof! {
            verification::lemma_grew_by_one(old(self), self, old(self).decls@.len() as int);
            verification::lemma_kernel_pushed(old(self), &pre, self, old(self).decls@.len() as int);
        }
    }

    #[cfg_attr(verus_only, verus_spec(r =>
        ensures
            verification::exited(old(self), final(self), &r, reason),
            verification::keeps_routed(old(self), final(self)),
    ))]
    fn exit_with(&mut self, reason: ExitReason) -> Progress<E::Instant> {
        self.holds.clear();
        self.broadcasts.clear();
        self.answers.clear();
        self.flows.iter_mut().for_each(VecDeque::clear);
        // Nothing a stopped instance asked for may still run.
        self.plugins.clear_commands();
        self.phase = Phase::Exited;
        self.exit = Some(reason.clone());
        Progress::Exited(reason)
    }

    /// The provider of the Request with message index `index` on
    /// `sender`'s validated route, or `None` if `sender` did not declare
    /// that Request.
    // design-basis:request-lifecycle
    #[cfg_attr(verus_only, verus_spec(r =>
        ensures r == verification::route(&self.routes, sender, index),
    ))]
    fn route(&self, sender: PluginId, index: usize) -> Option<PluginId> {
        // `match`es, not `and_then`: Verus sees which entry it reads.
        match self.routes.requests.get(sender.0) {
            Some(row) => match row.get(index) {
                Some(provider) => *provider,
                None => None,
            },
            None => None,
        }
    }

    /// Who a Request Envelope `env` is delivered to: the provider stored
    /// with it at admission, with no lookup by its Message's run-time
    /// index. Every queued Request has one (`verification::requests_routed`).
    // design-basis:request-lifecycle, design-basis:messages-contract
    #[cfg_attr(verus_only, verus_spec(r =>
        ensures
            #[verifier::proof_note("design-basis:request-lifecycle: a Request's target list is the provider stored with it, and no other plugin")]
            verification::request_target(env, r@),
    ))]
    fn request_target(env: &Envelope<M>) -> Vec<PluginId> {
        option_to_vec(env.provider)
    }

    #[cfg_attr(verus_only, verus_spec(r =>
        requires
            verification::holds_inv(old(self)),
            verification::cf_ok(old(self)),
            #[verifier::proof_note("design-basis:request-lifecycle: a Request reaches delivery carrying its provider")]
            verification::routed(*env),
        ensures
            verification::holds_step(old(self), final(self)),
            verification::keeps_routed(old(self), final(self)),
            r matches Err(reason) ==> (reason is Miswired || (reason is Halted && verification::scheduler_explores::<S>())),
            #[verifier::proof_note("design-basis:fact-confirmation: a successful delivery only appends to the flows and enqueues no confirmation; every new wait is the delivered seq's (on an appended Envelope when it was tracked) or a new broadcast's on itself, tracked with its Fact on its sender's flow; and a delivered tracked broadcast waits for every untracked Message it appended")]
            r is Ok ==> verification::handled(old(self), final(self), env.seq),
    ))]
    fn deliver<W: Witness<M>, S: Scheduler>(
        &mut self,
        env: &Envelope<M>,
        w: &mut W,
        scheduler: &mut S,
    ) -> Result<(), ExitReason> {
        let targets: Vec<PluginId> = match env.route {
            Route::Fact { .. } if explores::<S>() => {
                return self.fan_out(env.msg.index(), env, w, scheduler);
            }
            Route::Fact { .. } => self
                .routes
                .facts
                .get(&env.msg.index())
                .cloned()
                .unwrap_or_default(),
            Route::Request { .. } => Self::request_target(env),
            // Only the first Cancel of a Request still open reaches its
            // provider; any other was a no-op when it was absorbed.
            Route::Cancel { id, .. } => match self.open.get_mut(&id) {
                Some(o) if o.cancel == CancelState::Queued => {
                    o.cancel = CancelState::Ran;
                    option_to_vec(o.handler)
                }
                _ => Vec::new(),
            },
            Route::Response { to, .. } | Route::Outcome { to } | Route::Confirmation { to, .. } => {
                alloc::vec![to]
            }
            // A provider's answer after `Detached`: for Witnesses only.
            Route::Late { .. } => Vec::new(),
        };
        #[cfg(verus_only)]
        proof_decl! {
            verification::lemma_handled_none(old(self), self, env.seq);
            // The plugins this delivery has handed `env` to, in order.
            let ghost all = targets@;
            let ghost mut dispatched = Seq::<PluginId>::empty();
        }
        #[cfg_attr(verus_only, verus_spec(it =>
            invariant
                verification::holds_step(old(self), self),
                verification::cf_ok(old(self)),
                verification::handled(old(self), self, env.seq),
                verification::keeps_routed(old(self), self),
                it.seq() == all,
                env.route is Request ==> verification::request_target(env, all),
                dispatched == all.subrange(0, it.index() as int),
        ))]
        for target in targets {
            #[cfg(verus_only)]
            proof_decl! {
                let ghost pre: Self = *self;
            }
            if let Err(miswired) = self.deliver_to(target, env, w) {
                return Err(ExitReason::Miswired(miswired));
            }
            // Ghost code cannot see whether the call above ran, so this
            // record is trusted to follow it.
            #[cfg(verus_only)]
            proof! {
                verification::lemma_handled_trans(old(self), &pre, self, env.seq);
                dispatched = dispatched.push(target);
            }
        }
        // The recorded recipients of a Request are exactly the provider
        // stored with it.
        #[cfg(verus_only)]
        proof! {
            assert(dispatched =~= all);
            assert(env.route is Request ==> verification::request_target(env, dispatched));
        }
        Ok(())
    }

    /// Delivers the Fact `env`, of message index `index`, to each of its
    /// handlers in the order `scheduler` picks ([`ChoicePoint::Recipient`]),
    /// for a scheduler that explores. Stops on a scheduler halt or at the
    /// first handler that breaks its wiring.
    #[cfg_attr(verus_only, verus_spec(r =>
        requires verification::holds_inv(old(self)), verification::cf_ok(old(self)), env.route is Fact,
        ensures
            verification::holds_step(old(self), final(self)),
            r matches Err(reason) ==> (reason is Miswired || reason is Halted),
            verification::keeps_routed(old(self), final(self)),
            #[verifier::proof_note("design-basis:fact-confirmation: a successful delivery only appends to the flows and enqueues no confirmation; every new wait is the delivered seq's (on an appended Envelope when it was tracked) or a new broadcast's on itself, tracked with its Fact on its sender's flow; and a delivered tracked broadcast waits for every untracked Message it appended")]
            r is Ok ==> verification::handled(old(self), final(self), env.seq),
    ))]
    #[cfg_attr(verus_only, verifier::exec_allows_no_decreases_clause)]
    fn fan_out<W: Witness<M>, S: Scheduler>(
        &mut self,
        index: usize,
        env: &Envelope<M>,
        w: &mut W,
        scheduler: &mut S,
    ) -> Result<(), ExitReason> {
        let mut remaining = core::mem::take(&mut self.remaining);
        remaining.clear();
        if let Some(handlers) = self.routes.facts.get(&index) {
            remaining.extend_from_slice(handlers);
        }
        let mut result = Ok(());
        let mut start = 0;
        #[cfg(verus_only)]
        proof! { verification::lemma_handled_none(old(self), self, env.seq); }
        #[cfg_attr(verus_only, verus_spec(
            invariant
                verification::holds_step(old(self), self),
                result matches Err(reason) ==> (reason is Miswired || reason is Halted),
                verification::cf_ok(old(self)),
                result is Ok ==> verification::handled(old(self), self, env.seq),
                verification::keeps_routed(old(self), self),
                env.route is Fact,
        ))]
        while let Some(rest) = remaining.get_mut(start..).filter(|r| !r.is_empty()) {
            let point = ChoicePoint::Recipient {
                seq: env.seq,
                remaining: rest,
            };
            let Pick::Index(i) = pick(scheduler, w, &point) else {
                result = Err(ExitReason::Halted);
                break;
            };
            let Some(target) = take_at(rest, i) else {
                break;
            };
            start = start.saturating_add(1);
            #[cfg(verus_only)]
            proof_decl! {
                let ghost pre: Self = *self;
            }
            if let Err(miswired) = self.deliver_to(target, env, w) {
                result = Err(ExitReason::Miswired(miswired));
                break;
            }
            #[cfg(verus_only)]
            proof! {
                if result is Ok {
                    verification::lemma_handled_trans(old(self), &pre, self, env.seq);
                }
            }
        }
        #[cfg(verus_only)]
        proof_decl! {
            let ghost pre: Self = *self;
        }
        self.remaining = remaining;
        #[cfg(verus_only)]
        proof! {
            if result is Ok {
                verification::lemma_handled_frame(old(self), &pre, old(self), self, env.seq);
            }
        }
        result
    }

    /// Delivers `env` to `target` and takes in what it emitted.
    #[cfg_attr(verus_only, verus_spec(r =>
        requires
            verification::holds_inv(old(self)),
            verification::cf_ok(old(self)),
            #[verifier::proof_note("design-basis:request-lifecycle: a Request is handed only to the provider stored with it")]
            verification::addressed(*env, target),
        ensures
            verification::holds_step(old(self), final(self)),
            verification::keeps_routed(old(self), final(self)),
            #[verifier::proof_note("design-basis:fact-confirmation: a successful delivery only appends to the flows and enqueues no confirmation; every new wait is the delivered seq's (on an appended Envelope when it was tracked) or a new broadcast's on itself, tracked with its Fact on its sender's flow; and a delivered tracked broadcast waits for every untracked Message it appended")]
            r is Ok ==> verification::handled(old(self), final(self), env.seq),
    ))]
    fn deliver_to<W: Witness<M>>(
        &mut self,
        target: PluginId,
        env: &Envelope<M>,
        w: &mut W,
    ) -> Result<(), Miswired> {
        // Every target has a label: it is a passing Preflight's route, the
        // sender of a Request (a plugin that was delivered to), or an
        // Outcome's owner, which `take_in` checked against its `Decl`. A
        // target with no label or no Hold counter is not one of this
        // application's plugins, so there is nobody to deliver to, as
        // `Plugins::deliver` would find; and a counter is never restarted at 0.
        let (Some(label), Some(&next_hold)) = (self.label(target), self.next_hold.get(target.0))
        else {
            // Verus does not see this check: it cannot prove it unreachable
            // (that needs the roster to match `decls`), and a panic it cannot
            // rule out fails verification. Only debug builds would panic.
            #[cfg(not(verus_only))]
            debug_assert!(false, "delivery target {target:?} has no Decl");
            #[cfg(verus_only)]
            proof! { verification::lemma_handled_none(old(self), self, env.seq); }
            return Ok(());
        };
        let d = Delivery {
            env,
            gated: matches!(self.phase, Phase::Starting | Phase::Stopping),
            next_hold,
            view: self.view(target),
        };
        let emitted = self.plugins.deliver(target, d, w);
        #[cfg(verus_only)]
        proof_decl! {
            let ghost pre: Self = *self;
            let ghost sent = emitted.sent@;
        }
        let r = self.absorb(target, label, next_hold, env.seq, emitted);
        #[cfg(verus_only)]
        proof! {
            if r is Ok {
                verification::lemma_handled_absorb(&pre, self, env.seq, target, sent);
                verification::lemma_handled_frame(&pre, self, old(self), self, env.seq);
            }
        }
        r
    }

    /// What `plugin`'s handlers see of the driver: who they are, and the
    /// id the next Request gets.
    #[cfg_attr(verus_only, verus_verify)]
    fn view(&self, plugin: PluginId) -> View {
        View {
            me: plugin,
            next_request: self.next_request,
        }
    }

    /// Whether a provider may end a Request in cancellation state `state`
    /// with `how` ([`Out::stopped`](crate::Out::stopped) or
    /// [`Out::detached`](crate::Out::detached)).
    ///
    /// The checks follow the terminal-answer rules.
    /// A Request the driver already
    /// detached takes a `stopped`, which goes to `Route::Late`. Otherwise
    /// `stopped` needs its cancel handler to have run, or the instance to be
    /// Stopping, and `detached` always needs its cancel handler to have run.
    // design-basis:request-lifecycle#one-terminal-answer
    #[cfg_attr(verus_only, verus_verify)]
    fn may_end(&self, state: CancelState, how: Canceled) -> bool {
        match (state, how) {
            (CancelState::Ran, _) | (CancelState::Detached, Canceled::Stopped) => true,
            (CancelState::None | CancelState::Queued, Canceled::Stopped) => {
                self.phase == Phase::Stopping
            }
            (_, Canceled::Detached) => false,
        }
    }

    /// Check what one plugin, labeled `label`, emitted against its
    /// wiring and its Hold counter, `issued_from` when it was delivered to,
    /// then enqueue it. Nothing is enqueued unless all of it passes, and a
    /// mistake names the plugin by `label`.
    #[cfg_attr(verus_only, verus_spec(r =>
        requires verification::absorbable(old(self), plugin, issued_from),
        ensures
            #[verifier::proof_note("design-basis:holds-gate-phases: a delivery keeps the Hold invariant, issues no key twice and changes no phase")]
            verification::holds_step(old(self), final(self)),
            #[verifier::proof_note("design-basis:holds-gate-phases: an accepted delivery leaves its plugin Hold counter at the count it reported, so no key is issued twice")]
            verification::counter_kept(final(self), plugin, e.next_hold, &r),
            #[verifier::proof_note("design-basis:holds-gate-phases: a delivery is accepted only with Holds its own outbox issued")]
            verification::holds_checked(issued_from, &e, &r),
            #[verifier::proof_note("design-basis:holds-gate-phases: a successful gated delivery applies its Hold operations in order")]
            r is Ok ==> verification::hold_effect(old(self), final(self), plugin, e.holds@),
            #[verifier::proof_note("design-basis:fact-confirmation: a delivery enqueues every Fact, Request and Cancel it sent, each Request with the provider of the sender's validated route, adds tracking only for the Messages it enqueued, and tracks every one of them when it delivered a broadcast waiting to be confirmed")]
            r is Ok ==> verification::tracked(old(self), final(self), cause, plugin, e.sent@),
            #[verifier::proof_note("design-basis:request-lifecycle: a delivery is accepted only when every Request it sent is on one of its sender's validated routes")]
            r is Ok ==> verification::requests_declared(&old(self).routes, plugin, e.sent@),
            #[verifier::proof_note("design-basis:request-lifecycle: every Request a delivery enqueues carries its provider")]
            verification::keeps_routed(old(self), final(self)),
    ))]
    #[allow(
        clippy::too_many_lines,
        reason = "Keep validation and the ensuing queue updates together under one Verus contract"
    )]
    fn absorb(
        &mut self,
        plugin: PluginId,
        label: PluginLabel,
        issued_from: u64,
        cause: u64,
        e: Emitted<M>,
    ) -> Result<(), Miswired> {
        let mut answered = Vec::new();
        // The loop's early returns need `self` unchanged and its invariant restated.
        #[cfg_attr(verus_only, verus_spec(it =>
            invariant
                self == old(self),
                verification::holds_inv(old(self)),
                verification::cf_ok(old(self)),
                it.seq().len() == e.sent@.len(),
                forall|j: int| 0 <= j < it.seq().len() ==> *#[trigger] it.seq()[j] == e.sent@[j],
                verification::requests_declared(&self.routes, plugin, e.sent@.subrange(0, it.index() as int)),
        ))]
        for s in &e.sent {
            match s {
                // A Request is admitted only on one of its sender's
                // validated routes, selected by the index it was sent with:
                // one it did not declare, with an `Answer` handler, has none.
                Sent::Request { index, .. } => {
                    if self.route(plugin, *index).is_none() {
                        let resp = paired::<M>(*index).unwrap_or(*index);
                        return Err(Miswired::UnhandledResponse {
                            plugin: label,
                            request: message_name::<M>(*index),
                            response: message_name::<M>(resp),
                        });
                    }
                }
                Sent::Response {
                    id,
                    from,
                    request,
                    msg,
                } => match self.open.get(id) {
                    None => {
                        return Err(Miswired::AnsweredTwice {
                            plugin: label,
                            request,
                        });
                    }
                    // The id is open, but not as this Request: the Reply
                    // was not one the driver gave for it, so the Response
                    // would close a Request of another type or requester.
                    // Only a helper-minted Reply gets here, and it always
                    // names `OUTSIDE`, so the requester check catches it;
                    // the type check backs it up.
                    Some(o) if o.from != *from || paired::<M>(msg.index()) != Some(o.index) => {
                        return Err(Miswired::ForeignReply {
                            plugin: label,
                            request,
                        });
                    }
                    Some(o) if o.handler != Some(plugin) => {
                        return Err(Miswired::NotItsRequest {
                            plugin: label,
                            request,
                        });
                    }
                    Some(_) if answered.contains(id) => {
                        return Err(Miswired::AnsweredTwice {
                            plugin: label,
                            request,
                        });
                    }
                    Some(_) => answered.push(*id),
                },
                // Only the requester may cancel. The RequestId carries its
                // requester, so this holds after the Request has ended too.
                Sent::Cancel { from, request, .. } if *from != plugin => {
                    return Err(Miswired::NotItsCancel {
                        plugin: label,
                        request,
                    });
                }
                Sent::Confirmed { then, .. } => {
                    let declared = match self.decls.get(plugin.0) {
                        Some(decl) => decl.confirmations.contains(&then.index()),
                        None => false,
                    };
                    if !declared {
                        return Err(Miswired::UndeclaredConfirmation {
                            plugin: label,
                            confirmation: message_name::<M>(then.index()),
                            kernel: <M as Contains<ShutdownRequested>>::project(then).is_some(),
                        });
                    }
                }
                // Facts need no declaration. The Cancel passed the requester check.
                Sent::Fact(_) | Sent::Cancel { .. } => {}
                Sent::Stopped {
                    id,
                    from,
                    index,
                    request,
                    how,
                } => match self.open.get(id) {
                    None => {
                        return Err(Miswired::AnsweredTwice {
                            plugin: label,
                            request,
                        });
                    }
                    Some(o) if o.from != *from || o.index != *index => {
                        return Err(Miswired::ForeignReply {
                            plugin: label,
                            request,
                        });
                    }
                    Some(o) if o.handler != Some(plugin) => {
                        return Err(Miswired::NotItsRequest {
                            plugin: label,
                            request,
                        });
                    }
                    Some(_) if answered.contains(id) => {
                        return Err(Miswired::AnsweredTwice {
                            plugin: label,
                            request,
                        });
                    }
                    // A stop is something the requester is waiting to hear
                    // only once the provider has seen its Cancel, or while
                    // the instance is Stopping; a Request already detached
                    // takes any answer, which goes to `Route::Late`.
                    // Detaching it needs its cancel handler to have run.
                    Some(o) if !self.may_end(o.cancel, *how) => {
                        return Err(Miswired::NotCanceled {
                            plugin: label,
                            request,
                        });
                    }
                    Some(_) => answered.push(*id),
                },
            }
        }
        #[cfg(verus_only)]
        proof! { assert(e.sent@.subrange(0, e.sent@.len() as int) =~= e.sent@); }
        // The Holds must be the ones this delivery's own outbox issued:
        // `Out::hold` promises it, but only the batch reaches the driver, so
        // it checks before accepting any of it (design-basis:holds-gate-phases).
        if !holds_issued(issued_from, e.next_hold, &e.holds) {
            return Err(Miswired::HoldKeyNotIssued { plugin: label });
        }
        if let Some(n) = self.next_hold.get_mut(plugin.0) {
            *n = e.next_hold;
        }
        // Holds only mean something while a phase is gated. A key from an
        // earlier phase was cleared on entering this one and is never
        // reissued, so releasing it does nothing.
        if matches!(self.phase, Phase::Starting | Phase::Stopping) {
            apply_holds(&mut self.holds, plugin, &label, &e.holds);
        }
        self.next_request = e.next_request;
        // Whether this delivery is of a broadcast waiting to be confirmed,
        // read before any broadcast the handler sent is added. Everything
        // below goes on `plugin`'s own flow, so with no flow there is
        // nothing to track.
        let tracking = plugin.0 < self.flows.len() && self.broadcasts.contains_key(&cause);
        #[cfg(verus_only)]
        proof_decl! {
            let ghost sent = e.sent@;
            verification::lemma_absorbing_start(old(self), self, cause, plugin, sent);
        }
        #[cfg_attr(verus_only, verus_spec(it =>
            invariant
                verification::holds_step(old(self), self),
                verification::counter_at(self, plugin, e.next_hold),
                verification::hold_effect(old(self), self, plugin, e.holds@),
                verification::cf_ok(old(self)),
                tracking == ((plugin.0 as int) < old(self).flows@.len() && old(self).broadcasts@.contains_key(cause)),
                it.seq() == sent,
                verification::absorbing(old(self), self, cause, plugin, sent, it.index()),
                verification::counted(old(self), self, plugin, sent, it.index()),
                verification::asked(old(self), self, plugin, sent, it.index()),
                verification::told(old(self), self, plugin, sent, it.index()),
                verification::keeps_routed(old(self), self),
                self.routes == old(self).routes,
                verification::requests_declared(&old(self).routes, plugin, sent),
        ))]
        for s in e.sent {
            #[cfg(verus_only)]
            proof_decl! {
                let ghost n: int = it.index();
                let ghost head: Self = *self;
                assert(s == sent[n]);
                verification::lemma_facts_sent_step(sent, n);
                verification::lemma_asks_sent_step(plugin, self.routes, sent, n);
            }
            match s {
                Sent::Fact(m) => {
                    #[cfg(verus_only)]
                    proof_decl! {
                        let ghost pre: Self = *self;
                    }
                    let _ = self.emit(
                        plugin,
                        Some(cause),
                        Route::Fact { from: Some(plugin) },
                        m,
                        None,
                        tracking,
                        cause,
                    );
                    #[cfg(verus_only)]
                    proof! {
                        verification::lemma_emitted(old(self), &pre, self, cause, plugin, tracking, sent, n, pre.next_seq);
                        verification::lemma_entries_pushed(old(self), &pre, self, plugin, self.flows@[plugin.0 as int]@.last());
                        verification::lemma_skipped(old(self), self, cause, plugin, sent, n);
                    }
                }
                Sent::Confirmed { msg, then } => {
                    #[cfg(verus_only)]
                    proof_decl! {
                        let ghost pre: Self = *self;
                    }
                    let seq = self.emit(
                        plugin,
                        Some(cause),
                        Route::Fact { from: Some(plugin) },
                        msg,
                        None,
                        tracking,
                        cause,
                    );
                    #[cfg(verus_only)]
                    proof_decl! {
                        verification::lemma_emitted(old(self), &pre, self, cause, plugin, tracking, sent, n, seq);
                        verification::lemma_entries_pushed(old(self), &pre, self, plugin, self.flows@[plugin.0 as int]@.last());
                        let ghost mid: Self = *self;
                    }
                    // A seq is only taken again after 2^64 Envelopes; a
                    // confirmed Fact still waiting under it keeps its entry.
                    #[expect(clippy::map_entry, reason = "Verus has no spec for the entry API")]
                    if !self.broadcasts.contains_key(&seq) {
                        let mut waiting = BTreeSet::new();
                        waiting.insert(seq);
                        self.broadcasts.insert(
                            seq,
                            Broadcast {
                                to: plugin,
                                then: *then,
                                waiting,
                            },
                        );
                    }
                    #[cfg(verus_only)]
                    proof! { verification::lemma_rooted(old(self), &pre, &mid, self, cause, plugin, sent, n, seq); }
                }
                Sent::Request { id, index, msg } => {
                    // The route the check above found: the provider this
                    // Request carries to delivery.
                    let provider = self.route(plugin, index);
                    self.open.insert(
                        id,
                        Open {
                            index,
                            from: plugin,
                            handler: provider,
                            cancel: CancelState::None,
                        },
                    );
                    #[cfg(verus_only)]
                    proof_decl! {
                        let ghost pre: Self = *self;
                        verification::lemma_absorbing_frame(old(self), &head, &pre, cause, plugin, sent, n);
                    }
                    let _ = self.emit(
                        plugin,
                        Some(cause),
                        Route::Request { from: plugin, id },
                        msg,
                        provider,
                        tracking,
                        cause,
                    );
                    #[cfg(verus_only)]
                    proof! {
                        verification::lemma_emitted(old(self), &pre, self, cause, plugin, tracking, sent, n, pre.next_seq);
                        verification::lemma_entries_pushed(old(self), &pre, self, plugin, self.flows@[plugin.0 as int]@.last());
                        verification::lemma_skipped(old(self), self, cause, plugin, sent, n);
                    }
                }
                Sent::Response { id, msg, .. } => {
                    if let Some(o) = self.open.remove(&id) {
                        let route = o.answer_route(id);
                        #[cfg(verus_only)]
                        proof_decl! {
                            let ghost pre: Self = *self;
                            verification::lemma_absorbing_frame(old(self), &head, &pre, cause, plugin, sent, n);
                        }
                        let _ = self.emit(plugin, Some(cause), route, msg, None, tracking, cause);
                        #[cfg(verus_only)]
                        proof! {
                            verification::lemma_emitted(old(self), &pre, self, cause, plugin, tracking, sent, n, pre.next_seq);
                            verification::lemma_entries_pushed(old(self), &pre, self, plugin, self.flows@[plugin.0 as int]@.last());
                        }
                    }
                    #[cfg(verus_only)]
                    proof! {
                        if self.flows == head.flows && self.broadcasts == head.broadcasts && self.answers == head.answers && self.next_seq == head.next_seq {
                            verification::lemma_absorbing_frame(old(self), &head, self, cause, plugin, sent, n);
                        }
                        verification::lemma_skipped(old(self), self, cause, plugin, sent, n);
                    }
                }
                Sent::Stopped { id, how, .. } => {
                    if let Some(o) = self.open.remove(&id) {
                        let route = o.answer_route(id);
                        let msg = M::inject(Cancellation {
                            request: o.index,
                            how,
                        });
                        #[cfg(verus_only)]
                        proof_decl! {
                            let ghost pre: Self = *self;
                            verification::lemma_absorbing_frame(old(self), &head, &pre, cause, plugin, sent, n);
                        }
                        let _ = self.emit(plugin, Some(cause), route, msg, None, tracking, cause);
                        #[cfg(verus_only)]
                        proof! {
                            verification::lemma_emitted(old(self), &pre, self, cause, plugin, tracking, sent, n, pre.next_seq);
                            verification::lemma_entries_pushed(old(self), &pre, self, plugin, self.flows@[plugin.0 as int]@.last());
                        }
                    }
                    #[cfg(verus_only)]
                    proof! {
                        if self.flows == head.flows && self.broadcasts == head.broadcasts && self.answers == head.answers && self.next_seq == head.next_seq {
                            verification::lemma_absorbing_frame(old(self), &head, self, cause, plugin, sent, n);
                        }
                        verification::lemma_skipped(old(self), self, cause, plugin, sent, n);
                    }
                }
                // Every Cancel is on the queue, so Witnesses see it. Only one
                // absorbed while its Request is open and uncanceled does
                // anything; any other is a no-op (design-basis:request-lifecycle).
                Sent::Cancel { id, index, .. } => {
                    #[cfg(verus_only)]
                    proof_decl! {
                        let ghost pre: Self = *self;
                    }
                    let seq = self.emit(
                        plugin,
                        Some(cause),
                        Route::Cancel { from: plugin, id },
                        M::inject(Cancel { request: index }),
                        None,
                        tracking,
                        cause,
                    );
                    #[cfg(verus_only)]
                    proof! {
                        verification::lemma_emitted(old(self), &pre, self, cause, plugin, tracking, sent, n, seq);
                        verification::lemma_entries_pushed(old(self), &pre, self, plugin, self.flows@[plugin.0 as int]@.last());
                        verification::lemma_skipped(old(self), self, cause, plugin, sent, n);
                    }
                    #[cfg(verus_only)]
                    proof_decl! {
                        let ghost canceled: Self = *self;
                    }
                    let Some(o) = self.open.get_mut(&id) else {
                        #[cfg(verus_only)]
                        proof! { verification::lemma_absorbing_frame(old(self), &canceled, self, cause, plugin, sent, n + 1); }
                        continue;
                    };
                    if o.cancel != CancelState::None {
                        #[cfg(verus_only)]
                        proof! { verification::lemma_absorbing_frame(old(self), &canceled, self, cause, plugin, sent, n + 1); }
                        continue;
                    }
                    if self.routes.cancels.contains(&o.index) {
                        o.cancel = CancelState::Queued;
                        #[cfg(verus_only)]
                        proof! { verification::lemma_absorbing_frame(old(self), &canceled, self, cause, plugin, sent, n + 1); }
                        continue;
                    }
                    // Nobody can stop it: answer `Detached` now, on the
                    // requester's own flow. The entry stays open, so the
                    // provider's answer goes to `Route::Late` when it comes.
                    o.cancel = CancelState::Detached;
                    let msg = M::inject(Cancellation {
                        request: o.index,
                        how: Canceled::Detached,
                    });
                    #[cfg(verus_only)]
                    proof_decl! {
                        let ghost pre2: Self = *self;
                        verification::lemma_absorbing_frame(old(self), &canceled, &pre2, cause, plugin, sent, n + 1);
                    }
                    let _ = self.emit(
                        plugin,
                        Some(seq),
                        Route::Response { to: plugin, id },
                        msg,
                        None,
                        tracking,
                        cause,
                    );
                    #[cfg(verus_only)]
                    proof! {
                        verification::lemma_emitted(old(self), &pre2, self, cause, plugin, tracking, sent, n + 1, pre2.next_seq);
                        verification::lemma_entries_pushed(old(self), &pre2, self, plugin, self.flows@[plugin.0 as int]@.last());
                    }
                }
            }
        }
        #[cfg(verus_only)]
        proof! {
            verification::lemma_distinct(old(self), self, plugin);
            assert(sent.subrange(0, sent.len() as int) =~= sent);
        }
        Ok(())
    }

    /// Enqueues `msg` on `plugin`'s flow, with `provider`, as `enqueue` does, and, when
    /// `tracking`, tracks it as a Message the broadcast `root` waits for.
    // design-basis:fact-confirmation
    #[cfg_attr(verus_only, verus_spec(r =>
        requires
            verification::cf_ok(old(self)),
            tracking ==> old(self).broadcasts@.contains_key(root),
            !(route is Confirmation),
        ensures
            r == old(self).next_seq,
            final(self).next_seq as int == (old(self).next_seq as int + 1) % 0x1_0000_0000_0000_0000,
            verification::same_lifecycle(old(self), final(self)),
            verification::pushed(old(self), final(self), plugin.0 as int,
                Envelope { seq: old(self).next_seq, cause, route, msg, provider }),
            verification::emitted(old(self), final(self), plugin, r),
            verification::answer_tracked(old(self), final(self), root, r, tracking),
            verification::routed(Envelope { seq: old(self).next_seq, cause, route, msg, provider })
                ==> verification::keeps_routed(old(self), final(self)),
    ))]
    #[expect(
        clippy::too_many_arguments,
        reason = "the Verus contract names each part of the Envelope it enqueues"
    )]
    fn emit(
        &mut self,
        plugin: PluginId,
        cause: Option<u64>,
        route: Route,
        msg: M,
        provider: Option<PluginId>,
        tracking: bool,
        root: u64,
    ) -> u64 {
        let seq = self.enqueue(Some(plugin), cause, route, msg, provider);
        #[cfg(verus_only)]
        proof_decl! {
            let ghost pre: Self = *self;
        }
        if tracking {
            self.track_answer(root, seq);
        }
        #[cfg(verus_only)]
        proof! { verification::lemma_routed_same(&pre, self); }
        seq
    }

    /// Tracks the Message `seq` as one the broadcast `root` waits for,
    /// unless it is `root` itself or already tracked, which only a seq
    /// taken again after 2^64 Envelopes can be.
    // design-basis:fact-confirmation
    #[cfg_attr(verus_only, verus_spec(
        requires
            verification::cf_ok(old(self)),
            old(self).broadcasts@.contains_key(root),
        ensures
            verification::answer_tracked(old(self), final(self), root, seq, true),
            verification::same_lifecycle(old(self), final(self)),
            verification::flows_same(old(self), final(self)),
            final(self).next_seq == old(self).next_seq,
    ))]
    fn track_answer(&mut self, root: u64, seq: u64) {
        #[cfg(verus_only)]
        proof_decl! {
            let ghost pre: Self = *self;
        }
        if seq != root && !self.answers.contains_key(&seq) {
            if let Some(b) = self.broadcasts.get_mut(&root) {
                b.waiting.insert(seq);
            }
            self.answers.insert(seq, root);
        }
        #[cfg(verus_only)]
        proof! { verification::lemma_track_answer(&pre, self, root, seq); }
    }

    /// Records that the Message `seq` has been delivered, and enqueues the
    /// confirmation of each broadcast that has nothing left to wait for:
    /// the one `seq` answered, then `seq`'s own.
    // design-basis:fact-confirmation, design-basis:flows-served-in-turn
    #[cfg_attr(verus_only, verus_spec(
        requires
            verification::cf_ok(old(self)),
        ensures
            #[verifier::proof_note("design-basis:fact-confirmation: settling the supplied seq removes it from the tracking, and a broadcast is confirmed once, exactly when nothing it waits for is left")]
            verification::settled(old(self), final(self), seq),
            verification::same_lifecycle(old(self), final(self)),
            verification::keeps_routed(old(self), final(self)),
    ))]
    fn settle(&mut self, seq: u64) {
        #[cfg(verus_only)]
        proof_decl! {
            let ghost s0: Self = *self;
            let ghost was_answer = self.answers@.contains_key(seq);
            let ghost r1 = self.answers@[seq];
        }
        let answered = self.answers.remove(&seq);
        #[cfg(verus_only)]
        proof_decl! {
            let ghost s0p: Self = *self;
            verification::lemma_unindexed(&s0, self, seq, was_answer, r1);
        }
        if let Some(root) = answered {
            self.settle_one(root, seq);
        }
        #[cfg(verus_only)]
        proof_decl! {
            let ghost s1: Self = *self;
            verification::lemma_settling_own(self, seq);
        }
        self.settle_one(seq, seq);
        #[cfg(verus_only)]
        proof! { verification::lemma_settled(&s0, &s0p, &s1, self, seq, was_answer, r1); }
    }

    /// Takes `by` out of what the broadcast `root` waits for, and enqueues
    /// its confirmation if nothing is left.
    #[cfg_attr(verus_only, verus_spec(
        requires
            verification::settling(old(self), root, by),
        ensures
            verification::settled_one(old(self), final(self), root, by),
            verification::same_lifecycle(old(self), final(self)),
            verification::keeps_routed(old(self), final(self)),
    ))]
    fn settle_one(&mut self, root: u64, by: u64) {
        let done = match self.broadcasts.get_mut(&root) {
            Some(b) => {
                b.waiting.remove(&by);
                b.waiting.is_empty()
            }
            None => false,
        };
        if !done {
            #[cfg(verus_only)]
            proof! { verification::lemma_settle_one_coherent(old(self), self, root, by); }
            return;
        }
        if let Some(b) = self.broadcasts.remove(&root) {
            #[cfg(verus_only)]
            proof! { verification::lemma_settle_one_coherent(old(self), self, root, by); }
            let _ = self.enqueue(
                Some(b.to),
                Some(by),
                Route::Confirmation { to: b.to, of: root },
                b.then,
                None,
            );
        }
    }
}

/// A broadcast sent with [`Out::send_then`](crate::Out::send_then), waiting
/// to be confirmed.
// design-basis:fact-confirmation
#[cfg_attr(
    verus_only,
    vstd::prelude::verus_verify,
    verifier::reject_recursive_types(M)
)]
struct Broadcast<M> {
    /// The plugin that sent it, which the confirmation goes back to.
    to: PluginId,
    /// The confirmation it named.
    then: M,
    /// The `seq`s it still waits for: its own Fact until that is
    /// delivered, and each Message a handler sent while handling it, until
    /// that is delivered. Never empty: the confirmation is enqueued, and
    /// the entry removed, when the last one is delivered.
    waiting: BTreeSet<u64>,
}

/// Asks `scheduler` at `point` when it has at least two options, makes an
/// out-of-range answer 0, and tells `witness` what was picked. With fewer
/// than two options, selects 0 without asking either. A halt is returned
/// without reporting a choice.
#[cfg_attr(verus_only, verus_verify)]
fn pick<M, S: Scheduler, W: Witness<M>>(
    scheduler: &mut S,
    witness: &mut W,
    point: &ChoicePoint<'_>,
) -> Pick {
    let options = point.len();
    if options < 2 {
        return Pick::Index(0);
    }
    match scheduler.choose(point) {
        Pick::Index(i) => {
            let i = if i < options { i } else { 0 };
            witness.chose(point, i);
            Pick::Index(i)
        }
        Pick::Halt => Pick::Halt,
    }
}

/// Takes the option at `i` out of `options` in O(1): returns it and moves
/// option 0 into its place, so the caller drops `options[0]` by starting
/// its window one later. Picking option 0 keeps the rest in order. `None`
/// if `i` is out of range.
#[cfg_attr(verus_only, verus_verify)]
fn take_at<T: Copy>(options: &mut [T], i: usize) -> Option<T> {
    let first = *options.first()?;
    let slot = options.get_mut(i)?;
    Some(core::mem::replace(slot, first))
}

/// Whether `now` has reached `at`, by the Ecosystem's own `>=`.
#[cfg_attr(verus_only, verus_spec(r => ensures r == verification::instant_ge(now, at)))]
fn reached<E: Ecosystem>(now: E::Instant, at: E::Instant) -> bool {
    // C3: the Ecosystem's comparison is a function of its inputs.
    #[cfg(verus_only)]
    proof! { verification::spec::assumptions::axiom_instant_comparison::<E>(); }
    now >= at
}

/// Executes pending Commands until they run out or the scheduler halts.
/// Verus cannot check this function because it names `E::Hub`, a generic
/// associated type (<https://github.com/verus-lang/verus/issues/2384>).
#[cfg_attr(verus_only, verus_verify(external))]
fn execute_commands<E: Ecosystem, M: Messages, P: Plugins<E, M>, W: Witness<M>, S: Scheduler>(
    plugins: &mut P,
    commanding: &mut Vec<PluginId>,
    hub: &mut E::Hub<M>,
    witness: &mut W,
    scheduler: &mut S,
) -> Result<(), ExitReason> {
    if !S::EXPLORES {
        plugins.execute(hub);
        return Ok(());
    }
    let mut pending = core::mem::take(commanding);
    pending.clear();
    plugins.pending(&mut pending);
    let mut start = 0;
    while let Some(rest) = pending.get_mut(start..).filter(|r| !r.is_empty()) {
        let Pick::Index(i) = pick(scheduler, witness, &ChoicePoint::Command { pending: rest })
        else {
            *commanding = pending;
            return Err(ExitReason::Halted);
        };
        let Some(&owner) = rest.get(i) else {
            break;
        };
        if !plugins.execute_next(owner, hub) {
            take_at(rest, i);
            start = start.saturating_add(1);
        }
    }
    *commanding = pending;
    Ok(())
}

/// `S::EXPLORES`, behind a function: Verus cannot read trait constants. Its
/// one assumption is in `verification/spec/assumptions.rs`.
#[cfg_attr(verus_only, verus::trusted)]
fn explores<S: Scheduler>() -> bool {
    S::EXPLORES
}

/// Places and releases plugin `p`'s Holds in `holds`, in the order of `ops`.
/// It borrows only the map, so it can change nothing else.
#[cfg_attr(verus_only, verus_spec(
    requires verification::holds_map_ok(old(holds)),
    ensures
        #[verifier::proof_note("design-basis:holds-gate-phases: the Hold map is the ordered application of the delivery Hold operations")]
        verification::applied(old(holds), final(holds), p, ops@),
        verification::applied_from(old(holds), final(holds), p, ops@),
))]
fn apply_holds(
    holds: &mut BTreeMap<(PluginId, HoldKey), (PluginLabel, &'static str)>,
    p: PluginId,
    label: &PluginLabel,
    ops: &[HoldOp],
) {
    #[cfg(verus_only)]
    proof! { verification::spec::assumptions::axiom_hold_key_order(); }
    let mut i = 0;
    #[cfg_attr(verus_only, verus_spec(
        invariant verification::applying(old(holds), holds, p, ops@, i as int),
        decreases ops@.len() - i,
    ))]
    while i < ops.len() {
        match ops.get(i) {
            Some(HoldOp::Place(k, hold)) => {
                holds.insert((p, *k), (label.clone(), *hold));
            }
            Some(HoldOp::Release(k)) => {
                holds.remove(&(p, *k));
            }
            None => {}
        }
        i += 1;
    }
}

/// Whether `ops` are the Holds an outbox whose count was `from` can issue
/// and end at `to`: the count does not go back, and each placed key is in
/// `from..to`, above every key placed before it in `ops`.
#[cfg_attr(verus_only, verus_spec(r => ensures r == verification::lifecycle::batch_ok(from, to, ops@)))]
fn holds_issued(from: u64, to: u64, ops: &[HoldOp]) -> bool {
    if to < from {
        return false;
    }
    // The least key the next Place may have.
    let mut floor = from;
    let mut i = 0;
    #[cfg_attr(verus_only, verus_spec(
        invariant
            verification::issuing(from, to, ops@, i as int, floor),
        decreases ops@.len() - i,
    ))]
    while i < ops.len() {
        if let Some(HoldOp::Place(k, _)) = ops.get(i) {
            if k.0 < floor || k.0 >= to {
                return false;
            }
            floor = k.0 + 1;
        }
        i += 1;
    }
    true
}

/// `o` as a Vec of its item, if it has one. Not `o.into_iter().collect()`:
/// Verus has no specification for `Option`'s iterator.
#[cfg_attr(verus_only, verus_spec(r =>
    ensures r@ == match o { Some(x) => seq![x], None => Seq::<T>::empty() },
))]
fn option_to_vec<T>(o: Option<T>) -> Vec<T> {
    match o {
        Some(x) => alloc::vec![x],
        None => Vec::new(),
    }
}

/// `M::PAIRED[i]`, behind a function: Verus cannot read trait constants.
#[cfg_attr(verus_only, verus_verify(external_body), verus::trusted)]
fn paired<M: Messages>(i: usize) -> Option<usize> {
    M::PAIRED.get(i).copied()
}

/// `M::NAMES[i]`, behind a function: Verus cannot read trait constants.
#[cfg_attr(verus_only, verus_verify(external_body), verus::trusted)]
fn message_name<M: Messages>(i: usize) -> &'static str {
    M::NAMES.get(i).copied().unwrap_or("<unknown>")
}

#[cfg(test)]
mod tests;
