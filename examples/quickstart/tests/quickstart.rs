use std::time::Duration;

use ganzir::ExitReason;
use ganzir_ecosystem_sim::VirtualTime;
use ganzir_run::InstanceId;
use ganzir_signal::SignalOutcome;
use ganzir_sim::{Record, Recorder, SimConfig, SimExit};
use quickstart::{Msg, WorkOutcome, run_sim, run_tokio, sim_app};

ganzir_test::preflight_test!(quickstart_passes_preflight, sim_app());
ganzir_test::determinism_test!(quickstart_is_deterministic, sim_app(), SimConfig::default());

#[test]
fn simulated_signal_waits_for_work_during_stopping() {
    for seed in 0..16 {
        let cfg = SimConfig {
            seed,
            ..SimConfig::default()
        };
        let mut recorder = Recorder::new();
        let run = run_sim(cfg, &mut recorder).expect("quickstart passes Preflight");

        let trace: Vec<_> = recorder
            .records
            .iter()
            .filter_map(|record| match record {
                Record::Commanded { cmd, .. } if cmd == "Work" => Some("work commanded"),
                Record::Commanded { cmd, .. } if cmd == "Finish" => Some("finish commanded"),
                Record::Delivered(env) => match env.msg {
                    Msg::SignalOutcome(SignalOutcome::Interrupted) => Some("signal delivered"),
                    Msg::Stopping(_) => Some("Stopping delivered"),
                    Msg::WorkOutcome(WorkOutcome::Worked) => Some("work completed"),
                    Msg::WorkOutcome(WorkOutcome::Finished) => Some("finish confirmed"),
                    _ => None,
                },
                _ => None,
            })
            .collect();

        // Work is still active at Stopping. The clean exit after the
        // confirmation requires the Hold to have kept the runtime alive
        // across the virtual-time wait and then been released.
        assert_eq!(
            trace,
            [
                "work commanded",
                "signal delivered",
                "Stopping delivered",
                "finish commanded",
                "work completed",
                "finish confirmed",
            ],
            "seed {seed}"
        );
        assert_eq!(run.exit, SimExit::Exited(ExitReason::Clean), "seed {seed}");
        assert_eq!(run.now, VirtualTime(1_250), "seed {seed}");
    }
}

#[test]
fn tokio_finishes_without_a_signal() {
    let instance = InstanceId::random().expect("operating system provides entropy");
    let result = run_tokio(instance, Duration::from_millis(2)).expect("quickstart runs on Tokio");
    assert_eq!(result.exit, ExitReason::Clean, "{result}");
}
