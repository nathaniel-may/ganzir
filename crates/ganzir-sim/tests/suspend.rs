//! The suspend example (`suspend_example/mod.rs`) run under simulation over
//! many seeds, once with the [`Confirmed`] coordinator and once with the
//! [`Counting`] one, for each kind of participant. Every case checks the
//! same rule, judged at the coordinator's decision, the delivery whose
//! handler sent `Suspended`: it is sent once, after every hold placed in
//! answer to `QuietDown` has arrived, and while no hold delivered so far is
//! open. A hold that reaches the coordinator after it decided, even before
//! `Suspended` is delivered, is too late for this suspend under either
//! version: the protocol has no way to take an announcement back.
// design-basis:order-independence, design-basis:one-queue
#![allow(clippy::expect_used, clippy::panic, reason = "tests")]

extern crate alloc;

mod suspend_example;

use alloc::collections::BTreeMap;

use ganzir::{App, AppBuilder, Envelope, ExitReason, Plugins, PreflightError};
use ganzir_ecosystem_sim::{Sim, VirtualTime};
use ganzir_sim::{Recorder, SimConfig, SimExit, run};
use suspend_example::{
    Answers, Chores, Confirmed, Counting, Held, Msg, Participant, QuietDown, Released, Suspended,
};

const SEEDS: u64 = 64;

fn cfg(seed: u64) -> SimConfig {
    SimConfig {
        seed,
        shutdown_at: Some(VirtualTime(1_000)),
        ..SimConfig::default()
    }
}

/// The application: a coordinator and the given participants, each with its
/// own [`Chores`] adapter.
macro_rules! application {
    ($coordinator:expr; $(($label:expr, $answers:expr)),+ $(,)?) => {
        App::<Sim, Msg>::builder()
            .add_plugin($coordinator)
            $(.add_plugin((Participant::new($label, $answers), Chores)))+
    };
}

/// What a run's Witness saw.
fn delivered(rec: &Recorder<Msg>) -> Vec<Envelope<Msg>> {
    rec.delivered().cloned().collect()
}

/// Checks the suspend rule on a run's deliveries, or says how it broke.
fn suspended_correctly(log: &[Envelope<Msg>]) -> Result<(), String> {
    let quiet = log
        .iter()
        .find(|e| e.msg == Msg::QuietDown(QuietDown))
        .ok_or("no QuietDown")?
        .seq;
    let suspends: Vec<usize> = log
        .iter()
        .enumerate()
        .filter(|(_, e)| e.msg == Msg::Suspended(Suspended))
        .map(|(i, _)| i)
        .collect();
    let [at] = suspends.as_slice() else {
        return Err(format!("Suspended sent {} times", suspends.len()));
    };
    // The decision is the delivery whose handler sent `Suspended`.
    let cause = log
        .get(*at)
        .and_then(|e| e.cause)
        .ok_or("Suspended has no cause")?;
    let decided = log
        .iter()
        .position(|e| e.seq == cause)
        .ok_or("the deciding delivery is missing")?;
    let before = log.get(..=decided).unwrap_or_default();
    for e in log.iter().skip(decided + 1) {
        if let Msg::Held(Held { label }) = e.msg
            && e.cause == Some(quiet)
        {
            return Err(format!("`{label}` answered with a hold after the decision"));
        }
    }
    let mut open: BTreeMap<&str, i64> = BTreeMap::new();
    for e in before {
        match e.msg {
            Msg::Held(Held { label }) => *open.entry(label).or_default() += 1,
            Msg::Released(Released { label }) => *open.entry(label).or_default() -= 1,
            _ => {}
        }
    }
    match open.iter().find(|(_, n)| **n > 0) {
        Some((label, _)) => Err(format!("decided to suspend while `{label}` still held")),
        None => Ok(()),
    }
}

/// Whether a `Held` was delivered after the delivery whose handler sent
/// `Suspended` and before `Suspended` itself: the coordinator had decided,
/// and the hold reached it before the announcement did.
fn held_after_decision(log: &[Envelope<Msg>]) -> bool {
    let Some(at) = log.iter().position(|e| e.msg == Msg::Suspended(Suspended)) else {
        return false;
    };
    let decided = log
        .get(at)
        .and_then(|e| e.cause)
        .and_then(|cause| log.iter().position(|e| e.seq == cause));
    decided.is_some_and(|d| {
        log.get(d + 1..at)
            .unwrap_or_default()
            .iter()
            .any(|e| matches!(e.msg, Msg::Held(_)))
    })
}

/// How each coordinator did over every seed.
#[derive(Debug, Default)]
struct Tally {
    correct: u64,
    wrong: Vec<(u64, String)>,
    never: u64,
    /// Correct runs in which a `Held` reached the coordinator after its
    /// decision and before `Suspended` was delivered.
    late_after_decision: u64,
}

fn tally<P: Plugins<Sim, Msg>>(app: impl Fn() -> AppBuilder<Sim, Msg, P>) -> Tally {
    let mut t = Tally::default();
    for seed in 0..SEEDS {
        let mut rec = Recorder::new();
        let out = run(app().build().expect("preflight"), cfg(seed), &mut rec);
        assert_eq!(
            out.exit,
            SimExit::Exited(ExitReason::Clean),
            "seed {seed}: {out}"
        );
        let log = delivered(&rec);
        if !log.iter().any(|e| e.msg == Msg::Suspended(Suspended)) {
            t.never += 1;
            continue;
        }
        match suspended_correctly(&log) {
            Ok(()) => {
                t.correct += 1;
                if held_after_decision(&log) {
                    t.late_after_decision += 1;
                }
            }
            Err(why) => t.wrong.push((seed, why)),
        }
    }
    t
}

/// Runs the same participants under both coordinators. The counting one
/// is built for as many participants as are listed, which its Preflight
/// check verifies.
macro_rules! both {
    ($(($label:expr, $answers:expr)),+ $(,)?) => {{
        let n = [$($label),+].len();
        (
            tally(|| application!(Confirmed::default(); $(($label, $answers)),+)),
            tally(|| application!(Counting::new(n); $(($label, $answers)),+)),
        )
    }};
}

// ------------------------------------------------------------------- tests

#[test]
fn a_participant_with_work_and_one_without() {
    let (confirmed, counting) = both![("cache", Answers::Work { ms: 20 }), ("log", Answers::Idle),];
    assert_eq!(confirmed.correct, SEEDS, "{confirmed:?}");
    assert_eq!(counting.correct, SEEDS, "{counting:?}");
}

#[test]
fn a_participant_that_answers_twice() {
    let (confirmed, counting) = both![
        ("cache", Answers::Work { ms: 20 }),
        ("chatty", Answers::Twice),
        ("log", Answers::Idle),
    ];
    assert_eq!(confirmed.correct, SEEDS, "{confirmed:?}");
    // The second answer stands in for a participant that has not answered
    // yet, so under some seeds the count is complete before the cache's
    // hold arrives, and the counting coordinator suspends too early.
    assert!(!counting.wrong.is_empty(), "{counting:?}");
    assert_eq!(counting.never, 0, "{counting:?}");
}

#[test]
fn a_participant_that_holds_twice_and_releases_once() {
    // Both coordinators need each `Held` balanced by a `Released` with its
    // label: the confirmation tolerates duplicate no-hold answers, not an
    // unbalanced hold.
    let (confirmed, counting) = both![
        ("cache", Answers::HeldTwice { ms: 20 }),
        ("log", Answers::Idle),
    ];
    assert_eq!(confirmed.never, SEEDS, "{confirmed:?}");
    assert_eq!(counting.never, SEEDS, "{counting:?}");
}

#[test]
fn a_participant_that_never_answers() {
    let (confirmed, counting) = both![
        ("cache", Answers::Work { ms: 20 }),
        ("mute", Answers::Never),
    ];
    assert_eq!(confirmed.correct, SEEDS, "{confirmed:?}");
    // The count never completes: the counting coordinator never suspends.
    assert_eq!(counting.never, SEEDS, "{counting:?}");
}

#[test]
fn two_participants_of_the_same_logic_type_and_label() {
    let (confirmed, counting) = both![
        ("worker", Answers::Work { ms: 20 }),
        ("worker", Answers::Work { ms: 30 }),
        ("log", Answers::Idle),
    ];
    // Both coordinators count holds per label, so the first `worker`
    // release leaves the second open.
    assert_eq!(confirmed.correct, SEEDS, "{confirmed:?}");
    assert_eq!(counting.correct, SEEDS, "{counting:?}");
}

#[test]
fn a_participant_that_joins_in_the_middle_of_a_suspend() {
    // Idle when asked; work arrives at 5 ms, while the cache still holds
    // until 20 ms, and holds until 35 ms.
    let (confirmed, counting) = both![
        ("cache", Answers::Work { ms: 20 }),
        ("late", Answers::JoinsAt { at: 5, ms: 30 }),
    ];
    assert_eq!(confirmed.correct, SEEDS, "{confirmed:?}");
    assert_eq!(counting.correct, SEEDS, "{counting:?}");
}

#[test]
fn a_participant_whose_work_arrives_as_the_last_hold_is_released() {
    // Work arrives at 20 ms, when the cache releases. Under some seeds the
    // late `Held` reaches the coordinator after it decided on the cache's
    // `Released` and before `Suspended` is delivered; under others it comes
    // first and is waited for. Either way the decision is consistent with
    // what the coordinator had heard.
    let (confirmed, counting) = both![
        ("cache", Answers::Work { ms: 20 }),
        ("late", Answers::JoinsAt { at: 20, ms: 30 }),
    ];
    assert_eq!(confirmed.correct, SEEDS, "{confirmed:?}");
    assert_eq!(counting.correct, SEEDS, "{counting:?}");
    // Both orders happen, so the case is really exercised.
    for t in [&confirmed, &counting] {
        assert!(t.late_after_decision > 0, "{t:?}");
        assert!(t.late_after_decision < SEEDS, "{t:?}");
    }
}

#[test]
fn every_participant_idle_suspends_at_once() {
    let (confirmed, counting) = both![("a", Answers::Idle), ("b", Answers::Idle)];
    assert_eq!(confirmed.correct, SEEDS, "{confirmed:?}");
    assert_eq!(counting.correct, SEEDS, "{counting:?}");
}

#[test]
fn the_counting_coordinator_checks_its_participant_count_at_preflight() {
    let report = application!(
        Counting::new(3);
        ("cache", Answers::Work { ms: 20 }),
        ("log", Answers::Idle),
    )
    .build()
    .expect_err("built for three, given two");
    assert!(
        matches!(
            report.errors.as_slice(),
            [PreflightError::Rejected { reason, .. }]
                if reason.contains("build it with `Counting::new(2)`")
        ),
        "{report}"
    );
}
