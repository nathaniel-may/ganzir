//! Planted bugs are found, correct programs pass, and skipping loses nothing.
#![allow(clippy::expect_used, clippy::panic, reason = "tests")]

extern crate alloc;

mod bills;

use alloc::collections::BTreeSet;
use std::sync::Mutex;

use bills::{
    CORRECT, DAY, Lease, PLANTED, RIGHT, Rules, assert_paid_once, open_bills, plain, with_time,
};
use ganzir_ecosystem_sim::VirtualDuration;
use ganzir_explore::{Coverage, Failure, FailureKind, Settings, explore};

fn check(rules: Rules, bills: u32, settings: &Settings) -> Result<Coverage, Failure> {
    explore("pays_each_bill_once", settings, |trial| {
        assert_paid_once(&trial.run(open_bills(bills), |w| with_time(rules, w)));
    })
}

#[test]
fn every_planted_bug_is_found_with_the_default_settings() {
    for (name, rules) in PLANTED {
        let failure = check(rules, 1, &Settings::default()).expect_err(name);
        assert_eq!(failure.kind(), FailureKind::Body, "{name}: {failure}");
        let plan = failure.plan().expect("a run failed");
        assert_eq!(plan.faults.len(), 1, "{name}: {failure}");
    }
}

#[test]
fn correct_programs_pass_with_one_and_with_two_faults() {
    for (name, rules) in RIGHT {
        for faults in [1, 2] {
            check(rules, 1, &Settings::default().faults(faults))
                .unwrap_or_else(|f| panic!("{name}: {f}"));
        }
    }
    for faults in [1, 2] {
        plain_correct(&Settings::default().faults(faults));
    }
}

#[test]
fn a_program_that_gives_up_after_a_day_passes_when_the_power_is_back_within_one() {
    let rules = Rules {
        give_up: true,
        ..CORRECT
    };
    let failure = check(rules, 1, &Settings::default()).expect_err("ten years is too long");
    assert!(failure.to_string().contains("ten years later"), "{failure}");
    let settings = Settings::default()
        .faults(2)
        .power_back_within(VirtualDuration(DAY / 2));
    // That says nothing about a freeze.
    let failure = check(rules, 1, &settings).expect_err("it can stand still for longer");
    assert!(
        failure
            .to_string()
            .contains("use `assume(ThawsWithin(..))`"),
        "{failure}"
    );
    let settings = settings.thaws_within(VirtualDuration(DAY / 4));
    // Nor do both say anything about an Outcome, which can still be ten years late.
    let failure = check(rules, 1, &settings).expect_err("so is an Outcome");
    assert!(
        failure.to_string().contains("use `assume(OutcomesOnTime)`"),
        "{failure}"
    );
    check(rules, 1, &settings.outcomes_on_time()).unwrap_or_else(|f| panic!("{f}"));
}

#[test]
fn a_bug_with_a_lease_hides_when_time_does_not_matter() {
    let rules = Rules {
        lease: Lease::Unchecked,
        ..CORRECT
    };
    let settings = Settings::default();
    check(rules, 1, &settings).expect_err("it pays after its lease has run out");
    check(rules, 1, &settings.time_does_not_matter()).unwrap_or_else(|f| panic!("{f}"));
}

/// Fewer than by default, because a program that repeats its payment while the
/// bank's Outcome is late uses up its share of them in many runs here.
const STEPS: u64 = 10_000;

/// The worlds that a program can end in.
fn ends(rules: Rules, bills: u32, settings: &Settings) -> (BTreeSet<String>, Coverage) {
    let ends = Mutex::new(BTreeSet::new());
    let settings = &settings.clone().max_steps(STEPS);
    let covered = explore("ends", settings, |trial| {
        let end = trial.run(open_bills(bills), |w| with_time(rules, w));
        ends.lock().expect("one thread").insert(format!("{end:?}"));
    });
    let covered = covered.unwrap_or_else(|f| panic!("{f}"));
    (ends.into_inner().expect("one thread"), covered)
}

#[test]
fn skipping_loses_no_final_world() {
    std::thread::scope(|scope| {
        for (name, rules) in PLANTED.into_iter().chain(RIGHT) {
            for (bills, faults) in [(1, 1), (2, 1), (3, 1), (1, 2)] {
                scope.spawn(move || {
                    let settings = Settings::default().faults(faults).run_all();
                    let (skipping, few) = ends(rules, bills, &settings);
                    let (thorough, many) = ends(rules, bills, &settings.thorough());
                    assert_eq!(skipping, thorough, "{name}, {bills} bills, {faults} faults");
                    assert!(few.runs() < many.runs(), "{name}: it skipped nothing");
                });
            }
        }
    });
}

#[test]
fn an_estimate_is_within_a_factor_of_three() {
    for (name, rules) in PLANTED.into_iter().chain(RIGHT) {
        for faults in [1, 2] {
            let (_, before) = ends(rules, 1, &Settings::default().faults(faults - 1));
            let (_, all) = ends(rules, 1, &Settings::default().faults(faults));
            // Enough for the runs before, also by their own estimate.
            let limited = Settings::default()
                .faults(faults)
                .max_steps(STEPS)
                .max_runs(before.runs() * 2);
            let failure = explore("ends", &limited, |trial| {
                trial.run(open_bills(1), |w| with_time(rules, w));
            })
            .expect_err("over the limit");
            assert_eq!(failure.kind(), FailureKind::OverLimit);
            assert!(failure.runs() * 3 < all.runs(), "{name}: it did the bulk");
            let estimate = failure.estimate().expect("an estimate");
            assert!(
                estimate <= all.runs() * 3 && all.runs() <= estimate * 3,
                "{name}: {estimate} for {}",
                all.runs()
            );
        }
    }
}

#[test]
fn three_and_four_faults_end() {
    // Far above what they take, and far below an exploration that goes on
    // for ever.
    for (faults, most) in [(3, 10_000), (4, 100_000)] {
        plain_correct(&Settings::default().faults(faults).max_runs(most));
    }
}

fn plain_correct(settings: &Settings) -> Coverage {
    let covered = explore("plain", settings, |trial| {
        assert_paid_once(&trial.run(open_bills(1), |w| plain(CORRECT, w)));
    });
    covered.unwrap_or_else(|f| panic!("{f}"))
}
