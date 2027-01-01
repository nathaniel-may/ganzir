//! Plugin checks use the finished application's declared wiring before delivery.
// design-basis:plugin-preflight

#![deny(dead_code)]
#![allow(clippy::expect_used, clippy::panic, reason = "tests")]

extern crate alloc;

use alloc::borrow::Cow;
use alloc::rc::Rc;
use core::convert::Infallible;
use core::fmt::Debug;
use core::marker::PhantomData;
use core::num::NonZeroU32;

use ganzir::{
    Adapter, Answer, App, AppBuilder, Cancel, Cancellation, ChoicePoint, Contains, DriverSettings,
    Ecosystem, Envelope, Kind, Logic, LogicDefinition, Out, PluginId, Plugins, PreflightError,
    Reply, RequestId, Roster, Start, Started, Starting, Stopping, Wiring, Witness,
};

enum Here {}

impl Ecosystem for Here {
    type Cx<O> = ();
    type Hub<M> = ();
    type Instant = u64;
    type Duration = u64;

    fn after(at: u64, duration: u64) -> u64 {
        at.saturating_add(duration)
    }
}

impl<M: 'static> ganzir::Executes<M> for Here {
    fn execute<A: Adapter<Ecosystem = Self>>(_: &mut (), _: PluginId, _: &mut A, _: A::Command)
    where
        M: Contains<A::Outcome>,
    {
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Tick;
#[derive(Debug, Clone, PartialEq, Eq)]
struct Query;
#[derive(Debug, Clone, PartialEq, Eq)]
struct ResultReady;
#[derive(Debug, Clone, PartialEq, Eq)]
struct Finished;

ganzir_macros::fact!(Tick);
ganzir_macros::request!(Query => ResultReady);
ganzir_macros::outcome!(Finished);
ganzir_macros::messages! {
    enum Msg { Tick(Tick), Query(Query), ResultReady(ResultReady), Finished(Finished) }
}

/// Counts deliveries from inside a plugin, so a test can show there were none.
#[expect(
    clippy::disallowed_types,
    reason = "a test looks at the count while the application holds it"
)]
type Count = core::cell::Cell<usize>;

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

struct Check {
    reason: Option<String>,
    deliveries: Rc<Count>,
}

impl LogicDefinition for Check {
    type Command = Infallible;
    type Outcome = Infallible;

    fn name() -> Cow<'static, str> {
        "check".into()
    }

    fn check(&self, id: PluginId, roster: &Roster) -> Vec<String> {
        assert!(roster.handles::<Starting>(id));
        self.reason.iter().cloned().collect()
    }
}

impl Logic<Msg> for Check {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|this: &mut Self, _: &Starting, _: &mut Out<Msg, Self>| {
            this.deliveries.set(this.deliveries.get() + 1);
        });
    }
}

struct Work {
    reject: bool,
}

impl LogicDefinition for Work {
    type Command = ();
    type Outcome = Finished;

    fn name() -> Cow<'static, str> {
        "work".into()
    }

    fn check(&self, id: PluginId, roster: &Roster) -> Vec<String> {
        assert!(roster.is_logic::<Self>(id));
        if self.reject {
            return vec!["enable work".into(), "set its deadline".into()];
        }
        Vec::new()
    }
}

impl Logic<Msg> for Work {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Starting, _: &mut Out<Msg, Self>| {})
            .on(|_: &mut Self, _: &Started, _: &mut Out<Msg, Self>| {})
            .on(|_: &mut Self, _: &Stopping, _: &mut Out<Msg, Self>| {})
            .on(|_: &mut Self, _: &Tick, _: &mut Out<Msg, Self>| {})
            .on(|_: &mut Self, _: &Query, _: Reply<Query>, _: &mut Out<Msg, Self>| {})
            .on(|_: &mut Self, _: Reply<Query>, _: &mut Out<Msg, Self>| {})
            .on(|_: &mut Self, _: &Finished, _: &mut Out<Msg, Self>| {});
    }
}

struct Worker;

impl Adapter for Worker {
    type Ecosystem = Here;
    type Command = ();
    type Outcome = Finished;

    fn execute(&mut self, (): (), _: &mut ()) {}
}

struct Client;

impl LogicDefinition for Client {
    type Command = Infallible;
    type Outcome = Infallible;

    fn name() -> Cow<'static, str> {
        "client".into()
    }

    fn check(&self, id: PluginId, roster: &Roster) -> Vec<String> {
        assert!(roster.handles::<ResultReady>(id));
        assert!(!roster.handles::<Query>(id));
        assert!(!roster.handles::<Cancellation>(id));
        assert!(roster.is_logic::<Self>(id));
        assert!(roster.inputs(id).eq([("ResultReady", Kind::Response)]));
        let worker = roster
            .labels()
            .find(|label| roster.is_logic::<Work>(label.id));
        let Some(worker) = worker else {
            return vec!["add a Work plugin".into()];
        };
        assert_work_inputs(roster, worker.id);
        Vec::new()
    }
}

impl Logic<Msg> for Client {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: Answer<'_, Query>, _: RequestId<Query>, _: &mut Out<Msg, Self>| {});
    }
}

fn assert_work_inputs(roster: &Roster, id: PluginId) {
    assert!(roster.inputs(id).eq([
        ("Starting", Kind::Fact),
        ("Started", Kind::Fact),
        ("Stopping", Kind::Fact),
        ("Tick", Kind::Fact),
        ("Query", Kind::Request),
        ("Finished", Kind::Outcome),
    ]));
    assert!(roster.handles::<Starting>(id));
    assert!(roster.handles::<Started>(id));
    assert!(roster.handles::<Stopping>(id));
    assert!(roster.handles::<Tick>(id));
    assert!(roster.handles::<Query>(id));
    assert!(roster.handles::<Finished>(id));
    assert!(!roster.handles::<ResultReady>(id));
    assert!(!roster.handles::<Cancel>(id));
    assert!(!roster.handles::<Cancellation>(id));
    assert!(!roster.is_logic::<Quiet>(id));
}

struct Broken;

impl LogicDefinition for Broken {
    type Command = Infallible;
    type Outcome = Infallible;

    fn name() -> Cow<'static, str> {
        "broken".into()
    }
}

impl Logic<Msg> for Broken {
    fn wire(w: &mut Wiring<Self, Msg>) {
        let on_tick = |_: &mut Self, _: &Tick, _: &mut Out<Msg, Self>| {};
        w.on(on_tick).on(on_tick);
    }
}

#[test]
fn the_check_finds_the_same_problem_at_every_plugin_position() {
    let deliveries = Rc::new(Count::new(0));
    let reason = String::from("choose an index");
    let check = || Check {
        reason: Some(reason.clone()),
        deliveries: Rc::clone(&deliveries),
    };

    fn assert_rejection(app: AppBuilder<Here, Msg, impl Plugins<Here, Msg>>, index: usize) {
        let report = app.build().expect_err("the index is missing");
        let [PreflightError::Rejected { plugin, reason }] = report.errors.as_slice() else {
            panic!("{report}");
        };
        assert_eq!(plugin.id.index(), index);
        assert_eq!(plugin.name, "check");
        assert_eq!(reason, "choose an index");
    }

    assert_rejection(
        App::builder()
            .add_plugin(check())
            .add_plugin(Quiet)
            .add_plugin(Quiet),
        0,
    );
    assert_rejection(
        App::builder()
            .add_plugin(Quiet)
            .add_plugin(check())
            .add_plugin(Quiet),
        1,
    );
    assert_rejection(
        App::builder()
            .add_plugin(Quiet)
            .add_plugin(Quiet)
            .add_plugin(check()),
        2,
    );
}

#[test]
fn pure_and_adapted_findings_accompany_wiring_errors() {
    let deliveries = Rc::new(Count::new(0));
    let app = App::<Here, Msg>::builder()
        .add_plugin_as(
            "renamed",
            Check {
                reason: Some("choose an index".into()),
                deliveries: Rc::clone(&deliveries),
            },
        )
        .add_plugin(Broken)
        .add_plugin((Work { reject: true }, Worker));
    let report = app.build().expect_err("all three plugins have problems");
    let [
        PreflightError::WiredTwice {
            plugin: broken,
            message,
        },
        PreflightError::Rejected {
            plugin: pure,
            reason: first,
        },
        PreflightError::Rejected {
            plugin: adapted,
            reason: second,
        },
        PreflightError::Rejected {
            plugin: same_adapter,
            reason: third,
        },
    ] = report.errors.as_slice()
    else {
        panic!("{report}");
    };
    assert_eq!((broken.name.as_ref(), *message), ("broken", "Tick"));
    assert_eq!(
        (pure.id.index(), pure.name.as_ref(), first.as_str()),
        (0, "renamed", "choose an index")
    );
    assert_eq!(
        (adapted.id.index(), adapted.name.as_ref(), second.as_str()),
        (2, "work", "enable work")
    );
    assert_eq!(same_adapter, adapted);
    assert_eq!(third, "set its deadline");
}

#[test]
fn building_refuses_a_rejected_application_without_delivery() {
    let deliveries = Rc::new(Count::new(0));
    let app = App::<Here, Msg>::builder().add_plugin(Check {
        reason: Some("choose an index".into()),
        deliveries: Rc::clone(&deliveries),
    });
    let report = app.build().expect_err("the index is missing");
    let [PreflightError::Rejected { plugin, reason }] = report.errors.as_slice() else {
        panic!("{report}");
    };
    assert_eq!(plugin.name, "check");
    assert_eq!(reason, "choose an index");
    assert_eq!(deliveries.get(), 0);
}

#[test]
fn same_type_and_name_checks_use_their_own_config_and_position() {
    let deliveries = Rc::new(Count::new(0));
    let app = App::<Here, Msg>::builder()
        .add_plugin(Check {
            reason: None,
            deliveries: Rc::clone(&deliveries),
        })
        .add_plugin(Check {
            reason: Some("choose an index".into()),
            deliveries: Rc::clone(&deliveries),
        });
    let report = app.build().expect_err("the second instance lacks an index");
    let [PreflightError::Rejected { plugin, reason }] = report.errors.as_slice() else {
        panic!("{report}");
    };
    assert_eq!(plugin.id.index(), 1);
    assert_eq!(plugin.name, "check");
    assert_eq!(reason, "choose an index");
}

#[derive(Default)]
struct Keep(Option<Roster>);

impl Witness<Msg> for Keep {
    fn started(&mut self, start: &Start<'_>) {
        self.0 = Some(start.roster.clone());
    }

    fn delivered(&mut self, _: &Envelope<Msg>) {}
    fn commanded<C: Debug>(&mut self, _: PluginId, _: &C) {}
    fn chose(&mut self, _: &ChoicePoint<'_>, _: usize) {}
}

fn witness_roster(app: AppBuilder<Here, Msg, impl Plugins<Here, Msg>>) -> Roster {
    let mut driver = app
        .build()
        .expect("the worker is fully wired")
        .into_driver();
    let mut keep = Keep::default();
    driver.start(
        &mut keep,
        DriverSettings {
            starting_deadline: None,
            stopping_deadline: None,
            quantum: NonZeroU32::MIN,
        },
    );
    keep.0.expect("the Witness received the roster")
}

#[test]
fn preflight_and_witness_rosters_expose_the_declared_inputs() {
    let app = App::<Here, Msg>::builder()
        .add_plugin(Client)
        .add_plugin_as("work", Quiet)
        .add_plugin((Work { reject: false }, Worker));
    let roster = witness_roster(app);
    let [client, quiet, worker]: [&_; 3] = roster
        .labels()
        .collect::<Vec<_>>()
        .try_into()
        .expect("three plugins");
    assert_eq!(quiet.name, worker.name);
    assert!(roster.is_logic::<Quiet>(quiet.id));
    assert!(roster.is_logic::<Work>(worker.id));
    assert!(roster.handles::<ResultReady>(client.id));
    assert!(!roster.handles::<Finished>(quiet.id));
    assert!(roster.inputs(quiet.id).next().is_none());
    assert!(
        roster
            .inputs(client.id)
            .eq([("ResultReady", Kind::Response)])
    );
    assert_work_inputs(&roster, worker.id);
    assert!(
        witness_roster(App::builder())
            .inputs(worker.id)
            .next()
            .is_none()
    );
}

fn assert_distinct_logic_types<A, B>(first: A, second: B)
where
    A: Logic<Msg, Command = Infallible, Outcome = Infallible>,
    B: Logic<Msg, Command = Infallible, Outcome = Infallible>,
{
    let roster = witness_roster(App::builder().add_plugin(first).add_plugin(second));
    let [first, second]: [&_; 2] = roster
        .labels()
        .collect::<Vec<_>>()
        .try_into()
        .expect("two plugins");
    assert_eq!(first.name, second.name);
    assert!(roster.is_logic::<A>(first.id));
    assert!(!roster.is_logic::<B>(first.id));
    assert!(!roster.is_logic::<A>(second.id));
    assert!(roster.is_logic::<B>(second.id));
}

struct Generic<T>(PhantomData<T>);

impl<T: 'static> LogicDefinition for Generic<T> {
    type Command = Infallible;
    type Outcome = Infallible;

    fn name() -> Cow<'static, str> {
        "generic".into()
    }
}

impl<T: 'static> Logic<Msg> for Generic<T> {
    fn wire(_: &mut Wiring<Self, Msg>) {}
}

#[test]
fn logic_matching_distinguishes_generic_arguments() {
    assert_distinct_logic_types(Generic::<u8>(PhantomData), Generic::<u16>(PhantomData));
}

#[test]
fn logic_matching_distinguishes_same_named_types_from_sibling_blocks() {
    macro_rules! local_logic {
        () => {{
            struct LocalLogic;

            impl LogicDefinition for LocalLogic {
                type Command = Infallible;
                type Outcome = Infallible;

                fn name() -> Cow<'static, str> {
                    "local".into()
                }
            }

            impl Logic<Msg> for LocalLogic {
                fn wire(_: &mut Wiring<Self, Msg>) {}
            }

            LocalLogic
        }};
    }

    assert_distinct_logic_types(local_logic!(), local_logic!());
}
