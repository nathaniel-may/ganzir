//! `AppBuilder`, an application under construction, and `App`, a checked one.

use alloc::borrow::Cow;
use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;
use core::any::{TypeId, type_name};
use core::convert::Infallible;
use core::fmt::{self, Debug};
use core::marker::PhantomData;

use crate::adapter::{AdapterFor, Ecosystem, Executes};
use crate::driver::{Driver, Witness};
use crate::envelope::{Envelope, PluginId};
use crate::message::{Contains, Messages};
use crate::ordering::OrderingLevel;
use crate::plugin::{Decl, HoldOp, Logic, LogicDefinition, Out, Sent, View, Wiring};
use crate::preflight::{PreflightError, PreflightReport, Routes, preflight};
use crate::roster::{PluginLabel, Roster};

/// An application under construction: its Ecosystem `E`, message enum `M`, and
/// plugin list `P`.
///
/// [`App::builder`] starts one. Add plugins with
/// [`add_plugin`](Self::add_plugin), then call [`build`](Self::build), which
/// checks how they fit together and gives the [`App`] a runtime for `E` runs.
///
/// To run one application in several Ecosystems, write it as a function
/// generic over `E` and over each adapter,
/// `application<E, T, S>(time: T, signal: S) -> AppBuilder<E, Msg, impl Plugins<E, Msg>>`,
/// with bounds such as `T: AdapterFor<TimeLogic, Ecosystem = E>`.
///
/// # Examples
///
/// A function that shares setup between tests returns an `AppBuilder`, so a
/// test can add a plugin of its own before it calls `build`:
///
/// ```
/// # use std::borrow::Cow;
/// # use core::convert::Infallible;
/// # use ganzir::{Adapter, Contains, Ecosystem, PluginId};
/// # pub enum AnyEco {}
/// # impl Ecosystem for AnyEco {
/// #     type Cx<O> = ();
/// #     type Hub<M> = ();
/// #     type Instant = u64; type Duration = u64;
/// #     fn after(at: u64, d: u64) -> u64 { at.saturating_add(d) }
/// # }
/// # impl<M: 'static> ganzir::Executes<M> for AnyEco {
/// #     fn execute<A: Adapter<Ecosystem = Self>>(_: &mut (), _: PluginId, _: &mut A, _: A::Command) where M: Contains<A::Outcome> {}
/// # }
/// # use ganzir::{Logic, LogicDefinition, Wiring};
/// # ganzir_macros::messages! { pub enum Msg {} }
/// # pub struct Backup;
/// # impl LogicDefinition for Backup {
/// #     type Command = Infallible;
/// #     type Outcome = Infallible;
/// #     fn name() -> Cow<'static, str> { "backup".into() }
/// # }
/// # impl Logic<Msg> for Backup { fn wire(_: &mut Wiring<Self, Msg>) {} }
/// # pub struct Probe;
/// # impl LogicDefinition for Probe {
/// #     type Command = Infallible;
/// #     type Outcome = Infallible;
/// #     fn name() -> Cow<'static, str> { "probe".into() }
/// # }
/// # impl Logic<Msg> for Probe { fn wire(_: &mut Wiring<Self, Msg>) {} }
/// use ganzir::{App, AppBuilder, Plugins, PreflightReport};
///
/// fn application() -> AppBuilder<AnyEco, Msg, impl Plugins<AnyEco, Msg>> {
///     App::builder().add_plugin(Backup)
/// }
///
/// # /*
/// #[test]
/// # */
/// fn the_application_fits_together() -> Result<(), PreflightReport> {
///     let _ = application().build()?;
///     Ok(())
/// }
///
/// # /*
/// #[test]
/// # */
/// fn it_fits_together_with_a_probe() -> Result<(), PreflightReport> {
///     let app = application().add_plugin(Probe).build()?;
///     // Run `app` in simulation here.
/// #   let _ = app;
///     Ok(())
/// }
/// # the_application_fits_together()?;
/// # it_fits_together_with_a_probe()?;
/// # Ok::<(), PreflightReport>(())
/// ```
///
/// Any test that runs the application in simulation shows that it fits
/// together too, since a runtime takes only an [`App`].
#[must_use = "an `AppBuilder` runs nothing: call `build()` to get the `App` a runtime takes"]
pub struct AppBuilder<E, M, P = Nil> {
    plugins: P,
    ordering: OrderingLevel,
    _p: PhantomData<fn() -> (E, M)>,
}

/// A checked application, ready for a runtime: its Ecosystem `E`, message
/// enum `M`, and plugin list `P`.
///
/// Only [`AppBuilder::build`] makes one, and only when Preflight passes, so a
/// runtime that takes an `App` can't meet one whose plugins don't fit
/// together. Nothing can be added to it.
///
/// Its [`Debug`] lists its plugins and its ordering level.
///
/// # Examples
///
/// Add every plugin before [`build`](AppBuilder::build). An `App` has no
/// `add_plugin`:
///
/// ```compile_fail,E0599
/// # use std::borrow::Cow;
/// # use core::convert::Infallible;
/// # use ganzir::{Adapter, App, Contains, Ecosystem, Logic, LogicDefinition, PluginId, Wiring};
/// # pub enum AnyEco {}
/// # impl Ecosystem for AnyEco {
/// #     type Cx<O> = ();
/// #     type Hub<M> = ();
/// #     type Instant = u64; type Duration = u64;
/// #     fn after(at: u64, d: u64) -> u64 { at.saturating_add(d) }
/// # }
/// # impl<M: 'static> ganzir::Executes<M> for AnyEco {
/// #     fn execute<A: Adapter<Ecosystem = Self>>(_: &mut (), _: PluginId, _: &mut A, _: A::Command) where M: Contains<A::Outcome> {}
/// # }
/// # ganzir_macros::messages! { pub enum Msg {} }
/// # pub struct Quiet;
/// # impl LogicDefinition for Quiet {
/// #     type Command = Infallible;
/// #     type Outcome = Infallible;
/// #     fn name() -> Cow<'static, str> { "quiet".into() }
/// # }
/// # impl Logic<Msg> for Quiet { fn wire(_: &mut Wiring<Self, Msg>) {} }
/// let app = App::<AnyEco, Msg>::builder().build()?;
/// let app = app.add_plugin(Quiet);
/// # Ok::<(), ganzir::PreflightReport>(())
/// ```
///
/// Adding the plugin to the builder compiles:
///
/// ```
/// # use std::borrow::Cow;
/// # use core::convert::Infallible;
/// # use ganzir::{Adapter, App, Contains, Ecosystem, Logic, LogicDefinition, PluginId, Wiring};
/// # pub enum AnyEco {}
/// # impl Ecosystem for AnyEco {
/// #     type Cx<O> = ();
/// #     type Hub<M> = ();
/// #     type Instant = u64; type Duration = u64;
/// #     fn after(at: u64, d: u64) -> u64 { at.saturating_add(d) }
/// # }
/// # impl<M: 'static> ganzir::Executes<M> for AnyEco {
/// #     fn execute<A: Adapter<Ecosystem = Self>>(_: &mut (), _: PluginId, _: &mut A, _: A::Command) where M: Contains<A::Outcome> {}
/// # }
/// # ganzir_macros::messages! { pub enum Msg {} }
/// # pub struct Quiet;
/// # impl LogicDefinition for Quiet {
/// #     type Command = Infallible;
/// #     type Outcome = Infallible;
/// #     fn name() -> Cow<'static, str> { "quiet".into() }
/// # }
/// # impl Logic<Msg> for Quiet { fn wire(_: &mut Wiring<Self, Msg>) {} }
/// let app = App::<AnyEco, Msg>::builder().add_plugin(Quiet).build()?;
/// assert!(format!("{app:?}").contains("quiet"));
/// # Ok::<(), ganzir::PreflightReport>(())
/// ```
// design-basis:parse-once
#[must_use = "an `App` does nothing until a runtime runs it"]
pub struct App<E, M, P = Nil> {
    plugins: P,
    ordering: OrderingLevel,
    // What Preflight read and what it made of it, kept so a Driver is built
    // from exactly what was checked.
    decls: Vec<Decl>,
    routes: Routes,
    _p: PhantomData<fn() -> (E, M)>,
}

impl<E: Ecosystem, M: Messages> App<E, M, Nil> {
    /// Starts an application with no plugins, at the default ordering level.
    ///
    /// The Ecosystem must support the application Message enum through [`Executes`].
    /// See [`AppBuilder`] for how to finish the application.
    pub fn builder() -> AppBuilder<E, M, Nil>
    where
        E: Executes<M>,
    {
        AppBuilder {
            plugins: Nil,
            ordering: OrderingLevel::default(),
            _p: PhantomData,
        }
    }
}

impl<E: Ecosystem, M: Messages, P: Plugins<E, M>> App<E, M, P> {
    /// Builds the [`Driver`] a runtime steps.
    ///
    /// It can't fail: the wiring was checked when the application was built.
    pub fn into_driver(self) -> Driver<E, M, P> {
        Driver::new(self.plugins, self.decls, self.routes, self.ordering)
    }
}

impl<E, M, P> Debug for App<E, M, P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let plugins: Vec<PluginLabel> = self
            .decls
            .iter()
            .enumerate()
            .map(|(i, d)| d.label(PluginId(i)))
            .collect();
        f.debug_struct("App")
            .field("plugins", &plugins)
            .field("ordering", &self.ordering)
            .finish_non_exhaustive()
    }
}

impl<E: Ecosystem, M: Messages, P: Plugins<E, M>> AppBuilder<E, M, P> {
    /// Adds a plugin: a pure logic, or `(logic, adapter)`.
    ///
    /// The adapter must belong to `E`, be an [`AdapterFor`] the logic, and
    /// report an Outcome listed in `M`; anything else does not compile (see
    /// [`Plugin`]). Plugins are numbered in the order they are added. The
    /// plugin's name is its logic's [`LogicDefinition::name`]; use
    /// [`add_plugin_as`](Self::add_plugin_as) to give it another.
    pub fn add_plugin<X, K>(self, plugin: X) -> AppBuilder<E, M, Cons<X, K, X::Command, P>>
    where
        X: Plugin<E, M, K>,
    {
        self.push(None, plugin)
    }

    /// Adds a plugin as [`add_plugin`](Self::add_plugin) does, named `name`
    /// instead of its logic's [`LogicDefinition::name`].
    ///
    /// The name labels the plugin and is its config section, so use it when
    /// two plugins in one application would otherwise claim one section, such as
    /// two instances of one plugin, or to tell them apart in logs. The kernel
    /// checks nothing about `name`: any string is a name, and two plugins may
    /// share one, since the plugin's position identifies it. `main` passes
    /// the same string to any consumer that keys on names, such as a config
    /// loader. The caller keeps the names in agreement.
    ///
    /// # Examples
    ///
    /// ```
    /// # use std::borrow::Cow;
    /// # use core::convert::Infallible;
    /// # use ganzir::{Adapter, Contains, Ecosystem, PluginId};
    /// # pub enum AnyEco {}
    /// # impl Ecosystem for AnyEco {
    /// #     type Cx<O> = ();
    /// #     type Hub<M> = ();
    /// #     type Instant = u64; type Duration = u64;
    /// #     fn after(at: u64, d: u64) -> u64 { at.saturating_add(d) }
    /// # }
    /// # impl<M: 'static> ganzir::Executes<M> for AnyEco {
    /// #     fn execute<A: Adapter<Ecosystem = Self>>(_: &mut (), _: PluginId, _: &mut A, _: A::Command) where M: Contains<A::Outcome> {}
    /// # }
    /// use ganzir::{App, Logic, LogicDefinition, Wiring};
    ///
    /// ganzir_macros::messages! { pub enum Msg {} }
    ///
    /// pub struct Mirror;
    /// impl LogicDefinition for Mirror {
    ///     type Command = Infallible;
    ///     type Outcome = Infallible;
    ///     fn name() -> Cow<'static, str> {
    ///         "mirror".into()
    ///     }
    /// }
    /// impl Logic<Msg> for Mirror {
    ///     fn wire(_: &mut Wiring<Self, Msg>) {}
    /// }
    ///
    /// // Two instances of one plugin, told apart by name.
    /// let app = App::<AnyEco, Msg>::builder()
    ///     .add_plugin(Mirror)
    ///     .add_plugin_as("mirror-fork", Mirror);
    /// assert!(app.build().is_ok());
    /// ```
    // design-basis:plugin-names
    pub fn add_plugin_as<X, K>(
        self,
        name: impl Into<Cow<'static, str>>,
        plugin: X,
    ) -> AppBuilder<E, M, Cons<X, K, X::Command, P>>
    where
        X: Plugin<E, M, K>,
    {
        self.push(Some(name.into()), plugin)
    }

    fn push<X, K>(
        self,
        name: Option<Cow<'static, str>>,
        plugin: X,
    ) -> AppBuilder<E, M, Cons<X, K, X::Command, P>>
    where
        X: Plugin<E, M, K>,
    {
        let plugins = Cons {
            plugin,
            name,
            pending: VecDeque::new(),
            tail: self.plugins,
            _k: PhantomData,
        };
        AppBuilder {
            plugins,
            ordering: self.ordering,
            _p: PhantomData,
        }
    }

    /// Sets the application's ordering level, strict serializable by default.
    ///
    /// [`build`](Self::build) rejects a level weaker than any plugin requires.
    pub fn with_ordering(mut self, level: OrderingLevel) -> Self {
        self.ordering = level;
        self
    }

    /// Runs Preflight and gives the checked [`App`].
    ///
    /// It checks the wiring and runs every plugin's composition check. Pure
    /// and IO-free, so it works in a plain `#[test]`; see [`AppBuilder`].
    ///
    /// # Errors
    ///
    /// Returns a [`PreflightReport`] listing every [`PreflightError`]
    /// found, including problems reported by [`LogicDefinition::check`].
    // design-basis:parse-once, design-basis:plugin-preflight
    pub fn build(self) -> Result<App<E, M, P>, PreflightReport> {
        let decls = self.decls();
        let routes = self.checked_routes(&decls)?;
        Ok(App {
            plugins: self.plugins,
            ordering: self.ordering,
            decls,
            routes,
            _p: PhantomData,
        })
    }

    fn checked_routes(&self, decls: &[Decl]) -> Result<Routes, PreflightReport> {
        let wired = preflight::<M>(decls, self.ordering);
        let roster = Roster::new(decls);
        let mut findings = Vec::new();
        self.plugins.check(&roster, &mut findings);
        if findings.is_empty() {
            return wired;
        }
        let mut errors = wired.err().map_or_else(Vec::new, |report| report.errors);
        errors.extend(
            findings
                .into_iter()
                .map(|(plugin, reason)| PreflightError::Rejected { plugin, reason }),
        );
        Err(PreflightReport { errors })
    }

    fn decls(&self) -> Vec<Decl> {
        let mut decls = Vec::new();
        self.plugins.declare(&mut decls);
        decls
    }
}

/// A plugin, as [`AppBuilder::add_plugin`] accepts it: a pure logic, or a
/// `(logic, adapter)` pair.
///
/// `K` is inferred and only keeps the two apart: `()` for a pure logic, and
/// [`Adapted<A>`] for a `(logic, adapter)` pair with adapter `A`. Only the
/// kernel implements it.
///
/// # Examples
///
/// A function that adds a plugin it is given, such as a test helper that
/// builds an application around one extra plugin, bounds it as `add_plugin`
/// does. `Plugin<E, M, K>` with `K` left generic accepts a pure logic or a
/// `(logic, adapter)` pair; `Plugin<E, M, ()>` accepts only a pure logic.
///
/// ```
/// # use core::convert::Infallible;
/// # use ganzir::{Adapter, Contains, Ecosystem, LogicDefinition, Out, Wiring};
/// # pub enum Here {}
/// # impl Ecosystem for Here {
/// #     type Cx<O> = ();
/// #     type Hub<M> = ();
/// #     type Instant = u64; type Duration = u64;
/// #     fn after(at: u64, d: u64) -> u64 { at.saturating_add(d) }
/// # }
/// # impl<M: 'static> ganzir::Executes<M> for Here {
/// #     fn execute<A: Adapter<Ecosystem = Self>>(_: &mut (), _: ganzir::PluginId, _: &mut A, _: A::Command) where M: Contains<A::Outcome> {}
/// # }
/// # #[derive(Debug, Clone, PartialEq, Eq)]
/// # pub struct Done;
/// # ganzir_macros::outcome!(Done);
/// # pub struct Pure;
/// # impl LogicDefinition for Pure {
/// #     type Command = ();
/// #     type Outcome = Done;
/// #     fn name() -> std::borrow::Cow<'static, str> { "pure".into() }
/// # }
/// # impl<M: ganzir::Messages + Contains<Done>> Logic<M> for Pure {
/// #     fn wire(w: &mut Wiring<Self, M>) { w.on(|_: &mut Self, _: &Done, _: &mut Out<M, Self>| {}); }
/// # }
/// # pub struct HereAdapter;
/// # impl Adapter for HereAdapter {
/// #     type Ecosystem = Here;
/// #     type Command = ();
/// #     type Outcome = Done;
/// #     fn execute(&mut self, _: (), _: &mut ()) {}
/// # }
/// # pub struct Quiet;
/// # impl LogicDefinition for Quiet {
/// #     type Command = Infallible;
/// #     type Outcome = Infallible;
/// #     fn name() -> std::borrow::Cow<'static, str> { "quiet".into() }
/// # }
/// # impl<M: ganzir::Messages> Logic<M> for Quiet {
/// #     fn wire(_: &mut Wiring<Self, M>) {}
/// # }
/// use ganzir::{App, AppBuilder, Logic, Plugin, Plugins};
///
/// ganzir_macros::messages! { pub enum Msg { Done(Done) } }
///
/// fn with_extra<X, K>(extra: X) -> AppBuilder<Here, Msg, impl Plugins<Here, Msg>>
/// where
///     X: Plugin<Here, Msg, K>,
/// {
///     App::builder().add_plugin((Pure, HereAdapter)).add_plugin(extra)
/// }
///
/// let _ = with_extra(Quiet);
/// let _ = with_extra((Pure, HereAdapter));
/// ```
///
/// Both mismatches below are compile errors. Setup shared by the examples: two
/// Ecosystems, `Here` and `There`, and a plugin whose adapter is `Here`'s.
///
/// ```
/// # use ganzir::{Adapter, App, Contains, Ecosystem, Logic, Out, Wiring};
/// # pub enum Here {}
/// # pub enum There {}
/// # impl Ecosystem for Here {
/// #     type Cx<O> = ();
/// #     type Hub<M> = ();
/// #     type Instant = u64; type Duration = u64;
/// #     fn after(at: u64, d: u64) -> u64 { at.saturating_add(d) }
/// # }
/// # impl<M: 'static> ganzir::Executes<M> for Here {
/// #     fn execute<A: Adapter<Ecosystem = Self>>(_: &mut (), _: ganzir::PluginId, _: &mut A, _: A::Command) where M: Contains<A::Outcome> {}
/// # }
/// # impl Ecosystem for There {
/// #     type Cx<O> = ();
/// #     type Hub<M> = ();
/// #     type Instant = u64; type Duration = u64;
/// #     fn after(at: u64, d: u64) -> u64 { at.saturating_add(d) }
/// # }
/// # impl<M: 'static> ganzir::Executes<M> for There {
/// #     fn execute<A: Adapter<Ecosystem = Self>>(_: &mut (), _: ganzir::PluginId, _: &mut A, _: A::Command) where M: Contains<A::Outcome> {}
/// # }
/// # #[derive(Debug, Clone, PartialEq, Eq)]
/// # pub struct Done;
/// # ganzir_macros::outcome!(Done);
/// # pub struct Pure;
/// # impl ganzir::LogicDefinition for Pure {
/// #     type Command = ();
/// #     type Outcome = Done;
/// #     fn name() -> std::borrow::Cow<'static, str> { "pure".into() }
/// # }
/// # impl<M: ganzir::Messages + Contains<Done>> Logic<M> for Pure {
/// #     fn wire(w: &mut Wiring<Self, M>) { w.on(|_: &mut Self, _: &Done, _: &mut Out<M, Self>| {}); }
/// # }
/// # pub struct HereAdapter;
/// # impl Adapter for HereAdapter {
/// #     type Ecosystem = Here;
/// #     type Command = ();
/// #     type Outcome = Done;
/// #     fn execute(&mut self, _: (), _: &mut ()) {}
/// # }
/// ganzir_macros::messages! { pub enum Msg { Done(Done) } }
/// let _ = App::<Here, Msg>::builder().add_plugin((Pure, HereAdapter));
/// ```
///
/// An adapter from another Ecosystem:
///
/// ```compile_fail,E0277
/// # use ganzir::{Adapter, App, Contains, Ecosystem, Logic, Out, Wiring};
/// # pub enum Here {}
/// # pub enum There {}
/// # impl Ecosystem for Here {
/// #     type Cx<O> = ();
/// #     type Hub<M> = ();
/// #     type Instant = u64; type Duration = u64;
/// #     fn after(at: u64, d: u64) -> u64 { at.saturating_add(d) }
/// # }
/// # impl<M: 'static> ganzir::Executes<M> for Here {
/// #     fn execute<A: Adapter<Ecosystem = Self>>(_: &mut (), _: ganzir::PluginId, _: &mut A, _: A::Command) where M: Contains<A::Outcome> {}
/// # }
/// # impl Ecosystem for There {
/// #     type Cx<O> = ();
/// #     type Hub<M> = ();
/// #     type Instant = u64; type Duration = u64;
/// #     fn after(at: u64, d: u64) -> u64 { at.saturating_add(d) }
/// # }
/// # impl<M: 'static> ganzir::Executes<M> for There {
/// #     fn execute<A: Adapter<Ecosystem = Self>>(_: &mut (), _: ganzir::PluginId, _: &mut A, _: A::Command) where M: Contains<A::Outcome> {}
/// # }
/// # #[derive(Debug, Clone, PartialEq, Eq)]
/// # pub struct Done;
/// # ganzir_macros::outcome!(Done);
/// # pub struct Pure;
/// # impl ganzir::LogicDefinition for Pure {
/// #     type Command = ();
/// #     type Outcome = Done;
/// #     fn name() -> std::borrow::Cow<'static, str> { "pure".into() }
/// # }
/// # impl<M: ganzir::Messages + Contains<Done>> Logic<M> for Pure {
/// #     fn wire(w: &mut Wiring<Self, M>) { w.on(|_: &mut Self, _: &Done, _: &mut Out<M, Self>| {}); }
/// # }
/// # pub struct HereAdapter;
/// # impl Adapter for HereAdapter {
/// #     type Ecosystem = Here;
/// #     type Command = ();
/// #     type Outcome = Done;
/// #     fn execute(&mut self, _: (), _: &mut ()) {}
/// # }
/// ganzir_macros::messages! { pub enum Msg { Done(Done) } }
/// let _ = App::<There, Msg>::builder().add_plugin((Pure, HereAdapter));
/// ```
///
/// A message enum without the adapter's Outcome:
///
/// ```compile_fail,E0277
/// # use ganzir::{Adapter, App, Contains, Ecosystem, Logic, Out, Wiring};
/// # pub enum Here {}
/// # impl Ecosystem for Here {
/// #     type Cx<O> = ();
/// #     type Hub<M> = ();
/// #     type Instant = u64; type Duration = u64;
/// #     fn after(at: u64, d: u64) -> u64 { at.saturating_add(d) }
/// # }
/// # impl<M: 'static> ganzir::Executes<M> for Here {
/// #     fn execute<A: Adapter<Ecosystem = Self>>(_: &mut (), _: ganzir::PluginId, _: &mut A, _: A::Command) where M: Contains<A::Outcome> {}
/// # }
/// # #[derive(Debug, Clone, PartialEq, Eq)]
/// # pub struct Done;
/// # ganzir_macros::outcome!(Done);
/// # pub struct Pure;
/// # impl ganzir::LogicDefinition for Pure {
/// #     type Command = ();
/// #     type Outcome = Done;
/// #     fn name() -> std::borrow::Cow<'static, str> { "pure".into() }
/// # }
/// # impl<M: ganzir::Messages + Contains<Done>> Logic<M> for Pure {
/// #     fn wire(w: &mut Wiring<Self, M>) { w.on(|_: &mut Self, _: &Done, _: &mut Out<M, Self>| {}); }
/// # }
/// # pub struct HereAdapter;
/// # impl Adapter for HereAdapter {
/// #     type Ecosystem = Here;
/// #     type Command = ();
/// #     type Outcome = Done;
/// #     fn execute(&mut self, _: (), _: &mut ()) {}
/// # }
/// ganzir_macros::messages! { pub enum Small {} }
/// let _ = App::<Here, Small>::builder().add_plugin((Pure, HereAdapter));
/// ```
// design-basis:adapters-keyed-on-ecosystem
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a plugin for this application",
    note = "a plugin is a `Logic<M>` with `Command = Infallible` and `Outcome = Infallible`, or `(logic, adapter)` where the adapter's Ecosystem is the application's, it is an `AdapterFor<logic>`, the Ecosystem implements `Executes<M>`, and the logic's Outcome is in the application's `ganzir_macros::messages!`"
)]
pub trait Plugin<E: Ecosystem, M: Messages, K> {
    // `'static` here, not only on `Cons`'s impl, so a generic application
    // function bounded by `X: Plugin<E, M, K>` needs no extra bound (E0310).
    #[doc(hidden)]
    type Command: Debug + 'static;
    #[doc(hidden)]
    type Logic: Logic<M, Command = Self::Command>;
    #[doc(hidden)]
    #[allow(
        private_interfaces,
        reason = "only the kernel calls this hidden method, so its kernel-private types never reach a caller"
    )]
    fn declare(d: &mut Decl);
    #[doc(hidden)]
    fn check(&self, id: PluginId, roster: &Roster) -> Vec<String>;
    #[doc(hidden)]
    fn deliver(&mut self, env: &Envelope<M>, out: &mut Out<M, Self::Logic>);
    #[doc(hidden)]
    fn execute(&mut self, owner: PluginId, cmd: Self::Command, hub: &mut E::Hub<M>);
}

fn declare<M: Messages, L: Logic<M>>(d: &mut Decl) {
    d.name = L::name();
    d.type_path = type_name::<L>();
    d.ordering = L::ORDERING;
    L::wire(&mut Wiring::declare(d));
}

impl<E, M, L> Plugin<E, M, ()> for L
where
    E: Ecosystem,
    M: Messages,
    L: Logic<M> + LogicDefinition<Command = Infallible, Outcome = Infallible>,
{
    type Command = Infallible;
    type Logic = L;
    #[allow(
        private_interfaces,
        reason = "only the kernel calls this hidden method, so its kernel-private types never reach a caller"
    )]
    fn declare(d: &mut Decl) {
        declare::<M, L>(d);
    }
    fn check(&self, id: PluginId, roster: &Roster) -> Vec<String> {
        L::check(self, id, roster)
    }
    fn deliver(&mut self, env: &Envelope<M>, out: &mut Out<M, L>) {
        L::wire(&mut Wiring::deliver(self, env, out));
    }
    // A pure logic gives no Commands. (Not `match cmd {}`: Verus has no
    // zero-arm `match`.)
    fn execute(&mut self, _: PluginId, _: Infallible, _: &mut E::Hub<M>) {}
}

impl<E, M, L, A> Plugin<E, M, Adapted<A>> for (L, A)
where
    E: Executes<M>,
    M: Messages + Contains<L::Outcome>,
    L: Logic<M>,
    A: AdapterFor<L, Ecosystem = E>,
{
    type Command = L::Command;
    type Logic = L;
    #[allow(
        private_interfaces,
        reason = "only the kernel calls this hidden method, so its kernel-private types never reach a caller"
    )]
    fn declare(d: &mut Decl) {
        declare::<M, L>(d);
        d.adapter_outcome = Some(<M as Contains<L::Outcome>>::INDEX);
    }
    fn check(&self, id: PluginId, roster: &Roster) -> Vec<String> {
        L::check(&self.0, id, roster)
    }
    fn deliver(&mut self, env: &Envelope<M>, out: &mut Out<M, L>) {
        L::wire(&mut Wiring::deliver(&mut self.0, env, out));
    }
    fn execute(&mut self, owner: PluginId, cmd: L::Command, hub: &mut E::Hub<M>) {
        E::execute(hub, owner, &mut self.1, cmd);
    }
}

/// The marker [`Plugin`]'s `K` is for a `(logic, adapter)` pair with
/// adapter `A`. A pure logic's is `()`.
///
/// Never built: it exists only as a type, so that code outside the kernel
/// can write one impl for pure plugins and another for adapted ones over
/// the plugin list ([`Cons`]). If `K` were the adapter type itself, those
/// two impls would overlap: coherence rejects an impl for `K = ()` beside
/// one for any adapter (E0119, "upstream crates may add a new impl of trait
/// `Adapter` for type `()`").
///
/// What such a pair of impls is for: a pure logic's Command is `Infallible`, and
/// `Infallible` is not `serde::Serialize` on stable serde, so a trait such
/// as "every plugin's Command is `Serialize`" has to skip pure plugins.
///
/// **Expected to go away.** Once
/// [serde-rs/serde#3134](https://github.com/serde-rs/serde/pull/3134)
/// stabilizes `Serialize for !`, a trait over the list can require
/// `Serialize` of every Command, pure ones included, and `Adapted<A>` has
/// no remaining purpose. Removing it then is a breaking change to
/// [`Plugin`]'s `K`.
// design-basis:witness-command-type
pub struct Adapted<A>(PhantomData<fn() -> A>);

/// The list of plugins an [`AppBuilder`] or [`App`] holds.
///
/// Name it as `impl Plugins<E, Msg>` to return an `AppBuilder` from a
/// function without spelling out its type; every runtime for `E` accepts the
/// `App` it builds. Only the kernel implements it.
#[cfg_attr(verus_only, verus::trusted)]
pub trait Plugins<E: Ecosystem, M: Messages> {
    #[doc(hidden)]
    const LEN: usize;
    #[doc(hidden)]
    #[allow(
        private_interfaces,
        reason = "only the kernel calls this hidden method, so its kernel-private types never reach a caller"
    )]
    fn declare(&self, out: &mut Vec<Decl>);
    #[doc(hidden)]
    fn check(&self, roster: &Roster, out: &mut Vec<(PluginLabel, String)>);
    #[doc(hidden)]
    #[allow(
        private_interfaces,
        reason = "only the kernel calls this hidden method, so its kernel-private types never reach a caller"
    )]
    fn deliver<W: Witness<M>>(&mut self, to: PluginId, d: Delivery<'_, M>, w: &mut W)
    -> Emitted<M>;
    // Gives each adapter every Command waiting for it: plugin order, then
    // the order each logic gave them.
    #[doc(hidden)]
    fn execute(&mut self, hub: &mut E::Hub<M>);
    // Appends the plugins with a Command waiting to `out`, in plugin order.
    #[doc(hidden)]
    fn pending(&self, out: &mut Vec<PluginId>);
    // Gives plugin `to`'s adapter its oldest waiting Command, if it has one,
    // and says whether another is still waiting for it.
    #[doc(hidden)]
    fn execute_next(&mut self, to: PluginId, hub: &mut E::Hub<M>) -> bool;
    #[doc(hidden)]
    fn clear_commands(&mut self);
    // Whether any logic gave a Command its adapter has not yet taken.
    #[doc(hidden)]
    fn has_pending(&self) -> bool;
}

/// The empty plugin list: the `P` of [`App::builder`].
///
/// Public so code outside the kernel can name the list's type and write a
/// trait over it, with one impl for `Nil` and one for [`Cons`].
/// It carries nothing, so building one outside the kernel gives nothing
/// away: a list with plugins is a [`Cons`], whose fields are private.
// design-basis:witness-command-type
pub struct Nil;

/// A plugin list of at least one plugin: the `P` an application has
/// after [`AppBuilder::add_plugin`].
///
/// Public, with private fields, so code outside the kernel can name the
/// list's type and write a trait over it, such as "every adapted plugin's
/// Command is `serde::Serialize`", with one impl for [`Nil`] and one for
/// `Cons`, but can neither build a list nor read one. Each
/// `add_plugin` puts the new plugin at the head, so the head is the plugin
/// added last.
///
/// The type parameters, in this order:
///
/// - `X`: the plugin, as `add_plugin` was given it: a pure logic, or a
///   `(logic, adapter)` pair.
/// - `K`: its [`Plugin`] marker: `()` for a pure logic, [`Adapted<A>`] for a
///   pair with adapter `A`.
/// - `C`: its Command type, `X`'s [`Plugin::Command`], which is the
///   logic's [`LogicDefinition::Command`].
/// - `T`: the rest of the list, ending in [`Nil`].
///
/// Their order and meaning are a stable contract: impls outside the kernel
/// depend on both, so changing either is a breaking change.
// design-basis:witness-command-type
pub struct Cons<X, K, C, T> {
    // One plugin, the name `add_plugin_as` gave it if any, the Commands its
    // logic gave that the runtime has not yet executed, and the rest of the
    // list.
    plugin: X,
    name: Option<Cow<'static, str>>,
    pending: VecDeque<C>,
    tail: T,
    _k: PhantomData<fn() -> K>,
}

/// One delivery to one plugin: the Envelope, whether the phase is gated so
/// Holds mean something, the key that plugin's next Hold gets, and what it
/// sees of the driver (who it is, and the id its next Request gets).
#[cfg_attr(verus_only, verus::trusted)]
pub(crate) struct Delivery<'a, M> {
    pub(crate) env: &'a Envelope<M>,
    pub(crate) gated: bool,
    pub(crate) next_hold: u64,
    pub(crate) view: View,
}

/// What one plugin emitted during one delivery.
#[cfg_attr(verus_only, verus::trusted)]
pub(crate) struct Emitted<M> {
    pub(crate) sent: Vec<Sent<M>>,
    pub(crate) holds: Vec<HoldOp>,
    /// The key the plugin's next Hold gets, after this delivery.
    pub(crate) next_hold: u64,
    /// The id the next Request sent gets.
    pub(crate) next_request: u64,
}

impl<E: Ecosystem, M: Messages> Plugins<E, M> for Nil {
    const LEN: usize = 0;
    #[allow(
        private_interfaces,
        reason = "only the kernel calls this hidden method, so its kernel-private types never reach a caller"
    )]
    fn declare(&self, _: &mut Vec<Decl>) {}
    fn check(&self, _: &Roster, _: &mut Vec<(PluginLabel, String)>) {}
    #[allow(
        private_interfaces,
        reason = "only the kernel calls this hidden method, so its kernel-private types never reach a caller"
    )]
    fn deliver<W: Witness<M>>(&mut self, _: PluginId, d: Delivery<'_, M>, _: &mut W) -> Emitted<M> {
        Emitted {
            sent: Vec::new(),
            holds: Vec::new(),
            next_hold: d.next_hold,
            next_request: d.view.next_request,
        }
    }
    fn execute(&mut self, _: &mut E::Hub<M>) {}
    fn pending(&self, _: &mut Vec<PluginId>) {}
    fn execute_next(&mut self, _: PluginId, _: &mut E::Hub<M>) -> bool {
        false
    }
    fn clear_commands(&mut self) {}
    fn has_pending(&self) -> bool {
        false
    }
}

// The head is the plugin added last, so its id is the tail's length.
impl<E, M, X, K, C, T> Plugins<E, M> for Cons<X, K, C, T>
where
    E: Ecosystem,
    M: Messages,
    X: Plugin<E, M, K, Command = C>,
    C: Debug + 'static,
    T: Plugins<E, M>,
{
    const LEN: usize = T::LEN + 1;
    #[allow(
        private_interfaces,
        reason = "only the kernel calls this hidden method, so its kernel-private types never reach a caller"
    )]
    fn declare(&self, out: &mut Vec<Decl>) {
        self.tail.declare(out);
        let mut d = Decl::new(TypeId::of::<X::Logic>());
        X::declare(&mut d);
        if let Some(name) = &self.name {
            d.name.clone_from(name);
        }
        out.push(d);
    }
    fn check(&self, roster: &Roster, out: &mut Vec<(PluginLabel, String)>) {
        self.tail.check(roster, out);
        let id = PluginId(T::LEN);
        for reason in self.plugin.check(id, roster) {
            if let Some(plugin) = roster.label(id) {
                out.push((plugin, reason));
            }
        }
    }
    #[allow(
        private_interfaces,
        reason = "only the kernel calls this hidden method, so its kernel-private types never reach a caller"
    )]
    fn deliver<W: Witness<M>>(
        &mut self,
        to: PluginId,
        d: Delivery<'_, M>,
        w: &mut W,
    ) -> Emitted<M> {
        if to.0 != T::LEN {
            return self.tail.deliver(to, d, w);
        }
        let mut out = Out::<M, X::Logic>::new(d.gated, d.next_hold, d.view);
        self.plugin.deliver(d.env, &mut out);
        for c in &out.commands {
            w.commanded(to, c);
        }
        self.pending.extend(out.commands);
        Emitted {
            sent: out.sent,
            holds: out.holds,
            next_hold: out.next_hold,
            next_request: out.next_request,
        }
    }
    // Plugin order, then the order each logic gave them.
    fn execute(&mut self, hub: &mut E::Hub<M>) {
        self.tail.execute(hub);
        let owner = PluginId(T::LEN);
        for cmd in core::mem::take(&mut self.pending) {
            self.plugin.execute(owner, cmd, hub);
        }
    }
    fn pending(&self, out: &mut Vec<PluginId>) {
        self.tail.pending(out);
        if !self.pending.is_empty() {
            out.push(PluginId(T::LEN));
        }
    }
    fn execute_next(&mut self, to: PluginId, hub: &mut E::Hub<M>) -> bool {
        if to.0 != T::LEN {
            return self.tail.execute_next(to, hub);
        }
        if let Some(cmd) = self.pending.pop_front() {
            self.plugin.execute(to, cmd, hub);
        }
        !self.pending.is_empty()
    }
    fn clear_commands(&mut self) {
        self.tail.clear_commands();
        self.pending.clear();
    }
    fn has_pending(&self) -> bool {
        !self.pending.is_empty() || self.tail.has_pending()
    }
}
