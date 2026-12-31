//! Which runs to do, in which order, and when to stop.

use alloc::borrow::ToOwned;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::panic::AssertUnwindSafe;
use std::panic::catch_unwind;

use crate::fault::{Fault, Plan, PlannedFault};
use crate::report::{Coverage, Failure, FailureKind, Sampled, count};
use crate::run::{
    Base, Cause, Event, Explorer, Halt, Last, Point, Restart, Seen, Session, What, message,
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
/// let coverage = explore("stops_on_a_signal", &Settings::default(), |sim| {
///     sim.run((), application);
/// })?;
/// assert!(coverage.runs() > 1);
/// # Ok::<(), ganzir_explore::Failure>(())
/// ```
// design-basis:fault-exploration
pub fn explore(
    test: &str,
    settings: &Settings,
    body: impl Fn(Explorer<'_>),
) -> Result<Coverage, Failure> {
    let mut exploration = Exploration {
        settings,
        body,
        seen: Seen::default(),
        bases: Vec::new(),
        coverage: Coverage::new(test, settings),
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
}

/// A run to do: a run already done, and one more thing that goes wrong after
/// everything in it.
///
/// That is a new fault, or a higher count for one that is already there: the
/// power of a second instance goes, or a late Outcome waits for one more move
/// of the clock. A count is raised only at the moment when the run could go
/// either way. So each plan is reached once, through runs that are already
/// done, also when another fault is what makes the higher count possible.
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
    /// What happened in each run.
    #[cfg(test)]
    logs: Vec<Vec<Rc<Event>>>,
}

impl<B: Fn(Explorer<'_>)> Exploration<'_, B> {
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
            nodes.push(Node::new(plan, done));
        }

        for level in 1..=settings.faults {
            let estimate = self.estimate(&nodes, level);
            if !self.admit(level, estimate)? {
                return self.sample(&nodes, level, estimate);
            }
            let mut next = Vec::new();
            for parent in &nodes {
                for child in self.children(parent, level) {
                    self.explore(parent, child, level, estimate, &mut next)?;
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
        parent: &Node,
        child: Child,
        level: u32,
        estimate: u64,
        next: &mut Vec<Node>,
    ) -> Result<(), Failure> {
        let left = self.settings.faults.saturating_sub(level);
        let mut done = Vec::new();
        let mut waiting: Vec<(usize, Child)> = Vec::new();
        self.visit(parent, child, (level, estimate), &mut done, &mut waiting)?;
        while let Some((from, child)) = waiting.pop() {
            let Some(parent) = done.get(from).cloned() else {
                break;
            };
            self.visit(&parent, child, (level, estimate), &mut done, &mut waiting)?;
        }
        if left > 0 {
            next.extend(done.into_iter().filter_map(Rc::into_inner));
        }
        Ok(())
    }

    fn visit(
        &mut self,
        parent: &Node,
        child: Child,
        (level, estimate): (u32, u64),
        done: &mut Vec<Rc<Node>>,
        waiting: &mut Vec<(usize, Child)>,
    ) -> Result<(), Failure> {
        if self.known(&child) {
            self.coverage.skipped = self.coverage.skipped.saturating_add(1);
            return Ok(());
        }
        self.limit(level, estimate)?;
        let node = self.child(parent, child)?;
        // The last ones first, because they are taken from the end.
        let more = self.children(&node, level).into_iter().rev();
        waiting.extend(more.map(|child| (done.len(), child)));
        if level == self.settings.faults {
            let above = self.children(&node, level.saturating_add(1));
            self.coverage.longer |= above.iter().any(|child| child.last != Last::New);
        }
        done.push(Rc::new(node));
        Ok(())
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
        let most = usize::try_from(node.plan.order)
            .ok()
            .and_then(|order| self.bases.get(order))
            .map_or(0, |base| base.clock_moves)
            .saturating_add(2);
        let mut points: Vec<&Point> = node.points.iter().collect();
        points.sort_by_key(|p| (p.step, p.what.fault_kind(), p.place));
        let mut children = Vec::new();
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
                        let mut restart = restart.clone();
                        restart.at.0 = restart.at.0.saturating_add(off.0);
                        push(new(Fault::PowerLoss { off }), Last::New, Some(restart), 1);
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
                    push(
                        new(Fault::LateOutcome { clock_moves: 1 }),
                        Last::New,
                        None,
                        1,
                    );
                }
                // A program that polls while it waits would allow any count.
                // Beyond this one, everything that the run without a fault
                // does has long overtaken the Outcome.
                What::Waited { moves, .. } if *moves >= most => self.coverage.longer = true,
                What::Waited {
                    fault,
                    moves,
                    likely,
                } => {
                    let clock_moves = moves.saturating_add(1);
                    push(
                        raised(*fault, Fault::LateOutcome { clock_moves }),
                        Last::Wait {
                            fault: *fault,
                            beyond: *moves,
                        },
                        None,
                        (*likely).min(most.saturating_sub(*moves)),
                    );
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
    fn estimate(&mut self, nodes: &[Node], level: u32) -> u64 {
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
    fn sample(&mut self, nodes: &[Node], level: u32, about: u64) -> Result<(), Failure> {
        let OverLimit::Sample { runs, seed } = self.settings.over_limit else {
            return Ok(());
        };
        let mut candidates: Vec<(usize, Child)> = Vec::new();
        for (index, node) in nodes.iter().enumerate() {
            for child in self.children(node, level) {
                candidates.extend(as_drawn(child).map(|child| (index, child)));
            }
        }
        let total = u64::try_from(candidates.len()).unwrap_or(u64::MAX);
        let mut candidates: Vec<Option<(usize, Child)>> =
            candidates.into_iter().map(Some).collect();

        let mut draw = Draw::new(seed, total);
        let mut done: u64 = 0;
        while done < runs
            && let Some(index) = draw.next()
        {
            let drawn = usize::try_from(index)
                .ok()
                .and_then(|index| candidates.get_mut(index))
                .and_then(Option::take);
            let Some((node, child)) = drawn.and_then(|(i, child)| Some((nodes.get(i)?, child)))
            else {
                break;
            };
            if self.known(&child) {
                self.coverage.skipped = self.coverage.skipped.saturating_add(1);
                continue;
            }
            self.child(node, child)?;
            done = done.saturating_add(1);
        }
        self.coverage.sampled = Some(Sampled {
            runs: done,
            about: about.max(done),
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
            (self.body)(Explorer {
                session: &mut session,
            });
        }));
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
            (None, Err(panic)) => (FailureKind::Body, message(panic.as_ref())),
            (None, Ok(())) if !session.called => (
                FailureKind::NeverRan,
                "The test never called `run`, so there was nothing to explore. Call \
                 `sim.run(world, application)` in its body."
                    .to_owned(),
            ),
            (None, Ok(())) => {
                self.coverage.tried(&session);
                return Ok(session);
            }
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
        Self {
            plan,
            events: session.events,
            points: session.points,
        }
    }
}

/// The runs to draw from that `child` stands for. A sample adds one thing to
/// a run already done, so it draws the higher counts directly.
fn as_drawn(child: Child) -> impl Iterator<Item = Child> {
    let mut more = Vec::new();
    match (child.last, child.plan.faults.last().map(|f| f.fault)) {
        (Last::New, Some(Fault::SecondInstance { commands: None })) if child.likely > 1 => {
            let mut plan = child.plan.clone();
            if let Some(last) = plan.faults.last_mut() {
                last.fault = Fault::SecondInstance { commands: Some(1) };
            }
            more.push(plan);
        }
        (Last::Wait { fault, beyond }, _) => {
            for higher in 2..=child.likely {
                let mut plan = child.plan.clone();
                if let Some(late) = plan.faults.get_mut(fault) {
                    late.fault = Fault::LateOutcome {
                        clock_moves: beyond.saturating_add(higher),
                    };
                }
                more.push(plan);
            }
        }
        _ => {}
    }
    let (last, after) = (child.last, child.after);
    core::iter::once(child).chain(more.into_iter().map(move |plan| Child {
        plan,
        last,
        after,
        restart: None,
        likely: 1,
    }))
}

/// Draws each number below a total once, in an order fixed by a seed.
struct Draw {
    state: u64,
    left: u64,
    /// The numbers that were moved into the place of one already drawn.
    moved: BTreeMap<u64, u64>,
}

impl Draw {
    fn new(seed: u64, total: u64) -> Self {
        Self {
            state: seed,
            left: total,
            moved: BTreeMap::new(),
        }
    }
}

impl Iterator for Draw {
    type Item = u64;

    /// One step of a Fisher-Yates shuffle that stores only what it moved.
    fn next(&mut self) -> Option<u64> {
        // splitmix64. The modulo bias is harmless: any fixed draw will do.
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        let at = (z ^ (z >> 31)).checked_rem(self.left)?;
        self.left = self.left.saturating_sub(1);
        let last = self.moved.remove(&self.left).unwrap_or(self.left);
        if at == self.left {
            return Some(last);
        }
        Some(self.moved.insert(at, last).unwrap_or(at))
    }
}

#[cfg(test)]
mod tests;
