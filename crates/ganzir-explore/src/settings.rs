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
/// // #[ganzir_explore::test(faults = 2, assume(OneInstance, PowerBackWithin(VirtualDuration(1_000))))]
/// let settings = Settings::default()
///     .faults(2)
///     .one_instance()
///     .power_back_within(VirtualDuration(1_000));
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
    pub(crate) longest_freeze: VirtualDuration,
    pub(crate) outcomes_on_time: bool,
    pub(crate) never_stopped: bool,
    pub(crate) one_instance: bool,
    pub(crate) time_does_not_matter: bool,
    pub(crate) start: VirtualTime,
    pub(crate) driver: DriverSettings<Sim>,
    pub(crate) max_steps: u64,
    /// The largest count of a late Outcome, if a test of this crate sets it.
    pub(crate) clock_moves: Option<u64>,
}

/// The least that the largest count of a late Outcome is.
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
            longest_freeze: TEN_YEARS,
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
    ///
    /// It must be at least 1. With 0 the test fails before its body runs.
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
    ///
    /// See [when that holds](crate#when-each-assumption-holds).
    #[must_use]
    pub fn power_stays_on(mut self) -> Self {
        self.power_stays_on = true;
        self
    }
    /// Says that the power is never off for longer than `longest`
    /// (`assume(PowerBackWithin(longest))`), instead of [`TEN_YEARS`].
    ///
    /// A `longest` above [`TEN_YEARS`] changes nothing.
    ///
    /// Use it only if something refuses to start the application after a longer
    /// outage. It is only about the power. The application can still stand
    /// still for ten years, unless [`thaws_within`](Self::thaws_within) says
    /// otherwise, and an Outcome can still be ten years late, unless
    /// [`outcomes_on_time`](Self::outcomes_on_time) rules that out.
    ///
    /// See [when that holds](crate#when-each-assumption-holds).
    #[must_use]
    pub fn power_back_within(mut self, longest: VirtualDuration) -> Self {
        self.longest_off = longest.min(TEN_YEARS);
        self
    }
    /// Says that the application never stands still for longer than `longest`
    /// (`assume(ThawsWithin(longest))`), instead of [`TEN_YEARS`].
    ///
    /// A freeze then lasts exactly `longest`, or [`TEN_YEARS`] if that is
    /// shorter. No other length is tried, and with 0 no freeze at all.
    ///
    /// It bounds [`Fault::Freeze`](crate::Fault::Freeze) alone. The first
    /// instance can still stand still for longer while a second one works, and
    /// only [`one_instance`](Self::one_instance) rules that out.
    ///
    /// See [when that holds](crate#when-each-assumption-holds).
    #[must_use]
    pub fn thaws_within(mut self, longest: VirtualDuration) -> Self {
        self.longest_freeze = longest.min(TEN_YEARS);
        self
    }
    /// Rules out late Outcomes of every adapter (`assume(OutcomesOnTime)`).
    ///
    /// Without it, an application that polls until the Outcome arrives, with no
    /// virtual time passing, fails at the step limit, also if it is right. Use it
    /// there only if no adapter's Outcome can be late. Otherwise let virtual time
    /// pass between two polls.
    ///
    /// See [when that holds](crate#when-each-assumption-holds).
    #[must_use]
    pub fn outcomes_on_time(mut self) -> Self {
        self.outcomes_on_time = true;
        self
    }
    /// Rules out an operator who stops the instance (`assume(NeverStopped)`).
    ///
    /// See [when that holds](crate#when-each-assumption-holds).
    #[must_use]
    pub fn never_stopped(mut self) -> Self {
        self.never_stopped = true;
        self
    }
    /// Rules out a second instance (`assume(OneInstance)`).
    ///
    /// See [when that holds](crate#when-each-assumption-holds).
    #[must_use]
    pub fn one_instance(mut self) -> Self {
        self.one_instance = true;
        self
    }
    /// Skips a restart that differs from an earlier one only in its time
    /// (`assume(TimeDoesNotMatter)`), and with it the long time off and every
    /// freeze.
    ///
    /// The clock also stays where it is before a late Outcome that nothing else
    /// is left to wait for. Off by default, because it hides bugs with leases
    /// and deadlines, and with whatever else depends on the time or the date.
    ///
    /// See [when that holds](crate#when-each-assumption-holds).
    #[must_use]
    pub fn time_does_not_matter(mut self) -> Self {
        self.time_does_not_matter = true;
        self
    }

    /// Starts the first instance at `start`.
    ///
    /// Leave time after it: the test fails if the clock of any run would reach
    /// or pass the largest [`VirtualTime`]. Each long time off, each freeze, and
    /// each late Outcome that nothing else is left to wait for, takes
    /// [`TEN_YEARS`]. [`power_back_within`](Self::power_back_within) and
    /// [`thaws_within`](Self::thaws_within) shorten the first two.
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
    /// It must be at least 1. With 0 the test fails before its body runs.
    ///
    /// If an instance misses a phase deadline and no new fault happened while it
    /// ran, the next one has only the steps that are left, however that one ends.
    /// So a world on which no instance can start ends the run. If a new fault did
    /// happen, the next one has the full limit.
    ///
    /// An application that polls until an Outcome arrives, without any virtual
    /// time passing, never gets a late one, and reaches this limit however high
    /// it is. Let virtual time pass between two polls then, or say
    /// `assume(OutcomesOnTime)` if [that holds](crate#when-each-assumption-holds).
    #[must_use]
    pub fn max_steps(mut self, steps: u64) -> Self {
        self.max_steps = steps;
        self
    }

    /// The largest count of a late Outcome, where the clock moves `base` times
    /// without a fault. An application that polls until the Outcome arrives
    /// always has more to do, so there has to be one.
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

    /// How long a freeze lasts, or `None` if none is tried.
    pub(crate) fn freeze(&self) -> Option<VirtualDuration> {
        let tried = !self.time_does_not_matter && self.longest_freeze > VirtualDuration(0);
        tried.then_some(self.longest_freeze)
    }
}
