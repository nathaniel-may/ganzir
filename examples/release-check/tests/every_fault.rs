//! One example test, run again under every fault: the power goes, the
//! application freezes, an Outcome arrives late, an operator stops the instance,
//! a second one is at work.

#![deny(dead_code)]

use ganzir::{Adapter, App, AppBuilder, Plugins};
use ganzir_ecosystem_sim::{Sim, SimCx};
use ganzir_explore::{Settings, Shared, Trial, explore};
use release_check::{CheckReport, Msg, ReleaseCommand, ReleaseGate, ReleaseOutcome, Revision};

const CANDIDATE: Revision = Revision("b2c4e6f");

/// Everything outside the application. It outlives an instance.
#[derive(Debug, Hash)]
struct World {
    report: CheckReport,
    released: Vec<Revision>,
}

/// A check service that also releases, and ignores a repeated release.
struct SimService {
    world: Shared<World>,
}

impl Adapter for SimService {
    type Ecosystem = Sim;
    type Command = ReleaseCommand;
    type Outcome = ReleaseOutcome;

    fn execute(&mut self, command: ReleaseCommand, cx: &mut SimCx<ReleaseOutcome>) {
        let outcome = self.world.change(cx, |w| match command {
            ReleaseCommand::ReadCheck => ReleaseOutcome::CheckRead(w.report.clone()),
            ReleaseCommand::Release(revision) => {
                if !w.released.contains(&revision) {
                    w.released.push(revision);
                }
                ReleaseOutcome::Done
            }
            ReleaseCommand::Refuse(_) => ReleaseOutcome::Done,
        });
        cx.submit_now(outcome);
    }
}

fn application(world: Shared<World>) -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>> {
    App::builder().add_plugin((ReleaseGate::new(CANDIDATE), SimService { world }))
}

#[ganzir_explore::test]
fn a_passing_check_releases_the_candidate(trial: Trial) {
    let world = World {
        report: CheckReport::Passed(CANDIDATE),
        released: vec![],
    };
    let end = trial.run(world, application);
    assert_eq!(end.released, [CANDIDATE]);
}

/// The same service, but it releases again when it is told again.
struct ForgetfulService {
    world: Shared<World>,
}

impl Adapter for ForgetfulService {
    type Ecosystem = Sim;
    type Command = ReleaseCommand;
    type Outcome = ReleaseOutcome;

    fn execute(&mut self, command: ReleaseCommand, cx: &mut SimCx<ReleaseOutcome>) {
        let outcome = self.world.change(cx, |w| match command {
            ReleaseCommand::ReadCheck => ReleaseOutcome::CheckRead(w.report.clone()),
            ReleaseCommand::Release(revision) => {
                w.released.push(revision);
                ReleaseOutcome::Done
            }
            ReleaseCommand::Refuse(_) => ReleaseOutcome::Done,
        });
        cx.submit_now(outcome);
    }
}

/// The report of the same test on the forgetful service. An application's own
/// test uses the attribute, which fails with this text.
fn report(settings: &Settings) -> String {
    explore("releases_the_candidate_once", settings, |trial| {
        let world = World {
            report: CheckReport::Passed(CANDIDATE),
            released: vec![],
        };
        let end = trial.run(world, |world| {
            App::<Sim, Msg>::builder()
                .add_plugin((ReleaseGate::new(CANDIDATE), ForgetfulService { world }))
        });
        assert_eq!(end.released, [CANDIDATE]);
    })
    .expect_err("the service releases twice")
    .to_string()
}

/// `report` against a file beside this test.
fn assert_reads(report: &str, expected: &str) {
    assert_eq!(format!("{report}\n"), expected);
}

#[test]
fn a_stop_shows_that_the_service_is_forgetful() {
    assert_reads(
        &report(&Settings::default()),
        include_str!("reports/stop.txt"),
    );
}

#[test]
fn so_does_a_second_instance() {
    assert_reads(
        &report(&Settings::default().never_stopped()),
        include_str!("reports/second_instance.txt"),
    );
}

#[test]
fn so_does_a_power_loss() {
    assert_reads(
        &report(&Settings::default().never_stopped().one_instance()),
        include_str!("reports/power_loss.txt"),
    );
}
