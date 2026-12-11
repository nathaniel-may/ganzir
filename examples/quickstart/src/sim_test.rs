//! Check the print Commands in delivery order for complete and interrupted runs.

use ganzir::ExitReason;
use ganzir_sim::{Record, SimExit};

use super::*;

#[test]
fn full_run_reports_the_canceled_trial_and_three_completed_items() {
    assert_progress_lines(
        SimSignal::never(),
        &[
            "Trial canceled",
            "Item 1 completed",
            "Item 2 completed",
            "Item 3 completed",
        ],
    );
}

#[test]
fn interrupted_run_reports_the_drained_item_before_exit() {
    assert_progress_lines(
        SimSignal::at(VirtualTime(2_750)),
        &[
            "Trial canceled",
            "Item 1 completed",
            "Item 2 drained during Stopping",
        ],
    );
}

#[test]
fn interrupt_during_trial_reports_that_it_drained() {
    assert_progress_lines(
        SimSignal::at(VirtualTime(250)),
        &["Trial canceled and drained during Stopping"],
    );
}

fn assert_progress_lines(signal: SimSignal, expected: &[&str]) {
    for seed in 0..16 {
        let cfg = SimConfig {
            seed,
            ..SimConfig::default()
        };
        let mut recorder = Recorder::new();
        let run = ganzir_sim::run(
            sim_app_with_signal(signal)
                .build()
                .expect("quickstart passes Preflight"),
            cfg,
            &mut recorder,
        );
        assert_eq!(run.exit, SimExit::Exited(ExitReason::Clean), "seed {seed}");

        let lines: Vec<_> = recorder
            .records
            .iter()
            .filter_map(|record| match record {
                Record::Commanded { cmd, .. } => cmd.strip_prefix('"')?.strip_suffix('"'),
                _ => None,
            })
            .collect();
        assert_eq!(lines, expected, "seed {seed}");
    }
}
