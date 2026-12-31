//! Which runs to do, in which order, and when to stop.

use alloc::borrow::ToOwned;
use alloc::collections::BTreeSet;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::panic::AssertUnwindSafe;
use std::panic::catch_unwind;

use ganzir_ecosystem_sim::VirtualTime;

use crate::fault::{FAR_END, Fault, Plan, PlannedFault};
use crate::report::{Coverage, Failure, FailureKind, Sampled, count};
use crate::run::{
    Base, Cause, Event, Halt, Last, Point, Restart, Seen, Session, Trial, What, message,
};
use crate::settings::{OverLimit, Settings};

/// Runs `body` once without a fault, then again with every combination of
/// faults that `settings` asks for, and returns what was covered.
///
/// This is what the [`test`](macro@crate::test) attribute calls. Use it for a
/// test that looks at the [`Coverage`] or at the [`Failure`] itself. `test`
/// names the test in both.
///
/// It stops at the first failure. A panic in the body or in a plugin prints
/// Rust's own message, once.
///
/// # Errors
///
/// Returns a [`Failure`], whose [`kind`](Failure::kind) tells a run that
/// failed from an exploration that could not be done, such as one with more
/// runs than [`Settings::max_runs`] allows.
///
/// # Panics
///
/// Panics if dropping `body` does, as when a value that it captured panics in
/// its `Drop`. That panic comes out in place of the [`Coverage`] or the
/// [`Failure`].
///
/// # Abort
///
/// The process aborts, and the [`Failure`] is lost, if a `Drop` in the
/// application or in `body` panics while a panic unwinds, as anywhere in Rust.
/// A test built with `panic = "abort"` aborts at its first panic.
///
/// # Examples
///
/// ```
/// use ganzir::{App, AppBuilder, Plugins};
/// use ganzir_ecosystem_sim::{Sim, VirtualTime};
/// use ganzir_explore::{Settings, Shared, explore};
/// use ganzir_signal::SignalOutcome;
/// use ganzir_signal_sim::SimSignal;
///
/// ganzir_macros::messages! { pub enum Msg { SignalOutcome(SignalOutcome) } }
///
/// fn application(_: Shared<()>) -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>> {
///     App::builder().add_plugin(ganzir_signal::plugin(SimSignal::at(VirtualTime(10))))
/// }
///
/// let coverage = explore("stops_on_a_signal", &Settings::default(), |trial| {
///     trial.run((), application);
/// })?;
/// assert!(coverage.runs() > 1);
/// # Ok::<(), ganzir_explore::Failure>(())
/// ```
// design-basis:fault-exploration
pub fn explore(
    test: &str,
    settings: &Settings,
    body: impl Fn(Trial<'_>),
) -> Result<Coverage, Failure> {
    let mut exploration = Exploration {
        settings,
        body,
        seen: Seen::default(),
        bases: Vec::new(),
        coverage: Coverage::new(test, settings),
        kept: 0,
        most_kept: MOST_KEPT,
        #[cfg(test)]
        logs: Vec::new(),
    };
    exploration.all()?;
    Ok(exploration.coverage)
}

/// A run already done, to which later runs add a fault.
struct Node {
    plan: Plan,
    events: Vec<Rc<Event>>,
    points: Vec<Point>,
    /// About how many bytes it takes that the run it repeats doesn't.
    size: usize,
}

/// The most bytes that the runs kept for others to repeat may take: 2 GiB.
///
/// With two faults, every run with one fault is kept. A program whose world is
/// so large that they take more needs minutes for the runs with two.
const MOST_KEPT: usize = 2 << 30;

/// A run to do: a run already done, and one more thing that goes wrong after
/// everything in it.
///
/// That is a new fault, or a higher count for one that is already there: the
/// power of a second instance goes, or a late Outcome waits for one more move
/// of the clock, or, from a count of one, for as long as it can. A count is
/// raised only at the moment when the run could go either way. So each plan is
/// reached once, through runs that are already done, also when another fault is
/// what makes the higher count possible.
struct Child {
    plan: Plan,
    last: Last,
    after: usize,
    /// What the fresh instance starts from, when that is known beforehand.
    restart: Option<Restart>,
    /// About how many runs it stands for in an estimate.
    likely: u64,
}

struct Exploration<'a, B> {
    settings: &'a Settings,
    body: B,
    seen: Seen,
    /// How the run without a fault went, for each order.
    bases: Vec<Base>,
    coverage: Coverage,
    /// How many bytes the runs take that are kept for others to repeat.
    kept: usize,
    most_kept: usize,
    /// What happened in each run.
    #[cfg(test)]
    logs: Vec<Vec<Rc<Event>>>,
}

impl<B: Fn(Trial<'_>)> Exploration<'_, B> {
    fn all(&mut self) -> Result<(), Failure> {
        let settings = self.settings;
        if settings.orders == 0 || settings.max_steps == 0 {
            return Err(self.failure(
                FailureKind::Settings,
                "`orders` and `max_steps` must be at least 1".to_owned(),
            ));
        }
        self.admit(0, settings.orders)?;
        // The runs that the next number of faults adds to.
        let mut nodes = Vec::new();
        for order in 0..settings.orders {
            self.limit(0, settings.orders)?;
            let plan = Plan {
                order,
                faults: Vec::new(),
            };
            let done = self.run(plan.clone(), Last::None, Vec::new())?;
            self.bases.push(Base {
                stalled: done.stalled,
                clock_moves: done.clock_moves,
            });
            if settings.faults > 0 {
                let node = Rc::new(Node::new(plan, done));
                self.keep(&node)?;
                nodes.push(node);
            }
        }

        for level in 1..=settings.faults {
            let estimate = self.estimate(&nodes, level);
            if !self.admit(level, estimate)? {
                return self.sample(nodes, level, estimate);
            }
            let mut next = Vec::new();
            for parent in nodes {
                for child in self.children(&parent, level) {
                    self.explore(&parent, child, level, estimate, &mut next)?;
                }
                // Before the last level, the runs in `next` still hold what
                // they repeat of this one, so it stays counted.
                if level == settings.faults {
                    self.release(parent);
                }
            }
            nodes = next;
        }
        Ok(())
    }

    /// Does the run of `child`, and those that only raise a count in it
    /// without weighing more. Keeps them in `next` if more can be added.
    fn explore(
        &mut self,
        parent: &Rc<Node>,
        child: Child,
        level: u32,
        estimate: u64,
        next: &mut Vec<Rc<Node>>,
    ) -> Result<(), Failure> {
        let last = level == self.settings.faults;
        let mut waiting = Vec::from([(Rc::clone(parent), child)]);
        while let Some((parent, child)) = waiting.pop() {
            if self.known(&child) {
                self.coverage.skipped = self.coverage.skipped.saturating_add(1);
                self.release(parent);
                continue;
            }
            self.limit(level, estimate)?;
            let node = Rc::new(self.child(&parent, child)?);
            self.release(parent);
            let more = self.children(&node, level);
            if last {
                let above = self.children(&node, level.saturating_add(1));
                self.coverage.longer |= above.iter().any(|child| child.last != Last::New);
            }
            if !last || !more.is_empty() {
                self.keep(&node)?;
            }
            // The last ones first, because they are taken from the end.
            let more = more.into_iter().rev();
            waiting.extend(more.map(|child| (Rc::clone(&node), child)));
            if !last {
                next.push(node);
            }
        }
        Ok(())
    }

    /// Counts a run that others will repeat. Fails when all of them together
    /// take too much memory.
    fn keep(&mut self, node: &Node) -> Result<(), Failure> {
        self.kept = self.kept.saturating_add(node.size);
        if self.kept <= self.most_kept {
            return Ok(());
        }
        Err(self.failure(
            FailureKind::OverLimit,
            "The runs that later ones repeat, up to a new fault, took more than 2 GiB of memory \
             in all. Each keeps the whole world after every Command.\n\
             Choose one:\n  \
             - keep less in the world, such as only the newest entries of a log\n  \
             - fewer faults, or fewer orders: `faults = ..`, `orders = ..`\n  \
             - a statement that rules a fault out: `assume(OneInstance)`, `assume(NeverStopped)`, \
             `assume(OutcomesOnTime)`, `assume(PowerStaysOn)`"
                .to_owned(),
        ))
    }

    /// Lets go of a kept run, which is freed once nothing else holds it.
    fn release(&mut self, node: Rc<Node>) {
        if let Some(node) = Rc::into_inner(node) {
            self.kept = self.kept.saturating_sub(node.size);
        }
    }

    /// Whether the runs of a number of faults may start. `false` asks for a
    /// sample of them instead.
    fn admit(&self, faults: u32, estimate: u64) -> Result<bool, Failure> {
        if self.coverage.runs.saturating_add(estimate) <= self.settings.max_runs {
            return Ok(true);
        }
        match self.settings.over_limit {
            OverLimit::RunAll => Ok(true),
            OverLimit::Sample { .. } if faults > 0 => Ok(false),
            _ => Err(self.over_limit(faults, estimate, false)),
        }
    }

    /// Fails at the limit, when an estimate was too low.
    fn limit(&self, faults: u32, estimate: u64) -> Result<(), Failure> {
        if self.settings.over_limit == OverLimit::Fail
            && self.coverage.runs >= self.settings.max_runs
        {
            return Err(self.over_limit(faults, estimate, true));
        }
        Ok(())
    }

    fn over_limit(&self, faults: u32, estimate: u64, stopped: bool) -> Failure {
        let Settings { max_runs, .. } = self.settings;
        let runs = self.coverage.runs;
        let total = runs.saturating_add(estimate);
        let faults = count(u64::from(faults), "fault");
        let mut text = if stopped {
            format!(
                "The runs reached `max_runs = {max_runs}` while trying {faults} at once. About \
                 {estimate} runs were expected for that, and it needs more.\n"
            )
        } else {
            format!(
                "Trying {faults} at once needs about {estimate} runs, after {runs} for fewer: \
                 about {total} in all. That is over `max_runs = {max_runs}`, so none of them were \
                 started.\n"
            )
        };
        text.push_str(
            "Choose one, as a setting of the attribute:\n  \
             - more runs: `max_runs = ..`\n  \
             - fewer faults: `faults = ..`\n  \
             - a statement that rules a fault out: `assume(OneInstance)`, `assume(NeverStopped)`, \
             `assume(OutcomesOnTime)`, `assume(PowerStaysOn)`\n  \
             - every run, however many: `over_limit = run_all`\n  \
             - Outcomes that are late by less, for an application that polls: `clock_moves = ..`\n  \
             - a sample: `over_limit = sample(1_000, seed = 1)`",
        );
        let mut failure = self.failure(FailureKind::OverLimit, text);
        failure.set_estimate(total);
        failure
    }

    fn failure(&self, kind: FailureKind, text: String) -> Failure {
        Failure::new(&self.coverage.test, self.coverage.runs, kind, text)
    }

    /// Everything that can go wrong after a run's last fault and makes its
    /// plan weigh `weight`, in the order to try it.
    fn children(&mut self, node: &Node, weight: u32) -> Vec<Child> {
        let settings = self.settings;
        let base = usize::try_from(node.plan.order)
            .ok()
            .and_then(|order| self.bases.get(order))
            .map_or(0, |base| base.clock_moves);
        let most = settings.most_clock_moves(base);
        let mut points: Vec<&Point> = node.points.iter().collect();
        points.sort_by_key(|p| (p.step, p.what.fault_kind(), p.place));
        let mut children = Vec::new();
        let last_move = node
            .events
            .iter()
            .rposition(|event| matches!(**event, Event::Moved { .. }));
        for point in points {
            let mut push = |plan: Plan, last, restart, likely| {
                if plan.weight() == weight {
                    children.push(Child {
                        plan,
                        last,
                        after: point.after,
                        restart,
                        likely,
                    });
                }
            };
            let new = |fault| {
                let mut plan = node.plan.clone();
                plan.faults.push(PlannedFault {
                    place: point.place,
                    fault,
                });
                plan
            };
            let raised = |index: usize, fault| {
                let mut plan = node.plan.clone();
                if let Some(planned) = plan.faults.get_mut(index) {
                    planned.fault = fault;
                }
                plan
            };
            match &point.what {
                What::Carried { restart } if !settings.power_stays_on => {
                    for off in settings.times_off() {
                        // Without one the run goes past the last virtual time,
                        // and fails there.
                        let at = restart.at.0.checked_add(off.0).map(VirtualTime);
                        let restart = at.map(|at| Restart {
                            at,
                            ..restart.clone()
                        });
                        push(new(Fault::PowerLoss { off }), Last::New, restart, 1);
                    }
                }
                What::SecondCarried { fault, commands } if !settings.power_stays_on => {
                    let raised = raised(
                        *fault,
                        Fault::SecondInstance {
                            commands: Some(*commands),
                        },
                    );
                    push(raised, Last::Cut { fault: *fault }, None, 1);
                }
                // Whether another Outcome overtakes it shows only in the run
                // itself: the application may do more while it waits.
                What::Due if !settings.outcomes_on_time => {
                    // One for a count of one, and one for as late as it can
                    // be, which is the same if the clock moves no more.
                    let moves_on = last_move.is_some_and(|last| last >= point.after);
                    push(
                        new(Fault::LateOutcome { clock_moves: 1 }),
                        Last::New,
                        None,
                        if moves_on { 2 } else { 1 },
                    );
                }
                What::Waited {
                    fault,
                    moves,
                    far_end,
                    one_more,
                    likely,
                } => {
                    let last = Last::Wait {
                        fault: *fault,
                        beyond: *moves,
                    };
                    let late = |clock_moves| raised(*fault, Fault::LateOutcome { clock_moves });
                    let now = node.plan.faults.get(*fault).map(|planned| planned.fault);
                    if *one_more && *moves < most {
                        let likely = (*likely).min(most.saturating_sub(*moves));
                        push(late(moves.saturating_add(1)), last, None, likely);
                    } else if *one_more {
                        // A program that polls while it waits would allow any
                        // count.
                        let least = self.coverage.stopped_at.map_or(most, |at| at.min(most));
                        self.coverage.stopped_at = Some(least);
                    }
                    if *far_end && now == Some(Fault::LateOutcome { clock_moves: 1 }) {
                        push(late(FAR_END), last, None, 1);
                    }
                }
                What::Delivered if !settings.never_stopped => {
                    push(new(Fault::Stop), Last::New, None, 1);
                }
                What::Batch if !settings.one_instance => {
                    // One to its end, and one whose power goes after the
                    // first Command.
                    let likely = if settings.power_stays_on { 1 } else { 2 };
                    let fault = Fault::SecondInstance { commands: None };
                    push(new(fault), Last::New, None, likely);
                }
                _ => {}
            }
        }
        children
    }

    fn known(&self, child: &Child) -> bool {
        let left = self.settings.faults.saturating_sub(child.plan.weight());
        child
            .restart
            .as_ref()
            .is_some_and(|r| self.seen.covers(self.settings, child.plan.order, r, left))
    }

    /// How many runs the next number of faults takes, counted from the runs
    /// it adds to.
    fn estimate(&mut self, nodes: &[Rc<Node>], level: u32) -> u64 {
        let mut restarts = BTreeSet::new();
        let mut runs: u64 = 0;
        for node in nodes {
            for child in self.children(node, level) {
                let new = match &child.restart {
                    Some(restart) if !self.settings.thorough => {
                        !self.known(&child) && restarts.insert((child.plan.order, restart.clone()))
                    }
                    _ => true,
                };
                if new {
                    runs = runs.saturating_add(child.likely);
                }
            }
        }
        runs
    }

    /// Does `parent`'s run again, with one more thing going wrong.
    fn child(&mut self, parent: &Node, child: Child) -> Result<Node, Failure> {
        let known = parent.events.iter().take(child.after).cloned().collect();
        let done = self.run(child.plan.clone(), child.last, known)?;
        Ok(Node::new(child.plan, done))
    }

    /// Draws runs from the next number of faults, without drawing one twice.
    ///
    /// A higher count joins the runs to draw from once a run has shown that it
    /// makes a difference, as in [`Self::explore`].
    fn sample(&mut self, nodes: Vec<Rc<Node>>, level: u32, about: u64) -> Result<(), Failure> {
        let OverLimit::Sample { runs, seed } = self.settings.over_limit else {
            return Ok(());
        };
        let mut candidates: Vec<(Rc<Node>, Child)> = Vec::new();
        for node in nodes {
            let children = self.children(&node, level).into_iter();
            candidates.extend(children.map(|child| (Rc::clone(&node), child)));
            self.release(node);
        }
        let mut draw = Draw(seed);
        let mut done: u64 = 0;
        while done < runs
            && let Some(index) = draw.below(candidates.len())
        {
            let (parent, child) = candidates.swap_remove(index);
            if self.known(&child) {
                self.coverage.skipped = self.coverage.skipped.saturating_add(1);
                self.release(parent);
                continue;
            }
            let node = Rc::new(self.child(&parent, child)?);
            self.release(parent);
            done = done.saturating_add(1);
            let more = self.children(&node, level);
            if !more.is_empty() {
                self.keep(&node)?;
            }
            candidates.extend(more.into_iter().map(|child| (Rc::clone(&node), child)));
        }
        self.coverage.sampled = Some(Sampled {
            runs: done,
            // With none left to draw, the number is known.
            about: if candidates.is_empty() {
                done
            } else {
                let left = u64::try_from(candidates.len()).unwrap_or(u64::MAX);
                about.max(done.saturating_add(left))
            },
            faults: level,
        });
        Ok(())
    }

    /// Calls the body once under `plan`.
    fn run(&mut self, plan: Plan, last: Last, known: Vec<Rc<Event>>) -> Result<Session, Failure> {
        let mut session = Session {
            settings: self.settings.clone(),
            order: plan.order,
            left: self.settings.faults.saturating_sub(plan.weight()),
            plan: plan.faults.clone(),
            known,
            base: usize::try_from(plan.order)
                .ok()
                .and_then(|order| self.bases.get(order))
                .copied(),
            last,
            settled: last == Last::None,
            seen: core::mem::take(&mut self.seen),
            ..Session::default()
        };
        self.coverage.runs = self.coverage.runs.saturating_add(1);
        let body = catch_unwind(AssertUnwindSafe(|| {
            (self.body)(Trial {
                session: &mut session,
            });
        }))
        .map_err(message);
        self.seen = core::mem::take(&mut session.seen);
        #[cfg(test)]
        self.logs.push(session.events.clone());

        let (kind, text) = match (session.halt.take(), body) {
            (Some(Halt::Known), _) => {
                self.coverage.cut = self.coverage.cut.saturating_add(1);
                self.coverage.tried(&session);
                return Ok(session);
            }
            (Some(Halt::Failed(cause)), _) => cause_text(cause),
            (None, Err(text)) => (FailureKind::Body, text),
            (None, Ok(())) if !session.called => (
                FailureKind::NeverRan,
                "The test never called `run`, so there was nothing to explore. Call \
                 `trial.run(world, application)` in its body."
                    .to_owned(),
            ),
            (None, Ok(())) => {
                self.coverage.tried(&session);
                return Ok(session);
            }
        };
        // Whatever failed before the run's new fault, it had passed there in
        // the run that this one repeats.
        let kind = if session.settled {
            kind
        } else {
            FailureKind::NotRepeatable
        };
        let mut failure = self.failure(kind, text);
        failure.set_run(plan, session.hits, session.world);
        Err(failure)
    }
}

fn cause_text(cause: Cause) -> (FailureKind, String) {
    match cause {
        Cause::InstancePanicked(text) => (
            FailureKind::Instance,
            format!("The application panicked: {text}"),
        ),
        Cause::Ended(text) => (
            FailureKind::Instance,
            format!("The application failed: {text}"),
        ),
        Cause::TimeEnded(text) => (FailureKind::Instance, text),
        Cause::Preflight(text) => (FailureKind::Preflight, text),
        Cause::WorldKept => (
            FailureKind::WorldKept,
            "The application is gone, but a handle to its world is still alive, so the world \
             can't be returned. Keep each `Shared` only in the adapters that `application` \
             builds, and not in a static, a thread-local or a variable of the test."
                .to_owned(),
        ),
        Cause::NotRepeatable { expected, actual } => (
            FailureKind::NotRepeatable,
            format!(
                "The application or one of its simulated adapters isn't repeatable. This run had \
                 to repeat an earlier one up to its last fault, but it differed before that:\n  \
                 earlier: {expected}\n  \
                 now:     {actual}\n\
                 The usual causes are a `HashSet` or `HashMap` whose order shows, a real clock, \
                 and a random number. Use a `BTreeSet` or `BTreeMap`, take the time from \
                 `cx.now()`, and take random numbers from a generator with a fixed seed, kept in \
                 the adapter's state or in the world."
            ),
        ),
    }
}

impl Node {
    fn new(plan: Plan, session: Session) -> Self {
        let own = session.events.len().saturating_sub(session.known.len());
        let size = session
            .recorded
            .saturating_sub(session.repeated)
            .saturating_add(own.saturating_mul(size_of::<Event>()))
            .saturating_add(size_of_val(session.events.as_slice()))
            .saturating_add(size_of_val(session.points.as_slice()));
        Self {
            size,
            plan,
            events: session.events,
            points: session.points,
        }
    }
}

/// Draws numbers in an order fixed by a seed.
struct Draw(u64);

impl Draw {
    /// The next number below `total`, or `None` if there is none.
    fn below(&mut self, total: usize) -> Option<usize> {
        // splitmix64. The modulo bias is harmless: any fixed draw will do.
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        let at = (z ^ (z >> 31)).checked_rem(u64::try_from(total).ok()?)?;
        usize::try_from(at).ok()
    }
}

#[cfg(test)]
mod tests;
