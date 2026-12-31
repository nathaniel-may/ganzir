//! What an exploration tries, and what its author rules out.

use ganzir::DriverSettings;
use ganzir_ecosystem_sim::{Sim, VirtualDuration, VirtualTime};
use ganzir_run::DriverDefaults;
use ganzir_sim::SimConfig;

use crate::fault::TEN_YEARS;

/// How much an exploration tries, which faults can't happen, and how each
/// instance is simulated.
///
/// The [`test`](macro@crate::test) attribute makes one from its arguments. With
/// [`explore`](crate::explore) you build it yourself, from the same names.
///
/// # Examples
///
/// ```
/// use ganzir_ecosystem_sim::VirtualDuration;
/// use ganzir_explore::Settings;
///
/// // #[ganzir_explore::test(faults = 2, assume(OneInstance, BackWithin(VirtualDuration(1_000))))]
/// let settings = Settings::default()
///     .faults(2)
///     .one_instance()
///     .back_within(VirtualDuration(1_000));
/// # let _ = settings;
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub(crate) faults: u32,
    pub(crate) orders: u64,
    pub(crate) max_runs: u64,
    pub(crate) over_limit: OverLimit,
    pub(crate) thorough: bool,
    pub(crate) power_stays_on: bool,
    pub(crate) longest_off: VirtualDuration,
    pub(crate) outcomes_on_time: bool,
    pub(crate) never_stopped: bool,
    pub(crate) one_instance: bool,
    pub(crate) time_does_not_matter: bool,
    pub(crate) start: VirtualTime,
    pub(crate) driver: DriverSettings<Sim>,
    pub(crate) max_steps: u64,
    /// The largest count of a late Outcome, if the test sets it.
    pub(crate) clock_moves: Option<u64>,
}

/// The least that the largest count of a late Outcome is, unless a test sets
/// it.
///
/// A count is tried only while the application has more to do, so this many is
/// reached only by work that goes on while it waits. More would find a bug that
/// needs a longer wait, but each one costs runs in every test that polls, for
/// each of its Outcomes.
const CLOCK_MOVES: u64 = 20;

/// What to do when the runs would go over the limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OverLimit {
    Fail,
    RunAll,
    Sample { runs: u64, seed: u64 },
}

impl Default for Settings {
    /// One fault, one order and at most 100,000 runs, with nothing ruled out
    /// and the simulation's own start time, phase deadlines and step limit.
    fn default() -> Self {
        let sim = SimConfig::default();
        Self {
            faults: 1,
            orders: 1,
            max_runs: 100_000,
            over_limit: OverLimit::Fail,
            thorough: false,
            power_stays_on: false,
            longest_off: TEN_YEARS,
            outcomes_on_time: false,
            never_stopped: false,
            one_instance: false,
            time_does_not_matter: false,
            start: sim.start,
            driver: Sim::default_settings(),
            max_steps: sim.max_steps,
            clock_moves: None,
        }
    }
}

impl Settings {
    /// Tries every combination of up to `faults` faults, by their
    /// [weights](crate::Fault::weight).
    #[must_use]
    pub fn faults(mut self, faults: u32) -> Self {
        self.faults = faults;
        self
    }
    /// Tries `orders` orders of Ganzir's own choices, with the seeds from 0.
    ///
    /// One order doesn't replace `ganzir_test::determinism_test!`, which
    /// covers several.
    #[must_use]
    pub fn orders(mut self, orders: u64) -> Self {
        self.orders = orders;
        self
    }
    /// Refuses to do more than `runs` runs.
    ///
    /// See [`run_all`](Self::run_all) and [`sample`](Self::sample) for what
    /// can happen instead of a failure.
    #[must_use]
    pub fn max_runs(mut self, runs: u64) -> Self {
        self.max_runs = runs;
        self
    }
    /// Does every run, however many there are (`over_limit = run_all`).
    #[must_use]
    pub fn run_all(mut self) -> Self {
        self.over_limit = OverLimit::RunAll;
        self
    }
    /// Draws a sample where the runs would go over the limit
    /// (`over_limit = sample(runs, seed = seed)`).
    ///
    /// Every smaller number of faults is tried in full first. Then `runs`
    /// different runs are drawn from the next number, each a run that was
    /// already done with one more fault or a higher count in it. A number of
    /// faults whose estimate fitted under the limit is tried in full, even if
    /// it turns out to need more.
    #[must_use]
    pub fn sample(mut self, runs: u64, seed: u64) -> Self {
        self.over_limit = OverLimit::Sample { runs, seed };
        self
    }
    /// Turns off all skipping of restarts that can't show anything new.
    #[must_use]
    pub fn thorough(mut self) -> Self {
        self.thorough = true;
        self
    }

    /// Rules out every power loss (`assume(PowerStaysOn)`), also a second
    /// instance's.
    #[must_use]
    pub fn power_stays_on(mut self) -> Self {
        self.power_stays_on = true;
        self
    }
    /// Says that the power is never off for longer than `longest`
    /// (`assume(BackWithin(longest))`), instead of [`TEN_YEARS`].
    ///
    /// For a program that rightly gives up after a while.
    #[must_use]
    pub fn back_within(mut self, longest: VirtualDuration) -> Self {
        self.longest_off = longest.min(TEN_YEARS);
        self
    }
    /// Rules out late Outcomes (`assume(OutcomesOnTime)`).
    #[must_use]
    pub fn outcomes_on_time(mut self) -> Self {
        self.outcomes_on_time = true;
        self
    }
    /// Rules out an operator who stops the instance (`assume(NeverStopped)`).
    #[must_use]
    pub fn never_stopped(mut self) -> Self {
        self.never_stopped = true;
        self
    }
    /// Rules out a second instance (`assume(OneInstance)`).
    #[must_use]
    pub fn one_instance(mut self) -> Self {
        self.one_instance = true;
        self
    }
    /// Skips a restart that differs from an earlier one only in its time
    /// (`assume(TimeDoesNotMatter)`), and with it the long time off.
    ///
    /// Off by default, because it hides bugs with leases and deadlines. In the
    /// later half of virtual time it skips nothing more, because an instance can
    /// run out of time there.
    #[must_use]
    pub fn time_does_not_matter(mut self) -> Self {
        self.time_does_not_matter = true;
        self
    }

    /// Starts the first instance at `start`.
    ///
    /// Leave time after it. A run with a fault is given up if virtual time ends
    /// before a fresh instance could start, or no later than a phase deadline
    /// that an instance misses. The [`Coverage`](crate::Coverage) says so.
    #[must_use]
    pub fn start(mut self, start: VirtualTime) -> Self {
        self.start = start;
        self
    }
    /// Sets each instance's Starting deadline, or `None` for no deadline.
    #[must_use]
    pub fn starting_deadline(mut self, deadline: impl Into<Option<VirtualDuration>>) -> Self {
        self.driver.starting_deadline = deadline.into();
        self
    }
    /// Sets each instance's Stopping deadline, or `None` for no deadline.
    #[must_use]
    pub fn stopping_deadline(mut self, deadline: impl Into<Option<VirtualDuration>>) -> Self {
        self.driver.stopping_deadline = deadline.into();
        self
    }
    /// Sets the most driver steps one instance may take before the test
    /// fails.
    ///
    /// Instances that miss a phase deadline one after another, with no new
    /// fault in between, share one limit. So a world on which no instance can
    /// start ends the run.
    ///
    /// Leave room for the faults: an application that polls takes steps while
    /// an Outcome is late, up to a share of this limit.
    #[must_use]
    pub fn max_steps(mut self, steps: u64) -> Self {
        self.max_steps = steps;
        self
    }

    /// Makes an Outcome late by at most `moves` moves of the clock, at least 1.
    ///
    /// Each count is tried as long as the application still has something to
    /// do. An application that polls until the Outcome arrives always has, so
    /// there has to be a largest one. By default it is 20, or two more than the
    /// clock moves in the run without a fault if that is more. The
    /// [`Coverage`](crate::Coverage) says when the largest one stopped it.
    #[must_use]
    pub fn clock_moves(mut self, moves: u64) -> Self {
        self.clock_moves = Some(moves.max(1));
        self
    }

    /// The largest count of a late Outcome, where the clock moves `base` times
    /// without a fault.
    pub(crate) fn most_clock_moves(&self, base: u64) -> u64 {
        self.clock_moves
            .unwrap_or_else(|| base.saturating_add(2).max(CLOCK_MOVES))
    }

    /// The times off to try, shortest first.
    pub(crate) fn times_off(&self) -> impl Iterator<Item = VirtualDuration> + use<> {
        let longer = !self.time_does_not_matter && self.longest_off > VirtualDuration(0);
        [Some(VirtualDuration(0)), longer.then_some(self.longest_off)]
            .into_iter()
            .flatten()
    }
}
