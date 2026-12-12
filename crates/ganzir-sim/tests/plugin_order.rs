//! The sim's seed reaches what plugin order decides: the `Stopping` example
//! from the order-independence principle (`stopping/mod.rs`), where the order the worker and the client
//! hear `Stopping` in decides which valid answer the client gets, `Stopped`
//! or `Detached`.
// design-basis:order-independence, design-basis:request-lifecycle
#![allow(clippy::expect_used, clippy::panic, reason = "tests")]

extern crate alloc;

mod stopping;

use ganzir::{Canceled, ExitReason, Route};
use ganzir_ecosystem_sim::Sim;
use ganzir_run::{DriverDefaults, NoWitness};
use ganzir_sim::{Recorder, SimExit, run};
use stopping::{Msg, application, config, detached};

/// How the application exits under the sim's [`Seeded`](ganzir_sim::Seeded) scheduler from `seed`.
fn exit(seed: u64) -> ExitReason {
    let out = run(
        application().build().expect("preflight"),
        config(seed),
        &mut NoWitness,
    );
    match out.exit {
        SimExit::Exited(reason) => reason,
        other => panic!("seed {seed}: expected an exit, got {other:?}"),
    }
}

/// How the application exits in plugin order. The sim always explores
/// ([`run_with`](ganzir_sim::run_with) included), so this steps
/// the driver by hand with [`PluginOrder`](ganzir::PluginOrder).
fn exit_in_plugin_order() -> ExitReason {
    use ganzir::{PluginOrder, Progress};
    use ganzir_ecosystem_sim::SimHub;

    let cfg = config(0);
    let settings = Sim::default_settings();
    let mut driver = application().build().expect("preflight").into_driver();
    let mut hub = SimHub::new(cfg.start);
    let mut shutdown_at = cfg.shutdown_at;
    driver.start(&mut NoWitness, settings);
    for _ in 0..cfg.max_steps {
        match driver.step(hub.now(), hub.take_due(), &mut NoWitness, &mut PluginOrder) {
            Progress::Delivered { .. } => {
                driver.execute(&mut hub, &mut NoWitness, &mut PluginOrder)
            }
            Progress::Exited(reason) => return reason,
            Progress::Idle { wake_at } => match (hub.next_at(), shutdown_at.take(), wake_at) {
                (Some(at), s, _) => {
                    shutdown_at = s;
                    hub.advance_to(at);
                }
                (None, Some(s), _) => {
                    hub.advance_to(s);
                    driver.request_shutdown();
                }
                (None, None, Some(d)) => hub.advance_to(d),
                (None, None, None) => panic!("stalled"),
            },
        }
    }
    panic!("step limit")
}

#[test]
fn in_plugin_order_the_application_always_exits_the_same_way() {
    let first = exit_in_plugin_order();
    for _ in 0..8 {
        assert_eq!(exit_in_plugin_order(), first);
    }
    // The worker is added first, so it hears Stopping first: its stop is
    // absorbed before the client's Cancel, and the client hears `Stopped`.
    assert_eq!(first, ExitReason::Clean, "{first}");
}

#[test]
fn across_seeds_the_client_hears_both_answers() {
    let exits: Vec<_> = (0..64).map(exit).collect();
    assert!(exits.contains(&ExitReason::Clean), "{exits:?}");
    assert!(exits.iter().any(detached), "{exits:?}");
    // No third outcome: every order gives one of the two valid answers.
    assert!(
        exits.iter().all(|e| *e == ExitReason::Clean || detached(e)),
        "{exits:?}"
    );
}

/// The Job's one terminal answer under `seed`, and how many of the worker's
/// answers went to `Route::Late`.
fn answer(seed: u64) -> (Canceled, usize) {
    let mut rec = Recorder::new();
    let _ = run(
        application().build().expect("preflight"),
        config(seed),
        &mut rec,
    );
    let answers: Vec<_> = rec
        .delivered()
        .filter_map(|e| match (&e.msg, e.route) {
            (Msg::Cancellation(c), Route::Response { .. }) => Some(c.how),
            (Msg::JobDone(_), Route::Response { .. }) => panic!("seed {seed}: a Response"),
            _ => None,
        })
        .collect();
    let [how] = answers[..] else {
        panic!("seed {seed}: {answers:?}")
    };
    let late = rec
        .delivered()
        .filter(|e| matches!(e.route, Route::Late { .. }))
        .count();
    (how, late)
}

#[test]
fn across_seeds_the_job_ends_stopped_or_detached_with_one_answer() {
    let answers: Vec<_> = (0..64).map(answer).collect();
    // `Stopped` when the worker's stop is absorbed first: nothing is late.
    assert!(answers.contains(&(Canceled::Stopped, 0)), "{answers:?}");
    // `Detached` when the client's Cancel is: the stop is on `Route::Late`.
    assert!(answers.contains(&(Canceled::Detached, 1)), "{answers:?}");
    assert!(
        answers
            .iter()
            .all(|a| *a == (Canceled::Stopped, 0) || *a == (Canceled::Detached, 1)),
        "{answers:?}"
    );
}

#[test]
fn the_same_seed_always_gives_the_same_exit() {
    for seed in 0..64 {
        assert_eq!(exit(seed), exit(seed), "seed {seed}");
    }
}
