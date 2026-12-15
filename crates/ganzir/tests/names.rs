//! Plugin names: any string is a name,
//! two plugins may share one, `add_plugin_as` overrides it, every report
//! names plugins by a `PluginLabel` that tells same-named plugins apart, and
//! every Witness gets the roster when the instance starts.
// design-basis:plugin-names, design-basis:admission

#![allow(clippy::expect_used, clippy::panic, reason = "tests")]

extern crate alloc;

use alloc::borrow::Cow;
use core::any::type_name;
use core::convert::Infallible;
use core::fmt::Debug;
use core::num::NonZeroU32;

use ganzir::{
    Adapter, App, AppBuilder, ChoicePoint, Contains, DriverSettings, Ecosystem, Envelope,
    ExitReason, Logic, LogicDefinition, Miswired, Out, PluginId, PluginLabel, PluginOrder,
    PreflightError, Progress, Roster, Start, Starting, Wiring, Witness,
};

/// An Ecosystem with no adapters, for driving an application by hand.
pub enum Here {}
impl Ecosystem for Here {
    type Cx<O> = ();
    type Hub<M> = ();
    type Instant = u64;
    type Duration = u64;
    fn after(at: u64, d: u64) -> u64 {
        at.saturating_add(d)
    }
}

impl<M: 'static> ganzir::Executes<M> for Here {
    fn execute<A: Adapter<Ecosystem = Self>>(_: &mut (), _: PluginId, _: &mut A, _: A::Command)
    where
        M: Contains<A::Outcome>,
    {
    }
}

/// The settings every test here starts with unless it says otherwise. The
/// kernel has no defaults, so a test states every setting.
fn settings() -> DriverSettings<Here> {
    DriverSettings {
        starting_deadline: None,
        stopping_deadline: Some(25_000),
        quantum: NonZeroU32::MIN,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ping;
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pong;
ganzir_macros::request!(Ping => Pong);
ganzir_macros::messages! { pub enum Msg { Ping(Ping), Pong(Pong) } }

/// Pure logics that wire nothing, each declaring the name given.
macro_rules! named {
    ($($logic:ident = $name:expr),+ $(,)?) => {$(
        pub struct $logic;
        impl LogicDefinition for $logic {
            type Command = Infallible;
            type Outcome = Infallible;
            fn name() -> Cow<'static, str> {
                $name.into()
            }
        }
        impl Logic<Msg> for $logic {
            fn wire(_: &mut Wiring<Self, Msg>) {}
        }
    )+};
}
named!(
    WorkOrders = "work-orders",
    OtherWorkOrders = "work-orders",
    Core = "core",
    Empty = "",
    Snake = "Work_Orders",
    Quiet = "quiet",
);

/// Handles `Pong`, so sends `Ping`, which nothing handles.
pub struct Asker;
impl LogicDefinition for Asker {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> Cow<'static, str> {
        "asker".into()
    }
}
impl Logic<Msg> for Asker {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(
            |_: &mut Self,
             _: ganzir::Answer<'_, Ping>,
             _: ganzir::RequestId<Ping>,
             _: &mut Out<Msg, Self>| {},
        );
    }
}

/// Holds Starting forever.
pub struct Holder;
impl LogicDefinition for Holder {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> Cow<'static, str> {
        "holder".into()
    }
}
impl Logic<Msg> for Holder {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Starting, out: &mut Out<Msg, Self>| {
            let _ = out.hold("forever");
        });
    }
}

/// Sends a `Ping` on Starting without handling its `Pong`.
pub struct Deaf;
impl LogicDefinition for Deaf {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> Cow<'static, str> {
        "deaf".into()
    }
}
impl Logic<Msg> for Deaf {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Starting, out: &mut Out<Msg, Self>| {
            let _ = out.request(Ping);
        });
    }
}

/// Keeps the roster the Witness is given at start.
#[derive(Default)]
struct Keep(Option<Roster>);
impl<M> Witness<M> for Keep {
    fn started(&mut self, start: &Start<'_>) {
        self.0 = Some(start.roster.clone());
    }
    fn delivered(&mut self, _: &Envelope<M>) {}
    fn commanded<C: Debug>(&mut self, _: PluginId, _: &C) {}
    fn chose(&mut self, _: &ChoicePoint<'_>, _: usize) {}
}

/// Starts `app` and steps it until it exits, returning the exit and the
/// roster its Witness was given.
fn run<P: ganzir::Plugins<Here, Msg>>(
    app: AppBuilder<Here, Msg, P>,
    settings: DriverSettings<Here>,
) -> (ExitReason, Roster) {
    let mut driver = app.build().expect("preflight").into_driver();
    let mut keep = Keep::default();
    driver.start(&mut keep, settings);
    let roster = keep.0.take().expect("started was called");
    let mut now = 0;
    for _ in 0..100 {
        match driver.step(now, core::iter::empty(), &mut keep, &mut PluginOrder) {
            Progress::Delivered { .. } => {}
            Progress::Idle { wake_at: Some(at) } => now = at,
            Progress::Idle { wake_at: None } => driver.request_shutdown(),
            Progress::Exited(reason) => return (reason, roster),
        }
    }
    panic!("the instance never exited")
}

/// Every plugin's label, from the roster.
fn labels(roster: &Roster) -> Vec<PluginLabel> {
    roster
        .iter()
        .map(|(id, _)| roster.label(id).expect("a plugin in the roster"))
        .collect()
}

#[test]
fn two_plugins_with_one_name_pass_preflight_and_run() {
    let app = || {
        App::<Here, Msg>::builder()
            .add_plugin(WorkOrders)
            .add_plugin(OtherWorkOrders)
            .add_plugin_as("work-orders", Quiet)
    };
    assert_eq!(app().build().err(), None);
    let (exit, roster) = run(app(), settings());
    assert_eq!(exit, ExitReason::Clean, "{exit}");
    let names: Vec<_> = roster.iter().map(|(_, n)| n).collect();
    assert_eq!(names, ["work-orders"; 3]);
}

#[test]
fn any_string_is_a_name() {
    let long = "a".repeat(100);
    for name in ["core", "", "Work_Orders", long.as_str()] {
        let app = App::<Here, Msg>::builder().add_plugin_as(name.to_owned(), Quiet);
        assert_eq!(app.build().err(), None, "{name:?}");
    }
    // A declared name passes the same way.
    let app = App::<Here, Msg>::builder()
        .add_plugin(Core)
        .add_plugin(Empty)
        .add_plugin(Snake);
    assert_eq!(app.build().err(), None);
}

#[test]
fn a_label_prints_the_position_the_name_and_the_type_path() {
    let (_, roster) = run(
        App::builder()
            .add_plugin(Quiet)
            .add_plugin_as("", WorkOrders),
        settings(),
    );
    let printed: Vec<_> = labels(&roster).iter().map(ToString::to_string).collect();
    assert_eq!(
        printed,
        [
            format!("#0 quiet ({})", type_name::<Quiet>()),
            format!("#1  ({})", type_name::<WorkOrders>()),
        ]
    );
}

#[test]
fn a_preflight_error_tells_two_same_named_plugins_apart() {
    // Two plugins named `twin` both send `Ping`, which nobody handles.
    let report = App::<Here, Msg>::builder()
        .add_plugin_as("twin", Asker)
        .add_plugin_as("twin", Asker)
        .build()
        .expect_err("Ping has no handler");
    let [PreflightError::MissingRequestHandler { request, senders }] = report.errors.as_slice()
    else {
        panic!("{report}");
    };
    assert_eq!(*request, "Ping");
    let [first, second] = senders.as_slice() else {
        panic!("{report}");
    };
    assert_eq!(
        (first.name.as_ref(), second.name.as_ref()),
        ("twin", "twin")
    );
    assert_ne!(first.to_string(), second.to_string());
    let asker = type_name::<Asker>();
    assert_eq!(
        report.errors.first().map(ToString::to_string).as_deref(),
        Some(
            format!(
                "no plugin handles Request `Ping` (sent by `#0 twin ({asker})`, `#1 twin ({asker})`, which handle its Response)"
            )
            .as_str()
        )
    );
}

#[test]
fn a_miswired_exit_tells_two_same_named_plugins_apart() {
    // Both are named `twin`; only the second sends a Ping it cannot take
    // the Pong for.
    let (exit, roster) = run(
        App::builder()
            .add_plugin_as("twin", Quiet)
            .add_plugin_as("twin", Deaf),
        settings(),
    );
    let ExitReason::Miswired(Miswired::UnhandledResponse { plugin, .. }) = &exit else {
        panic!("{exit}");
    };
    let [quiet, deaf] = labels(&roster).try_into().expect("two plugins");
    assert_eq!(plugin, &deaf);
    assert_ne!(plugin.to_string(), quiet.to_string());
    assert_eq!(
        exit.to_string(),
        format!(
            "miswired: `#1 twin ({})` sent Request `Ping` but wires no `Answer<'_, Ping>` handler for its Response `Pong`, which would reach nobody",
            type_name::<Deaf>()
        )
    );
}

#[test]
fn the_roster_label_is_the_label_in_the_kernels_reports() {
    let settings = DriverSettings {
        starting_deadline: Some(5),
        ..settings()
    };
    let (exit, roster) = run(
        App::builder()
            .add_plugin_as("setup", Quiet)
            .add_plugin_as("setup", Holder),
        settings,
    );
    let ExitReason::StartupDeadlineExceeded { outstanding } = &exit else {
        panic!("{exit}");
    };
    let [hold] = outstanding.as_slice() else {
        panic!("{exit}");
    };
    assert_eq!(hold.label, "forever");
    assert_eq!(roster.label(hold.plugin.id).as_ref(), Some(&hold.plugin));
    assert_eq!(hold.plugin.id.index(), 1);
}

/// Records each start-up call in order, with the roster's names.
#[derive(Default)]
struct StartLog {
    calls: Vec<String>,
}
impl<M> Witness<M> for StartLog {
    fn chose(&mut self, _: &ChoicePoint<'_>, _: usize) {}
    fn started(&mut self, start: &Start<'_>) {
        let names: Vec<_> = start
            .roster
            .iter()
            .map(|(id, n)| format!("{}={n}", id.index()))
            .collect();
        self.calls.push(format!("started {}", names.join(" ")));
    }
    fn delivered(&mut self, _: &Envelope<M>) {}
    fn commanded<C: Debug>(&mut self, _: PluginId, _: &C) {}
}

#[test]
fn the_roster_is_given_once_with_overrides_in_plugin_order() {
    let mut driver = App::<Here, Msg>::builder()
        .add_plugin(WorkOrders)
        .add_plugin_as("work-orders-mirror", OtherWorkOrders)
        .add_plugin(Quiet)
        .build()
        .expect("preflight")
        .into_driver();
    let mut log = StartLog::default();
    assert!(driver.start(&mut log, settings()));
    // A second start changes nothing, and gives no roster.
    assert!(!driver.start(&mut log, settings()));
    assert_eq!(
        log.calls,
        ["started 0=work-orders 1=work-orders-mirror 2=quiet",]
    );
}

#[test]
fn the_roster_looks_up_names_by_id() {
    let (_, roster) = run(
        App::builder()
            .add_plugin(Quiet)
            .add_plugin_as("loud", Snake),
        settings(),
    );
    let ids: Vec<_> = roster.iter().map(|(id, _)| id).collect();
    let names: Vec<_> = ids.iter().map(|&id| roster.name(id)).collect();
    assert_eq!(names, [Some("quiet"), Some("loud")]);
}
