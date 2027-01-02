//! One run: the instances that share one world, and the faults that hit them.

use alloc::borrow::ToOwned;
use alloc::boxed::Box;
use alloc::collections::{BTreeMap, BTreeSet, VecDeque};
use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec;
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

use crate::fault::{Fault, Kind, PlannedFault, TEN_YEARS};
use crate::report::length;
use crate::settings::Settings;
use crate::story::{Past, Story, ms};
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
    /// that fails or whose rest is known already doesn't return.
    /// It unwinds through the body, so the body never sees a world from halfway.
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
    /// Two worlds are compared by a digest of what they give to [`Hash`]. Their
    /// `Debug` text is only for reports. So the world's `Hash` must include
    /// everything that its `==` would compare, and whatever else the adapters or
    /// the test's asserts look at, also if `==` leaves it out. It must give the
    /// same for the same world in every run.
    ///
    /// A derived one gives every field to that field's own `Hash`. So look at
    /// the handwritten ones among the types inside the world too. If one leaves
    /// something out on purpose, wrap the value in a type for the test, whose
    /// `==` and `Hash` both include it.
    ///
    /// The standard library only says that a `Hash` should include what `==`
    /// compares, and the example in its own docs leaves a field out. So a
    /// handwritten one can be lawful and still hide a change. Then two worlds
    /// that differ are taken for the same, a restart may be left out, and the
    /// test can pass.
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
    /// run. Let the unwind pass. A body that catches it breaks the
    /// exploration: it goes on without a world, and what it finds from there
    /// on is ignored. The test still fails if the run did.
    ///
    /// # Abort
    ///
    /// The process aborts, and the report is lost, if a `Drop` of yours panics
    /// while a panic unwinds, as anywhere in Rust: say, an adapter's after its
    /// own `execute` panicked, or two adapters' one after the other.
    ///
    /// It can also abort, or be killed, when memory runs out. Nothing limits
    /// memory, and a run keeps the world's `Debug` text after each Command that
    /// changes it. So an application that never ends while its world grows can
    /// fill the memory before it reaches [`Settings::max_steps`].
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
    Failed(Cause),
}

/// What failed in a run, other than the body.
#[derive(Debug)]
pub(crate) enum Cause {
    InstancePanicked(String),
    /// An instance ended in a way that fails the test, or the clock would have
    /// reached the last virtual time. Says so in a sentence.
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
        /// Each world that the Command made, or the one that it left as it was.
        worlds: Vec<Snapshot>,
    },
}

impl Event {
    /// What happened, and the world after it.
    pub(crate) fn describe(&self) -> String {
        let what = match self {
            Self::Started {
                instance,
                at,
                roster,
                world: _,
            } => format!(
                "instance {instance} started at {} ms with {}",
                at.0,
                roster.as_ref().map_or_else(String::new, plugins)
            ),
            Self::Moved { instance, to } => {
                format!("the clock of instance {instance} moved to {} ms", to.0)
            }
            Self::Due {
                instance,
                by,
                command,
                number,
                outcome,
                at,
            } => format!(
                "the Outcome `{outcome}` of `{command}`, Command {} of instance {instance}, \
                 was due for {by} at {} ms",
                number.saturating_add(1),
                at.0
            ),
            Self::Delivered {
                instance,
                envelope,
                gave,
                at,
            } => format!(
                "instance {instance} was delivered `{envelope}` at {} ms, and {}",
                at.0,
                list(gave, "no plugin gave a Command", |(by, command)| {
                    format!("{by} gave `{command}`")
                })
            ),
            Self::Carried {
                instance,
                by,
                command,
                reported,
                at,
                worlds: _,
            } => format!(
                "{by} of instance {instance} carried out `{command}` at {} ms, reporting {}",
                at.0,
                list(reported, "no Outcome", |(at, outcome)| {
                    format!("`{outcome}` for {} ms", at.0)
                })
            ),
        };
        let worlds = match self {
            Self::Started { world, .. } => core::slice::from_ref(world),
            Self::Carried { worlds, .. } => worlds,
            Self::Moved { .. } | Self::Due { .. } | Self::Delivered { .. } => return what,
        };
        let worlds: Vec<_> = worlds.iter().map(|world| &*world.text).collect();
        format!("{what}, and the world was {}", worlds.join(", then "))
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
    /// Groups places. Those of one group are tried in the order of the first
    /// kind of fault that each can have.
    pub(crate) step: u64,
    /// How many events came before a fault here.
    pub(crate) after: usize,
    pub(crate) what: What,
}

#[derive(Debug, Clone)]
pub(crate) enum What {
    /// A Command was carried out. `restart` is what a fresh instance would
    /// start from if the power went now.
    Carried {
        restart: Restart,
        /// Whether the instance has stood still since the Command.
        thawed: bool,
    },
    /// A second instance, which would work to its end, carried out its
    /// Command number `commands`. Its power could go now.
    SecondCarried {
        fault: usize,
        commands: u64,
        /// Whether the instance has stood still since the Command.
        thawed: bool,
    },
    /// A late Outcome comes through after `moves` clock moves. It could wait
    /// for longer.
    Waited {
        fault: usize,
        moves: u64,
        /// Whether as late as it can be is another run than this one.
        far_end: bool,
        /// Whether waiting for one more clock move is another run than both.
        one_more: bool,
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
    /// The kind of fault that can happen at this place, or the first of them:
    /// after a Command the application can also freeze.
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
    /// The world's [digest](Snapshot::digest).
    pub(crate) world: u64,
    /// The driver steps that instances before it used up of the limit it shares
    /// with them.
    pub(crate) spent: u64,
}

impl Restart {
    fn new(instance: u32, at: VirtualTime, world: &Snapshot, spent: u64) -> Self {
        Self {
            instance,
            at,
            world: world.digest,
            spent,
        }
    }
}

/// The restarts already explored, each with the weight of faults that was
/// left for what follows it.
#[derive(Debug, Default)]
pub(crate) struct Seen {
    restarts: BTreeMap<(u64, Restart), u32>,
}

impl Seen {
    fn key(settings: &Settings, order: u64, restart: &Restart) -> (u64, Restart) {
        let mut restart = restart.clone();
        if settings.time_does_not_matter {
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
                .restarts
                .get(&Self::key(settings, order, restart))
                .is_some_and(|known| *known >= left)
    }
    /// Notes `restart` as explored.
    pub(crate) fn insert(&mut self, settings: &Settings, order: u64, restart: &Restart, left: u32) {
        if !settings.thorough {
            self.restarts
                .insert(Self::key(settings, order, restart), left);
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

/// A fault that hit.
#[derive(Debug, Clone)]
pub(crate) struct Hit {
    pub(crate) fault: Fault,
    /// Which copy of the application it hit, as [`Story`] numbers them.
    pub(crate) copy: u64,
    /// Whether the Command before a power loss had reported an Outcome.
    pub(crate) answered: bool,
    /// Whether the first copy started again after it.
    pub(crate) restarted: bool,
    /// A late Outcome in words.
    answer: String,
    /// Whether a late Outcome came through. No other fault changes it.
    pub(crate) arrival: Arrival,
}

impl Hit {
    fn new(fault: Fault, copy: u64) -> Self {
        Self {
            fault,
            copy,
            answered: false,
            restarted: false,
            answer: String::new(),
            arrival: Arrival::NotYet,
        }
    }
}

/// Whether a late Outcome came through before its instance ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Arrival {
    NotYet,
    /// After all the clock moves it had to wait for, which were so many.
    Counted(u64),
    /// When nothing else was left to do, and the clock had moved on by so much.
    Alone(VirtualDuration),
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

    pub(crate) called: bool,
    pub(crate) halt: Option<Halt>,
    pub(crate) world: Option<String>,
    pub(crate) events: Vec<Rc<Event>>,
    pub(crate) points: Vec<Point>,
    pub(crate) hits: Vec<Hit>,
    /// The same, as a report tells it.
    pub(crate) story: Story,
    pub(crate) stalled: bool,
    pub(crate) clock_moves: u64,
    /// The most Commands after which a second instance lost its power.
    pub(crate) cut_after: u64,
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
        copy: u64,
    },
}

/// How one instance ended.
enum How {
    Clean,
    Stalled,
    /// A phase deadline passed.
    Deadline(ExitReason),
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
    /// The time that the clock moves `to` from `now`, or a failure if virtual
    /// time ends no later. `None` is past its end. `before` says what was still
    /// to happen.
    fn in_time(
        &mut self,
        now: VirtualTime,
        to: Option<VirtualTime>,
        before: &str,
    ) -> Result<VirtualTime, Cut> {
        match to {
            Some(to) if to < VirtualTime(u64::MAX) => Ok(to),
            _ => Err(self.failed(format!(
                "Virtual time ended at {} ms, before {}. {}A `start` or a timer is too far ahead.",
                u64::MAX,
                before,
                match now {
                    VirtualTime(0) => String::new(),
                    VirtualTime(now) => format!("The clock was at {now} ms. "),
                }
            ))),
        }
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
        self.in_time(at, Some(at), "the application could start")?;
        // Two runs can differ in nothing but their order.
        let order = (self.settings.orders > 1).then_some(self.order);
        self.story.start(at, order);
        // The steps of the instances that missed a deadline one after another
        // with no further fault. They share one step limit, so a world on
        // which no instance can start ends the run.
        let mut spent: u64 = 0;
        loop {
            let faults = self.next_fault;
            let end = self.instance(world, application, at, Role::Main, spent)?;
            at = end.now;
            let mut streak = 0;
            match end.how {
                How::PowerLost(off) => {
                    at = self.in_time(at, after(at, off), "the power was back")?;
                    self.story.start_again(Some(off));
                }
                How::Clean if end.stopped => self.story.start_again(None),
                How::Clean => {
                    self.story.ends(1, FINISH);
                    break;
                }
                How::Stalled => {
                    self.may_stall(1, &end)?;
                    self.story.ends(1, IDLE);
                    self.stalled = true;
                    break;
                }
                How::Deadline(exit) => {
                    if self.next_fault == 0 {
                        return Err(self.failed(format!("The application ended{}: {exit}", ms(at))));
                    }
                    let same = self.next_fault == faults;
                    if same && spent > 0 {
                        self.story.start_once_more();
                    } else {
                        self.story.ends(1, &missed(&exit, at));
                        self.story.start_again(None);
                    }
                    if same {
                        streak = spent.saturating_add(end.steps);
                    }
                }
            }
            spent = streak;
            for hit in &mut self.hits {
                hit.restarted = true;
            }
            if self.settled {
                let restart = Restart::new(self.started, at, &world.snapshot(), spent);
                if self
                    .seen
                    .covers(&self.settings, self.order, &restart, self.left)
                {
                    return Err(self.cut(Halt::Known));
                }
                self.seen
                    .insert(&self.settings, self.order, &restart, self.left);
            }
        }
        if !self.settled || self.events.len() < self.known.len() {
            return Err(self.ended_early());
        }
        Ok(())
    }

    /// Fails unless an instance may end with nothing left to do: only if the
    /// run without a fault ended that way, and never after a stop.
    fn may_stall(&mut self, copy: u64, end: &End) -> Result<(), Cut> {
        let why = if end.stopped {
            "It was stopped, but it never exited"
        } else if self.base.is_some_and(|base| !base.stalled) {
            "It exits when nothing goes wrong"
        } else {
            return Ok(());
        };
        let (name, at) = (self.story.name(copy), ms(end.now));
        Err(self.failed(format!(
            "The {name} stalled{at}, with nothing queued or scheduled. {why}."
        )))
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

    /// Whether the next planned fault is a freeze at `place`.
    fn freezes(&self, place: u64) -> bool {
        self.plan
            .get(self.next_fault)
            .is_some_and(|f| f.place == place && f.fault.kind() == Kind::Freeze)
    }

    /// Tells the Hub which planned faults follow one of the next `batch`
    /// Commands. Every Command is a place, and there is another one after each
    /// freeze.
    // design-basis:ganzir-explore/freeze
    fn prepare<M>(&self, hub: &mut SimHub<M>, batch: u64, role: Role) {
        let mut planned = self.plan.iter().skip(self.next_fault).peekable();
        let mut place = self.next_place;
        let mut clock = hub.now();
        for commands in 1..=batch {
            while let Some(next) = planned.next_if(|f| f.place == place) {
                match next.fault {
                    Fault::Freeze { lasts } => match after(clock, lasts) {
                        Some(to) if to < VirtualTime(u64::MAX) => {
                            hub.freeze_after(commands, lasts);
                            clock = to;
                            place = place.saturating_add(1);
                        }
                        // The run fails there, so no Command may follow.
                        _ => return hub.cut_power_after(commands),
                    },
                    Fault::PowerLoss { .. } if role == Role::Main => {
                        return hub.cut_power_after(commands);
                    }
                    _ => return,
                }
            }
            place = place.saturating_add(1);
        }
    }

    /// Notes how the late Outcomes of these faults came through, and tells it.
    /// Every fault that happened has one hit, in the order of the plan.
    fn arrive(&mut self, through: &[(usize, Arrival)], at: VirtualTime) {
        for (nth, &(fault, arrival)) in through.iter().enumerate() {
            let when = match arrival {
                Arrival::NotYet => continue,
                // Told from one that comes through later in the same way.
                _ if nth > 0 => "at the same moment".to_owned(),
                Arrival::Counted(_) => {
                    format!(
                        "at {} ms, once nothing else is left to do at that time",
                        at.0
                    )
                }
                Arrival::Alone(VirtualDuration(0)) => "once nothing else is left to do".to_owned(),
                Arrival::Alone(moved) => {
                    format!("{} after nothing else is left to do", length(moved))
                }
            };
            if let Some(hit) = self.hits.get_mut(fault) {
                hit.arrival = arrival;
                self.story.arrives(&hit.answer, &when);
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
        let copy = match role {
            Role::Main => 1,
            Role::Second { copy, .. } => copy,
        };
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

        let mut past = Past::default();
        let mut held = Held::default();
        // The Outcomes that the instance gets in its next step after a wait,
        // and how the late ones among them came through.
        let mut ready = (Vec::new(), Vec::new());
        let mut moves: u64 = 0;
        // The points where a late Outcome came through, each with the clock's
        // count then.
        let mut let_go: Vec<(usize, u64)> = Vec::new();
        let mut stopped = false;
        let mut steps: u64 = 0;
        let limit = self.settings.max_steps.saturating_sub(spent);
        let most = self
            .settings
            .most_clock_moves(self.base.map_or(0, |base| base.clock_moves));

        let how = 'run: loop {
            if steps >= limit {
                let max = self.settings.max_steps;
                let (name, at) = (self.story.name(copy), ms(hub.now()));
                return Err(self.failed(if spent == 0 {
                    format!(
                        "The {name} took {max} steps without exiting, the most that `max_steps` \
                         allows."
                    )
                } else {
                    format!(
                        "The {name} took {max} steps in all without exiting, the most that \
                         `max_steps` allows, counted over this start and the ones before it \
                         that missed a phase deadline with no new fault. It got no \
                         further{at}."
                    )
                }));
            }
            steps = steps.saturating_add(1);
            let step = self.step();

            let (mut arrived, through) = core::mem::take(&mut ready);
            // Everything that is due is compared before a fault can hit any
            // of it.
            let mut due_now = Vec::new();
            for due in hub.take_due_outcomes() {
                let (by, command, nth) = past.due(due.command);
                self.event(Event::Due {
                    instance,
                    by: Rc::clone(&by),
                    command,
                    number: due.command,
                    outcome: format!("{:?}", due.outcome).into(),
                    at: hub.now(),
                })?;
                due_now.push((due, by, nth));
            }
            for (due, by, nth) in due_now {
                let place = self.place(step, What::Due);
                let until = match self.planned(place, Kind::Late)? {
                    Some(Fault::LateOutcome { clock_moves }) => {
                        let answer = past.answer(due.command, nth, self.started > 1);
                        let due_at = past.due_at(due.command, nth).unwrap_or(hub.now());
                        self.story.hold_back(copy, &answer, &by, due_at);
                        self.hits.push(Hit {
                            answer,
                            ..Hit::new(Fault::LateOutcome { clock_moves }, copy)
                        });
                        Some(Until {
                            since: moves,
                            moves: clock_moves,
                            most,
                            fault: self.next_fault.saturating_sub(1),
                        })
                    }
                    _ => None,
                };
                if let Some(until) = until {
                    let number = held.number();
                    held.waiting.push_back(Waiting {
                        owner: due.owner,
                        until,
                        outcomes: vec![(number, due.outcome)],
                    });
                } else if let Some(outcome) = held.behind(due.owner, due.outcome) {
                    arrived.push((due.owner, outcome));
                }
            }

            // Before the step, because a handler can panic on one.
            let told = self.story.steps.len();
            self.arrive(&through, hub.now());

            match driver.step(hub.now(), arrived, &mut log, &mut scheduler) {
                Progress::Delivered { .. } => {
                    past.delivered(Rc::clone(&log.message));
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
                    if !given.is_empty() {
                        loop {
                            let place = self.place(step, What::Batch);
                            let Some(Fault::SecondInstance { commands }) =
                                self.planned(place, Kind::Second)?
                            else {
                                break;
                            };
                            let commands_of =
                                given.iter().map(|(p, c)| (log.name(*p), Rc::clone(c)));
                            let batch: Vec<_> = commands_of.collect();
                            let place = past.before(&batch, hub.now(), self.started > 1);
                            self.hits
                                .push(Hit::new(Fault::SecondInstance { commands }, copy));
                            let now =
                                self.second(world, application, hub.now(), commands, copy, &place)?;
                            snapshot = world.snapshot();
                            if now > hub.now() {
                                hub.advance_to(now);
                                moves = moves.saturating_add(1);
                                self.moved(instance, now)?;
                            }
                        }

                        let step = self.step();
                        let batch = u64::try_from(given.len()).unwrap_or(u64::MAX);
                        // The Hub's clock is past every freeze of the batch once
                        // it is carried out, so this one follows along.
                        let mut clock = hub.now();
                        self.prepare(&mut hub, batch, role);
                        let before = hub.carried_out();
                        log.chosen.clear();
                        // A Command can panic because of a freeze before it in
                        // the same batch. So what came before it is noted first,
                        // and the panic goes on after that. It is never dropped
                        // on the way: a payload can panic in its `Drop`.
                        let panicked = catch_unwind(AssertUnwindSafe(|| {
                            driver.execute(&mut hub, &mut log, &mut scheduler);
                        }))
                        .err()
                        .map(ManuallyDrop::new);
                        let count = hub.carried_out().saturating_sub(before);
                        let mut reports = reports(&hub, before);
                        let mut left = world.take_left().into_iter().peekable();
                        for (nth, (plugin, command)) in
                            (0..count).zip(in_order(given, &mut log.chosen))
                        {
                            let number = before.saturating_add(nth);
                            if world.missed() == Some(number) {
                                let (name, at) = (self.story.name(copy), ms(clock));
                                return Err(self.failed(format!(
                                    "A simulated adapter of the {name} caught a panic of the \
                                     world's `Hash` or `Debug`{at}, so the world after its \
                                     Command can't be compared."
                                )));
                            }
                            let mut worlds = Vec::new();
                            while let Some((_, world)) = left.next_if(|(c, _)| *c == number) {
                                worlds.push(world);
                            }
                            match worlds.last() {
                                Some(last) => snapshot = last.clone(),
                                None => worlds.push(snapshot.clone()),
                            }
                            let by = log.name(plugin);
                            // An Outcome's `Debug` can panic, also because of a
                            // freeze earlier in the batch. So each Command's
                            // are shown only once that is noted.
                            let reported: Vec<(VirtualTime, Rc<str>)> = reports
                                .remove(&number)
                                .unwrap_or_default()
                                .into_iter()
                                .map(|(at, outcome)| (at, format!("{outcome:?}").into()))
                                .collect();
                            let answers = reported.iter().map(|(at, _)| *at).collect();
                            past.carried(Rc::clone(&by), Rc::clone(&command), answers);
                            self.event(Event::Carried {
                                instance,
                                by,
                                command,
                                reported,
                                at: clock,
                                worlds,
                            })?;
                            let started = self.started;
                            let carried = |at, thawed| match role {
                                Role::Main => What::Carried {
                                    // A power loss begins the count of steps anew.
                                    restart: Restart::new(started, at, &snapshot, 0),
                                    thawed,
                                },
                                Role::Second { fault, .. } => What::SecondCarried {
                                    fault,
                                    commands: number.saturating_add(1),
                                    thawed,
                                },
                            };
                            let mut place = self.place(step, carried(clock, false));
                            if self.freezes(place)
                                && let Some(fault @ Fault::Freeze { lasts }) =
                                    self.planned(place, Kind::Freeze)?
                            {
                                let when = past.now(clock, self.started > 1);
                                self.story.freeze(copy, lasts, &when);
                                self.hits.push(Hit::new(fault, copy));
                                clock = self.in_time(
                                    clock,
                                    after(clock, lasts),
                                    "the application went on",
                                )?;
                                past.thawed();
                                moves = moves.saturating_add(1);
                                self.moved(instance, clock)?;
                                place = self.place(step, carried(clock, true));
                            }
                            if role == Role::Main
                                && let Some(fault) = self.planned(place, Kind::Power)?
                            {
                                let Fault::PowerLoss { off } = fault else {
                                    return Err(self.ended_early());
                                };
                                let place = past.now(clock, self.started > 1);
                                self.story.cut_power(copy, &place);
                                self.hits.push(Hit {
                                    answered: past.answered(),
                                    ..Hit::new(fault, copy)
                                });
                                break 'run How::PowerLost(off);
                            }
                        }
                        if let Some(payload) = panicked {
                            resume_unwind(ManuallyDrop::into_inner(payload));
                        }
                        if hub.power_is_cut() {
                            if let Role::Second { fault, .. } = role {
                                self.cut_after = self.cut_after.max(hub.carried_out());
                                if self.last == (Last::Cut { fault }) {
                                    self.settle()?;
                                }
                            }
                            let off = VirtualDuration(0);
                            let place = past.now(hub.now(), self.started > 1);
                            self.story.cut_power(copy, &place);
                            break How::PowerLost(off);
                        }
                    }
                    if !log.stopping {
                        let place = self.place(step, What::Delivered);
                        if let Some(fault) = self.planned(place, Kind::Stop)? {
                            let place = past.now(hub.now(), self.started > 1);
                            self.story.stop(copy, &place);
                            self.hits.push(Hit::new(fault, copy));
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
                    // The driver takes in nothing once a deadline has passed.
                    self.story.steps.truncate(told);
                    for (fault, _) in through {
                        if let Some(hit) = self.hits.get_mut(fault) {
                            hit.arrival = Arrival::NotYet;
                        }
                    }
                    break How::Deadline(exit);
                }
                Progress::Exited(exit) => {
                    let (name, at) = (self.story.name(copy), ms(hub.now()));
                    return Err(self.failed(format!("The {name} ended{at}: {exit}")));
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
                    let stays = self.settings.time_does_not_matter;
                    let rest = match next {
                        Some(_) => Rest::Work,
                        None if stays => Rest::Nothing,
                        None => Rest::Time,
                    };
                    let now = self.let_go(&mut held, moves, step, rest, &mut let_go)?;
                    if !now.outcomes.is_empty() {
                        ready = now.after(VirtualDuration(0));
                        continue;
                    }
                    if next.is_none() && held.first().is_none() {
                        break How::Stalled;
                    }
                    // With nothing scheduled, a late Outcome is all there is to
                    // wait for.
                    let to = next.or_else(|| after(hub.now(), TEN_YEARS));
                    let to = self.in_time(
                        hub.now(),
                        to,
                        match next {
                            Some(_) => "the next thing that was scheduled",
                            None => "a late answer arrived",
                        },
                    )?;
                    hub.advance_to(to);
                    moves = moves.saturating_add(1);
                    self.moved(instance, to)?;
                    if next.is_none() {
                        let last =
                            self.let_go(&mut held, moves, step, Rest::Nothing, &mut let_go)?;
                        ready = last.after(TEN_YEARS);
                    }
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
    /// of them could wait for longer. With [`Rest::Nothing`] one comes through
    /// even if none has waited its full count.
    fn let_go<M>(
        &mut self,
        held: &mut Held<M>,
        moves: u64,
        step: u64,
        rest: Rest,
        points: &mut Vec<(usize, u64)>,
    ) -> Result<Freed<M>, Cut> {
        // The Outcomes that come through at one moment are decided on in the
        // order of their faults, so every combination of them has one run. That
        // leaves out one that comes through only because a later one waits on:
        // the run that this one repeats could not decide on it.
        let mut decided = BTreeSet::new();
        if let Last::Wait { fault, beyond } = self.last
            && !self.settled
        {
            let before = held.going(moves, rest, Some((fault, beyond)));
            let going = held.going(moves, rest, None);
            let faults = |going: Vec<bool>| -> BTreeSet<usize> {
                let waiting = held.waiting.iter().zip(going);
                let going = waiting.filter(|(_, goes)| *goes);
                going.map(|(w, _)| w.until.fault).collect()
            };
            let (before, going) = (faults(before), faults(going));
            if before.contains(&fault) && !going.contains(&fault) {
                self.settle()?;
                decided = before;
                decided.retain(|earlier| *earlier < fault);
            }
        }
        let freed = held.release(moves, rest);
        for (index, late) in freed
            .late
            .iter()
            .enumerate()
            .filter(|(_, l)| l.counted.is_some())
        {
            let fault = late.until.fault;
            // One more move is as late as it can be if that is the move before
            // the last Outcome left. If one comes through in any case it would
            // be this one, unless another one goes first.
            let one_more = freed.goes_without(index)
                || match rest {
                    Rest::Work => true,
                    Rest::Time => held.waiting.iter().any(|w| w.owner != late.owner),
                    Rest::Nothing => held.waits_before(fault),
                };
            let bounded = rest == Rest::Work && late.until.waited(moves) >= late.until.most;
            let far_end = !bounded && (one_more || rest == Rest::Time);
            if !(one_more || far_end) || decided.contains(&fault) {
                continue;
            }
            let what = What::Waited {
                fault,
                // The clock can have moved further than planned, when a second
                // instance took time. Counts in between give this same run.
                moves: late.until.waited(moves),
                far_end,
                one_more,
                likely: 1,
            };
            if let Some(index) = self.point(self.next_place, step, what) {
                points.push((index, moves));
            }
        }
        Ok(freed)
    }

    /// Runs a second instance from `at`, and returns when it ended. The copy
    /// `first` stands still meanwhile, at a place that is given in words.
    fn second<W, M, P>(
        &mut self,
        world: &Kept<W>,
        application: &impl Fn(Shared<W>) -> AppBuilder<Sim, M, P>,
        at: VirtualTime,
        commands: Option<u64>,
        first: u64,
        place: &str,
    ) -> Result<VirtualTime, Cut>
    where
        W: Debug + Hash,
        M: Messages + Debug,
        P: Plugins<Sim, M>,
    {
        let fault = self.next_fault.saturating_sub(1);
        let copy = self.story.start_copy(first, place);
        let role = Role::Second {
            fault,
            commands,
            copy,
        };
        let end = self.instance(world, application, at, role, 0)?;
        match &end.how {
            How::PowerLost(_) => {}
            How::Clean if end.stopped => {
                self.story.ends(copy, "finish. Don't start it again");
            }
            How::Clean => self.story.ends(copy, FINISH),
            How::Stalled => {
                self.may_stall(copy, &end)?;
                self.story.ends(copy, IDLE);
            }
            How::Deadline(exit) => {
                let missed = missed(exit, end.now);
                self.story
                    .ends(copy, &format!("{missed}. Don't start it again"));
            }
        }
        self.story.go_on(first, end.now);
        self.to_end |= !matches!(end.how, How::PowerLost(_));
        Ok(end.now)
    }

    fn moved(&mut self, instance: u32, to: VirtualTime) -> Result<(), Cut> {
        self.clock_moves = self.clock_moves.saturating_add(1);
        self.event(Event::Moved { instance, to })
    }
}

/// `time` after `now`, or `None` if it is past the end of virtual time.
fn after(now: VirtualTime, time: VirtualDuration) -> Option<VirtualTime> {
    now.0.checked_add(time.0).map(VirtualTime)
}

const FINISH: &str = "finish";
const IDLE: &str = "run until nothing is left to do";

/// What an instance does until it misses a phase deadline, in words.
fn missed(exit: &ExitReason, at: VirtualTime) -> String {
    let phase = match exit {
        ExitReason::StartupDeadlineExceeded { .. } => "Starting",
        _ => "Stopping",
    };
    format!("run until {phase}'s deadline ends it{}", ms(at))
}

/// The Outcomes on their way that Commands from number `from` on reported, by
/// the Command's number, each with when it is due.
fn reports<M>(hub: &SimHub<M>, from: u64) -> BTreeMap<u64, Vec<(VirtualTime, &M)>> {
    let mut reports: BTreeMap<u64, Vec<_>> = BTreeMap::new();
    for (at, scheduled) in hub.scheduled().filter(|(_, s)| s.command >= from) {
        reports
            .entry(scheduled.command)
            .or_default()
            .push((at, &scheduled.outcome));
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

/// The Outcomes that wait although they are due.
///
/// A wait can go on for a hundred thousand driver steps, so each one looks only
/// at the late Outcomes, which are never more than the faults.
struct Held<M> {
    /// The late ones, in the order they were due.
    waiting: VecDeque<Waiting<M>>,
    /// How many have waited so far, to put them in order again.
    count: u64,
}

/// A late Outcome, with those that wait only because it does.
struct Waiting<M> {
    owner: PluginId,
    until: Until,
    /// The Outcome, and the later ones of its adapter up to the next late one,
    /// each with its number among all that have waited.
    outcomes: Vec<(u64, M)>,
}

#[derive(Clone, Copy)]
struct Until {
    /// The count of clock moves when it began to wait.
    since: u64,
    /// How many more to wait for.
    moves: u64,
    /// How many it waits for at most while something else is scheduled.
    most: u64,
    /// The number of the fault that makes it wait.
    fault: usize,
}

impl Until {
    /// The count of clock moves after which it comes through.
    fn count(&self, rest: Rest) -> u64 {
        if rest == Rest::Work {
            self.moves.min(self.most)
        } else {
            self.moves
        }
    }
    /// How many clock moves it has waited for.
    fn waited(&self, moves: u64) -> u64 {
        moves.saturating_sub(self.since)
    }
}

/// The Outcomes that come through at one moment, in their order.
struct Freed<M> {
    outcomes: Vec<(PluginId, M)>,
    /// The late ones among them.
    late: Vec<Late>,
}

/// A late Outcome that comes through.
struct Late {
    owner: PluginId,
    until: Until,
    /// The count of clock moves it has waited for, if that let it through.
    counted: Option<u64>,
}

/// The Outcomes that an instance gets, and how the late ones among them came
/// through, each by the number of its fault.
type Ready<M> = (Vec<(PluginId, M)>, Vec<(usize, Arrival)>);

/// What is left to do for an instance when late Outcomes can come through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rest {
    /// Something is scheduled.
    Work,
    /// Nothing but the late Outcomes, for which the clock can still move on.
    Time,
    /// Nothing but the late Outcomes, and one comes through now.
    Nothing,
}

impl<M> Freed<M> {
    /// The Outcomes, and how the late ones among them came through. Those whose
    /// count wasn't reached did because nothing else was left to do, and so did
    /// all of them if the clock then moved on by `moved`.
    fn after(self, moved: VirtualDuration) -> Ready<M> {
        let through = self.late.iter().map(|late| {
            let counted = late.counted.filter(|_| moved.0 == 0);
            let arrival = counted.map_or(Arrival::Alone(moved), Arrival::Counted);
            (late.until.fault, arrival)
        });
        let through = through.collect();
        (self.outcomes, through)
    }
    /// Whether another Outcome would still come through if number `index` of
    /// the late ones waited on. It holds back the later ones of its own
    /// adapter, and no others.
    fn goes_without(&self, index: usize) -> bool {
        let owner = self.late.get(index).map(|late| late.owner);
        self.late
            .iter()
            .enumerate()
            .any(|(other, late)| other < index || Some(late.owner) != owner)
    }
}

impl<M> Default for Held<M> {
    fn default() -> Self {
        Self {
            waiting: VecDeque::new(),
            count: 0,
        }
    }
}

impl<M> Held<M> {
    fn number(&mut self) -> u64 {
        self.count = self.count.saturating_add(1);
        self.count
    }
    /// Makes an Outcome wait if one of its adapter waits already, and gives it
    /// back otherwise.
    fn behind(&mut self, owner: PluginId, outcome: M) -> Option<M> {
        let number = self.number();
        let mut waiting = self.waiting.iter_mut();
        match waiting.rfind(|w| w.owner == owner) {
            Some(late) => {
                late.outcomes.push((number, outcome));
                None
            }
            None => Some(outcome),
        }
    }
    /// The one that waited first.
    fn first(&self) -> Option<&Waiting<M>> {
        self.waiting.front()
    }
    /// Which of the late ones come through now, in their order: every one that has
    /// waited long enough and has none of its adapter's before it. With
    /// [`Rest::Nothing`], the one that waited first has waited long enough if none
    /// has. `instead` gives one fault another count.
    fn going(&self, moves: u64, rest: Rest, instead: Option<(usize, u64)>) -> Vec<bool> {
        let due = |w: &Waiting<M>| {
            let count = instead.filter(|(fault, _)| *fault == w.until.fault);
            let count = count.map_or(w.until.count(rest), |(_, count)| count);
            w.until.waited(moves) >= count
        };
        let mut fronts = BTreeSet::new();
        let none_due = !self
            .waiting
            .iter()
            .any(|w| fronts.insert(w.owner) && due(w));
        let mut blocked = BTreeSet::new();
        let waiting = self.waiting.iter().enumerate();
        waiting
            .map(|(index, w)| {
                let long_enough = due(w) || (rest == Rest::Nothing && none_due && index == 0);
                let goes = long_enough && !blocked.contains(&w.owner);
                if !goes {
                    blocked.insert(w.owner);
                }
                goes
            })
            .collect()
    }
    /// Whether the Outcome of an earlier fault than `fault` still waits.
    fn waits_before(&self, fault: usize) -> bool {
        self.waiting.iter().any(|w| w.until.fault < fault)
    }
    /// Lets go of the late Outcomes that come through now, as [`Self::going`]
    /// says, and of those that waited behind them.
    fn release(&mut self, moves: u64, rest: Rest) -> Freed<M> {
        let going = self.going(moves, rest, None);
        let mut late = Vec::new();
        let mut outcomes = Vec::new();
        for (waiting, goes) in core::mem::take(&mut self.waiting).into_iter().zip(going) {
            if !goes {
                self.waiting.push_back(waiting);
                continue;
            }
            let Waiting { owner, until, .. } = waiting;
            late.push(Late {
                owner,
                until,
                counted: Some(until.count(rest)).filter(|count| until.waited(moves) >= *count),
            });
            let freed = waiting.outcomes.into_iter();
            outcomes.extend(freed.map(|(number, outcome)| (number, owner, outcome)));
        }
        outcomes.sort_by_key(|(number, ..)| *number);
        let outcomes = outcomes.into_iter().map(|(_, owner, m)| (owner, m));
        Freed {
            outcomes: outcomes.collect(),
            late,
        }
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
            .labels()
            .map(|label| {
                let same = start.roster.labels().filter(|l| l.name == label.name);
                if same.count() > 1 {
                    // Outside the quotes, so no plugin's own name can say this.
                    format!("`{}` (plugin #{})", label.name, label.id.index()).into()
                } else {
                    format!("`{}`", label.name).into()
                }
            })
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
