//! A plugin's logic half: its wiring and the `Out` its handlers emit through.

use alloc::borrow::Cow;
use alloc::string::String;
use alloc::vec::Vec;
use core::any::TypeId;
use core::fmt::Debug;
#[cfg(verus_only)]
use vstd::prelude::*;

use core::marker::PhantomData;

use crate::cancel::{Answer, Cancel, Canceled, Cancellation};
use crate::envelope::{Envelope, PluginId, Reply, RequestId, Route};
use crate::lifecycle::HoldKey;
use crate::message::{Contains, Fact, Kind, Message, Messages, Outcome, Request};
use crate::ordering::OrderingLevel;
use crate::roster::{DeclaredInput, PluginLabel, Roster};

// The trusted roster vocabulary cannot depend on LogicDefinition under Verus.
impl Roster {
    /// Tests whether the plugin at `id` has exactly the logic type `L`.
    ///
    /// Returns false for an absent plugin or a different logic type.
    ///
    /// # Examples
    ///
    /// A type that does not implement [`LogicDefinition`] cannot be queried.
    ///
    /// ```compile_fail,E0277
    /// use ganzir::{PluginId, Roster};
    ///
    /// fn check(roster: &Roster, id: PluginId) {
    ///     roster.is_logic::<()>(id);
    /// }
    /// ```
    #[must_use]
    pub fn is_logic<L: LogicDefinition>(&self, id: PluginId) -> bool {
        self.has_logic_type(id, TypeId::of::<L>())
    }
}

/// The Message-independent half of a logic's declaration: its plugin name,
/// the Command type it gives its adapter, the Outcome type the adapter
/// reports, and the weakest ordering level it is correct under.
///
/// None of these depend on the application's message enum, so a plugin's
/// constructor can name its adapter as
/// [`AdapterFor<Self>`](crate::AdapterFor) without one. A pure logic, with
/// no adapter, writes `type Command = Infallible; type Outcome = Infallible;`.
///
/// [`name`](Self::name) has no default, so a logic that does not declare
/// one does not compile:
///
/// ```compile_fail,E0046
/// use core::convert::Infallible;
/// use ganzir::LogicDefinition;
/// pub struct Nameless;
/// impl LogicDefinition for Nameless {
///     type Command = Infallible;
///     type Outcome = Infallible;
/// }
/// ```
///
/// The roster compares every plugin's Rust type identity, so the logic type
/// must be `'static`. Own data needed by the logic or share ownership, for
/// example with an `Arc` where the target supports it. A logic that borrows
/// application data fails where it implements the trait.
///
/// ```compile_fail,E0478,E0803
/// use std::{borrow::Cow, convert::Infallible};
/// use ganzir::LogicDefinition;
///
/// struct BorrowingLogic<'a>(&'a str);
///
/// impl<'a> LogicDefinition for BorrowingLogic<'a> {
///     type Command = Infallible;
///     type Outcome = Infallible;
///     fn name() -> Cow<'static, str> { "borrowing-logic".into() }
/// }
/// ```
// design-basis:adapters-keyed-on-ecosystem, design-basis:plugin-preflight
pub trait LogicDefinition: Sized + 'static {
    /// Labels the plugin in config, logs and the kernel's reports.
    ///
    /// Choose a specific kebab-case name such as `timed-work`. The first-party
    /// config loader rejects two plugins claiming the same section. An application
    /// can give either plugin a different name with
    /// [`AppBuilder::add_plugin_as`](crate::AppBuilder::add_plugin_as) and use the same name
    /// when registering its section with the loader.
    ///
    /// The kernel accepts any string and allows duplicate names. It
    /// identifies plugins by position. Its reports and the
    /// [`Roster`](crate::Roster) a Witness receives use a
    /// [`PluginLabel`](crate::PluginLabel) with the position, name and type path.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::borrow::Cow;
    /// use std::convert::Infallible;
    /// use ganzir::LogicDefinition;
    ///
    /// struct TimedWork;
    ///
    /// impl LogicDefinition for TimedWork {
    ///     type Command = Infallible;
    ///     type Outcome = Infallible;
    ///
    ///     fn name() -> Cow<'static, str> {
    ///         "timed-work".into()
    ///     }
    /// }
    ///
    /// assert_eq!(TimedWork::name(), "timed-work");
    /// ```
    // design-basis:plugin-names, design-basis:admission
    fn name() -> Cow<'static, str>;

    /// Reports composition problems using this logic's configuration and the full roster.
    ///
    /// Preflight calls this for every plugin before any Message is delivered,
    /// including when wiring or another check finds a problem. `id` identifies
    /// this plugin's own entry. For the same configuration and composition,
    /// return the same findings regardless of plugin order. Use `id` to identify
    /// this plugin, without depending on its numeric position.
    ///
    /// Like [`Logic::wire`], this check is pure. It reads no external state and
    /// has no effects. Return one line per problem that points to the edit
    /// that fixes it. The report supplies the reporting plugin's
    /// label. An empty list means the plugin accepts the application and is the
    /// default for logic with no composition requirements.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::{borrow::Cow, convert::Infallible};
    /// use ganzir::{App, Kind, Logic, LogicDefinition, Out, PluginId, Roster, Wiring};
    /// # use ganzir::{Adapter, Contains, Ecosystem};
    /// # pub enum Here {}
    /// # impl Ecosystem for Here {
    /// #     type Cx<O> = ();
    /// #     type Hub<M> = ();
    /// #     type Instant = u64;
    /// #     type Duration = u64;
    /// #     fn after(at: u64, d: u64) -> u64 { at.saturating_add(d) }
    /// #     fn execute<A: Adapter<Ecosystem = Self>, M: Contains<A::Outcome> + Send + 'static>(_: &mut (), _: PluginId, _: &mut A, _: A::Command) {}
    /// # }
    /// # #[derive(Debug, Clone, PartialEq, Eq)]
    /// # struct Changed;
    /// # ganzir_macros::fact!(Changed);
    /// # ganzir_macros::messages! { enum Msg { Changed(Changed) } }
    ///
    /// struct Monitor;
    /// impl LogicDefinition for Monitor {
    ///     type Command = Infallible;
    ///     type Outcome = Infallible;
    ///     fn name() -> Cow<'static, str> { "monitor".into() }
    ///
    ///     fn check(&self, id: PluginId, roster: &Roster) -> Vec<String> {
    ///         let has_reader = roster.labels().any(|label| {
    ///             label.id != id && roster.inputs(label.id).any(|(_, kind)| kind == Kind::Fact)
    ///         });
    ///         if has_reader {
    ///             return Vec::new();
    ///         }
    ///         vec!["add a plugin that handles a Fact".into()]
    ///     }
    /// }
    /// # impl Logic<Msg> for Monitor {
    /// #     fn wire(_: &mut Wiring<Self, Msg>) {}
    /// # }
    /// # struct Reader;
    /// # impl LogicDefinition for Reader {
    /// #     type Command = Infallible;
    /// #     type Outcome = Infallible;
    /// #     fn name() -> Cow<'static, str> { "reader".into() }
    /// # }
    /// # impl Logic<Msg> for Reader {
    /// #     fn wire(w: &mut Wiring<Self, Msg>) {
    /// #         w.on(|_: &mut Self, _: &Changed, _: &mut Out<Msg, Self>| {});
    /// #     }
    /// # }
    ///
    /// let application = || App::<Here, Msg>::builder().add_plugin(Monitor);
    /// let report = application().build().expect_err("a Fact handler is missing");
    /// assert_eq!(report.to_string(), format!(
    ///     "Preflight found 1 problem(s):\n  - `#0 monitor ({})`: add a plugin that handles a Fact\n",
    ///     std::any::type_name::<Monitor>(),
    /// ));
    /// assert!(application().add_plugin(Reader).build().is_ok());
    /// ```
    // design-basis:plugin-preflight
    fn check(&self, _id: PluginId, _roster: &Roster) -> Vec<String> {
        Vec::new()
    }

    /// What this logic asks its adapter to do. `Debug` because Witnesses see
    /// every Command. `Infallible` for a pure logic.
    ///
    /// `'static`, so a Witness can learn its type through
    /// [`Witness::commanded`](crate::Witness::commanded)'s `Any` bound and
    /// record its fields. A Command owns its data: one that
    /// borrows does not compile where it is declared.
    // design-basis:witness-command-type
    type Command: Debug + 'static;
    /// What its adapter reports back, declared with
    /// `ganzir_macros::outcome!`. Its handler must be wired, or Preflight
    /// reports [`UnhandledOutcome`](crate::PreflightError::UnhandledOutcome).
    /// `Infallible` for a pure logic.
    type Outcome: Outcome;
    /// The weakest ordering level this logic is correct under. Leave the
    /// default, strict serializable, unless the logic is correct under a
    /// weaker one.
    const ORDERING: OrderingLevel = OrderingLevel::StrictSerializable;
}

/// A plugin's pure logic half: its state, and the handlers it wires for the
/// application's message enum `M`.
///
/// `M` is usually left generic behind a `ganzir_macros::uses!` bound so one
/// plugin crate serves any application. Everything else about the logic is in
/// its [`LogicDefinition`].
///
/// A handler is an ordinary method taking `&mut Out<M, Self>`. Its input
/// parameters say what it takes: `&T` for a Fact or its adapter's Outcome,
/// `&R, Reply<R>` for a Request, `Answer<'_, R>, RequestId<R>` for the one
/// terminal answer to a Request `R` it sent ([`Answer`]), and `Reply<R>`
/// alone for a provider's cancel handler, which runs at most once when the
/// requester cancels a Request it is working on. Wiring it in
/// [`wire`](Self::wire) is the plugin's only declaration: a plugin that
/// wires an `Answer` handler for `R` is taken to send `R`,
/// which is how Preflight knows who sends what. Sending a Request whose
/// Response the plugin does not handle stops the instance with
/// [`Miswired::UnhandledResponse`](crate::Miswired).
///
/// Keep handlers private and put `#![deny(dead_code)]` on the crate: a
/// handler left out of `wire` is then a compile error (see [`Wiring`]).
/// Unit-test handlers through the wiring with `ganzir-test`'s `deliver`, built
/// on [`Outside`].
///
/// # Examples
///
/// A plugin that loads a cache before the application runs, answers `Ping`s,
/// and flushes the cache before the instance exits. Each phase waits for
/// the adapter only because of the Hold: a Command alone does not wait for
/// its Outcome. Each Hold's key is kept in the logic's state, so releasing
/// one Hold can never end the other.
///
/// ```
/// use ganzir::{HoldKey, Logic, LogicDefinition, Out, Reply, Starting, Stopping, Wiring};
///
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// pub struct Ping;
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// pub struct Pong;
/// ganzir_macros::request!(Ping => Pong);
///
/// /// What the cache logic asks its adapter to do.
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// pub enum CacheCommand { Load, Flush }
/// /// What the cache adapter reports back.
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// pub enum CacheOutcome { Loaded, Flushed }
/// ganzir_macros::outcome!(CacheOutcome);
/// ganzir_macros::uses!(pub trait CacheMessages: Ping, Pong, CacheOutcome);
///
/// #[derive(Default)]
/// pub struct CacheLogic {
///     loading: Option<HoldKey>,
///     flushing: Option<HoldKey>,
/// }
/// impl LogicDefinition for CacheLogic {
///     type Command = CacheCommand;
///     type Outcome = CacheOutcome;
///     fn name() -> std::borrow::Cow<'static, str> {
///         "cache-logic".into()
///     }
/// }
/// impl<M: CacheMessages> Logic<M> for CacheLogic {
///     fn wire(w: &mut Wiring<Self, M>) {
///         w.on(Self::on_starting)
///             .on(Self::on_stopping)
///             .on(Self::on_ping)
///             .on(Self::on_outcome);
///     }
/// }
/// impl CacheLogic {
///     fn on_starting<M: CacheMessages>(&mut self, _: &Starting, out: &mut Out<M, Self>) {
///         // Running waits for `Loaded` because of this Hold.
///         self.loading = out.hold("load cache");
///         out.command(CacheCommand::Load);
///     }
///     fn on_stopping<M: CacheMessages>(&mut self, _: &Stopping, out: &mut Out<M, Self>) {
///         // Cleanup that must finish needs a Hold. Without it the instance
///         // can exit as soon as the adapter takes the Command.
///         self.flushing = out.hold("flush cache");
///         out.command(CacheCommand::Flush);
///     }
///     fn on_ping<M: CacheMessages>(&mut self, _: &Ping, reply: Reply<Ping>, out: &mut Out<M, Self>) {
///         out.respond(reply, Pong);
///     }
///     fn on_outcome<M: CacheMessages>(&mut self, o: &CacheOutcome, out: &mut Out<M, Self>) {
///         let key = match o {
///             CacheOutcome::Loaded => self.loading.take(),
///             CacheOutcome::Flushed => self.flushing.take(),
///         };
///         // Releasing a Hold that a phase change already cleared does nothing.
///         if let Some(key) = key {
///             out.release(key);
///         }
///     }
/// }
/// ```
///
/// A pure logic declares no Command or Outcome:
///
/// ```
/// use core::convert::Infallible;
/// use ganzir::{Logic, LogicDefinition, Out, Wiring};
///
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// pub struct Ping;
/// ganzir_macros::fact!(Ping);
/// ganzir_macros::uses!(pub trait PingReaderMessages: Ping);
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
///         w.on(Self::on_ping);
///     }
/// }
/// impl PingReader {
///     fn on_ping<M: PingReaderMessages>(&mut self, _: &Ping, _: &mut Out<M, Self>) {}
/// }
/// ```
// design-basis:request-lifecycle
pub trait Logic<M: Messages>: LogicDefinition {
    /// Lists the handlers with [`Wiring::on`].
    ///
    /// Called once by Preflight to read the list, and once per delivery to
    /// dispatch, so it must wire the same handlers every time and do nothing
    /// else.
    fn wire(w: &mut Wiring<'_, Self, M>);
}

/// What one plugin wired; collected for Preflight, routing and the driver's
/// checks.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(verus_only, verus::trusted)]
pub(crate) struct Decl {
    /// The plugin's name: its logic's [`LogicDefinition::name`], or the
    /// name [`AppBuilder::add_plugin_as`](crate::AppBuilder::add_plugin_as) gave it.
    pub(crate) name: Cow<'static, str>,
    /// Its logic's type path, which every [`PluginLabel`] carries beside
    /// the position and the name.
    pub(crate) type_path: &'static str,
    pub(crate) logic_type: TypeId,
    /// Types wired as Message inputs, including a Response for each answer handler.
    pub(crate) handled: Vec<DeclaredInput>,
    pub(crate) ordering: OrderingLevel,
    /// Message indices of `&T` inputs: Facts and Outcomes, and anything
    /// Preflight rejects as a `&T` input (Requests without their Reply,
    /// Responses without `Answer`, and the kernel's `Cancel` and
    /// `Cancellation`).
    pub(crate) inputs: Vec<usize>,
    /// Message indices of `&R, Reply<R>` inputs.
    pub(crate) requests: Vec<usize>,
    /// Message indices of the Responses its `Answer<'_, R>` handlers take
    /// (`R::Response`'s), so the Requests it sends.
    pub(crate) responses: Vec<usize>,
    /// The Request and Response indices each `Answer<'_, R>` handler's
    /// types pair, `R`'s and `R::Response`'s, which Preflight checks
    /// against [`Messages::PAIRED`](crate::Messages::PAIRED).
    pub(crate) pairs: Vec<(usize, usize)>,
    /// Message indices of the Requests whose cancel handler
    /// (`Reply<R>` alone) it wires.
    pub(crate) cancels: Vec<usize>,
    /// The Outcome type its logic declares, if it has an adapter.
    pub(crate) adapter_outcome: Option<usize>,
    /// Message indices of the Facts it declares, with
    /// [`Wiring::confirmation`], as confirmations it names in
    /// [`Out::send_then`].
    pub(crate) confirmations: Vec<usize>,
}

impl Decl {
    pub(crate) fn new(logic_type: TypeId) -> Self {
        Self {
            name: Cow::default(),
            type_path: "",
            logic_type,
            handled: Vec::new(),
            ordering: OrderingLevel::default(),
            inputs: Vec::new(),
            requests: Vec::new(),
            responses: Vec::new(),
            pairs: Vec::new(),
            cancels: Vec::new(),
            adapter_outcome: None,
            confirmations: Vec::new(),
        }
    }

    /// The label of this plugin, at position `id`: what every kernel report
    /// and the roster print for it.
    #[cfg_attr(verus_only, verus_verify)]
    pub(crate) fn label(&self, id: PluginId) -> PluginLabel {
        PluginLabel {
            id,
            name: self.name.clone(),
            type_path: self.type_path,
        }
    }
}

enum Mode<'a, L: LogicDefinition, M> {
    Declare(&'a mut Decl),
    Deliver {
        logic: &'a mut L,
        env: &'a Envelope<M>,
        out: &'a mut Out<M, L>,
        done: bool,
    },
}

/// The list of handlers a logic's [`Logic::wire`] builds.
///
/// The same list declares the plugin to Preflight and dispatches each
/// delivery, so the two cannot drift.
///
/// A handler left out of `wire` is dead code, so `#![deny(dead_code)]` (on
/// in every first-party logic crate) rejects it:
///
/// ```compile_fail
/// #![deny(dead_code)]
/// use core::convert::Infallible;
/// use ganzir::{Logic, LogicDefinition, Out, Wiring};
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// pub struct Ping;
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// pub struct Pong;
/// ganzir_macros::fact!(Ping, Pong);
/// ganzir_macros::uses!(pub trait Uses: Ping, Pong);
/// pub struct Forgetful;
/// impl LogicDefinition for Forgetful {
///     type Command = Infallible;
///     type Outcome = Infallible;
///     fn name() -> std::borrow::Cow<'static, str> {
///         "forgetful".into()
///     }
/// }
/// impl<M: Uses> Logic<M> for Forgetful {
///     fn wire(w: &mut Wiring<Self, M>) {
///         w.on(Self::on_ping);
///     }
/// }
/// impl Forgetful {
///     fn on_ping<M: Uses>(&mut self, _: &Ping, _: &mut Out<M, Self>) {}
///     fn on_pong<M: Uses>(&mut self, _: &Pong, _: &mut Out<M, Self>) {} // "method `on_pong` is never used"
/// }
/// fn main() {}
/// ```
///
/// The same crate with `.on(Self::on_pong)` added compiles:
///
/// ```
/// #![deny(dead_code)]
/// use core::convert::Infallible;
/// use ganzir::{Logic, LogicDefinition, Out, Wiring};
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// pub struct Ping;
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// pub struct Pong;
/// ganzir_macros::fact!(Ping, Pong);
/// ganzir_macros::uses!(pub trait Uses: Ping, Pong);
/// pub struct Forgetful;
/// impl LogicDefinition for Forgetful {
///     type Command = Infallible;
///     type Outcome = Infallible;
///     fn name() -> std::borrow::Cow<'static, str> {
///         "forgetful".into()
///     }
/// }
/// impl<M: Uses> Logic<M> for Forgetful {
///     fn wire(w: &mut Wiring<Self, M>) {
///         w.on(Self::on_ping).on(Self::on_pong);
///     }
/// }
/// impl Forgetful {
///     fn on_ping<M: Uses>(&mut self, _: &Ping, _: &mut Out<M, Self>) {}
///     fn on_pong<M: Uses>(&mut self, _: &Pong, _: &mut Out<M, Self>) {}
/// }
/// fn main() {}
/// ```
///
/// A handler whose outbox belongs to another logic cannot be wired, because
/// its Commands would go to the wrong adapter:
///
/// ```compile_fail,E0277
/// use core::convert::Infallible;
/// use ganzir::{Logic, LogicDefinition, Out, Starting, Wiring};
/// pub struct Mine;
/// impl LogicDefinition for Mine {
///     type Command = Infallible;
///     type Outcome = Infallible;
///     fn name() -> std::borrow::Cow<'static, str> {
///         "mine".into()
///     }
/// }
/// pub struct Theirs;
/// impl LogicDefinition for Theirs {
///     type Command = Infallible;
///     type Outcome = Infallible;
///     fn name() -> std::borrow::Cow<'static, str> {
///         "theirs".into()
///     }
/// }
/// ganzir_macros::messages! { pub enum Msg {} }
/// impl Logic<Msg> for Mine {
///     fn wire(w: &mut Wiring<Self, Msg>) {
///         w.on(Self::on_starting); // "this function cannot be wired as a handler"
///     }
/// }
/// impl Mine {
///     fn on_starting(&mut self, _: &Starting, _: &mut Out<Msg, Theirs>) {}
/// }
/// ```
pub struct Wiring<'a, L: LogicDefinition, M> {
    mode: Mode<'a, L, M>,
}

impl<'a, L: LogicDefinition, M: Messages> Wiring<'a, L, M> {
    pub(crate) fn declare(d: &'a mut Decl) -> Self {
        Self {
            mode: Mode::Declare(d),
        }
    }
    pub(crate) fn deliver(logic: &'a mut L, env: &'a Envelope<M>, out: &'a mut Out<M, L>) -> Self {
        Self {
            mode: Mode::Deliver {
                logic,
                env,
                out,
                done: false,
            },
        }
    }

    /// Wires a handler, such as `Self::on_time`, whose input parameter says
    /// what it takes.
    ///
    /// Wiring two handlers for one input is a Preflight error
    /// ([`PreflightError::WiredTwice`](crate::PreflightError::WiredTwice)).
    #[allow(
        clippy::needless_pass_by_value,
        reason = "Wiring accepts function items and closures directly"
    )]
    pub fn on<K, H: Handler<L, M, K>>(&mut self, handler: H) -> &mut Self {
        match &mut self.mode {
            Mode::Declare(d) => {
                match H::SHAPE {
                    SHAPE_REQUEST => d.requests.push(H::INPUT),
                    SHAPE_RESPONSE => d.responses.push(H::INPUT),
                    SHAPE_CANCEL => d.cancels.push(H::INPUT),
                    _ => d.inputs.push(H::INPUT),
                }
                // Preflight checks `PAIRED` against these pairs, and takes
                // every Response handler to send its Request; a handler
                // shape that registers a Response must record its pair.
                if let Some(pair) = H::PAIR {
                    d.pairs.push(pair);
                }
                if H::SHAPE != SHAPE_CANCEL {
                    d.handled.push(DeclaredInput {
                        type_id: TypeId::of::<H::Input>(),
                        name: H::Input::NAME,
                        kind: H::Input::KIND,
                    });
                }
            }
            Mode::Deliver {
                logic,
                env,
                out,
                done,
            } => {
                if !*done {
                    *done = handler.call(logic, env, out);
                }
            }
        }
        self
    }

    /// Declares that this logic names Fact `C` as the confirmation of a
    /// Fact it sends with [`Out::send_then`].
    ///
    /// The logic must also wire a `&C` handler, where the confirmation
    /// arrives, or Preflight reports
    /// [`PreflightError::UnhandledConfirmation`](crate::PreflightError::UnhandledConfirmation).
    /// Naming a confirmation the logic did not declare stops the instance
    /// with [`Miswired::UndeclaredConfirmation`](crate::Miswired::UndeclaredConfirmation)
    /// the first time it is sent.
    ///
    /// `C` may be any Fact except the kernel's
    /// [`ShutdownRequested`](crate::ShutdownRequested): a confirmation
    /// reaches only its sender, so it would never ask the instance to stop,
    /// and Preflight reports
    /// [`PreflightError::KernelConfirmation`](crate::PreflightError::KernelConfirmation).
    /// To stop once a sent Fact is delivered, name a Fact of the logic's own
    /// and send `ShutdownRequested` with [`Out::send`] from its handler.
    ///
    /// # Examples
    ///
    /// ```
    /// use core::convert::Infallible;
    /// use ganzir::{App, Logic, LogicDefinition, Out, Started, Wiring};
    /// # use ganzir::{Adapter, Contains, Ecosystem, PluginId};
    /// # pub enum AnyEco {}
    /// # impl Ecosystem for AnyEco {
    /// #     type Cx<O> = ();
    /// #     type Hub<M> = ();
    /// #     type Instant = u64; type Duration = u64;
    /// #     fn after(at: u64, d: u64) -> u64 { at.saturating_add(d) }
    /// #     fn execute<A: Adapter<Ecosystem = Self>, M: Contains<A::Outcome> + Send + 'static>(_: &mut (), _: PluginId, _: &mut A, _: A::Command) {}
    /// # }
    /// #[derive(Debug, Clone, PartialEq, Eq)]
    /// pub struct Quiet;
    /// #[derive(Debug, Clone, PartialEq, Eq)]
    /// pub struct AllQuiet;
    /// ganzir_macros::fact!(Quiet, AllQuiet);
    /// ganzir_macros::messages! { pub enum Msg { Quiet(Quiet), AllQuiet(AllQuiet) } }
    ///
    /// pub struct Asker;
    /// impl LogicDefinition for Asker {
    ///     type Command = Infallible;
    ///     type Outcome = Infallible;
    ///     fn name() -> std::borrow::Cow<'static, str> { "asker".into() }
    /// }
    /// impl Logic<Msg> for Asker {
    ///     fn wire(w: &mut Wiring<Self, Msg>) {
    ///         w.on(Self::on_started)
    ///             .on(Self::on_all_quiet)
    ///             .confirmation::<AllQuiet>();
    ///     }
    /// }
    /// impl Asker {
    ///     fn on_started(&mut self, _: &Started, out: &mut Out<Msg, Self>) {
    ///         // `AllQuiet` comes back to this plugin alone once every
    ///         // handler of `Quiet` has run and what they sent is delivered.
    ///         out.send_then(Quiet, AllQuiet);
    ///     }
    ///     fn on_all_quiet(&mut self, _: &AllQuiet, _: &mut Out<Msg, Self>) {}
    /// }
    /// assert!(App::<AnyEco, Msg>::builder().add_plugin(Asker).build().is_ok());
    ///
    /// // Declared without a handler, the confirmation would reach nobody.
    /// pub struct Deaf;
    /// impl LogicDefinition for Deaf {
    ///     type Command = Infallible;
    ///     type Outcome = Infallible;
    ///     fn name() -> std::borrow::Cow<'static, str> { "deaf".into() }
    /// }
    /// impl Logic<Msg> for Deaf {
    ///     fn wire(w: &mut Wiring<Self, Msg>) {
    ///         w.confirmation::<AllQuiet>();
    ///     }
    /// }
    /// let report = App::<AnyEco, Msg>::builder().add_plugin(Deaf).build().expect_err("no handler");
    /// assert!(report.to_string().contains("wires no `&AllQuiet` handler"));
    /// ```
    // design-basis:one-queue
    pub fn confirmation<C: Fact>(&mut self) -> &mut Self
    where
        M: Contains<C>,
    {
        if let Mode::Declare(d) = &mut self.mode {
            d.confirmations.push(<M as Contains<C>>::INDEX);
        }
        self
    }
}

const SHAPE_PLAIN: u8 = 0;
const SHAPE_REQUEST: u8 = 1;
const SHAPE_RESPONSE: u8 = 2;
const SHAPE_CANCEL: u8 = 3;

/// A function that can be wired as a handler, implemented for each of the
/// four handler shapes.
///
/// `fn(&mut L, &T, &mut Out<M, L>)` takes a Fact or an Outcome `T`;
/// `fn(&mut L, &R, Reply<R>, &mut Out<M, L>)` takes a Request `R`;
/// `fn(&mut L, Answer<'_, R>, RequestId<R>, &mut Out<M, L>)` takes the one
/// terminal answer to a Request `R` the plugin sent, its Response or a
/// [`Canceled`] ([`Answer`]); and `fn(&mut L, Reply<R>, &mut Out<M, L>)` is
/// a provider's cancel handler for `R`. `K` is inferred from the signature
/// and only keeps the shapes apart. Only the kernel implements it.
///
/// An `Answer` handler must accept every lifetime of the Response it
/// borrows, so write it as a method or a fully annotated closure; see
/// [`Answer`].
///
/// Sealed: its supertrait is private, so a downstream impl does not
/// compile, and every handler is one of the four shapes above. The error
/// is E0277, "the trait bound `Anything: ganzir::plugin::sealed::Sealed<L, M, ()>`
/// is not satisfied":
///
/// ```compile_fail,E0277
/// use ganzir::{Envelope, Handler, LogicDefinition, Out};
///
/// pub struct Anything;
/// impl<L: LogicDefinition, M> Handler<L, M, ()> for Anything { // E0277
///     const INPUT: usize = 0;
///     const SHAPE: u8 = 0;
///     fn call(&self, _: &mut L, _: &Envelope<M>, _: &mut Out<M, L>) -> bool {
///         false
///     }
/// }
/// ```
#[diagnostic::on_unimplemented(
    message = "this function cannot be wired as a handler",
    note = "a handler is `fn(&mut self, &T, &mut Out<M, Self>)` for a Fact or Outcome `T`, `fn(&mut self, &R, Reply<R>, &mut Out<M, Self>)` for a Request `R`, `fn(&mut self, Answer<'_, R>, RequestId<R>, &mut Out<M, Self>)` for the answer to a Request `R` it sent, or `fn(&mut self, Reply<R>, &mut Out<M, Self>)` to stop an `R` its requester canceled",
    note = "an `Answer<'_, R>` handler must accept any lifetime: write it as a method, or annotate every closure parameter"
)]
pub trait Handler<L: LogicDefinition, M, K>: sealed::Sealed<L, M, K> {
    #[doc(hidden)]
    type Input: Message;
    #[doc(hidden)]
    const INPUT: usize;
    #[doc(hidden)]
    const SHAPE: u8;
    /// The Request and Response indices the handler's types pair, if it
    /// answers a Request it sends.
    #[doc(hidden)]
    const PAIR: Option<(usize, usize)> = None;
    #[doc(hidden)]
    fn call(&self, logic: &mut L, env: &Envelope<M>, out: &mut Out<M, L>) -> bool;
}

impl<L, M, T, F> Handler<L, M, (T,)> for F
where
    L: LogicDefinition,
    M: Contains<T>,
    T: Message,
    F: Fn(&mut L, &T, &mut Out<M, L>),
{
    type Input = T;
    const INPUT: usize = <M as Contains<T>>::INDEX;
    const SHAPE: u8 = SHAPE_PLAIN;
    fn call(&self, logic: &mut L, env: &Envelope<M>, out: &mut Out<M, L>) -> bool {
        match env.msg.project() {
            Some(t) => {
                self(logic, t, out);
                true
            }
            None => false,
        }
    }
}

impl<L, M, R, F> Handler<L, M, (R, Reply<R>)> for F
where
    L: LogicDefinition,
    M: Contains<R>,
    R: Request,
    F: Fn(&mut L, &R, Reply<R>, &mut Out<M, L>),
{
    type Input = R;
    const INPUT: usize = <M as Contains<R>>::INDEX;
    const SHAPE: u8 = SHAPE_REQUEST;
    fn call(&self, logic: &mut L, env: &Envelope<M>, out: &mut Out<M, L>) -> bool {
        match (env.route, env.msg.project()) {
            (Route::Request { id, from }, Some(r)) => {
                self(logic, r, Reply::new(id, from), out);
                true
            }
            _ => false,
        }
    }
}

/// A requester's handler for the one terminal answer to its Request `R`:
/// `fn(&mut self, Answer<'_, R>, RequestId<R>, &mut Out<M, Self>)`.
///
/// It registers under `R::Response`'s index, so Preflight takes the plugin
/// to send `R`, and it takes both the Response and a
/// [`Cancellation`] of an `R`.
impl<L, M, R, F> Handler<L, M, (Answer<'static, R>, RequestId<R>)> for F
where
    L: LogicDefinition,
    M: Messages + Contains<R> + Contains<R::Response>,
    R: Request,
    F: for<'a> Fn(&mut L, Answer<'a, R>, RequestId<R>, &mut Out<M, L>),
{
    type Input = R::Response;
    const INPUT: usize = <M as Contains<R::Response>>::INDEX;
    const SHAPE: u8 = SHAPE_RESPONSE;
    const PAIR: Option<(usize, usize)> = Some((
        <M as Contains<R>>::INDEX,
        <M as Contains<R::Response>>::INDEX,
    ));
    fn call(&self, logic: &mut L, env: &Envelope<M>, out: &mut Out<M, L>) -> bool {
        let Route::Response { id, to } = env.route else {
            return false;
        };
        let answer = match (
            <M as Contains<R::Response>>::project(&env.msg),
            <M as Contains<Cancellation>>::project(&env.msg),
        ) {
            (Some(r), _) => Answer::Response(r),
            (None, Some(c)) if c.request == <M as Contains<R>>::INDEX => Answer::Canceled(c.how),
            _ => return false,
        };
        self(logic, answer, RequestId::new(id, to), out);
        true
    }
}

/// A provider's cancel handler: `fn(&mut self, Reply<R>, &mut Out<M, Self>)`,
/// run at most once per Request, and only while it is open.
impl<L, M, R, F> Handler<L, M, (Reply<R>,)> for F
where
    L: LogicDefinition,
    M: Messages + Contains<R>,
    R: Request,
    F: Fn(&mut L, Reply<R>, &mut Out<M, L>),
{
    type Input = R;
    const INPUT: usize = <M as Contains<R>>::INDEX;
    const SHAPE: u8 = SHAPE_CANCEL;
    fn call(&self, logic: &mut L, env: &Envelope<M>, out: &mut Out<M, L>) -> bool {
        match (env.route, <M as Contains<Cancel>>::project(&env.msg)) {
            (Route::Cancel { from, id }, Some(c)) if c.request == <M as Contains<R>>::INDEX => {
                self(logic, Reply::new(id, from), out);
                true
            }
            _ => false,
        }
    }
}

/// Seals [`Handler`]: implemented for exactly the four shapes it is, with
/// the same bounds, and private to the kernel.
mod sealed {
    use super::{
        Answer, Contains, LogicDefinition, Message, Messages, Out, Reply, Request, RequestId,
    };

    pub trait Sealed<L: LogicDefinition, M, K> {}

    impl<L, M, T, F> Sealed<L, M, (T,)> for F
    where
        L: LogicDefinition,
        M: Contains<T>,
        T: Message,
        F: Fn(&mut L, &T, &mut Out<M, L>),
    {
    }

    impl<L, M, R, F> Sealed<L, M, (R, Reply<R>)> for F
    where
        L: LogicDefinition,
        M: Contains<R>,
        R: Request,
        F: Fn(&mut L, &R, Reply<R>, &mut Out<M, L>),
    {
    }

    impl<L, M, R, F> Sealed<L, M, (Answer<'static, R>, RequestId<R>)> for F
    where
        L: LogicDefinition,
        M: Messages + Contains<R> + Contains<R::Response>,
        R: Request,
        F: for<'a> Fn(&mut L, Answer<'a, R>, RequestId<R>, &mut Out<M, L>),
    {
    }

    impl<L, M, R, F> Sealed<L, M, (Reply<R>,)> for F
    where
        L: LogicDefinition,
        M: Messages + Contains<R>,
        R: Request,
        F: Fn(&mut L, Reply<R>, &mut Out<M, L>),
    {
    }
}

/// What a handler emits, held until it returns so a handler is one atomic
/// step. The driver checks it against the plugin's wiring.
#[cfg_attr(verus_only, verus::trusted)]
pub(crate) enum Sent<M> {
    Fact(M),
    /// A Fact whose sender is told, with `then`, once it has been handled.
    /// `then` is boxed so this variant does not double the size of every
    /// outbox item.
    Confirmed {
        msg: M,
        then: alloc::boxed::Box<M>,
    },
    Request {
        id: u64,
        msg: M,
    },
    Response {
        id: u64,
        /// The requester the Reply names.
        from: PluginId,
        request: &'static str,
        msg: M,
    },
    /// The provider ended the Request `id` without a Response
    /// ([`Out::stopped`], [`Out::detached`]).
    Stopped {
        id: u64,
        /// The requester the Reply names.
        from: PluginId,
        /// The Request's message index.
        index: usize,
        request: &'static str,
        how: Canceled,
    },
    /// The requester withdrew its Request `id` ([`Out::cancel`]).
    Cancel {
        id: u64,
        /// The requester the `RequestId` names.
        from: PluginId,
        /// The Request's message index.
        index: usize,
        request: &'static str,
    },
}

/// A Hold placed or released by a handler, in the order it did so.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(verus_only, verus::trusted)]
pub(crate) enum HoldOp {
    Place(HoldKey, &'static str),
    Release(HoldKey),
}

/// A handler's outbox: Facts, Requests, Responses, Commands for its own
/// adapter (`L::Command`), and Holds.
///
/// Nothing in it takes effect until the handler returns, so a handler is
/// one atomic step. The driver then checks it against the plugin's wiring:
/// if anything in it is [`Miswired`](crate::Miswired), the instance stops
/// and none of it is delivered or commanded.
pub struct Out<M, L: LogicDefinition> {
    pub(crate) sent: Vec<Sent<M>>,
    pub(crate) commands: Vec<L::Command>,
    pub(crate) holds: Vec<HoldOp>,
    /// Whether the phase is Starting or Stopping, so a Hold means something.
    gated: bool,
    /// The key the next Hold gets: this plugin's count of Holds so far.
    pub(crate) next_hold: u64,
    /// The id the next Request sent gets.
    pub(crate) next_request: u64,
    pub(crate) view: View,
}

/// What one plugin's handlers see of the driver at the start of a
/// delivery: who they are, and the next Request id.
///
/// It holds no list of the plugin's open Requests: a requester keeps its
/// own, such as `ganzir-requests`'s `SentRequests`.
// design-basis:admission
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(verus_only, verus::trusted)]
pub(crate) struct View {
    /// The plugin being delivered to.
    pub(crate) me: PluginId,
    pub(crate) next_request: u64,
}

/// The plugin an [`Outside`] delivers as: a position no application can have,
/// so a `RequestId` minted outside a driver never names a real requester,
/// and canceling with one is always
/// [`Miswired::NotItsCancel`](crate::Miswired::NotItsCancel).
const OUTSIDE: PluginId = PluginId(usize::MAX);

// Delivering outside any application, with no ids minted yet: what a test
// starts from.
impl Default for View {
    fn default() -> Self {
        Self {
            me: OUTSIDE,
            next_request: 0,
        }
    }
}

impl<M: Messages, L: LogicDefinition> Out<M, L> {
    /// An empty outbox for one delivery. `next_hold` is the plugin's count
    /// of Holds placed so far in this instance; `view` says who the plugin
    /// is and the id its next Request gets.
    pub(crate) fn new(gated: bool, next_hold: u64, view: View) -> Self {
        Self {
            sent: Vec::new(),
            commands: Vec::new(),
            holds: Vec::new(),
            gated,
            next_hold,
            next_request: view.next_request,
            view,
        }
    }
    /// Everything sent so far, in order: Facts, Requests and Responses. For
    /// tests; the driver reads the outbox itself.
    pub fn sent(&self) -> impl Iterator<Item = &M> {
        self.sent.iter().filter_map(|s| match s {
            Sent::Fact(m)
            | Sent::Confirmed { msg: m, .. }
            | Sent::Request { msg: m, .. }
            | Sent::Response { msg: m, .. } => Some(m),
            Sent::Stopped { .. } | Sent::Cancel { .. } => None,
        })
    }
    /// The Facts sent with [`send_then`](Self::send_then) so far, in
    /// order, each with the confirmation it named. For tests.
    pub fn confirmations(&self) -> impl Iterator<Item = (&M, &M)> {
        self.sent.iter().filter_map(|s| match s {
            Sent::Confirmed { msg, then } => Some((msg, &**then)),
            _ => None,
        })
    }
    /// The Requests of type `R` canceled so far, in order. For tests.
    pub fn cancels<R: Request>(&self) -> impl Iterator<Item = RequestId<R>> + '_
    where
        M: Contains<R>,
    {
        self.sent.iter().filter_map(|s| match *s {
            Sent::Cancel {
                id, from, index, ..
            } if index == <M as Contains<R>>::INDEX => Some(RequestId::new(id, from)),
            _ => None,
        })
    }
    /// The Requests of type `R` ended without a Response so far, in order,
    /// each with how: [`Canceled::Stopped`] for
    /// [`stopped`](Self::stopped) and [`Canceled::Detached`] for
    /// [`detached`](Self::detached). For tests.
    pub fn stops<R: Request>(&self) -> impl Iterator<Item = (Reply<R>, Canceled)> + '_
    where
        M: Contains<R>,
    {
        self.sent.iter().filter_map(|s| match *s {
            Sent::Stopped {
                id,
                from,
                index,
                how,
                ..
            } if index == <M as Contains<R>>::INDEX => Some((Reply::new(id, from), how)),
            _ => None,
        })
    }
    /// The Commands given so far, in order. For tests.
    #[must_use]
    pub fn commands(&self) -> &[L::Command] {
        &self.commands
    }
    /// The Holds placed so far, with their labels, in order. For tests.
    pub fn placed(&self) -> impl Iterator<Item = (HoldKey, &'static str)> {
        self.holds.iter().filter_map(|h| match *h {
            HoldOp::Place(k, label) => Some((k, label)),
            HoldOp::Release(_) => None,
        })
    }
    /// The keys released so far, in order. For tests.
    pub fn released(&self) -> impl Iterator<Item = HoldKey> {
        self.holds.iter().filter_map(|h| match *h {
            HoldOp::Release(k) => Some(k),
            HoldOp::Place(..) => None,
        })
    }
    /// Emits a Fact, delivered to every plugin that wires a handler for it.
    pub fn send<F: Fact>(&mut self, f: F)
    where
        M: Contains<F>,
    {
        self.sent.push(Sent::Fact(M::inject(f)));
    }
    /// Emits a Fact like [`send`](Self::send), and names `then`, a
    /// confirmation the driver delivers to this plugin alone once the Fact
    /// has been handled.
    ///
    /// The confirmation arrives after every plugin that handles `f` has run
    /// its handler for it, and after every Message the driver enqueued while
    /// taking in what those handlers emitted for it has been delivered: what
    /// they sent, and the automatic [`Detached`](crate::Canceled::Detached)
    /// answer to a Cancel they sent for a Request whose provider wires no
    /// cancel handler. A Message is delivered when the driver
    /// has taken it off its flow and every handler it reaches has run: none,
    /// for a Fact nobody handles or an answer on
    /// [`Route::Late`](crate::Route::Late). In particular:
    ///
    /// - A handler that sends nothing adds nothing to wait for.
    /// - A Request a handler sent is delivered when its provider's handler
    ///   has run. Its Response is not waited for.
    /// - Only what the driver enqueued while taking in the handlers'
    ///   emissions counts, not what those Messages cause in turn when
    ///   delivered, and not a Command or the Outcome its adapter later
    ///   reports. A
    ///   handler with work still to do says so in a Message it sends while
    ///   handling `f`.
    /// - A Fact nobody handles is confirmed once the Fact itself is
    ///   delivered.
    /// - Handlers run, and the confirmation arrives, in every phase,
    ///   Stopping included. An instance that exits first never delivers it.
    ///
    /// The confirmation travels on this plugin's own flow, as
    /// [`Route::Confirmation`](crate::Route::Confirmation), and reaches
    /// only this plugin's `&C` handler, even when other plugins handle `C`.
    /// Declare `C` in [`Logic::wire`] with [`Wiring::confirmation`]; a
    /// confirmation the logic did not declare stops the instance with
    /// [`Miswired::UndeclaredConfirmation`](crate::Miswired::UndeclaredConfirmation).
    /// The kernel's [`ShutdownRequested`](crate::ShutdownRequested) cannot
    /// be a confirmation (Preflight reports
    /// [`PreflightError::KernelConfirmation`](crate::PreflightError::KernelConfirmation)).
    ///
    /// [`Wiring::confirmation`]'s example sends one.
    // design-basis:one-queue, design-basis:flows-served-in-turn
    pub fn send_then<F: Fact, C: Fact>(&mut self, f: F, then: C)
    where
        M: Contains<F> + Contains<C>,
    {
        self.sent.push(Sent::Confirmed {
            msg: <M as Contains<F>>::inject(f),
            then: alloc::boxed::Box::new(<M as Contains<C>>::inject(then)),
        });
    }
    /// Sends a Request to its one handler, and returns the [`RequestId`]
    /// its Response will come back with, only to this plugin.
    ///
    /// The plugin must wire an [`Answer<'_, R>`](Answer) handler, or the
    /// instance stops with [`Miswired::UnhandledResponse`](crate::Miswired).
    /// That handler gets the Request's one terminal answer: its Response, or
    /// a [`Canceled`] if it was canceled or stopped during Stopping.
    #[must_use = "keep the RequestId to match the answer or cancel it; `let _ =` if the answer alone will do"]
    pub fn request<R: Request>(&mut self, r: R) -> RequestId<R>
    where
        M: Contains<R>,
    {
        let id = self.next_request;
        self.next_request = id.wrapping_add(1);
        self.sent.push(Sent::Request {
            id,
            msg: M::inject(r),
        });
        RequestId::new(id, self.view.me)
    }
    /// Answers the Request `reply` came with, sending `resp` back to its
    /// requester.
    ///
    /// Answering a Request twice, or one delivered to another plugin, stops
    /// the instance with [`Miswired`](crate::Miswired), as does answering
    /// with a Reply the driver did not give for that Request, such as one an
    /// [`Outside`] minted ([`Miswired::ForeignReply`](crate::Miswired::ForeignReply)).
    ///
    /// The kernel keeps no list of the Requests a provider has not yet
    /// answered: a provider that must answer them later, or all at once on
    /// [`Stopping`](crate::Stopping), keeps its own, such as
    /// `ganzir_requests::OpenRequests`, and answers through it.
    pub fn respond<R: Request>(&mut self, reply: Reply<R>, resp: R::Response)
    where
        M: Contains<R::Response>,
    {
        let id = reply.id();
        self.sent.push(Sent::Response {
            id: id.as_u64(),
            from: id.from(),
            request: R::NAME,
            msg: M::inject(resp),
        });
    }
    /// Withdraws the Request `id` this plugin sent.
    ///
    /// It gets no answer of its own: the Request's one terminal answer, to
    /// its [`Answer`] handler, is its Response or a [`Canceled`], decided
    /// by which of the Response and the Cancel the driver absorbs first.
    /// If the provider wires a cancel handler, that handler runs at most
    /// once and decides; if it does not, the answer is
    /// [`Canceled::Detached`] at once.
    ///
    /// It is idempotent: canceling a Request that has ended, or one already
    /// canceled, does nothing, though every Cancel is an Envelope on
    /// [`Route::Cancel`] that Witnesses see. Canceling one another plugin
    /// sent stops the instance with
    /// [`Miswired::NotItsCancel`](crate::Miswired::NotItsCancel).
    pub fn cancel<R: Request>(&mut self, id: RequestId<R>)
    where
        M: Contains<R>,
    {
        self.sent.push(Sent::Cancel {
            id: id.as_u64(),
            from: id.from(),
            index: <M as Contains<R>>::INDEX,
            request: R::NAME,
        });
    }
    /// Ends the Request `reply` came with without a Response: its work
    /// stopped before it finished, and this provider confirms it. Its
    /// requester gets [`Canceled::Stopped`] in place of a Response.
    ///
    /// Valid in two cases:
    ///
    /// - once this plugin's cancel handler has run for the Request;
    /// - during [`Stopping`](crate::Stopping), with no Cancel, for a
    ///   provider that cleans up its work on Stopping and reports each
    ///   Request once its cleanup is confirmed. Keep Stopping open for that
    ///   cleanup with a [`hold`](Self::hold), which is a separate call: the
    ///   Hold answers the Lifecycle, and `stopped` answers one requester.
    ///
    /// Anywhere else the instance stops with
    /// [`Miswired::NotCanceled`](crate::Miswired::NotCanceled): outside
    /// Stopping, a provider giving up on work its requester never withdrew
    /// is reporting a failure, which belongs in the protocol's own Response.
    /// A provider that cannot confirm its cleanup answers with that Response
    /// too.
    ///
    /// If the driver already answered the requester
    /// [`Canceled::Detached`], because this plugin has no cancel handler,
    /// the stop goes to nobody, on [`Route::Late`], and is always valid.
    /// After it, answering again is
    /// [`Miswired::AnsweredTwice`](crate::Miswired::AnsweredTwice).
    // design-basis:request-lifecycle#one-terminal-answer
    pub fn stopped<R: Request>(&mut self, reply: Reply<R>)
    where
        M: Contains<R>,
    {
        self.end(reply, Canceled::Stopped);
    }
    /// Ends the canceled Request `reply` came with without stopping its
    /// work: its requester gets [`Canceled::Detached`]. For a provider that
    /// forwarded the Cancel downstream and heard `Detached` back.
    ///
    /// Valid only once this plugin's cancel handler has run for the
    /// Request, during Stopping too; otherwise the instance stops with
    /// [`Miswired::NotCanceled`](crate::Miswired::NotCanceled). After it,
    /// answering again is
    /// [`Miswired::AnsweredTwice`](crate::Miswired::AnsweredTwice).
    pub fn detached<R: Request>(&mut self, reply: Reply<R>)
    where
        M: Contains<R>,
    {
        self.end(reply, Canceled::Detached);
    }
    fn end<R: Request>(&mut self, reply: Reply<R>, how: Canceled)
    where
        M: Contains<R>,
    {
        let id = reply.id();
        self.sent.push(Sent::Stopped {
            id: id.as_u64(),
            from: id.from(),
            index: <M as Contains<R>>::INDEX,
            request: R::NAME,
            how,
        });
    }
    /// Gives this plugin's own adapter a Command.
    ///
    /// The runtime runs it at some point after the handler returns. Until
    /// the adapter takes it, it delays only the gated boundaries, Starting →
    /// Running and Stopping → exit, so no phase change discards it. It does
    /// not wait for its Outcome: to keep a phase open until the adapter
    /// reports back, place a Hold with [`hold`](Self::hold).
    ///
    /// A Command of another logic's type does not compile:
    ///
    /// ```compile_fail,E0308
    /// use core::convert::Infallible;
    /// use ganzir::{Logic, LogicDefinition, Out, Starting, Wiring};
    /// #[derive(Debug)]
    /// pub enum TimeCommand { ReadClock }
    /// #[derive(Debug)]
    /// pub enum SignalCommand { Listen }
    /// #[derive(Debug, Clone, PartialEq, Eq)]
    /// pub struct TimeOutcome;
    /// ganzir_macros::outcome!(TimeOutcome);
    /// ganzir_macros::messages! { pub enum Msg { TimeOutcome(TimeOutcome) } }
    /// pub struct TimeLogic;
    /// impl LogicDefinition for TimeLogic {
    ///     type Command = TimeCommand;
    ///     type Outcome = TimeOutcome;
    ///     fn name() -> std::borrow::Cow<'static, str> {
    ///         "time".into()
    ///     }
    /// }
    /// impl Logic<Msg> for TimeLogic {
    ///     fn wire(w: &mut Wiring<Self, Msg>) {
    ///         w.on(Self::on_starting).on(Self::on_outcome);
    ///     }
    /// }
    /// impl TimeLogic {
    ///     fn on_starting(&mut self, _: &Starting, out: &mut Out<Msg, Self>) {
    ///         out.command(SignalCommand::Listen); // expected `TimeCommand`
    ///     }
    ///     fn on_outcome(&mut self, _: &TimeOutcome, _: &mut Out<Msg, Self>) {}
    /// }
    /// ```
    pub fn command(&mut self, c: L::Command) {
        self.commands.push(c);
    }
    /// Keeps the current phase, Starting or Stopping, open until the
    /// returned key is released or the phase's deadline passes.
    ///
    /// Place one for setup the application must wait for, and for cleanup that
    /// must finish before the instance exits: a [`command`](Self::command)
    /// alone does not wait for its Outcome. `label` says what the Hold waits
    /// for, and names it if the deadline passes
    /// ([`OutstandingHold`](crate::OutstandingHold)).
    ///
    /// The kernel issues the key. Keep it in the logic's state and pass it to
    /// [`release`](Self::release). Keys count up per plugin and are never
    /// reused within an instance, so a late Outcome from an earlier phase
    /// can never release a later Hold.
    ///
    /// Returns `None`, placing nothing, in any phase but Starting and
    /// Stopping. Entering a new phase clears every Hold, so a Hold placed
    /// while Starting never delays Stopping.
    #[must_use = "a Hold whose key is dropped can never be released, so it lasts until the deadline"]
    pub fn hold(&mut self, label: &'static str) -> Option<HoldKey> {
        if !self.gated {
            return None;
        }
        let key = HoldKey(self.next_hold);
        self.next_hold = self.next_hold.checked_add(1)?;
        self.holds.push(HoldOp::Place(key, label));
        Some(key)
    }
    /// Releases the Hold this plugin placed under `key`.
    ///
    /// Does nothing if the Hold is gone: already released, cleared by a
    /// phase change, or never this plugin's.
    pub fn release(&mut self, key: HoldKey) {
        self.holds.push(HoldOp::Release(key));
    }
}

/// Delivers Messages to a logic outside any application, as a plugin no application
/// has, so a test can run its handlers while they stay private.
///
/// This is the kernel's privileged half of a test kit, such as
/// `ganzir-test`'s `Seed` and `deliver`. Only the kernel builds an [`Out`]
/// and mints [`RequestId`]s and [`Reply`]s, so a test kit cannot
/// deliver without it. Everything an `Outside` mints names that plugin no
/// application has, so it never reaches a real driver: canceling with one of its
/// ids is [`Miswired::NotItsCancel`](crate::Miswired::NotItsCancel), and
/// answering with one of its Replies is
/// [`Miswired::ForeignReply`](crate::Miswired::ForeignReply).
///
/// It mints ids counting up from 0 across deliveries, as the driver would,
/// so each Request the logic sends, and each Request delivered to it, gets a
/// fresh id. Like the driver, it keeps no list of the logic's open Requests:
/// a requester keeps its own, such as `ganzir-requests`'s `SentRequests`. Hold
/// keys also count up across deliveries. No other driver check runs: a
/// [`Miswired`](crate::Miswired) emission comes back in the `Out` like any
/// other.
///
/// # Examples
///
/// ```
/// use core::convert::Infallible;
/// use ganzir::{Logic, LogicDefinition, Out, Outside, Started, Starting, Wiring};
///
/// ganzir_macros::messages! { pub enum Msg {} }
///
/// /// Holds on every Lifecycle Message it is given.
/// pub struct Holder;
/// impl LogicDefinition for Holder {
///     type Command = Infallible;
///     type Outcome = Infallible;
///     fn name() -> std::borrow::Cow<'static, str> {
///         "holder".into()
///     }
/// }
/// impl Logic<Msg> for Holder {
///     fn wire(w: &mut Wiring<Self, Msg>) {
///         w.on(|_: &mut Self, _: &Starting, out: &mut Out<Msg, Self>| {
///             let _ = out.hold("setup");
///         })
///         .on(|_: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
///             let _ = out.hold("too late");
///         });
///     }
/// }
///
/// let mut outside = Outside::<Msg>::new();
/// // Starting is gated, so the Hold is placed.
/// let out = outside.deliver(&mut Holder, Msg::Starting(Starting), None, true).expect("wired");
/// assert_eq!(out.placed().count(), 1);
/// // Started is not, as under a real driver.
/// let out = outside.deliver(&mut Holder, Msg::Started(Started), None, false).expect("wired");
/// assert_eq!(out.placed().count(), 0);
/// ```
// design-basis:request-lifecycle#request-correlation
pub struct Outside<M> {
    view: View,
    next_hold: u64,
    _m: PhantomData<fn() -> M>,
}

impl<M: Messages> Outside<M> {
    /// Ids and Hold keys starting at 0.
    #[must_use]
    pub fn new() -> Self {
        Self {
            view: View::default(),
            next_hold: 0,
            _m: PhantomData,
        }
    }
    fn mint(&mut self) -> u64 {
        let id = self.view.next_request;
        self.view.next_request = id.wrapping_add(1);
        id
    }
    /// Mints the id of an `R` as if the logic had sent it in an earlier
    /// delivery and it were still unanswered, for a test to answer or
    /// cancel. A logic that keeps a table of its Requests, such as
    /// `ganzir-requests`'s `SentRequests`, learns of it only if the test puts
    /// it there.
    pub fn pending<R: Request>(&mut self) -> RequestId<R>
    where
        M: Contains<R>,
    {
        RequestId::new(self.mint(), OUTSIDE)
    }
    /// Delivers `msg` to `logic` through its wiring, and returns what the
    /// handler emitted, or `None` if no wired handler takes it.
    ///
    /// A Request arrives with a [`Reply`] under a fresh id, and an Outcome
    /// as if from the logic's own adapter. A Response, or a
    /// [`Cancellation`], arrives on [`Route::Response`] with the id in
    /// `answering`, so an [`Answer`] handler takes it; with `None`, it
    /// arrives with id 0. A
    /// [`Cancel`] arrives on [`Route::Cancel`] for the Request `answering`,
    /// so the logic's cancel handler takes it, with a [`Reply`] for that id.
    /// Other kinds ignore `answering`.
    ///
    /// `answering` is normally the [`as_u64`](RequestId::as_u64) of a
    /// [`RequestId`] this `Outside` minted: one [`pending`](Self::pending)
    /// returned, or one the logic got from [`Out::request`] in an earlier
    /// delivery. Any other number is delivered all the same, as that
    /// number's `RequestId`: the `Outside` keeps no table to check it
    /// against.
    ///
    /// `gated` says whether the delivery is in a gated phase, Starting or
    /// Stopping, so that [`Out::hold`] places a Hold; otherwise `hold`
    /// returns `None`, as under a real driver. Which deliveries are gated is
    /// the caller's choice.
    pub fn deliver<L: Logic<M>>(
        &mut self,
        logic: &mut L,
        msg: M,
        answering: Option<u64>,
        gated: bool,
    ) -> Option<Handled<M, L>> {
        let cancel = <M as Contains<Cancel>>::project(&msg).is_some();
        let cancellation = <M as Contains<Cancellation>>::project(&msg).is_some();
        // A terminal answer, a Response or a Cancellation, to the Request
        // `answering`.
        let answer = Route::Response {
            to: OUTSIDE,
            id: answering.unwrap_or(0),
        };
        let route = match M::KINDS.get(msg.index()) {
            // The kernel's cancel Messages, as the driver routes them: a
            // Cancel of, or an answer to, the Request `answering`.
            _ if cancel => Route::Cancel {
                from: OUTSIDE,
                id: answering.unwrap_or(0),
            },
            _ if cancellation => answer,
            Some(Kind::Request) => {
                let id = self.mint();
                Route::Request { from: OUTSIDE, id }
            }
            Some(Kind::Response) => answer,
            Some(Kind::Outcome) => Route::Outcome { to: OUTSIDE },
            _ => Route::Fact {
                from: Some(OUTSIDE),
            },
        };
        let env = Envelope {
            seq: 0,
            cause: None,
            route,
            msg,
        };
        let mut out = Out::new(gated, self.next_hold, self.view.clone());
        let mut w = Wiring::deliver(logic, &env, &mut out);
        L::wire(&mut w);
        let handled = matches!(w.mode, Mode::Deliver { done: true, .. });
        self.view.next_request = out.next_request;
        self.next_hold = out.next_hold;
        handled.then_some(Handled(out))
    }
}

/// What a handler emitted in one [`Outside::deliver`], to read in a test:
/// it derefs to the [`Out`], so every reader (`sent`, `commands`, `placed`,
/// `released`, `cancels`, `stops`) works on it.
///
/// It gives only `&Out`, never an owned one, so safe code has no second
/// outbox to swap for the one a handler is given: the Hold keys and
/// counters a driver receives are the ones that handler's own `Out` minted.
///
/// ```compile_fail,E0507
/// use ganzir::{Handled, LogicDefinition, Out};
/// fn take<M, L: LogicDefinition>(h: Handled<M, L>) -> Out<M, L> {
///     *h // no owned `Out` comes out of a `Handled`
/// }
/// ```
pub struct Handled<M, L: LogicDefinition>(Out<M, L>);

impl<M, L: LogicDefinition> core::ops::Deref for Handled<M, L> {
    type Target = Out<M, L>;

    fn deref(&self) -> &Out<M, L> {
        &self.0
    }
}

impl<M: Messages> Default for Outside<M> {
    fn default() -> Self {
        Self::new()
    }
}
