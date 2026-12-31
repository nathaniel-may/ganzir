//! One run: the instances that share one world, and the faults that hit them.

use alloc::borrow::ToOwned;
use alloc::boxed::Box;
use alloc::collections::{BTreeMap, BTreeSet, VecDeque};
use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::any::Any;
use core::fmt::Debug;
use core::hash::Hash;
use core::mem::ManuallyDrop;
use core::panic::AssertUnwindSafe;
use std::panic::{catch_unwind, resume_unwind};

use ganzir::{
    AppBuilder, ChoicePoint, Contains, Envelope, ExitReason, Messages, PluginId, Plugins, Progress,
    Roster, ShutdownRequested, Start, Witness,
};
use ganzir_ecosystem_sim::{Sim, SimHub, VirtualDuration, VirtualTime};
use ganzir_run::{InstanceId, RunStart, RunWitness, start_run};
use ganzir_sim::{Seeded, SimConfig};

use crate::fault::{Fault, Kind, PlannedFault};
use crate::report::before_stop;
use crate::settings::Settings;
use crate::world::{Kept, Shared, Snapshot};

/// What an explored test gets, to run its application with.
///
/// See the [crate documentation](crate) for how a test uses it.
#[derive(Debug)]
pub struct Trial<'a> {
    pub(crate) session: &'a mut Session,
}

/// Says that a run ends early, and is what it unwinds with. Nothing prints it.
///
/// Only [`Session::cut`] makes one, and it keeps the reason first. So an
/// adapter's `Drop` that panics on the way out doesn't hide it. A second panic
/// during that unwind still aborts the process, as anywhere in Rust.
struct Cut;

impl Trial<'_> {
    /// Runs the application on `world` and returns the world as it is at the
    /// end.
    ///
    /// `application` builds one instance around its handle to the world, and
    /// is called again for each fresh instance. It returns an [`AppBuilder`], so
    /// a wiring mistake is reported as a failing test.
    ///
    /// The run ends when an instance ends by itself: it exits cleanly, or
    /// nothing is left to do, as in a service that waits for a signal. A run
    /// that fails, whose rest is known already, or for which virtual time ends
    /// too soon doesn't return. It unwinds through the body, so the body never
    /// sees a world from halfway.
    ///
    /// # Examples
    ///
    /// See the [crate example](crate#examples).
    ///
    /// It takes the trial by value, because one test explores one
    /// application. A second call doesn't compile:
    ///
    /// ```compile_fail,E0382
    /// # use ganzir::{App, AppBuilder, Plugins};
    /// # use ganzir_ecosystem_sim::Sim;
    /// # use ganzir_explore::{Shared, Trial};
    /// # ganzir_macros::messages! { pub enum Msg {} }
    /// fn application(_: Shared<u8>) -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>> {
    ///     App::builder()
    /// }
    /// fn body(trial: Trial) {
    ///     trial.run(0, application);
    ///     trial.run(0, application);
    /// }
    /// ```
    ///
    /// A world is compared through its [`Hash`] and its `Debug` text. A restart
    /// is skipped only when both are those of an earlier one, so between them
    /// they must show everything that the adapters or the test's asserts look
    /// at. Derived ones do. Hand-written ones must also show an equal world the
    /// same way in every run.
    ///
    /// A `HashSet` and a `HashMap` have no [`Hash`]. Use a `BTreeSet` or a
    /// `BTreeMap`:
    ///
    /// ```compile_fail,E0277
    /// # use ganzir::{App, AppBuilder, Plugins};
    /// # use ganzir_ecosystem_sim::Sim;
    /// # use ganzir_explore::{Shared, Trial};
    /// # use std::collections::HashSet;
    /// # ganzir_macros::messages! { pub enum Msg {} }
    /// fn application(_: Shared<HashSet<u8>>) -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>> {
    ///     App::builder()
    /// }
    /// fn body(trial: Trial) {
    ///     trial.run(HashSet::new(), application);
    /// }
    /// ```
    ///
    /// # Panics
    ///
    /// Unwinds when the run fails, or when its rest is known from an earlier
    /// run. Also unwinds when the run is given up because virtual time ends too
    /// soon: see [`Settings::start`](crate::Settings::start). The test can pass then,
    /// although the asserts after `run` were not reached in that run. Let the
    /// unwind pass. A body that catches it breaks the
    /// exploration: it goes on without a world, and what it finds from there
    /// on is ignored. The test still fails if the run did.
    ///
    /// # Abort
    ///
    /// The process aborts, and the report is lost, if a `Drop` of yours panics
    /// while a panic unwinds, as anywhere in Rust: say, an adapter's after its
    /// own `execute` panicked, or two adapters' one after the other.
    pub fn run<W, M, P>(
        self,
        world: W,
        application: impl Fn(Shared<W>) -> AppBuilder<Sim, M, P>,
    ) -> W
    where
        W: Debug + Hash,
        M: Messages + Debug,
        P: Plugins<Sim, M>,
    {
        let session = self.session;
        session.called = true;
        let world = Kept::new(world);
        let ended = catch_unwind(AssertUnwindSafe(|| session.main(&world, &application)));
        let ended = ended.map_err(message);
        if let Err(text) = &ended {
            session.fail(Cause::InstancePanicked(text.clone()));
        }
        // The author's `Debug` can panic, so any failure is kept by now.
        session.world = Some(shown(&world));
        if let Ok(Ok(())) = ended {
            match world.into_world() {
                Some(world) => return world,
                None => session.fail(Cause::WorldKept),
            };
        } else {
            // A `Drop` that panics during the unwind below would abort the
            // process, and the report with it.
            let _ = catch_unwind(AssertUnwindSafe(|| drop(world)));
        }
        resume_unwind(Box::new(Cut))
    }
}

/// The world for a report, or why it can't be shown.
fn shown<W: Debug + Hash>(world: &Kept<W>) -> String {
    catch_unwind(AssertUnwindSafe(|| world.text())).unwrap_or_else(|payload| {
        format!(
            "It can't be shown, because its `Debug` panicked: {}",
            message(payload)
        )
    })
}

/// The text of a panic's payload.
///
/// The payload is never dropped: one of the author's can panic in its `Drop`,
/// and that would hide the failure.
pub(crate) fn message(payload: Box<dyn Any + Send>) -> String {
    let payload = ManuallyDrop::new(payload);
    payload
        .downcast_ref::<&'static str>()
        .map(|text| (*text).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a panic whose payload is not text".to_owned())
}

/// Why a run ended before its application did.
#[derive(Debug)]
pub(crate) enum Halt {
    /// The rest is known: an earlier run restarted in the same state.
    Known,
    /// Virtual time ended before a fresh instance could start, or before a phase
    /// had its full time.
    NoTimeLeft,
    Failed(Cause),
}

/// What failed in a run, other than the body.
#[derive(Debug)]
pub(crate) enum Cause {
    InstancePanicked(String),
    /// An instance ended in a way that fails the test.
    Ended(String),
    NotRepeatable {
        expected: String,
        actual: String,
    },
    Preflight(String),
    WorldKept,
}

/// One thing that happened in a run. A later run repeats it, up to its last
/// fault.
#[derive(Debug, PartialEq)]
pub(crate) enum Event {
    Started {
        instance: u32,
        at: VirtualTime,
        /// Its plugins and the Messages each one handles. An Envelope doesn't
        /// say who gets a Fact, so this tells.
        roster: Option<Roster>,
        world: Snapshot,
    },
    Moved {
        instance: u32,
        to: VirtualTime,
    },
    /// An Outcome was due, whether or not it is made to wait.
    Due {
        instance: u32,
        by: Rc<str>,
        command: Rc<str>,
        /// The Command's number in the instance, from 0. It tells two with the
        /// same text apart.
        number: u64,
        /// Its `Debug` text.
        outcome: Rc<str>,
        at: VirtualTime,
    },
    Delivered {
        instance: u32,
        /// The Envelope's `Debug` text. It tells who gets the Message, except
        /// for a Fact: [`Event::Started`] tells who handles those.
        envelope: Rc<str>,
        /// The Commands that logic gave for it, each after its plugin.
        gave: Vec<(Rc<str>, Rc<str>)>,
        at: VirtualTime,
    },
    Carried {
        instance: u32,
        by: Rc<str>,
        command: Rc<str>,
        /// The Outcomes it reported, as `Debug` text, and when each is due.
        reported: Vec<(VirtualTime, Rc<str>)>,
        at: VirtualTime,
        world: Snapshot,
    },
}

impl Event {
    /// What happened, and the world after it.
    pub(crate) fn describe(&self) -> String {
        let (what, world) = match self {
            Self::Started {
                instance,
                at,
                roster,
                world,
            } => (
                format!(
                    "instance {instance} started at {} ms with {}",
                    at.0,
                    roster.as_ref().map_or_else(String::new, plugins)
                ),
                Some(&world.text),
            ),
            Self::Moved { instance, to } => (
                format!("the clock of instance {instance} moved to {} ms", to.0),
                None,
            ),
            Self::Due {
                instance,
                by,
                command,
                number,
                outcome,
                at,
            } => (
                format!(
                    "the Outcome `{outcome}` of `{command}`, Command {} of instance {instance}, \
                     was due for {by} at {} ms",
                    number.saturating_add(1),
                    at.0
                ),
                None,
            ),
            Self::Delivered {
                instance,
                envelope,
                gave,
                at,
            } => (
                format!(
                    "instance {instance} was delivered `{envelope}` at {} ms, and {}",
                    at.0,
                    list(gave, "no plugin gave a Command", |(by, command)| {
                        format!("{by} gave `{command}`")
                    })
                ),
                None,
            ),
            Self::Carried {
                instance,
                by,
                command,
                reported,
                at,
                world,
            } => (
                format!(
                    "{by} of instance {instance} carried out `{command}` at {} ms, reporting {}",
                    at.0,
                    list(reported, "no Outcome", |(at, outcome)| {
                        format!("`{outcome}` for {} ms", at.0)
                    })
                ),
                Some(&world.text),
            ),
        };
        match world {
            Some(world) => format!("{what}, and the world was {world}"),
            None => what,
        }
    }
}

/// Every plugin and the Messages it handles.
fn plugins(roster: &Roster) -> String {
    let labels: Vec<_> = roster.labels().collect();
    list(&labels, "no plugin", |label| {
        let handled: Vec<_> = roster.inputs(label.id).map(|(name, _)| name).collect();
        format!(
            "`#{} {}` ({}) handling {}",
            label.id.index(),
            label.name,
            label.type_path,
            list(&handled, "nothing", |name| format!("`{name}`"))
        )
    })
}

/// `items` in words, or `none` when there are none.
fn list<T>(items: &[T], none: &str, told: impl Fn(&T) -> String) -> String {
    if items.is_empty() {
        none.to_owned()
    } else {
        items.iter().map(told).collect::<Vec<_>>().join(", ")
    }
}

/// A place where a fault can happen.
#[derive(Debug, Clone)]
pub(crate) struct Point {
    pub(crate) place: u64,
    /// Groups the places that belong to one step of one instance.
    pub(crate) step: u64,
    /// How many events came before a fault here.
    pub(crate) after: usize,
    pub(crate) what: What,
}

#[derive(Debug, Clone)]
pub(crate) enum What {
    /// A Command was carried out. `restart` is what a fresh instance would
    /// start from if the power went now.
    Carried { restart: Restart },
    /// A second instance, which would work to its end, carried out its
    /// Command number `commands`. Its power could go now.
    SecondCarried { fault: usize, commands: u64 },
    /// A late Outcome comes through after `moves` clock moves. It could wait
    /// for more.
    Waited {
        fault: usize,
        moves: u64,
        /// How many higher counts are likely to make a difference.
        likely: u64,
    },
    /// An Outcome is due.
    Due,
    /// A Message was delivered.
    Delivered,
    /// A batch of Commands is about to be carried out.
    Batch,
}

impl What {
    /// The kind of fault that can happen at this place.
    pub(crate) fn fault_kind(&self) -> Kind {
        match self {
            Self::Carried { .. } | Self::SecondCarried { .. } => Kind::Power,
            Self::Due | Self::Waited { .. } => Kind::Late,
            Self::Delivered => Kind::Stop,
            Self::Batch => Kind::Second,
        }
    }
}

/// Everything that a fresh instance can see, and what else decides how the run
/// goes on.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Restart {
    /// It fixes the instance id, and the instance's order with it.
    pub(crate) instance: u32,
    pub(crate) at: VirtualTime,
    pub(crate) world: Rc<[u8]>,
    /// The world's `Debug` text. Two worlds that differ may give a `Hasher`
    /// the same bytes, so a restart is only the same if this is too.
    pub(crate) text: Rc<str>,
    /// The steps that instances before it used up of the limit it shares with
    /// them.
    pub(crate) spent: u64,
}

impl Restart {
    fn new(instance: u32, at: VirtualTime, world: &Snapshot, spent: u64) -> Self {
        Self {
            instance,
            at,
            world: Rc::clone(&world.bytes),
            text: Rc::clone(&world.text),
            spent,
        }
    }
}

/// The restarts already explored, each with the weight of faults that was
/// left for what follows it.
#[derive(Debug, Default)]
pub(crate) struct Seen(BTreeMap<(u64, Restart), u32>);

/// What one [`Seen::insert`] changed: the key, and what it held before.
#[derive(Debug)]
pub(crate) struct Inserted((u64, Restart), Option<u32>);

/// From here on, restarts are told apart by their time also if it does not
/// matter to the application, because the time left until the last virtual time
/// does. It is half of all, so no fault comes near it from an ordinary start.
const LATE: VirtualTime = VirtualTime(u64::MAX / 2);

impl Seen {
    fn key(settings: &Settings, order: u64, restart: &Restart) -> (u64, Restart) {
        let mut restart = restart.clone();
        if settings.time_does_not_matter && restart.at < LATE {
            restart.at = VirtualTime(0);
        }
        (order, restart)
    }
    /// Whether what follows `restart` is known for faults up to `left`.
    pub(crate) fn covers(
        &self,
        settings: &Settings,
        order: u64,
        restart: &Restart,
        left: u32,
    ) -> bool {
        !settings.thorough
            && self
                .0
                .get(&Self::key(settings, order, restart))
                .is_some_and(|known| *known >= left)
    }
    /// Notes `restart` as explored. Returns what [`Seen::undo`] needs, if that
    /// changed anything.
    pub(crate) fn insert(
        &mut self,
        settings: &Settings,
        order: u64,
        restart: &Restart,
        left: u32,
    ) -> Option<Inserted> {
        (!settings.thorough).then(|| {
            let key = Self::key(settings, order, restart);
            let before = self.0.insert(key.clone(), left);
            Inserted(key, before)
        })
    }
    /// Takes back what a run inserted, because it was given up and so explored
    /// none of it to the end.
    pub(crate) fn undo(&mut self, inserted: Vec<Inserted>) {
        for Inserted(key, before) in inserted.into_iter().rev() {
            match before {
                Some(left) => self.0.insert(key, left),
                None => self.0.remove(&key),
            };
        }
    }
}

/// What sets a run apart from the one it repeats. It happens after every other
/// fault of the plan, and new faults are added only after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Last {
    /// Nothing: this is the run without a fault.
    #[default]
    None,
    /// The plan's last fault is new.
    New,
    /// The second instance of this fault loses its power.
    Cut { fault: usize },
    /// The Outcome of this fault waits for more clock moves than `beyond`.
    Wait { fault: usize, beyond: u64 },
}

/// How the run without a fault went, under one order.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Base {
    pub(crate) stalled: bool,
    pub(crate) clock_moves: u64,
}

/// A fault that hit, with what a report says about it.
#[derive(Debug, Clone)]
pub(crate) struct Hit {
    pub(crate) fault: Fault,
    pub(crate) at: VirtualTime,
    pub(crate) instance: u32,
    /// The plugin and its Command. A stop has no plugin, and says here in
    /// words what the instance had done before it.
    pub(crate) by: Rc<str>,
    pub(crate) what: Rc<str>,
    /// Whether a late Outcome came through. No other fault changes it.
    pub(crate) arrival: Arrival,
}

/// Whether a late Outcome came through before its instance ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Arrival {
    NotYet,
    /// After all the clock moves it had to wait for.
    Counted,
    /// Before that, because nothing else was left to do.
    Anyway,
    /// Before that, to keep the wait from going on without end.
    Early,
}

/// One run while it goes on, and what it left behind.
#[derive(Debug, Default)]
pub(crate) struct Session {
    pub(crate) settings: Settings,
    pub(crate) order: u64,
    pub(crate) plan: Vec<PlannedFault>,
    /// The weight of faults that later runs can still add to this one.
    pub(crate) left: u32,
    /// What the run must repeat before its last fault.
    pub(crate) known: Vec<Rc<Event>>,
    /// `None` in the run without a fault.
    pub(crate) base: Option<Base>,
    pub(crate) last: Last,
    pub(crate) seen: Seen,
    /// What this run added to [`Session::seen`].
    pub(crate) inserted: Vec<Inserted>,

    pub(crate) called: bool,
    pub(crate) halt: Option<Halt>,
    pub(crate) world: Option<String>,
    pub(crate) events: Vec<Rc<Event>>,
    pub(crate) points: Vec<Point>,
    pub(crate) hits: Vec<Hit>,
    pub(crate) stalled: bool,
    pub(crate) clock_moves: u64,
    /// The most Commands after which a second instance lost its power.
    pub(crate) cut_after: u64,
    /// Whether a late Outcome came through early, to keep a wait from going on
    /// without end.
    pub(crate) hurried: bool,
    /// Whether a second instance worked to its end.
    pub(crate) to_end: bool,

    /// Whether what [`Session::last`] says has happened.
    pub(crate) settled: bool,
    pub(crate) next_place: u64,
    pub(crate) next_step: u64,
    pub(crate) next_fault: usize,
    pub(crate) started: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    Main,
    /// The second instance of the plan's fault number `fault`. It loses its
    /// power after so many Commands.
    Second {
        fault: usize,
        commands: Option<u64>,
    },
}

/// How one instance ended.
enum How {
    Clean,
    Stalled,
    /// A phase deadline passed. Holds the exit's text.
    Deadline(String),
    PowerLost(VirtualDuration),
}

struct End {
    how: How,
    now: VirtualTime,
    /// Whether a fault stopped it.
    stopped: bool,
    steps: u64,
}

impl Session {
    /// Keeps why the run ends early, unless it has a reason already.
    fn cut(&mut self, halt: Halt) -> Cut {
        self.halt.get_or_insert(halt);
        Cut
    }
    fn fail(&mut self, cause: Cause) -> Cut {
        self.cut(Halt::Failed(cause))
    }
    /// Fails because of how an instance ended.
    fn failed(&mut self, what: String) -> Cut {
        self.fail(Cause::Ended(what))
    }

    /// Runs instances one after another until one ends by itself.
    fn main<W, M, P>(
        &mut self,
        world: &Kept<W>,
        application: &impl Fn(Shared<W>) -> AppBuilder<Sim, M, P>,
    ) -> Result<(), Cut>
    where
        W: Debug + Hash,
        M: Messages + Debug,
        P: Plugins<Sim, M>,
    {
        let mut at = self.settings.start;
        // The steps of the instances that missed a deadline one after another
        // with no further fault. They share one step limit, so a world on
        // which no instance can start ends the run.
        let mut spent: u64 = 0;
        loop {
            let faults = self.next_fault;
            let instance = self.started.saturating_add(1);
            let end = self.instance(world, application, at, Role::Main, spent)?;
            at = end.now;
            let mut streak = 0;
            match end.how {
                How::PowerLost(off) => {
                    let Some(back) = at.0.checked_add(off.0) else {
                        return Err(self.cut(Halt::NoTimeLeft));
                    };
                    at = VirtualTime(back);
                }
                How::Clean if end.stopped => {}
                How::Clean => break,
                How::Stalled => {
                    self.may_stall(instance, &end)?;
                    self.stalled = true;
                    break;
                }
                How::Deadline(exit) => {
                    if self.next_fault == 0 {
                        return Err(self
                            .failed(format!("instance {instance} ended at {} ms: {exit}", at.0)));
                    }
                    if self.next_fault == faults {
                        streak = spent.saturating_add(end.steps);
                    }
                }
            }
            spent = streak;
            if self.settled {
                let restart = Restart::new(self.started, at, &world.snapshot(), spent);
                if self
                    .seen
                    .covers(&self.settings, self.order, &restart, self.left)
                {
                    return Err(self.cut(Halt::Known));
                }
                let inserted = self
                    .seen
                    .insert(&self.settings, self.order, &restart, self.left);
                self.inserted.extend(inserted);
            }
        }
        if !self.settled || self.events.len() < self.known.len() {
            return Err(self.ended_early());
        }
        Ok(())
    }

    /// Fails unless an instance may end with nothing left to do: only if the
    /// run without a fault ended that way, and never after a stop.
    fn may_stall(&mut self, instance: u32, end: &End) -> Result<(), Cut> {
        if end.stopped {
            return Err(self.failed(format!(
                "instance {instance} stalled at {} ms: the operator stopped it, but it never \
                 exited, with nothing queued or scheduled",
                end.now.0
            )));
        }
        if self.base.is_some_and(|base| !base.stalled) {
            return Err(self.failed(format!(
                "instance {instance} stalled at {} ms, with nothing queued or scheduled, although \
                 the application exits when nothing goes wrong",
                end.now.0
            )));
        }
        Ok(())
    }

    /// Records `event`, and compares it with the one that the run must
    /// repeat.
    fn event(&mut self, event: Event) -> Result<(), Cut> {
        let event = match self.known.get(self.events.len()) {
            Some(known) if **known == event => Rc::clone(known),
            Some(known) => {
                let cause = Cause::NotRepeatable {
                    expected: known.describe(),
                    actual: event.describe(),
                };
                return Err(self.fail(cause));
            }
            None => Rc::new(event),
        };
        self.events.push(event);
        Ok(())
    }

    fn ended_early(&mut self) -> Cut {
        let expected = self.known.get(self.events.len()).map_or_else(
            || "a place for the next fault".to_owned(),
            |event| event.describe(),
        );
        self.fail(Cause::NotRepeatable {
            expected,
            actual: "nothing more happened there".to_owned(),
        })
    }

    /// Numbers a place, and keeps it if a later run can add a fault here.
    fn place(&mut self, step: u64, what: What) -> u64 {
        let place = self.next_place;
        self.next_place = place.saturating_add(1);
        self.point(place, step, what);
        place
    }

    /// Keeps what can happen now, if a later run can add it. Returns its
    /// index.
    fn point(&mut self, place: u64, step: u64, what: What) -> Option<usize> {
        self.settled.then(|| {
            self.points.push(Point {
                place,
                step,
                after: self.events.len(),
                what,
            });
            self.points.len().saturating_sub(1)
        })
    }

    /// Notes that what sets this run apart has happened, just where the run
    /// it repeats left off.
    fn settle(&mut self) -> Result<(), Cut> {
        if self.next_fault != self.plan.len() || self.events.len() != self.known.len() {
            return Err(self.ended_early());
        }
        self.settled = true;
        Ok(())
    }

    /// The fault planned for `place`, if there is one. It counts as having
    /// happened from here on.
    fn planned(&mut self, place: u64, kind: Kind) -> Result<Option<Fault>, Cut> {
        let Some(planned) = self.plan.get(self.next_fault).filter(|f| f.place == place) else {
            return Ok(None);
        };
        let fault = planned.fault;
        self.next_fault = self.next_fault.saturating_add(1);
        if fault.kind() != kind {
            return Err(self.ended_early());
        }
        if self.last == Last::New && self.next_fault == self.plan.len() {
            self.settle()?;
        }
        Ok(Some(fault))
    }

    /// Notes how the late Outcomes of these faults came through. Every fault
    /// that happened has one hit, in the order of the plan.
    fn arrive(&mut self, through: &[(usize, Arrival)]) {
        for &(fault, arrival) in through {
            if let Some(hit) = self.hits.get_mut(fault) {
                hit.arrival = arrival;
            }
        }
    }

    fn step(&mut self) -> u64 {
        self.next_step = self.next_step.saturating_add(1);
        self.next_step
    }

    /// Runs one instance to its end. The loop is `ganzir-sim`'s, without a
    /// shutdown time and with the faults.
    #[expect(
        clippy::too_many_lines,
        reason = "one loop, in the order things happen"
    )]
    fn instance<W, M, P>(
        &mut self,
        world: &Kept<W>,
        application: &impl Fn(Shared<W>) -> AppBuilder<Sim, M, P>,
        at: VirtualTime,
        role: Role,
        spent: u64,
    ) -> Result<End, Cut>
    where
        W: Debug + Hash,
        M: Messages + Debug,
        P: Plugins<Sim, M>,
    {
        // The first instance under order N is the one that `ganzir-sim` runs
        // under seed N.
        let seed = self.order.wrapping_add(u64::from(self.started) << 32);
        self.started = self.started.saturating_add(1);
        let instance = self.started;
        let id = InstanceId::from_seed(seed);
        let app = application(world.handle(id))
            .build()
            .map_err(|report| self.fail(Cause::Preflight(report.to_string())))?;
        let cfg = SimConfig {
            driver: self.settings.driver,
            start: at,
            shutdown_at: None,
            max_steps: self.settings.max_steps,
            seed,
            instance: Some(id),
        };
        let mut log = Log::default();
        let mut driver = start_run(app, cfg.driver, id, &cfg, &(), &mut log);
        let mut hub = SimHub::<M>::new(at);
        let mut scheduler = Seeded::new(seed);
        if let Role::Second {
            commands: Some(commands),
            ..
        } = role
        {
            hub.cut_power_after(commands);
        }
        let mut snapshot = world.snapshot();
        self.event(Event::Started {
            instance,
            at,
            roster: log.roster.take(),
            world: snapshot.clone(),
        })?;

        let mut carried: Vec<(Rc<str>, Rc<str>)> = Vec::new();
        let mut held = Held::default();
        let mut ready = Let::default();
        let mut moves: u64 = 0;
        // The points where a late Outcome came through, each with the clock's
        // count then.
        let mut let_go: Vec<(usize, u64)> = Vec::new();
        let mut stopped = false;
        let mut steps: u64 = 0;
        let limit = self.settings.max_steps.saturating_sub(spent);
        // The step in which the clock last moved.
        let mut moved_at: u64 = 0;

        let how = loop {
            if steps >= limit {
                let max = self.settings.max_steps;
                return Err(self.failed(if spent == 0 {
                    format!("instance {instance} took {max} steps without exiting (the step limit)")
                } else {
                    format!(
                        "fresh instances kept missing a phase deadline, for {max} steps in all \
                         (the step limit); the last was instance {instance}, at {} ms",
                        hub.now().0
                    )
                }));
            }
            steps = steps.saturating_add(1);
            let step = self.step();

            let Let {
                outcomes: mut arrived,
                mut through,
            } = core::mem::take(&mut ready);
            // Everything that is due is compared before a fault can hit any
            // of it.
            let mut due_now = Vec::new();
            for due in hub.take_due_outcomes() {
                let (by, what) = usize::try_from(due.command)
                    .ok()
                    .and_then(|i| carried.get(i))
                    .cloned()
                    .unwrap_or_else(|| ("an adapter".into(), "a Command".into()));
                self.event(Event::Due {
                    instance,
                    by: Rc::clone(&by),
                    command: Rc::clone(&what),
                    number: due.command,
                    outcome: format!("{:?}", due.outcome).into(),
                    at: hub.now(),
                })?;
                due_now.push((due, by, what));
            }
            for (due, by, what) in due_now {
                let place = self.place(step, What::Due);
                let until = match self.planned(place, Kind::Late)? {
                    Some(Fault::LateOutcome { clock_moves }) => {
                        self.hits.push(Hit {
                            fault: Fault::LateOutcome { clock_moves },
                            at: hub.now(),
                            instance,
                            by,
                            what,
                            arrival: Arrival::NotYet,
                        });
                        Some(Until {
                            since: moves,
                            moves: clock_moves,
                            fault: self.next_fault.saturating_sub(1),
                        })
                    }
                    _ => None,
                };
                if until.is_some() || held.holds(due.owner) {
                    // Its share of the steps that are left. All late ones
                    // together leave enough for the instance to finish.
                    let shares = u64::from(self.settings.faults).saturating_add(2);
                    let share = limit.saturating_sub(steps) / shares;
                    held.waiting.push_back(Waiting {
                        owner: due.owner,
                        outcome: due.outcome,
                        until,
                        since: steps,
                        latest: steps.saturating_add(share),
                    });
                } else {
                    arrived.push((due.owner, due.outcome));
                }
            }

            if held.first().is_some_and(|first| {
                steps > first.latest
                    || steps.saturating_sub(first.since.max(moved_at)) > STEPS_AT_ONCE
            }) {
                self.hurried = true;
                let more = self.let_go(&mut held, moves, step, true, &mut let_go)?;
                arrived.extend(more.outcomes);
                through.extend(more.through.into_iter().map(|(fault, arrival)| {
                    let early = arrival == Arrival::Anyway;
                    (fault, if early { Arrival::Early } else { arrival })
                }));
            }
            // Before the step, because a handler can panic on one.
            self.arrive(&through);

            match driver.step(hub.now(), arrived, &mut log, &mut scheduler) {
                Progress::Delivered { .. } => {
                    let earlier = carried.len();
                    let given = core::mem::take(&mut log.given);
                    // With the batch, so that one that differs isn't blamed
                    // on a fault that hits before it is carried out.
                    self.event(Event::Delivered {
                        instance,
                        envelope: Rc::clone(&log.envelope),
                        gave: given
                            .iter()
                            .map(|(plugin, command)| (log.name(*plugin), Rc::clone(command)))
                            .collect(),
                        at: hub.now(),
                    })?;
                    if let Some((plugin, command)) = given.first() {
                        let (by, what) = (log.name(*plugin), Rc::clone(command));
                        loop {
                            let place = self.place(step, What::Batch);
                            let Some(Fault::SecondInstance { commands }) =
                                self.planned(place, Kind::Second)?
                            else {
                                break;
                            };
                            self.hits.push(Hit {
                                fault: Fault::SecondInstance { commands },
                                at: hub.now(),
                                instance,
                                by: Rc::clone(&by),
                                what: Rc::clone(&what),
                                arrival: Arrival::NotYet,
                            });
                            let now = self.second(world, application, hub.now(), commands)?;
                            snapshot = world.snapshot();
                            if now > hub.now() {
                                hub.advance_to(now);
                                moves = moves.saturating_add(1);
                                moved_at = steps;
                                self.moved(instance, now)?;
                            }
                        }

                        let step = self.step();
                        let first = self.next_place;
                        let batch = u64::try_from(given.len()).unwrap_or(u64::MAX);
                        let loss = self
                            .plan
                            .get(self.next_fault)
                            .filter(|_| role == Role::Main)
                            .and_then(|f| f.place.checked_sub(first))
                            .filter(|nth| *nth < batch);
                        if let Some(nth) = loss {
                            hub.cut_power_after(nth.saturating_add(1));
                        }
                        let before = hub.carried_out();
                        log.chosen.clear();
                        driver.execute(&mut hub, &mut log, &mut scheduler);
                        let count = hub.carried_out().saturating_sub(before);
                        let mut reports = reports(&hub, before);
                        let mut changes = world.take_changes().into_iter().peekable();
                        for (nth, (plugin, command)) in
                            (0..count).zip(in_order(given, &mut log.chosen))
                        {
                            let number = before.saturating_add(nth);
                            while let Some(change) = changes.next_if(|c| c.command == number) {
                                snapshot = change.world;
                            }
                            let by = log.name(plugin);
                            carried.push((Rc::clone(&by), Rc::clone(&command)));
                            self.event(Event::Carried {
                                instance,
                                by,
                                command,
                                reported: reports.remove(&number).unwrap_or_default(),
                                at: hub.now(),
                                world: snapshot.clone(),
                            })?;
                            let what = match role {
                                Role::Main => What::Carried {
                                    // A power loss begins the count of steps anew.
                                    restart: Restart::new(self.started, hub.now(), &snapshot, 0),
                                },
                                Role::Second { fault, .. } => What::SecondCarried {
                                    fault,
                                    commands: number.saturating_add(1),
                                },
                            };
                            self.place(step, what);
                        }
                        if let Some(nth) = loss {
                            let place = first.saturating_add(nth);
                            let Some(fault @ Fault::PowerLoss { off }) =
                                self.planned(place, Kind::Power)?
                            else {
                                return Err(self.ended_early());
                            };
                            let (by, what) = carried
                                .last()
                                .cloned()
                                .unwrap_or_else(|| ("an adapter".into(), "a Command".into()));
                            self.hits.push(Hit {
                                fault,
                                at: hub.now(),
                                instance,
                                by,
                                what,
                                arrival: Arrival::NotYet,
                            });
                            break How::PowerLost(off);
                        }
                        if hub.power_is_cut() {
                            if let Role::Second { fault, .. } = role {
                                self.cut_after = self.cut_after.max(hub.carried_out());
                                if self.last == (Last::Cut { fault }) {
                                    self.settle()?;
                                }
                            }
                            break How::PowerLost(VirtualDuration(0));
                        }
                    }
                    if !log.stopping {
                        let place = self.place(step, What::Delivered);
                        if let Some(fault) = self.planned(place, Kind::Stop)? {
                            self.hits.push(Hit {
                                fault,
                                at: hub.now(),
                                instance,
                                by: "".into(),
                                what: before_stop(&log.message, &carried, earlier).into(),
                                arrival: Arrival::NotYet,
                            });
                            driver.request_shutdown();
                            log.stopping = true;
                            stopped = true;
                        }
                    }
                }
                Progress::Exited(ExitReason::Clean) => break How::Clean,
                Progress::Exited(
                    exit @ (ExitReason::StartupDeadlineExceeded { .. }
                    | ExitReason::ShutdownDeadlineExceeded { .. }),
                ) => {
                    // The driver cuts a deadline short that is past the last
                    // virtual time, so the instance may not be to blame.
                    if self.next_fault > 0 && hub.now() == VirtualTime(u64::MAX) {
                        return Err(self.cut(Halt::NoTimeLeft));
                    }
                    // The driver takes in nothing once a deadline has passed.
                    for (_, arrival) in &mut through {
                        *arrival = Arrival::NotYet;
                    }
                    self.arrive(&through);
                    break How::Deadline(exit.to_string());
                }
                Progress::Exited(exit) => {
                    return Err(self.failed(format!(
                        "instance {instance} ended at {} ms: {exit}",
                        hub.now().0
                    )));
                }
                Progress::Idle { wake_at } => {
                    // A deadline at the same instant as an Outcome wins the
                    // tie: the next step checks it first.
                    let next = match (hub.next_at(), wake_at) {
                        (Some(a), Some(b)) => Some(a.min(b)),
                        (a, b) => a.or(b),
                    };
                    // What was due at this moment is done, so one that has
                    // waited its full count comes through.
                    ready = self.let_go(&mut held, moves, step, next.is_none(), &mut let_go)?;
                    if !ready.outcomes.is_empty() {
                        continue;
                    }
                    let Some(next) = next else {
                        break How::Stalled;
                    };
                    hub.advance_to(next);
                    moves = moves.saturating_add(1);
                    moved_at = steps;
                    self.moved(instance, next)?;
                }
            }
        };

        for (index, then) in let_go {
            if let Some(Point {
                what: What::Waited { likely, .. },
                ..
            }) = self.points.get_mut(index)
            {
                *likely = moves.saturating_sub(then).max(1);
            }
        }
        Ok(End {
            how,
            now: hub.now(),
            stopped,
            steps,
        })
    }

    /// Lets go of the late Outcomes that come through now, and keeps where one
    /// of them could wait for longer. With `one_anyway` one comes through even
    /// if none has waited its full count: nothing but them is left to do, or
    /// the instance works on without end at one moment.
    fn let_go<M>(
        &mut self,
        held: &mut Held<M>,
        moves: u64,
        step: u64,
        one_anyway: bool,
        points: &mut Vec<(usize, u64)>,
    ) -> Result<Let<M>, Cut> {
        let freed = held.release(moves, one_anyway);
        // The Outcomes that come through at one moment are decided on in the
        // order of their faults, so every combination of them has one run.
        let mut decided = None;
        if let Last::Wait { fault, beyond } = self.last
            && !self.settled
            && held.waits(fault, beyond, moves)
        {
            self.settle()?;
            decided = Some(fault);
        }
        for reached in &freed.counted {
            let &Reached {
                fault,
                moves: count,
                ..
            } = reached;
            // If one comes through anyway it would be this one, unless another
            // one goes first.
            let matters = !one_anyway || freed.goes_without(reached) || held.waits_before(fault);
            if !matters || decided.is_some_and(|d| fault < d) {
                continue;
            }
            let what = What::Waited {
                fault,
                moves: count,
                likely: 1,
            };
            if let Some(index) = self.point(self.next_place, step, what) {
                points.push((index, moves));
            }
        }
        Ok(Let {
            outcomes: freed.outcomes,
            through: freed.through,
        })
    }

    /// Runs a second instance from `at`, and returns when it ended.
    fn second<W, M, P>(
        &mut self,
        world: &Kept<W>,
        application: &impl Fn(Shared<W>) -> AppBuilder<Sim, M, P>,
        at: VirtualTime,
        commands: Option<u64>,
    ) -> Result<VirtualTime, Cut>
    where
        W: Debug + Hash,
        M: Messages + Debug,
        P: Plugins<Sim, M>,
    {
        let fault = self.next_fault.saturating_sub(1);
        let instance = self.started.saturating_add(1);
        let role = Role::Second { fault, commands };
        let end = self.instance(world, application, at, role, 0)?;
        if let How::Stalled = end.how {
            self.may_stall(instance, &end)?;
        }
        self.to_end |= !matches!(end.how, How::PowerLost(_));
        Ok(end.now)
    }

    fn moved(&mut self, instance: u32, to: VirtualTime) -> Result<(), Cut> {
        self.clock_moves = self.clock_moves.saturating_add(1);
        self.event(Event::Moved { instance, to })
    }
}

/// The Outcomes on their way that Commands from number `from` on reported, by
/// the Command's number: when each is due, and its `Debug` text.
fn reports<M: Debug>(hub: &SimHub<M>, from: u64) -> BTreeMap<u64, Vec<(VirtualTime, Rc<str>)>> {
    let mut reports: BTreeMap<u64, Vec<_>> = BTreeMap::new();
    for (at, scheduled) in hub.scheduled().filter(|(_, s)| s.command >= from) {
        let outcome = format!("{:?}", scheduled.outcome).into();
        reports
            .entry(scheduled.command)
            .or_default()
            .push((at, outcome));
    }
    reports
}

/// Puts a batch's Commands in the order their adapters took them: at each
/// choice point the plugin chosen, and otherwise the only one left.
fn in_order(
    given: Vec<(PluginId, Rc<str>)>,
    chosen: &mut VecDeque<PluginId>,
) -> Vec<(PluginId, Rc<str>)> {
    let mut waiting: BTreeMap<PluginId, VecDeque<Rc<str>>> = BTreeMap::new();
    for (plugin, command) in given {
        waiting.entry(plugin).or_default().push_back(command);
    }
    let mut ordered = Vec::new();
    loop {
        waiting.retain(|_, commands| !commands.is_empty());
        let next = if waiting.len() > 1 {
            chosen.pop_front()
        } else {
            waiting.keys().next().copied()
        };
        let Some(plugin) = next else {
            return ordered;
        };
        let Some(command) = waiting.get_mut(&plugin).and_then(VecDeque::pop_front) else {
            return ordered;
        };
        ordered.push((plugin, command));
    }
}

/// The most steps an instance takes at one virtual time while an Outcome
/// waits, before the Outcome comes through anyway.
///
/// Time passes in the real world, so an Outcome can't be overtaken by work
/// without end at one moment. Without this, an application that polls for it
/// in no time would fail at the step limit. It is far more than an ordinary
/// application does at one time, and few enough to reach in every run.
const STEPS_AT_ONCE: u64 = 1_000;

/// The Outcomes that wait although they are due.
struct Held<M> {
    waiting: VecDeque<Waiting<M>>,
}

struct Waiting<M> {
    owner: PluginId,
    outcome: M,
    until: Option<Until>,
    /// The instance's step in which it began to wait.
    since: u64,
    /// The last step in which it still waits.
    latest: u64,
}

#[derive(Clone, Copy)]
struct Until {
    /// The count of clock moves when it began to wait.
    since: u64,
    /// How many more to wait for.
    moves: u64,
    /// The number of the fault that makes it wait.
    fault: usize,
}

impl Until {
    fn reached(&self, moves: u64) -> bool {
        moves.saturating_sub(self.since) >= self.moves
    }
}

/// The Outcomes that come through at one moment, in their order.
struct Freed<M> {
    outcomes: Vec<(PluginId, M)>,
    /// Those of them whose count was reached.
    counted: Vec<Reached>,
    /// As in [`Let::through`].
    through: Vec<(usize, Arrival)>,
}

/// The Outcomes that the instance gets in its next step after a wait.
struct Let<M> {
    outcomes: Vec<(PluginId, M)>,
    /// The number of each fault whose late Outcome is among them, and how it
    /// came through.
    through: Vec<(usize, Arrival)>,
}

impl<M> Default for Let<M> {
    fn default() -> Self {
        Self {
            outcomes: Vec::new(),
            through: Vec::new(),
        }
    }
}

/// A late Outcome whose count was reached.
struct Reached {
    /// Its index in [`Freed::outcomes`].
    index: usize,
    owner: PluginId,
    /// The number of the fault that made it wait.
    fault: usize,
    /// The clock moves it waited for.
    moves: u64,
}

impl<M> Freed<M> {
    /// Whether another Outcome would still come through if this one waited
    /// on. It holds back the later ones of its own adapter, and no others.
    fn goes_without(&self, reached: &Reached) -> bool {
        self.outcomes
            .iter()
            .enumerate()
            .any(|(index, (owner, _))| index < reached.index || *owner != reached.owner)
    }
}

impl<M> Default for Held<M> {
    fn default() -> Self {
        Self {
            waiting: VecDeque::new(),
        }
    }
}

impl<M> Held<M> {
    fn holds(&self, owner: PluginId) -> bool {
        self.waiting.iter().any(|w| w.owner == owner)
    }
    /// The one that waited first.
    fn first(&self) -> Option<&Waiting<M>> {
        self.waiting.front()
    }
    /// Whether the Outcome of `fault` still waits, although a count of
    /// `beyond` would have let it go by now.
    fn waits(&self, fault: usize, beyond: u64, moves: u64) -> bool {
        let mut before = BTreeSet::new();
        self.waiting.iter().any(|w| {
            // One behind another of its adapter would wait in any case.
            before.insert(w.owner)
                && w.until.is_some_and(|u| {
                    u.fault == fault && Until { moves: beyond, ..u }.reached(moves)
                })
        })
    }
    /// Whether the Outcome of an earlier fault than `fault` still waits.
    fn waits_before(&self, fault: usize) -> bool {
        self.waiting
            .iter()
            .filter_map(|w| w.until)
            .any(|u| u.fault < fault)
    }
    /// Lets go of every Outcome that has waited long enough and has none of
    /// its adapter's before it. With `one_anyway`, the one that waited first has
    /// waited long enough if none has.
    fn release(&mut self, moves: u64, one_anyway: bool) -> Freed<M> {
        let due = |w: &Waiting<M>| w.until.is_none_or(|u| u.reached(moves));
        let none_due = {
            let mut fronts = BTreeSet::new();
            !self
                .waiting
                .iter()
                .any(|w| fronts.insert(w.owner) && due(w))
        };
        let mut through = Vec::new();
        if one_anyway
            && none_due
            && let Some(first) = self.waiting.front_mut()
            && let Some(until) = first.until.take()
        {
            through.push((until.fault, Arrival::Anyway));
        }
        let mut blocked = BTreeSet::new();
        let mut freed = Freed {
            outcomes: Vec::new(),
            counted: Vec::new(),
            through,
        };
        for waiting in core::mem::take(&mut self.waiting) {
            if blocked.contains(&waiting.owner) || !due(&waiting) {
                blocked.insert(waiting.owner);
                self.waiting.push_back(waiting);
            } else {
                if let Some(until) = waiting.until {
                    // The clock can have moved further than planned, when a
                    // second instance took time. Counts in between give this
                    // same run.
                    freed.counted.push(Reached {
                        index: freed.outcomes.len(),
                        owner: waiting.owner,
                        fault: until.fault,
                        moves: moves.saturating_sub(until.since),
                    });
                    freed.through.push((until.fault, Arrival::Counted));
                }
                freed.outcomes.push((waiting.owner, waiting.outcome));
            }
        }
        freed
    }
}

/// The Witness of one instance: what the run loop can't see itself.
struct Log {
    /// What each plugin handles, until the instance's first event takes it.
    roster: Option<Roster>,
    names: Vec<Rc<str>>,
    /// The Commands given since the last batch.
    given: Vec<(PluginId, Rc<str>)>,
    /// The plugins chosen to have their Command carried out next.
    chosen: VecDeque<PluginId>,
    /// The `Debug` text of the last Message.
    message: Rc<str>,
    /// The `Debug` text of the last Envelope.
    envelope: Rc<str>,
    /// Whether a shutdown has begun.
    stopping: bool,
}

impl Default for Log {
    fn default() -> Self {
        Self {
            roster: None,
            names: Vec::new(),
            given: Vec::new(),
            chosen: VecDeque::new(),
            message: "".into(),
            envelope: "".into(),
            stopping: false,
        }
    }
}

impl Log {
    fn name(&self, plugin: PluginId) -> Rc<str> {
        self.names
            .get(plugin.index())
            .cloned()
            .unwrap_or_else(|| "a plugin".into())
    }
}

impl<M: Messages + Debug> Witness<M> for Log {
    fn started(&mut self, start: &Start<'_>) {
        self.roster = Some(start.roster.clone());
        self.names = start
            .roster
            .iter()
            .filter_map(|(id, _)| start.roster.label(id))
            .map(|label| format!("`#{} {}`", label.id.index(), label.name).into())
            .collect();
    }
    fn delivered(&mut self, env: &Envelope<M>) {
        self.envelope = format!("{env:?}").into();
        self.message = format!("{:?}", env.msg).into();
        self.stopping |= <M as Contains<ShutdownRequested>>::project(&env.msg).is_some();
    }
    fn commanded<C: Debug>(&mut self, plugin: PluginId, cmd: &C) {
        self.given.push((plugin, format!("{cmd:?}").into()));
    }
    fn chose(&mut self, point: &ChoicePoint<'_>, picked: usize) {
        if let ChoicePoint::Command { pending } = point {
            self.chosen.extend(pending.get(picked));
        }
    }
}

impl<M: Messages + Debug> RunWitness<M> for Log {
    fn run_started(&mut self, _: &RunStart<'_>) {}
}
