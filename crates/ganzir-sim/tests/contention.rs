//! Two handlers of one Fact give Commands to adapters that
//! contend for a shared simulated store. With Command execution a choice
//! point, the seed decides which adapter writes first; and a recorded run's
//! choices replay it exactly.
// design-basis:choice-points
#![allow(clippy::expect_used, clippy::panic, reason = "tests")]

extern crate alloc;

use alloc::collections::BTreeSet;
use alloc::rc::Rc;
use alloc::vec::Vec;

use ganzir::{
    Adapter, App, AppBuilder, ChoicePoint, ExitReason, Logic, LogicDefinition, Out, Pick, Plugins,
    Scheduler, Starting, Wiring,
};
use ganzir_ecosystem_sim::{Sim, SimCx, VirtualTime};
use ganzir_sim::{
    ChoiceKind, Record, Recorder, Replay, Seeded, SimConfig, SimExit, run, run_replay,
    run_scheduled,
};

/// Outcome: the adapter wrote to the store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wrote {
    pub who: usize,
}
ganzir_macros::outcome!(Wrote);
ganzir_macros::messages! { pub enum Msg { Wrote(Wrote) } }

/// The shared store: who wrote, in order. Shared only between the two
/// adapters, which are test code, not logic.
#[expect(
    clippy::disallowed_types,
    reason = "two adapters of one test contend for it"
)]
type Store = Rc<core::cell::RefCell<Vec<usize>>>;

/// On Starting, tells its adapter to write.
struct Writer;
impl LogicDefinition for Writer {
    type Command = ();
    type Outcome = Wrote;
    fn name() -> alloc::borrow::Cow<'static, str> {
        "writer".into()
    }
}
impl Logic<Msg> for Writer {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Starting, out: &mut Out<Msg, Self>| out.command(()))
            .on(|_: &mut Self, _: &Wrote, _: &mut Out<Msg, Self>| {});
    }
}

/// Writes its plugin's number to the store, and reports it.
struct StoreWriter {
    who: usize,
    store: Store,
}
impl Adapter for StoreWriter {
    type Ecosystem = Sim;
    type Command = ();
    type Outcome = Wrote;
    fn execute(&mut self, _: (), cx: &mut SimCx<Wrote>) {
        self.store.borrow_mut().push(self.who);
        cx.submit_now(Wrote { who: self.who });
    }
}

fn application(store: &Store) -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>> {
    App::builder()
        .add_plugin_as(
            "a",
            (
                Writer,
                StoreWriter {
                    who: 0,
                    store: store.clone(),
                },
            ),
        )
        .add_plugin_as(
            "b",
            (
                Writer,
                StoreWriter {
                    who: 1,
                    store: store.clone(),
                },
            ),
        )
}

fn cfg(seed: u64) -> SimConfig {
    SimConfig {
        seed,
        shutdown_at: Some(VirtualTime(10)),
        ..SimConfig::default()
    }
}

/// Seeded everywhere except Commands, which run in plugin order: the sim
/// before the Command choice point, which shuffled only handlers and flows.
struct OldSim(Seeded);
impl Scheduler for OldSim {
    fn choose(&mut self, p: &ChoicePoint<'_>) -> Pick {
        match p {
            ChoicePoint::Command { .. } => Pick::Index(0),
            _ => self.0.choose(p),
        }
    }
}

#[test]
fn the_seed_decides_which_adapter_writes_first() {
    let mut first_new = BTreeSet::new();
    let mut first_old = BTreeSet::new();
    for seed in 0..32 {
        let store = Store::default();
        let out = run(
            application(&store).build().expect("preflight"),
            cfg(seed),
            &mut Recorder::new(),
        );
        assert_eq!(out.exit, SimExit::Exited(ExitReason::Clean), "{out}");
        first_new.insert(*store.borrow().first().expect("a write"));

        let store = Store::default();
        let out = run_scheduled(
            application(&store).build().expect("preflight"),
            cfg(seed),
            &(),
            &mut Recorder::new(),
            &mut OldSim(Seeded::new(seed)),
        );
        assert_eq!(out.exit, SimExit::Exited(ExitReason::Clean), "{out}");
        first_old.insert(*store.borrow().first().expect("a write"));
    }
    assert_eq!(first_new, BTreeSet::from([0, 1]));
    // Without the Command choice point, plugin order always wins.
    assert_eq!(first_old, BTreeSet::from([0]));
}

#[test]
fn a_recorded_runs_choices_replay_its_writes_exactly() {
    for seed in 0..16 {
        let store = Store::default();
        let mut rec = Recorder::new();
        let _ = run(
            application(&store).build().expect("preflight"),
            cfg(seed),
            &mut rec,
        );
        let writes = store.borrow().clone();

        let replayed = Store::default();
        let mut again = Recorder::new();
        let out = run_replay(
            application(&replayed).build().expect("preflight"),
            &mut Replay::from(rec.runs().expect("a sim recording").first().expect("a run")),
            &(),
            &mut again,
        );
        assert_eq!(out.exit, SimExit::Exited(ExitReason::Clean), "{out}");
        assert_eq!(again.records, rec.records, "seed {seed}");
        assert_eq!(writes, *replayed.borrow(), "seed {seed}");
    }
}

#[test]
fn replay_stops_before_executing_a_diverged_command_choice()
-> Result<(), Box<dyn core::error::Error>> {
    assert_replay_stops_before_adapter_calls(cfg(0))
}

#[test]
fn replay_reports_command_divergence_on_the_last_allowed_step()
-> Result<(), Box<dyn core::error::Error>> {
    assert_replay_stops_before_adapter_calls(SimConfig {
        max_steps: 1,
        ..cfg(0)
    })
}

fn assert_replay_stops_before_adapter_calls(
    config: SimConfig,
) -> Result<(), Box<dyn core::error::Error>> {
    let store = Store::default();
    let mut recorded = Recorder::new();
    let _ = run(application(&store).build()?, config, &mut recorded);
    let first_command_choice = recorded
        .records
        .iter()
        .position(|record| {
            matches!(
                record,
                Record::Chose {
                    kind: ChoiceKind::Command,
                    ..
                }
            )
        })
        .ok_or("expected a Command choice")?;
    let prefix = recorded
        .records
        .get(..first_command_choice)
        .ok_or("expected a recorded prefix")?;
    let choices_before_command = prefix
        .iter()
        .filter(|record| matches!(record, Record::Chose { .. }))
        .count();
    let commands_executed = store.borrow().len();
    assert_eq!(commands_executed, 2);

    let runs = recorded.runs()?;
    let recorded_run = runs.first().ok_or("expected a recorded run")?;
    let mut replay = Replay::new(config, recorded_run.choices().take(choices_before_command));
    let replayed = Store::default();
    let mut witness = Recorder::new();
    let out = run_replay(
        application(&replayed).build()?,
        &mut replay,
        &(),
        &mut witness,
    );
    let SimExit::Diverged(divergence) = out.exit else {
        return Err("expected replay divergence".into());
    };
    assert_eq!(divergence.step, 0);
    assert_eq!(divergence.choice, choices_before_command);
    assert_eq!(divergence.recorded, None);
    assert_eq!(divergence.offered, Some((ChoiceKind::Command, 2)));
    assert_eq!(witness.records, prefix);
    assert_eq!(
        replayed.borrow().len(),
        0,
        "adapter execute calls after divergence"
    );
    Ok(())
}

#[test]
fn scheduled_command_halt_is_reported_at_the_step_limit() -> Result<(), Box<dyn core::error::Error>>
{
    struct StopAtCommand;

    impl Scheduler for StopAtCommand {
        fn choose(&mut self, point: &ChoicePoint<'_>) -> Pick {
            match point {
                ChoicePoint::Command { .. } => Pick::Halt,
                _ => Pick::Index(0),
            }
        }
    }

    let config = SimConfig {
        max_steps: 1,
        ..cfg(0)
    };
    let store = Store::default();
    let out = run_scheduled(
        application(&store).build()?,
        config,
        &(),
        &mut Recorder::new(),
        &mut StopAtCommand,
    );
    assert_eq!(out.exit, SimExit::Exited(ExitReason::Halted));
    assert!(store.borrow().is_empty());
    Ok(())
}
