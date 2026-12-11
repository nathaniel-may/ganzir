use ganzir::{ExitReason, PreflightReport};
use ganzir_sim::{Record, Recorder, SimConfig, SimExit};
use release_check::{CheckReport, Revision, run_sim, sim_app};

const CANDIDATE: Revision = Revision("b2c4e6f");
const OLDER: Revision = Revision("a1b3d5e");

#[test]
fn release_check_passes_preflight() -> Result<(), PreflightReport> {
    let _ = sim_app(CANDIDATE, CheckReport::Passed(CANDIDATE)).build()?;
    Ok(())
}

ganzir_test::determinism_test!(
    release_check_is_deterministic,
    sim_app(CANDIDATE, CheckReport::Passed(OLDER)),
    SimConfig::default()
);

/// The Commands a recording Witness saw, under several seeds.
fn commands(report: &CheckReport) -> Vec<String> {
    let mut seen = Vec::new();
    for seed in 0..8 {
        let cfg = SimConfig {
            seed,
            ..SimConfig::default()
        };
        let mut recorder = Recorder::new();
        let run = run_sim(CANDIDATE, report.clone(), cfg, &mut recorder)
            .expect("release-check passes Preflight");
        assert_eq!(
            run.exit,
            SimExit::Exited(ExitReason::Clean),
            "seed {seed}: {run}"
        );
        let commanded: Vec<String> = recorder
            .records
            .iter()
            .filter_map(|record| match record {
                Record::Commanded { cmd, .. } => Some(cmd.clone()),
                _ => None,
            })
            .collect();
        if seed == 0 {
            seen = commanded;
        } else {
            assert_eq!(commanded, seen, "seed {seed}");
        }
    }
    seen
}

#[test]
fn a_current_passing_check_releases_the_candidate() {
    assert_eq!(
        commands(&CheckReport::Passed(CANDIDATE)),
        ["ReadCheck", r#"Release(Revision("b2c4e6f"))"#]
    );
}

#[test]
fn a_passing_check_for_an_older_revision_is_stale() {
    assert_eq!(
        commands(&CheckReport::Passed(OLDER)),
        [
            "ReadCheck",
            r#"Refuse(Stale { checked: Revision("a1b3d5e") })"#
        ]
    );
}

#[test]
fn a_failed_check_refuses_the_candidate() {
    assert_eq!(
        commands(&CheckReport::Failed(CANDIDATE)),
        ["ReadCheck", "Refuse(Failed)"]
    );
}
