//! A Witness that learns each Command's type, and a trait outside the
//! kernel that ranges over the plugin list.
//!
//! Both are written here, outside the kernel, to show they need nothing the
//! kernel doesn't offer:
//!
//! - a registry Witness that keeps a table from a Command's `TypeId` to a
//!   function rendering it through serde, and records a fixed placeholder
//!   for a type it has no renderer for;
//! - `AllCommandsSerialize`, a trait over `Nil` and `Cons` that fills the
//!   registry from the list and holds only when every adapted plugin's
//!   Command is `Serialize`. Pure plugins are skipped through their `()`
//!   marker, since their Command, `Infallible`, isn't `Serialize`.
//!
//! Every test runs a real sim application to a clean exit, under several seeds,
//! and asserts only what holds in every order.
// design-basis:witness-command-type, design-basis:order-independence
#![allow(clippy::expect_used, clippy::panic, reason = "tests")]

use std::any::{Any, TypeId};
use std::borrow::Cow;
use std::collections::HashMap;
use std::convert::Infallible;
use std::fmt::Debug;
use std::marker::PhantomData;

use ganzir::{
    Adapted, Adapter, Answer, App, AppBuilder, ChoicePoint, Cons, Envelope, ExitReason, Logic,
    LogicDefinition, Nil, Out, Plugin, PluginId, Plugins, Reply, RequestId, Route, Start, Started,
    Starting, Wiring, Witness,
};
use ganzir_ecosystem_sim::{Sim, SimCx, VirtualTime};
use ganzir_run::{RunStart, RunWitness};
use ganzir_sim::{Record, Recorder, SimConfig, SimExit, run};
use serde::Serialize;
use serde_json::{Value, json};

// ---------------------------------------------------------------- registry

/// What the registry records for a Command whose type it has no renderer
/// for.
const UNREGISTERED: &str = "<unregistered command>";

/// Renders one Command, given as `&dyn Any`, to JSON.
type Render = fn(&dyn Any) -> Value;

/// A table from a Command's type to its renderer.
#[derive(Default)]
struct Registry {
    renderers: HashMap<TypeId, Render>,
}
impl Registry {
    fn register<C: Serialize + Any>(&mut self) {
        self.renderers.insert(TypeId::of::<C>(), render::<C>);
    }
    fn render<C: Any>(&self, cmd: &C) -> Value {
        match self.renderers.get(&TypeId::of::<C>()) {
            Some(render) => render(cmd),
            None => Value::from(UNREGISTERED),
        }
    }
}

/// The renderer `register::<C>` stores: a downcast and a serde encode.
fn render<C: Serialize + Any>(cmd: &dyn Any) -> Value {
    cmd.downcast_ref::<C>()
        .and_then(|c| serde_json::to_value(c).ok())
        .unwrap_or_else(|| Value::from(UNREGISTERED))
}

/// Holds for a plugin list whose every adapted plugin's Command is
/// `Serialize`, and fills a [`Registry`] with a renderer for each.
#[diagnostic::on_unimplemented(
    message = "a plugin's Command in `{Self}` is not `serde::Serialize`, so the registry Witness cannot render it",
    label = "this application has a plugin whose Command is not `Serialize`",
    note = "derive or implement `serde::Serialize` for every adapted plugin's Command; an application returned as `impl Plugins<E, M>` must also name `+ AllCommandsSerialize`"
)]
trait AllCommandsSerialize {
    fn register(registry: &mut Registry);
}
impl AllCommandsSerialize for Nil {
    fn register(_: &mut Registry) {}
}
/// A pure plugin gives no Commands, so it adds no renderer.
impl<X, C, T: AllCommandsSerialize> AllCommandsSerialize for Cons<X, (), C, T> {
    fn register(registry: &mut Registry) {
        T::register(registry);
    }
}
impl<X, A, C, T> AllCommandsSerialize for Cons<X, Adapted<A>, C, T>
where
    C: Serialize + Any,
    T: AllCommandsSerialize,
{
    fn register(registry: &mut Registry) {
        registry.register::<C>();
        T::register(registry);
    }
}

/// Records every Command as `(plugin index, rendered Command)`.
#[derive(Default)]
struct RegistryWitness {
    registry: Registry,
    records: Vec<(usize, Value)>,
}
impl RegistryWitness {
    /// A Witness for `app`, with a renderer for every adapted plugin's
    /// Command and nothing registered by hand. Doesn't compile for an
    /// application with a Command that isn't `Serialize`.
    fn for_app<E, M, P: AllCommandsSerialize>(_: &App<E, M, P>) -> Self {
        let mut registry = Registry::default();
        P::register(&mut registry);
        Self {
            registry,
            records: Vec::new(),
        }
    }
    /// The rendered Commands, sorted, so a test doesn't depend on the order
    /// the seed ran the plugins in.
    fn rendered(&self) -> Vec<Value> {
        let mut out: Vec<Value> = self.records.iter().map(|(_, v)| v.clone()).collect();
        out.sort_by_key(|v| v.to_string());
        out
    }
}
impl<M> Witness<M> for RegistryWitness {
    fn started(&mut self, _: &Start<'_>) {}
    fn delivered(&mut self, _: &Envelope<M>) {}
    fn commanded<C: Debug + Any>(&mut self, plugin: PluginId, cmd: &C) {
        let rendered = self.registry.render(cmd);
        self.records.push((plugin.index(), rendered));
    }
    fn chose(&mut self, _: &ChoicePoint<'_>, _: usize) {}
}
impl<M> RunWitness<M> for RegistryWitness {
    fn run_started(&mut self, _: &RunStart<'_>) {}
}

/// Forwards everything to two Witnesses. Forwarding `commanded` needs its
/// full `Debug + Any` bound (E0310 otherwise).
struct Tee<A, B>(A, B);
impl<M, A: Witness<M>, B: Witness<M>> Witness<M> for Tee<A, B> {
    fn started(&mut self, start: &Start<'_>) {
        self.0.started(start);
        self.1.started(start);
    }
    fn delivered(&mut self, env: &Envelope<M>) {
        self.0.delivered(env);
        self.1.delivered(env);
    }
    fn commanded<C: Debug + Any>(&mut self, plugin: PluginId, cmd: &C) {
        self.0.commanded(plugin, cmd);
        self.1.commanded(plugin, cmd);
    }
    fn chose(&mut self, point: &ChoicePoint<'_>, picked: usize) {
        self.0.chose(point, picked);
        self.1.chose(point, picked);
    }
}
impl<M, A: RunWitness<M>, B: RunWitness<M>> RunWitness<M> for Tee<A, B> {
    fn run_started(&mut self, run: &RunStart<'_>) {
        self.0.run_started(run);
        self.1.run_started(run);
    }
}

// ----------------------------------------------------------------- plugins

/// The Outcome every test adapter could report. None does, but every
/// adapted logic wires it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Done;
ganzir_macros::outcome!(Done);

/// Request: a job that takes `ms` virtual milliseconds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    ms: u64,
}
/// Response to [`Job`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobDone;
ganzir_macros::request!(Job => JobDone);

/// The worker's adapter Outcome: the job it was given is finished.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finished {
    reply: Reply<Job>,
}
ganzir_macros::outcome!(Finished);

ganzir_macros::messages! {
    pub enum Msg {
        Job(Job),
        JobDone(JobDone),
        Done(Done),
        Finished(Finished),
    }
}

/// Gives its adapter each of `cmds` on Starting.
struct Gives<C> {
    cmds: Vec<C>,
}
impl<C: Debug + 'static> LogicDefinition for Gives<C> {
    type Command = C;
    type Outcome = Done;
    fn name() -> Cow<'static, str> {
        "gives".into()
    }
}
impl<C: Debug + 'static> Logic<Msg> for Gives<C> {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(Self::on_starting).on(Self::on_done);
    }
}
impl<C: Debug + 'static> Gives<C> {
    fn on_starting(&mut self, _: &Starting, out: &mut Out<Msg, Self>) {
        for cmd in self.cmds.drain(..) {
            out.command(cmd);
        }
    }
    fn on_done(&mut self, _: &Done, _: &mut Out<Msg, Self>) {}
}

/// Takes every Command and reports nothing.
struct Sink<C>(PhantomData<fn(C)>);
impl<C: Debug + 'static> Adapter for Sink<C> {
    type Ecosystem = Sim;
    type Command = C;
    type Outcome = Done;
    fn execute(&mut self, _: C, _: &mut SimCx<Done>) {}
}

/// An adapted plugin that gives its adapter `cmds` on Starting.
fn gives<C: Debug + 'static>(cmds: Vec<C>) -> (Gives<C>, Sink<C>) {
    (Gives { cmds }, Sink(PhantomData))
}

/// A pure plugin: its Command is `Infallible`.
struct Quiet;
impl LogicDefinition for Quiet {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> Cow<'static, str> {
        "quiet".into()
    }
}
impl Logic<Msg> for Quiet {
    fn wire(_: &mut Wiring<Self, Msg>) {}
}

/// Sends one [`Job`] on Started.
struct Requester;
impl LogicDefinition for Requester {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> Cow<'static, str> {
        "requester".into()
    }
}
impl Logic<Msg> for Requester {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(Self::on_started).on(Self::on_answer);
    }
}
impl Requester {
    fn on_started(&mut self, _: &Started, out: &mut Out<Msg, Self>) {
        let _ = out.request(Job { ms: 5 });
    }
    fn on_answer(&mut self, _: Answer<'_, Job>, _: RequestId<Job>, _: &mut Out<Msg, Self>) {}
}

/// The worker's Command: a `Reply`, rendered through the kernel's `serde`
/// feature, and how long the job takes.
#[derive(Debug, Serialize)]
struct Work {
    reply: Reply<Job>,
    ms: u64,
}

/// Does each [`Job`] through its adapter, and answers when it's finished.
struct Worker;
impl LogicDefinition for Worker {
    type Command = Work;
    type Outcome = Finished;
    fn name() -> Cow<'static, str> {
        "worker".into()
    }
}
impl Logic<Msg> for Worker {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(Self::on_job).on(Self::on_finished);
    }
}
impl Worker {
    fn on_job(&mut self, job: &Job, reply: Reply<Job>, out: &mut Out<Msg, Self>) {
        out.command(Work { reply, ms: job.ms });
    }
    fn on_finished(&mut self, f: &Finished, out: &mut Out<Msg, Self>) {
        out.respond(f.reply, JobDone);
    }
}

/// Finishes each job after its `ms`.
struct Clock;
impl Adapter for Clock {
    type Ecosystem = Sim;
    type Command = Work;
    type Outcome = Finished;
    fn execute(&mut self, w: Work, cx: &mut SimCx<Finished>) {
        let at = cx.now().0.saturating_add(w.ms);
        cx.schedule_at(VirtualTime(at), Finished { reply: w.reply });
    }
}

// ---------------------------------------------------------- Command types

/// Two Commands from two plugins whose `Debug` hides their fields, so both
/// print `Fetch { .. }`.
mod github {
    use serde::Serialize;

    #[derive(Serialize)]
    pub struct Fetch {
        pub repo: String,
    }
    impl core::fmt::Debug for Fetch {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            f.debug_struct("Fetch").finish_non_exhaustive()
        }
    }
}
mod mirror {
    use serde::Serialize;

    #[derive(Serialize)]
    pub struct Fetch {
        pub url: String,
    }
    impl core::fmt::Debug for Fetch {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            f.debug_struct("Fetch").finish_non_exhaustive()
        }
    }
}

#[derive(Debug, Serialize)]
struct Sleep {
    ms: u64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "kebab-case")]
enum Queue {
    Push { item: String },
    Pop,
}

/// Not `Serialize`.
#[derive(Debug)]
struct Opaque;

/// A Command whose `Serialize` leaves its secret out.
#[derive(Debug, Serialize)]
struct Login {
    user: String,
    #[serde(skip)]
    #[allow(dead_code, reason = "read only by `Debug`, which the test prints")]
    password: String,
}

// ------------------------------------------------------------------ helpers

const SEEDS: std::ops::Range<u64> = 0..4;

/// Runs `app` under `seed` to a clean exit, shutting down at one virtual
/// second.
fn run_clean<P, W>(app: App<Sim, Msg, P>, seed: u64, witness: &mut W)
where
    P: Plugins<Sim, Msg>,
    W: RunWitness<Msg>,
{
    let cfg = SimConfig {
        seed,
        shutdown_at: Some(VirtualTime(1_000)),
        ..SimConfig::default()
    };
    let out = run(app, cfg, witness);
    assert_eq!(
        out.exit,
        SimExit::Exited(ExitReason::Clean),
        "seed {seed}: {out}"
    );
}

/// Runs `app` under `seed` with a registry Witness built from it.
fn record<P>(app: AppBuilder<Sim, Msg, P>, seed: u64) -> RegistryWitness
where
    P: Plugins<Sim, Msg> + AllCommandsSerialize,
{
    let app = app.build().expect("preflight");
    let mut w = RegistryWitness::for_app(&app);
    run_clean(app, seed, &mut w);
    w
}

// ------------------------------------------------------------------- tests

/// (a) Two Command types with identical `Debug` output produce different
/// records. The serialized records are compared, never the `Debug` output.
#[test]
fn a_two_commands_with_identical_debug_produce_different_records() {
    let github = github::Fetch {
        repo: "example-app".into(),
    };
    let mirror = mirror::Fetch {
        url: "example-app".into(),
    };
    assert_eq!(format!("{github:?}"), format!("{mirror:?}"));
    for seed in SEEDS {
        let app = App::builder()
            .add_plugin(gives(vec![github::Fetch {
                repo: "example-app".into(),
            }]))
            .add_plugin(gives(vec![mirror::Fetch {
                url: "example-app".into(),
            }]));
        let w = record(app, seed);
        let by_plugin: HashMap<usize, Value> = w.records.iter().cloned().collect();
        assert_eq!(by_plugin.len(), 2, "seed {seed}");
        assert_eq!(by_plugin[&0], json!({ "repo": "example-app" }));
        assert_eq!(by_plugin[&1], json!({ "url": "example-app" }));
        assert_ne!(by_plugin[&0], by_plugin[&1]);
    }
}

/// (b) An application whose adapted plugins all have `Serialize` Commands passes
/// the trait, and every Command is rendered with nothing registered by hand.
#[test]
fn b_every_serialize_command_is_rendered_with_nothing_registered_by_hand() {
    for seed in SEEDS {
        let app = App::builder()
            .add_plugin(gives(vec![Sleep { ms: 25 }]))
            .add_plugin(gives(vec![Queue::Push { item: "a".into() }, Queue::Pop]))
            .add_plugin(gives(vec![7_u32]));
        let w = record(app, seed);
        assert_eq!(w.registry.renderers.len(), 3);
        assert_eq!(
            w.rendered(),
            [
                json!("pop"),
                json!(7),
                json!({ "ms": 25 }),
                json!({ "push": { "item": "a" } }),
            ],
            "seed {seed}"
        );
    }
}

/// (c) A pure plugin, whose Command is `Infallible`, passes the trait.
#[test]
fn c_a_pure_plugin_passes_the_trait() {
    for seed in SEEDS {
        let app = App::builder()
            .add_plugin(Quiet)
            .add_plugin(gives(vec![Sleep { ms: 1 }]))
            .add_plugin(Quiet);
        let w = record(app, seed);
        assert_eq!(w.registry.renderers.len(), 1);
        assert_eq!(w.records, [(1, json!({ "ms": 1 }))], "seed {seed}");
    }
}

/// An opaque application names the trait beside `Plugins`: its one bound.
fn base() -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg> + AllCommandsSerialize> {
    App::builder()
        .add_plugin(Quiet)
        .add_plugin(gives(vec![Sleep { ms: 3 }]))
}

/// A generic helper over `X: Plugin<Sim, Msg, K>` needs one bound more: that
/// the list it builds passes the trait.
fn with_extra<X, K>(extra: X) -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg> + AllCommandsSerialize>
where
    X: Plugin<Sim, Msg, K>,
    Cons<X, K, X::Command, Nil>: AllCommandsSerialize,
{
    App::builder().add_plugin(extra)
}

/// (d) An opaque application works, and so does a generic helper.
#[test]
fn d_an_opaque_application_and_a_generic_helper_work() {
    for seed in SEEDS {
        let w = record(base(), seed);
        assert_eq!(w.records, [(1, json!({ "ms": 3 }))], "seed {seed}");

        // An application grown from the opaque one: its list's tail is opaque.
        let grown = base().add_plugin(gives(vec![Queue::Pop]));
        let w = record(grown, seed);
        assert_eq!(
            w.rendered(),
            [json!("pop"), json!({ "ms": 3 })],
            "seed {seed}"
        );

        let w = record(with_extra(gives(vec![Sleep { ms: 9 }])), seed);
        assert_eq!(w.records, [(0, json!({ "ms": 9 }))], "seed {seed}");
        let w = record(with_extra(Quiet), seed);
        assert!(w.records.is_empty(), "seed {seed}");
    }
}

/// (e) A Witness that doesn't use the trait still runs an application that fails
/// it, and records the placeholder for an unregistered Command.
#[test]
fn e_a_witness_without_the_trait_records_the_placeholder() {
    for seed in SEEDS {
        // `Opaque` isn't `Serialize`: `RegistryWitness::for_app(&app)` would
        // not compile (see the crate's `compile_fail` doctests).
        let app = App::builder()
            .add_plugin(gives(vec![Opaque]))
            .add_plugin(gives(vec![Sleep { ms: 2 }]))
            .build()
            .expect("preflight");
        let mut w = RegistryWitness::default();
        w.registry.register::<Sleep>();
        run_clean(app, seed, &mut w);
        let by_plugin: HashMap<usize, Value> = w.records.iter().cloned().collect();
        assert_eq!(by_plugin[&0], json!(UNREGISTERED), "seed {seed}");
        assert_eq!(by_plugin[&1], json!({ "ms": 2 }), "seed {seed}");
    }
}

/// (f) `Tee<A, B>` forwards each Command to a registry side and a
/// `Debug`-only side.
#[test]
fn f_a_tee_forwards_each_command_to_both_sides() {
    for seed in SEEDS {
        let app = App::builder()
            .add_plugin(gives(vec![Sleep { ms: 4 }]))
            .add_plugin(gives(vec![Queue::Pop]))
            .build()
            .expect("preflight");
        let mut tee = Tee(RegistryWitness::for_app(&app), Recorder::<Msg>::new());
        run_clean(app, seed, &mut tee);
        let Tee(registry, recorder) = tee;
        assert_eq!(registry.rendered(), [json!("pop"), json!({ "ms": 4 })]);
        let mut debug: Vec<(usize, String)> = recorder
            .records
            .iter()
            .filter_map(|r| match r {
                Record::Commanded { plugin, cmd } => Some((plugin.index(), cmd.clone())),
                _ => None,
            })
            .collect();
        debug.sort();
        assert_eq!(
            debug,
            [(0, "Sleep { ms: 4 }".to_owned()), (1, "Pop".to_owned())],
            "seed {seed}"
        );
        let mut plugins: Vec<usize> = registry.records.iter().map(|(p, _)| *p).collect();
        plugins.sort();
        assert_eq!(plugins, [0, 1], "seed {seed}");
    }
}

/// (g) A Command holding a `Reply<T>` renders through the kernel's `serde`
/// feature, as the Request's bare number.
#[test]
fn g_a_reply_renders_through_the_kernel_serde_feature() {
    for seed in SEEDS {
        let app = App::builder()
            .add_plugin(Requester)
            .add_plugin((Worker, Clock))
            .build()
            .expect("preflight");
        let mut tee = Tee(RegistryWitness::for_app(&app), Recorder::<Msg>::new());
        run_clean(app, seed, &mut tee);
        let Tee(registry, recorder) = tee;
        let ids: Vec<u64> = recorder
            .delivered()
            .filter_map(|e| match e.route {
                Route::Request { id, .. } => Some(id),
                _ => None,
            })
            .collect();
        let [id] = ids.as_slice() else {
            panic!("seed {seed}: expected one Request, got {ids:?}");
        };
        assert_eq!(
            registry.records,
            [(1, json!({ "reply": id, "ms": 5 }))],
            "seed {seed}"
        );
        // The requester got its Response.
        assert!(
            recorder
                .delivered()
                .any(|e| matches!(e.route, Route::Response { .. })
                    && matches!(e.msg, Msg::JobDone(_))),
            "seed {seed}"
        );
    }
}

/// (h) A Command whose `Serialize` skips a field records without it:
/// redaction survives.
#[test]
fn h_a_skipped_field_is_not_recorded() {
    for seed in SEEDS {
        let login = Login {
            user: "ada".into(),
            password: "hunter2".into(),
        };
        // `Debug` would print it.
        assert!(format!("{login:?}").contains("hunter2"));
        let app = App::builder().add_plugin(gives(vec![login]));
        let w = record(app, seed);
        assert_eq!(w.records, [(0, json!({ "user": "ada" }))], "seed {seed}");
        assert!(
            !w.records
                .iter()
                .any(|(_, v)| v.to_string().contains("hunter2"))
        );
    }
}
