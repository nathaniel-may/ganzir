//! What an exploration says when it passes and when it fails.

use alloc::borrow::ToOwned;
use alloc::boxed::Box;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt;

use ganzir_ecosystem_sim::VirtualDuration;

use crate::fault::{DAY_MS, Fault, Kind, Plan, TEN_YEARS};
use crate::run::{Arrival, Hit, Session};
use crate::settings::Settings;

/// What a passing exploration covered.
///
/// Its [`Display`](fmt::Display) is the text that a passing test prints. It
/// names the largest count that was tried for each counted fault, and says so
/// when something was left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Coverage {
    pub(crate) test: String,
    settings: Settings,
    pub(crate) runs: u64,
    pub(crate) cut: u64,
    pub(crate) skipped: u64,
    pub(crate) sampled: Option<Sampled>,
    /// Whether a counted fault could have gone on for longer.
    pub(crate) longer: bool,
    /// The count at which a late Outcome that could have waited on was given
    /// up, if one was.
    pub(crate) stopped_at: Option<u64>,
    kinds: BTreeMap<Kind, u64>,
    clock_moves: u64,
    /// How far the clock moved on at most for a late Outcome, once nothing else
    /// was left to do.
    alone: Option<VirtualDuration>,
    /// How late at most an Outcome was that came through because the
    /// application worked on without end.
    worked_on: Option<VirtualDuration>,
    /// Whether an instance ended before its late Outcome arrived.
    never_arrived: bool,
    /// Whether an Outcome that was late by a count came through before it.
    hurried: bool,
    commands: u64,
    /// Whether a second instance worked to its end.
    to_end: bool,
    /// How long the power was off, in the runs that were done.
    off: BTreeSet<VirtualDuration>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Sampled {
    pub(crate) runs: u64,
    pub(crate) about: u64,
    /// The number of faults that the sample was drawn from.
    pub(crate) faults: u32,
}

impl Coverage {
    pub(crate) fn new(test: &str, settings: &Settings) -> Self {
        Self {
            test: test.to_owned(),
            settings: settings.clone(),
            runs: 0,
            cut: 0,
            skipped: 0,
            sampled: None,
            longer: false,
            stopped_at: None,
            kinds: BTreeMap::new(),
            clock_moves: 0,
            alone: None,
            worked_on: None,
            never_arrived: false,
            hurried: false,
            commands: 0,
            to_end: false,
            off: BTreeSet::new(),
        }
    }

    /// Notes a run that passed.
    pub(crate) fn tried(&mut self, run: &Session) {
        for hit in &run.hits {
            let runs = self.kinds.entry(hit.fault.kind()).or_default();
            *runs = runs.saturating_add(1);
            match (hit.fault, hit.arrival) {
                (Fault::PowerLoss { off }, _) => {
                    self.off.insert(off);
                }
                (Fault::LateOutcome { .. }, Arrival::Counted(moves)) => {
                    self.clock_moves = self.clock_moves.max(moves);
                }
                (Fault::LateOutcome { .. }, Arrival::Alone(moved)) => {
                    self.alone = self.alone.max(Some(moved));
                }
                (Fault::LateOutcome { .. }, Arrival::Hurried(late)) => {
                    self.worked_on = self.worked_on.max(Some(late));
                }
                (Fault::LateOutcome { .. }, Arrival::NotYet) => self.never_arrived = true,
                _ => {}
            }
        }
        self.hurried |= run.hurried;
        self.commands = self.commands.max(run.cut_after);
        self.to_end |= run.to_end;
    }

    /// How many runs were started, with those that were cut short.
    #[must_use]
    pub fn runs(&self) -> u64 {
        self.runs
    }
    /// How many of the runs were cut short, because an earlier run had
    /// already restarted in the same state.
    #[must_use]
    pub fn cut_short(&self) -> u64 {
        self.cut
    }
    /// How many power losses were left out before their run started, for the
    /// same reason.
    #[must_use]
    pub fn skipped(&self) -> u64 {
        self.skipped
    }
    /// The number of runs drawn and about how many there were to draw from,
    /// if the last number of faults was sampled.
    #[must_use]
    pub fn sampled(&self) -> Option<(u64, u64)> {
        self.sampled.map(|s| (s.runs, s.about))
    }
    /// The largest number of clock moves that an Outcome was late by.
    ///
    /// It counts only those that came through because the clock had moved so
    /// often. So it leaves out one that was as late as it could be, and one that
    /// had not arrived when its instance ended.
    #[must_use]
    pub fn largest_clock_moves(&self) -> u64 {
        self.clock_moves
    }
    /// The largest number of Commands after which a second instance lost its
    /// power.
    #[must_use]
    pub fn largest_commands(&self) -> u64 {
        self.commands
    }
}

/// `1 fault`, `2 faults`, `2 power losses`.
pub(crate) fn count(n: u64, one: &str) -> String {
    let plural = if one.ends_with('s') { "es" } else { "s" };
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {one}{plural}")
    }
}

/// A length of time, in days when it is a whole number of them.
fn length(time: VirtualDuration) -> String {
    if time == TEN_YEARS {
        return "ten years".to_owned();
    }
    let VirtualDuration(ms) = time;
    match ms.checked_div(DAY_MS) {
        Some(days) if days > 0 && days.saturating_mul(DAY_MS) == ms => count(days, "day"),
        _ => format!("{ms} ms"),
    }
}

/// When the power is back after a time off of `off`.
fn back(off: VirtualDuration) -> String {
    if off.0 == 0 {
        "at once".to_owned()
    } else {
        format!("{} later", length(off))
    }
}

impl fmt::Display for Coverage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = &self.settings;
        let faults = u64::from(s.faults);
        let orders = count(s.orders, "order");
        write!(f, "{}: {} passed, ", self.test, count(self.runs, "run"))?;
        match self.sampled {
            Some(Sampled {
                runs,
                about,
                faults: drawn,
            }) => {
                let drawn = u64::from(drawn);
                writeln!(
                    f,
                    "{}, then sampled {runs} of about {about} with {}, in {orders} \
                     of Ganzir's own choices",
                    match drawn {
                        0 | 1 => "every run without a fault".to_owned(),
                        n => format!(
                            "every run for up to {}",
                            count(n.saturating_sub(1), "fault")
                        ),
                    },
                    count(drawn, "fault")
                )?;
                if drawn < faults {
                    writeln!(
                        f,
                        "  not tried: more than {} at once",
                        count(drawn, "fault")
                    )?;
                }
            }
            None => writeln!(
                f,
                "for up to {} at once, in {orders} of Ganzir's own choices",
                count(faults, "fault")
            )?,
        }

        let ruled_out = |f: &mut fmt::Formatter<'_>, name: &str, by: &str| {
            writeln!(f, "  {name}: ruled out by `assume({by})`")
        };
        let tried = |kind| self.kinds.get(&kind).copied().unwrap_or_default();
        let line = |f: &mut fmt::Formatter<'_>, name: &str, kind, how: String| match tried(kind) {
            0 => {
                let why = if faults == 0 {
                    "the test asks for no faults"
                } else if self.sampled.is_some() {
                    "the sample has none"
                } else if kind == Kind::Power && self.skipped > 0 {
                    "each was skipped, see below"
                } else {
                    "no place for it"
                };
                writeln!(f, "  {name}: not tried, {why}")
            }
            n => writeln!(f, "  {name}: {}{how}", count(n, "time")),
        };
        if s.power_stays_on {
            ruled_out(f, "power loss", "PowerStaysOn")?;
        } else {
            let back: Vec<String> = self.off.iter().copied().map(back).collect();
            let how = format!(", with the power back {}", back.join(" or "));
            line(f, "power loss", Kind::Power, how)?;
        }
        if s.outcomes_on_time {
            ruled_out(f, "late Outcome", "OutcomesOnTime")?;
        } else {
            let mut how = Vec::new();
            if self.clock_moves > 0 {
                how.push(format!(
                    "by up to {}",
                    count(self.clock_moves, "clock move")
                ));
            }
            match self.alone {
                Some(VirtualDuration(0)) => {
                    how.push("until nothing else was left to do".to_owned());
                }
                Some(moved) => how.push(format!(
                    "until {} after nothing else was left to do",
                    length(moved)
                )),
                None => {}
            }
            if let Some(late) = self.worked_on {
                how.push(format!(
                    "by up to {} while the application took many steps",
                    length(late)
                ));
            }
            if self.never_arrived {
                how.push("not arrived when its instance ended".to_owned());
            }
            let how = format!(", {}", how.join(", or "));
            line(f, "late Outcome", Kind::Late, how)?;
        }
        if s.never_stopped {
            ruled_out(f, "stop by the operator", "NeverStopped")?;
        } else {
            line(f, "stop by the operator", Kind::Stop, String::new())?;
        }
        if s.one_instance {
            ruled_out(f, "second instance", "OneInstance")?;
        } else {
            let mut how = Vec::new();
            if self.to_end {
                how.push("to its end".to_owned());
            }
            if self.commands > 0 {
                let commands = count(self.commands, "Command");
                how.push(format!("until its power went after up to {commands}"));
            }
            let how = format!(", {}", how.join(" or "));
            line(f, "second instance", Kind::Second, how)?;
        }

        if self.longer {
            writeln!(
                f,
                "  not tried: higher counts of a second instance, or of a late Outcome that is \
                 not as late as it can be, which weigh two faults"
            )?;
        }
        if self.hurried {
            writeln!(
                f,
                "  not tried in full: a late Outcome that came through early, because the \
                 application did too many steps while it waited"
            )?;
        }
        if let Some(most) = self.stopped_at {
            writeln!(
                f,
                "  not tried: an Outcome late by more than {}, although the application had more \
                 to do, except as late as it can be and as the only fault. `clock_moves = ..` \
                 sets how many",
                count(most, "clock move")
            )?;
        }
        if s.thorough {
            writeln!(f, "  nothing was skipped (`thorough`)")?;
        } else {
            let same = if s.time_does_not_matter {
                "the same world and instance id (`assume(TimeDoesNotMatter)` ignores the time)"
            } else {
                "the same world, virtual time and instance id"
            };
            writeln!(
                f,
                "  skipped: {}, and {} cut short, because a restart with {same} was explored \
                 before",
                count(self.skipped, "power loss"),
                count(self.cut, "run")
            )?;
        }
        write!(
            f,
            "  This doesn't replace `ganzir_test::determinism_test!`, which covers several orders."
        )
    }
}

/// What kind of failure ended an exploration.
///
/// `#[non_exhaustive]`: a later release may add a variant, so a `match` on it
/// needs a `_` arm.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum FailureKind {
    /// The test's body panicked, such as in an `assert!`.
    Body,
    /// An instance panicked or ended in a way it must not, or virtual time
    /// ended.
    Instance,
    /// A run didn't repeat the part it shares with an earlier one: it went
    /// another way, or failed, before its new fault.
    NotRepeatable,
    /// The runs go over [`Settings::max_runs`], or those that others repeat
    /// take more than 2 GiB of memory.
    OverLimit,
    /// The application's plugins don't fit together.
    Preflight,
    /// The body never called [`Trial::run`](crate::Trial::run).
    NeverRan,
    /// A handle to the world outlived the application.
    WorldKept,
    /// The settings ask for something impossible.
    Settings,
}

/// Why an explored test failed.
///
/// Its [`Display`](fmt::Display) is the report. For a test that is
/// repeatable, body included, it is the same on every machine and every time.
/// With [`FailureKind::NotRepeatable`] the details can differ each time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure(Box<Inner>);

#[derive(Debug, Clone, PartialEq, Eq)]
struct Inner {
    test: String,
    runs: u64,
    kind: FailureKind,
    text: String,
    estimate: Option<u64>,
    plan: Option<Plan>,
    /// Each fault that hit in words, and what would rule it out.
    faults: Vec<(String, String)>,
    world: Option<String>,
}

impl Failure {
    pub(crate) fn new(test: &str, runs: u64, kind: FailureKind, text: String) -> Self {
        Self(Box::new(Inner {
            test: test.to_owned(),
            runs,
            kind,
            text,
            estimate: None,
            plan: None,
            faults: Vec::new(),
            world: None,
        }))
    }
    pub(crate) fn set_estimate(&mut self, runs: u64) {
        self.0.estimate = Some(runs);
    }
    pub(crate) fn set_run(&mut self, plan: Plan, hits: Vec<Hit>, world: Option<String>) {
        self.0.plan = Some(plan);
        self.0.faults = hits.iter().map(|hit| (words(hit), rule_out(hit))).collect();
        self.0.world = world;
    }

    /// What kind of failure it is.
    #[must_use]
    pub fn kind(&self) -> FailureKind {
        self.0.kind
    }
    /// How many runs it took to find it, with the one that failed.
    #[must_use]
    pub fn runs(&self) -> u64 {
        self.0.runs
    }
    /// The plan of the run that failed, or `None` if it isn't about one run.
    #[must_use]
    pub fn plan(&self) -> Option<&Plan> {
        self.0.plan.as_ref()
    }
    /// About how many runs the exploration needs in all, up to the number of
    /// faults it stopped at, if they go over [`Settings::max_runs`].
    #[must_use]
    pub fn estimate(&self) -> Option<u64> {
        self.0.estimate
    }
}

/// What an instance had handled when it was stopped: the last Message, given
/// as its `Debug` text, and the Commands it led to, or else the last one before
/// it. `carried` holds each Command of the instance after its plugin, the first
/// `earlier` of them from before that Message.
pub(crate) fn before_stop(message: &str, carried: &[(Rc<str>, Rc<str>)], earlier: usize) -> String {
    let told = |(by, command): &(Rc<str>, Rc<str>)| format!("{by} had carried out `{command}`");
    let led_to: Vec<String> = carried.iter().skip(earlier).map(told).collect();
    match (led_to.split_last(), carried.last()) {
        (Some((last, [])), _) => format!("`{message}` and {last}"),
        (Some((last, others)), _) => format!("`{message}`, {} and {last}", others.join(", ")),
        (None, Some(last)) => format!("`{message}`, with no Command since {}", told(last)),
        (None, None) => format!("`{message}` and before any Command was carried out"),
    }
}

fn words(hit: &Hit) -> String {
    let Hit {
        at, instance, by, ..
    } = hit;
    let at = at.0;
    let what = &hit.what;
    match hit.fault {
        Fault::PowerLoss { off } => {
            let back = back(off);
            format!(
                "At {at} ms the power of instance {instance} went, after {by} had carried out \
                 `{what}` and before its Outcome arrived. The power came back {back}, and a fresh instance started."
            )
        }
        Fault::LateOutcome { .. } => {
            let how = match hit.arrival {
                Arrival::NotYet => {
                    "was late, and it had not arrived when that instance ended".to_owned()
                }
                Arrival::Counted(moves) => {
                    format!("arrived late: after {}", count(moves, "more clock move"))
                }
                Arrival::Alone(VirtualDuration(0)) => {
                    "arrived late: once nothing else was left to do".to_owned()
                }
                Arrival::Alone(moved) => format!(
                    "arrived late: {} after nothing else was left to do",
                    length(moved)
                ),
                Arrival::Hurried(late) => format!(
                    "arrived late: after {}, in which the instance had taken many steps",
                    length(late)
                ),
            };
            format!(
                "At {at} ms an Outcome of `{what}` was due for {by} of instance {instance}, but \
                 it {how}."
            )
        }
        Fault::Stop => format!(
            "At {at} ms the operator stopped instance {instance}, after it had handled {what}. A \
             fresh instance started once it had ended."
        ),
        Fault::SecondInstance { commands } => {
            let until = match commands {
                None => "to its end".to_owned(),
                Some(n) => format!("until its power went after {}", count(n, "Command")),
            };
            format!(
                "At {at} ms, before {by} of instance {instance} carried out `{what}`, a second \
                 instance worked on the same world {until}."
            )
        }
    }
}

fn rule_out(hit: &Hit) -> String {
    match hit.fault {
        Fault::PowerLoss {
            off: VirtualDuration(0),
        } => "`assume(PowerStaysOn)`".to_owned(),
        Fault::PowerLoss { .. } => {
            "`assume(BackWithin(..))` with the longest time the power is off, or \
             `assume(PowerStaysOn)`"
                .to_owned()
        }
        Fault::LateOutcome { .. } => "`assume(OutcomesOnTime)`".to_owned(),
        Fault::Stop => "`assume(NeverStopped)`".to_owned(),
        Fault::SecondInstance { commands: None } => "`assume(OneInstance)`".to_owned(),
        Fault::SecondInstance { .. } => {
            "`assume(OneInstance)`, or `assume(PowerStaysOn)`".to_owned()
        }
    }
}

/// `text` with every line indented.
fn indented(text: &str) -> String {
    text.lines()
        .map(|line| {
            if line.is_empty() {
                "\n".to_string()
            } else {
                format!("    {line}\n")
            }
        })
        .collect()
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Inner {
            test,
            runs,
            kind,
            text,
            plan,
            faults,
            world,
            ..
        } = &*self.0;
        let Some(plan) = plan else {
            writeln!(f, "{test} could not be explored:\n")?;
            return write!(f, "{}", indented(text).trim_end_matches('\n'));
        };
        if plan.faults.is_empty() {
            writeln!(f, "{test} failed without a fault:\n")?;
        } else if *kind == FailureKind::NotRepeatable {
            writeln!(
                f,
                "{test} passed without a fault, but it isn't repeatable:\n"
            )?;
        } else {
            let n = u64::try_from(faults.len()).unwrap_or(u64::MAX);
            writeln!(
                f,
                "{test} passes without a fault, and fails with {}:\n",
                count(n, "fault")
            )?;
        }
        writeln!(f, "{}", indented(text))?;
        if !faults.is_empty() {
            writeln!(f, "What went wrong around it:")?;
            for (i, (words, rule_out)) in faults.iter().enumerate() {
                writeln!(f, "  {}. {words}", i.saturating_add(1))?;
                writeln!(f, "     If this can't happen, say so: {rule_out}.")?;
            }
            writeln!(f)?;
        }
        if let Some(world) = world {
            writeln!(f, "The world at the end:\n{}", indented(world))?;
        }
        write!(
            f,
            "Found on run {runs}, under order {} (the seed of Ganzir's own choices). {}",
            plan.order,
            if *kind == FailureKind::NotRepeatable {
                "The details can differ when the test runs again."
            } else {
                "A repeatable test gives the same report when it runs again."
            }
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stop_is_told_by_the_commands_before_it() {
        let carried: Vec<(Rc<str>, Rc<str>)> = [("`#0 a`", "One"), ("`#1 b`", "Two")]
            .map(|(by, command)| (by.into(), command.into()))
            .into();
        let words = |carried, earlier| before_stop("Said(Owed(1))", carried, earlier);
        assert_eq!(
            words(&[], 0),
            "`Said(Owed(1))` and before any Command was carried out"
        );
        assert_eq!(
            words(&carried, 0),
            "`Said(Owed(1))`, `#0 a` had carried out `One` and `#1 b` had carried out `Two`"
        );
        assert_eq!(
            words(&carried, 1),
            "`Said(Owed(1))` and `#1 b` had carried out `Two`"
        );
        assert_eq!(
            words(&carried, 2),
            "`Said(Owed(1))`, with no Command since `#1 b` had carried out `Two`"
        );
    }

    #[test]
    fn only_ten_years_are_told_in_years() {
        assert_eq!(length(TEN_YEARS), "ten years");
        assert_eq!(length(VirtualDuration(DAY_MS)), "1 day");
        assert_eq!(length(VirtualDuration(3_651 * DAY_MS)), "3651 days");
        assert_eq!(length(VirtualDuration(1_500)), "1500 ms");
    }
}
