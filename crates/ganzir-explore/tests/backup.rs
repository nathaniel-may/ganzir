//! An Outcome that only its own absence lets another one overtake: the
//! application turns to a backup bank when the first one hasn't answered.
#![deny(dead_code)]
#![allow(clippy::expect_used, clippy::panic, reason = "tests")]

extern crate alloc;

use alloc::borrow::Cow;

use ganzir::{
    Adapter, App, AppBuilder, Logic, LogicDefinition, Out, Plugins, ShutdownRequested, Started,
    Wiring,
};
use ganzir_ecosystem_sim::{Sim, SimCx};
use ganzir_explore::{FailureKind, Fault, Settings, Shared, explore};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paid;
ganzir_macros::outcome!(Paid);
/// One more look whether the first bank has answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Look(u32);
ganzir_macros::fact!(Look);
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UseBackup;
ganzir_macros::fact!(UseBackup);
ganzir_macros::messages! {
    pub enum Msg { Paid(Paid), Look(Look), UseBackup(UseBackup) }
}

/// Pays at the first bank, and turns to the backup after three looks.
#[derive(Default)]
struct First {
    answered: bool,
}
struct Backup;

impl LogicDefinition for First {
    type Command = ();
    type Outcome = Paid;
    fn name() -> Cow<'static, str> {
        "first".into()
    }
}
impl LogicDefinition for Backup {
    type Command = ();
    type Outcome = Paid;
    fn name() -> Cow<'static, str> {
        "backup".into()
    }
}

impl Logic<Msg> for First {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
            out.command(());
            out.send(Look(1));
        })
        .on(|this: &mut Self, look: &Look, out: &mut Out<Msg, Self>| {
            if this.answered {
                out.send(ShutdownRequested);
            } else if look.0 < 3 {
                out.send(Look(look.0 + 1));
            } else {
                out.send(UseBackup);
            }
        })
        .on(|this: &mut Self, _: &Paid, _: &mut Out<Msg, Self>| this.answered = true);
    }
}
impl Logic<Msg> for Backup {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &UseBackup, out: &mut Out<Msg, Self>| out.command(()))
            .on(|_: &mut Self, _: &Paid, out: &mut Out<Msg, Self>| out.send(ShutdownRequested));
    }
}

/// A bank that answers at once.
struct Bank {
    name: &'static str,
    payments: Shared<Vec<&'static str>>,
}
impl Adapter for Bank {
    type Ecosystem = Sim;
    type Command = ();
    type Outcome = Paid;
    fn execute(&mut self, (): (), cx: &mut SimCx<Paid>) {
        self.payments.change(cx, |all| all.push(self.name));
        cx.submit_now(Paid);
    }
}

fn application(
    payments: Shared<Vec<&'static str>>,
) -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>> {
    let bank = |name| Bank {
        name,
        payments: payments.clone(),
    };
    App::builder()
        .add_plugin((First::default(), bank("first")))
        .add_plugin((Backup, bank("backup")))
}

#[test]
fn a_late_outcome_is_tried_although_nothing_follows_it_when_it_is_on_time() {
    let settings = Settings::default()
        .power_stays_on()
        .never_stopped()
        .one_instance();
    let pays_once = |settings: &Settings| {
        explore("pays_once", settings, |trial| {
            assert_eq!(trial.run(vec![], application), ["first"]);
        })
    };
    pays_once(&settings.clone().faults(0)).unwrap_or_else(|f| panic!("{f}"));

    let failure = pays_once(&settings).expect_err("the backup pays again");
    assert_eq!(failure.kind(), FailureKind::Body, "{failure}");
    let plan = failure.plan().expect("a run failed");
    assert!(
        matches!(plan.faults[..], [f] if matches!(f.fault, Fault::LateOutcome { .. })),
        "{failure}"
    );
}
