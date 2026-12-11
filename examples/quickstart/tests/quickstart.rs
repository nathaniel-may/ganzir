use ganzir::{Canceled, ExitReason, PreflightReport, Route};
use ganzir_ecosystem_sim::VirtualTime;
use ganzir_signal::SignalOutcome;
use ganzir_sim::{Recorder, SimConfig, SimExit};
use quickstart::{Msg, Progress, run_sim, sim_app};

#[test]
fn quickstart_passes_preflight() -> Result<(), PreflightReport> {
    let _ = sim_app().build()?;
    Ok(())
}

ganzir_test::determinism_test!(quickstart_is_deterministic, sim_app(), SimConfig::default());

#[test]
fn simulated_cancel_and_stopping_answer_each_open_request() {
    for seed in 0..16 {
        let cfg = SimConfig {
            seed,
            ..SimConfig::default()
        };
        let mut recorder = Recorder::new();
        let run = run_sim(cfg, &mut recorder).expect("quickstart passes Preflight");
        assert_eq!(run.exit, SimExit::Exited(ExitReason::Clean), "seed {seed}");
        // Stopping begins at 2,750 ms. The Hold keeps it open through the next Ready.
        assert_eq!(run.now, VirtualTime(3_750), "seed {seed}");

        let timeline: Vec<_> = recorder
            .delivered()
            .filter_map(|env| match (&env.msg, env.route) {
                (Msg::Work(_), Route::Request { id, .. }) => Some(("request", id)),
                (Msg::Cancel(_), Route::Cancel { id, .. }) => Some(("cancel", id)),
                (Msg::Ready(ready), _) => Some(("ready", ready.0.as_u64())),
                (Msg::Cancellation(c), Route::Response { id, .. })
                    if c.how == Canceled::Stopped =>
                {
                    Some(("stopped", id))
                }
                (Msg::WorkDone(_), Route::Response { id, .. }) => Some(("completed", id)),
                (Msg::SignalOutcome(SignalOutcome::Interrupted), _) => Some(("signal", 0)),
                (Msg::Stopping(_), _) => Some(("stopping", 0)),
                _ => None,
            })
            .collect();
        let ids: Vec<_> = timeline
            .iter()
            .filter_map(|&(step, id)| (step == "request").then_some(id))
            .collect();
        let &[trial, first, second] = ids.as_slice() else {
            panic!("seed {seed}: expected three Requests, saw {timeline:?}");
        };
        assert_eq!(
            timeline,
            [
                ("request", trial),
                ("cancel", trial),
                ("ready", trial),
                ("stopped", trial),
                ("request", first),
                ("ready", first),
                ("completed", first),
                ("request", second),
                ("signal", 0),
                ("stopping", 0),
                ("ready", second),
                ("stopped", second),
            ],
            "seed {seed}",
        );
        assert_eq!(progress(&recorder), [1], "seed {seed}");
    }
}

fn progress(recorder: &Recorder<Msg>) -> Vec<u8> {
    recorder
        .delivered()
        .filter_map(|env| match env.msg {
            Msg::Progress(Progress::Completed(item)) => Some(item),
            _ => None,
        })
        .collect()
}
