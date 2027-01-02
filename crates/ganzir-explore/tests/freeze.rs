//! An application that stands still while time passes: the lease it still
//! believes in runs out, and only the store can refuse the write.
#![deny(dead_code)]
#![allow(clippy::expect_used, clippy::panic, reason = "tests")]

extern crate alloc;

use alloc::borrow::Cow;
use alloc::collections::BTreeSet;
use core::panic::AssertUnwindSafe;
use core::sync::atomic::{AtomicU32, Ordering};
use std::panic::catch_unwind;
use std::sync::Mutex;

use ganzir::{
    Adapter, Answer, App, AppBuilder, HoldKey, Logic, LogicDefinition, Out, Plugins, RequestId,
    ShutdownRequested, Started, Starting, Stopping, Wiring,
};
use ganzir_ecosystem_sim::{Sim, SimCx, VirtualDuration, VirtualTime};
use ganzir_explore::{Coverage, Failure, FailureKind, Fault, Settings, Shared, TEN_YEARS, explore};
use ganzir_time::{TimeIs, TimeOutcome, TimerFired, TimerRequested, When};
use ganzir_time_sim::SimTime;

/// How long a lease lasts, unless the program works it out.
const LEASE: u64 = 30_000;

#[derive(Debug, Hash, Default)]
struct World {
    leased_until: u64,
    value: u32,
    /// Whether something was written under a lease that had run out.
    too_late: bool,
    /// The time of the last heartbeat.
    beat: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Do {
    /// Look how much there is to do.
    Measure,
    TakeLease(u64),
    Read,
    Write(u32),
    /// Heartbeats, which have no Outcome.
    NoteTime,
    Renew,
    Poll,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Done {
    Measured(u64),
    Leased,
    Read(u32),
    Written,
    /// The lease had run out.
    Refused,
}
ganzir_macros::outcome!(Done);
ganzir_macros::messages! {
    pub enum Msg {
        Done(Done),
        TimeIs(TimeIs),
        TimerRequested(TimerRequested),
        TimerFired(TimerFired),
        TimeOutcome(TimeOutcome),
    }
}

/// The same lease bug in five programs. Each takes a lease, reads, and writes 1
/// if nothing is written yet. None looks at the lease again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Program {
    /// It does nothing else.
    Finite,
    /// Every second it writes the time into the World.
    NotesTime,
    /// Every second it renews the lease.
    Renews,
    /// Every second it reads, and changes nothing.
    Polls,
    /// Its lease lasts as long as the work that it finds.
    Measures,
}

const PROGRAMS: [Program; 5] = [
    Program::Finite,
    Program::NotesTime,
    Program::Renews,
    Program::Polls,
    Program::Measures,
];

struct Job {
    program: Program,
    stopping: bool,
}

impl Job {
    fn begin(&self) -> Do {
        match self.program {
            Program::Measures => Do::Measure,
            _ => Do::TakeLease(LEASE),
        }
    }
    /// What it does every second.
    fn beat(&self) -> Option<Do> {
        match self.program {
            Program::Finite | Program::Measures => None,
            Program::NotesTime => Some(Do::NoteTime),
            Program::Renews => Some(Do::Renew),
            Program::Polls => Some(Do::Poll),
        }
    }
    fn wait(&self, out: &mut Out<Msg, Self>) {
        if !self.stopping && self.beat().is_some() {
            let when = When::After(1_000);
            let _ = out.request(TimerRequested { when });
        }
    }
}

impl LogicDefinition for Job {
    type Command = Do;
    type Outcome = Done;
    fn name() -> Cow<'static, str> {
        "job".into()
    }
}

impl Logic<Msg> for Job {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|this: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
            out.command(this.begin());
            this.wait(out);
        })
        .on(
            |this: &mut Self,
             _: Answer<'_, TimerRequested>,
             _: RequestId<TimerRequested>,
             out: &mut Out<Msg, Self>| {
                if let Some(beat) = this.beat().filter(|_| !this.stopping) {
                    out.command(beat);
                }
                this.wait(out);
            },
        )
        .on(
            |this: &mut Self, _: &ShutdownRequested, _: &mut Out<Msg, Self>| {
                this.stopping = true;
            },
        )
        .on(
            |this: &mut Self, done: &Done, out: &mut Out<Msg, Self>| match done {
                Done::Measured(lasts) => out.command(Do::TakeLease(*lasts)),
                Done::Leased => out.command(Do::Read),
                Done::Read(0) => out.command(Do::Write(1)),
                Done::Read(_) | Done::Written => out.send(ShutdownRequested),
                Done::Refused => out.command(this.begin()),
            },
        );
    }
}

/// The store. It refuses a write under a lease that has run out if it
/// `checks`.
struct Store {
    world: Shared<World>,
    checks: bool,
}

impl Adapter for Store {
    type Ecosystem = Sim;
    type Command = Do;
    type Outcome = Done;
    fn execute(&mut self, command: Do, cx: &mut SimCx<Done>) {
        let now = cx.now().0;
        let done = self.world.change(cx, |w| {
            Some(match command {
                // Ten seconds for each of four rows.
                Do::Measure => Done::Measured(4 * 10_000),
                Do::TakeLease(lasts) => {
                    w.leased_until = now + lasts;
                    Done::Leased
                }
                Do::Read => Done::Read(w.value),
                Do::Write(_) if self.checks && now >= w.leased_until => Done::Refused,
                Do::Write(value) => {
                    w.too_late |= now >= w.leased_until;
                    w.value = value;
                    Done::Written
                }
                Do::NoteTime => {
                    w.beat = now;
                    return None;
                }
                Do::Renew => {
                    // Too late for one that has run out.
                    if now < w.leased_until {
                        w.leased_until = now + LEASE;
                    }
                    return None;
                }
                Do::Poll => return None,
            })
        });
        if let Some(done) = done {
            cx.submit_now(done);
        }
    }
}

fn application(
    world: Shared<World>,
    program: Program,
    checks: bool,
) -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>> {
    let job = Job {
        program,
        stopping: false,
    };
    App::builder()
        .add_plugin(ganzir_time::plugin(SimTime))
        .add_plugin((job, Store { world, checks }))
}

/// Explores `program` with a store that `checks` the lease or not.
fn check(program: Program, checks: bool, settings: &Settings) -> Result<Coverage, Failure> {
    explore("writes_in_time", settings, |trial| {
        let end = trial.run(World::default(), |w| application(w, program, checks));
        assert!(!end.too_late, "written after the lease had run out");
        assert_eq!(end.value, 1);
    })
}

#[test]
fn a_lease_that_runs_out_is_found_in_five_programs() {
    for program in PROGRAMS {
        let result = check(program, false, &Settings::default());
        let failure = result.expect_err(&format!("{program:?}: the lease has run out"));
        assert_eq!(failure.kind(), FailureKind::Body, "{program:?}:\n{failure}");
        let text = failure.to_string();
        assert!(
            text.contains("written after the lease had run out"),
            "{text}"
        );
    }
}

#[test]
fn a_store_that_refuses_the_write_makes_the_five_programs_pass() {
    for program in PROGRAMS {
        check(program, true, &Settings::default()).unwrap_or_else(|f| panic!("{program:?}:\n{f}"));
    }
}

/// The default settings, with nothing but freezes.
fn only_freeze() -> Settings {
    Settings::default()
        .power_stays_on()
        .outcomes_on_time()
        .never_stopped()
        .one_instance()
}

#[test]
fn a_freeze_alone_finds_the_bug_in_the_five_programs() {
    for program in PROGRAMS {
        let result = check(program, false, &only_freeze());
        let failure = result.expect_err(&format!("{program:?}: the lease has run out"));
        let plan = failure.plan().expect("a run failed");
        let freeze = Fault::Freeze { lasts: TEN_YEARS };
        assert!(
            matches!(plan.faults[..], [f] if f.fault == freeze),
            "{program:?}:\n{failure}"
        );
        for faults in [1, 2] {
            check(program, true, &only_freeze().faults(faults))
                .unwrap_or_else(|f| panic!("{program:?}:\n{f}"));
        }
    }
}

#[test]
fn a_freeze_shorter_than_the_lease_passes_and_a_longer_one_fails() {
    let thaws_within = |ms| {
        check(
            Program::Finite,
            false,
            &only_freeze().thaws_within(VirtualDuration(ms)),
        )
    };
    let covered = thaws_within(10_000).unwrap_or_else(|f| panic!("{f}"));
    let text = covered.to_string();
    assert!(
        text.contains("the application freezes: 4 times, for 10000 ms\n"),
        "{text}"
    );
    assert!(
        text.contains("not tried: a freeze shorter than 10000 ms."),
        "{text}"
    );
    // More than ten years are never tried, and the coverage says what was.
    let longer = only_freeze().thaws_within(VirtualDuration(TEN_YEARS.0 + 1));
    let covered = check(Program::Finite, true, &longer).unwrap_or_else(|f| panic!("{f}"));
    assert!(covered.to_string().contains("for ten years"), "{covered}");

    let failure = thaws_within(60_000).expect_err("it is longer than the lease");
    assert!(failure.to_string().contains("for 60000 ms"), "{failure}");
}

#[test]
fn what_rules_a_freeze_out_is_named() {
    let covered = |settings: &Settings| {
        let covered = check(Program::Finite, false, settings);
        covered.unwrap_or_else(|f| panic!("{f}")).to_string()
    };
    let text = covered(&only_freeze().thaws_within(VirtualDuration(0)));
    let out = "the application freezes: ruled out by `assume(ThawsWithin(VirtualDuration(0)))`";
    assert!(text.contains(out), "{text}");
    assert!(!text.contains("not tried"), "{text}");
    let text = covered(&only_freeze().time_does_not_matter());
    let out = "the application freezes: ruled out by `assume(TimeDoesNotMatter)`";
    assert!(text.contains(out), "{text}");
    assert!(!text.contains("not tried"), "{text}");
}

/// What is carried out, and when.
type Log = Vec<(&'static str, u64)>;

/// An adapter that notes each Command down. The answer takes a while.
struct Notes(Shared<Log>);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    what: &'static str,
    takes: u64,
}

fn note(what: &'static str, takes: u64) -> Note {
    Note { what, takes }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Noted(&'static str);

/// What an Outcome notes that can't be shown.
const UNSHOWN: &str = "unshown";

impl core::fmt::Debug for Noted {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        assert!(self.0 != UNSHOWN, "this Outcome has no text");
        f.debug_tuple("Noted").field(&self.0).finish()
    }
}
ganzir_macros::outcome!(Noted);
ganzir_macros::messages! { pub enum Noting { Noted(Noted) } }

impl Adapter for Notes {
    type Ecosystem = Sim;
    type Command = Note;
    type Outcome = Noted;
    fn execute(&mut self, Note { what, takes }: Note, cx: &mut SimCx<Noted>) {
        let now = cx.now().0;
        self.0.change(cx, |log| log.push((what, now)));
        cx.schedule_at(VirtualTime(now + takes), Noted(what));
    }
}

/// Logic given as plain functions, so each test shows its own.
struct Script {
    starting: fn(&mut Out<Noting, Self>) -> Option<HoldKey>,
    started: fn(&mut Out<Noting, Self>),
    noted: fn(&'static str, &mut Out<Noting, Self>),
    stopping: fn(&mut Out<Noting, Self>) -> Option<HoldKey>,
    /// The Outcome that releases its Hold.
    ready: &'static str,
    held: Option<HoldKey>,
}

/// Does nothing but what a test puts in its place.
const QUIET: Script = Script {
    starting: |_| None,
    started: |_| {},
    noted: |_, _| {},
    stopping: |_| None,
    ready: "",
    held: None,
};

impl LogicDefinition for Script {
    type Command = Note;
    type Outcome = Noted;
    fn name() -> Cow<'static, str> {
        "script".into()
    }
}

impl Logic<Noting> for Script {
    fn wire(w: &mut Wiring<Self, Noting>) {
        w.on(
            |this: &mut Self, _: &Starting, out: &mut Out<Noting, Self>| {
                this.held = (this.starting)(out);
            },
        )
        .on(|this: &mut Self, _: &Started, out: &mut Out<Noting, Self>| (this.started)(out))
        .on(
            |this: &mut Self, _: &Stopping, out: &mut Out<Noting, Self>| {
                this.held = (this.stopping)(out);
            },
        )
        .on(
            |this: &mut Self, noted: &Noted, out: &mut Out<Noting, Self>| {
                if let Some(key) = this.held.take_if(|_| noted.0 == this.ready) {
                    out.release(key);
                }
                (this.noted)(noted.0, out);
            },
        );
    }
}

/// Explores a script and returns every log it ended with.
fn ends(settings: &Settings, script: fn() -> Script) -> (BTreeSet<Log>, Result<Coverage, Failure>) {
    let ends = Mutex::new(BTreeSet::new());
    let result = explore("the_test", settings, |trial| {
        let end = trial.run(vec![], |w| {
            App::<Sim, Noting>::builder().add_plugin((script(), Notes(w)))
        });
        ends.lock().expect("one thread").insert(end);
    });
    (ends.into_inner().expect("one thread"), result)
}

const LATER: u64 = TEN_YEARS.0;

/// Takes a lease and writes in one batch.
fn batch() -> Script {
    Script {
        started: |out| {
            out.command(note("lease", 0));
            out.command(note("write", 0));
        },
        noted: |what, out| {
            if what == "write" {
                out.send(ShutdownRequested);
            }
        },
        ..QUIET
    }
}

#[test]
fn a_freeze_between_two_commands_of_a_batch_is_found() {
    let (ends, result) = ends(&only_freeze(), batch);
    result.unwrap_or_else(|f| panic!("{f}"));
    let expected: BTreeSet<Log> = [
        // Without a fault, and frozen after both.
        vec![("lease", 0), ("write", 0)],
        vec![("lease", 0), ("write", LATER)],
    ]
    .into();
    assert_eq!(ends, expected);

    let failure = explore("leases", &Settings::default(), |trial| {
        let end = trial.run(vec![], |w| {
            App::<Sim, Noting>::builder().add_plugin((batch(), Notes(w)))
        });
        let mut leased = 0;
        for (what, at) in end {
            match what {
                "lease" => leased = at,
                _ => assert!(at - leased < LEASE, "written after the lease had run out"),
            }
        }
    })
    .expect_err("it froze between the two");
    let plan = failure.plan().expect("a run failed");
    assert!(
        matches!(plan.faults[..], [f] if matches!(f.fault, Fault::Freeze { .. })),
        "{failure}"
    );
}

#[test]
fn one_batch_can_hold_several_planned_faults() {
    let settings = Settings::default()
        .faults(2)
        .outcomes_on_time()
        .never_stopped()
        .one_instance()
        .power_back_within(VirtualDuration(0))
        .thaws_within(VirtualDuration(50));
    let (ends, result) = ends(&settings, batch);
    result.unwrap_or_else(|f| panic!("{f}"));
    for expected in [
        // It froze after the lease, and then the power went after the write.
        vec![("lease", 0), ("write", 50), ("lease", 50), ("write", 50)],
        // The power went right after the freeze, so nothing was written.
        vec![("lease", 0), ("lease", 50), ("write", 50)],
    ] {
        assert!(ends.contains(&expected), "{expected:?} in {ends:?}");
    }
    // Both freezes, before and after the write.
    let (_, twice) = self::ends(&only_freeze().faults(2), batch);
    // None, either one, and both.
    assert_eq!(twice.unwrap_or_else(|f| panic!("{f}")).runs(), 4);
}

#[test]
fn what_came_due_during_a_freeze_arrives_in_its_order() {
    // The third takes longer than the freeze does.
    let script = || Script {
        started: |out| {
            out.command(note("b", 20));
            out.command(note("a", 10));
            out.command(note("c", 90));
        },
        noted: |what, out| match what {
            "a" => out.command(note("after a", 200)),
            "b" => out.command(note("after b", 200)),
            "c" => out.send(ShutdownRequested),
            _ => {}
        },
        ..QUIET
    };
    let (ends, result) = ends(&only_freeze().thaws_within(VirtualDuration(50)), script);
    result.unwrap_or_else(|f| panic!("{f}"));
    // It froze after the last Command of the batch.
    let expected = [
        ("b", 0),
        ("a", 0),
        ("c", 0),
        ("after a", 50),
        ("after b", 50),
    ];
    assert!(ends.contains(expected.as_slice()), "{ends:?}");
}

#[test]
fn a_freeze_may_make_a_program_miss_the_deadline_of_starting() {
    // Ready once its first Outcome is there.
    let script = || Script {
        starting: |out| {
            out.command(note("open", 0));
            out.hold("open")
        },
        started: |out| out.send(ShutdownRequested),
        ready: "open",
        ..QUIET
    };
    for faults in [1, 2] {
        let (ends, result) = ends(&Settings::default().faults(faults), script);
        result.unwrap_or_else(|f| panic!("{f}"));
        // A fresh instance started on the same World.
        let again = vec![("open", 0), ("open", LATER)];
        assert!(ends.contains(&again), "{ends:?}");
    }
    let (ends, result) = ends(&only_freeze(), script);
    result.unwrap_or_else(|f| panic!("{f}"));
    let expected = [vec![("open", 0)], vec![("open", 0), ("open", LATER)]];
    assert_eq!(ends, expected.into());
}

#[test]
fn a_freeze_may_make_a_program_miss_the_deadline_of_stopping() {
    // It gives the Command in the first step of Stopping, which starts its
    // time, and waits for the answer.
    let script = || Script {
        started: |out| out.send(ShutdownRequested),
        stopping: |out| {
            out.command(note("close", 0));
            out.hold("close")
        },
        ready: "close",
        ..QUIET
    };
    for faults in [1, 2] {
        let (_, result) = ends(&Settings::default().faults(faults), script);
        result.unwrap_or_else(|f| panic!("{f}"));
    }
    let (ends, result) = ends(&only_freeze(), script);
    result.unwrap_or_else(|f| panic!("{f}"));
    let expected = [vec![("close", 0)], vec![("close", 0), ("close", LATER)]];
    assert_eq!(ends, expected.into());
}

/// What goes wrong in [`Checks`], and when.
#[derive(Clone, Copy)]
enum Wrong {
    /// The adapter panics after a freeze.
    Adapter,
    /// The World can't be shown after a freeze, and the adapter catches that.
    World,
    /// The Outcome of a Command after a freeze can't be shown.
    Outcome,
    /// As `World`, but at the first Command of every run after the first one.
    WorldOnceRepeated,
}

/// Counts the Commands, and lets one of them go wrong.
struct Checks {
    world: Shared<Checked>,
    wrong: Wrong,
    repeated: bool,
}

/// A World that can't be shown while it is `broken`.
#[derive(Hash, Default)]
struct Checked {
    commands: u32,
    broken: bool,
}
impl core::fmt::Debug for Checked {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        assert!(!self.broken, "a broken world has no text");
        write!(f, "{} Commands", self.commands)
    }
}

impl Checks {
    /// Breaks the World, catches its panic, and mends it again.
    fn break_world(&self, cx: &mut SimCx<Noted>) {
        for broken in [true, false] {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                self.world.change(cx, |w| w.broken = broken);
            }));
        }
    }
}

impl Adapter for Checks {
    type Ecosystem = Sim;
    type Command = Note;
    type Outcome = Noted;
    fn execute(&mut self, Note { what, .. }: Note, cx: &mut SimCx<Noted>) {
        let late = cx.now().0 >= LATER;
        let first = self.world.change(cx, |w| {
            w.commands += 1;
            w.commands == 1
        });
        let mut outcome = Noted(what);
        match self.wrong {
            Wrong::Adapter => assert!(!late, "the connection has timed out"),
            Wrong::World if late => self.break_world(cx),
            Wrong::Outcome if late => outcome = Noted(UNSHOWN),
            Wrong::WorldOnceRepeated if first && self.repeated => self.break_world(cx),
            _ => {}
        }
        cx.submit_now(outcome);
    }
}

/// Explores two Commands of one batch, one of which goes wrong.
fn goes_wrong(wrong: Wrong, settings: &Settings) -> Failure {
    let runs = AtomicU32::new(0);
    explore("goes_wrong", settings, |trial| {
        let repeated = runs.fetch_add(1, Ordering::Relaxed) > 0;
        trial.run(Checked::default(), |world| {
            let checks = Checks {
                world,
                wrong,
                repeated,
            };
            App::<Sim, Noting>::builder().add_plugin((batch(), checks))
        });
    })
    .expect_err("one Command goes wrong")
}

#[test]
fn a_command_that_fails_after_a_freeze_in_its_batch_is_blamed_on_the_freeze() {
    for (wrong, told) in [
        (Wrong::Adapter, "panicked: the connection has timed out"),
        (Wrong::World, "caught a panic of the world's `Hash` or"),
        (Wrong::Outcome, "panicked: this Outcome has no text"),
    ] {
        for settings in [only_freeze(), only_freeze().faults(2)] {
            let failure = goes_wrong(wrong, &settings);
            assert_eq!(failure.kind(), FailureKind::Instance, "{failure}");
            let text = failure.to_string();
            assert!(text.contains(told), "{text}");
            assert!(
                text.starts_with("goes_wrong fails when the application freezes."),
                "{text}"
            );
            let step = "2. Freeze the application for ten years right after `Note { what: \
                        \"lease\", takes: 0 }` from `script` is carried out.";
            assert!(text.contains(step), "{text}");
        }
    }
}

#[test]
fn what_failed_before_a_freeze_in_the_same_batch_is_not_blamed_on_it() {
    let failure = goes_wrong(Wrong::WorldOnceRepeated, &only_freeze());
    assert_eq!(failure.kind(), FailureKind::NotRepeatable, "{failure}");
    let text = failure.to_string();
    assert!(text.contains("caught a panic of the world's"), "{text}");
    assert!(!text.contains("Freeze the application"), "{text}");
}

/// Two plugins that each ask an adapter of their own. The first one takes a
/// lease and asks for a price, and then the second one asks for the stock. That
/// takes longer, also when both answers came due during a freeze.
mod two_answers {
    use super::*;

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Asked;
    ganzir_macros::fact!(Asked);
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct InStock;
    ganzir_macros::fact!(InStock);
    ganzir_macros::messages! {
        pub enum Msg { Noted(Noted), Asked(Asked), InStock(InStock) }
    }

    /// Sells once it has the price and the stock. It sends its fencing token
    /// along, so that the shop can refuse a sale under an old lease. If the
    /// price comes last, it forgets the token.
    #[derive(Default)]
    struct Sells {
        priced: bool,
        in_stock: bool,
    }
    struct Stock;

    impl LogicDefinition for Sells {
        type Command = Note;
        type Outcome = Noted;
        fn name() -> Cow<'static, str> {
            "sells".into()
        }
    }
    impl LogicDefinition for Stock {
        type Command = Note;
        type Outcome = Noted;
        fn name() -> Cow<'static, str> {
            "stock".into()
        }
    }
    impl Logic<Msg> for Sells {
        fn wire(w: &mut Wiring<Self, Msg>) {
            w.on(|_: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
                out.command(note("lease", 0));
                out.command(note("price", 10));
            })
            .on(
                |this: &mut Self, noted: &Noted, out: &mut Out<Msg, Self>| match noted.0 {
                    "lease" => out.send(Asked),
                    "price" => {
                        this.priced = true;
                        if this.in_stock {
                            out.command(note("sell without a token", 0));
                        }
                    }
                    "sell" | "sell without a token" => out.send(ShutdownRequested),
                    _ => {}
                },
            )
            .on(|this: &mut Self, _: &InStock, out: &mut Out<Msg, Self>| {
                this.in_stock = true;
                if this.priced {
                    out.command(note("sell", 0));
                }
            });
        }
    }
    impl Logic<Msg> for Stock {
        fn wire(w: &mut Wiring<Self, Msg>) {
            w.on(|_: &mut Self, _: &Asked, out: &mut Out<Msg, Self>| {
                out.command(note("stock", 20));
            })
            .on(
                |_: &mut Self, noted: &Noted, out: &mut Out<Msg, Self>| match noted.0 {
                    "stock" => out.command(note("reserve", 1)),
                    _ => out.send(InStock),
                },
            );
        }
    }

    pub fn check(settings: &Settings) -> Result<Coverage, Failure> {
        explore("sells_in_time", settings, |trial| {
            let end: Log = trial.run(vec![], |w| {
                App::<Sim, Msg>::builder()
                    .add_plugin((Sells::default(), Notes(w.clone())))
                    .add_plugin((Stock, Notes(w)))
            });
            let mut leased = 0;
            for (what, at) in end {
                match what {
                    "lease" => leased = at,
                    "sell without a token" => {
                        assert!(at - leased < LEASE, "sold after the lease had run out");
                    }
                    _ => {}
                }
            }
        })
    }
}

#[test]
fn an_outcome_that_must_come_last_is_still_found_by_a_late_one() {
    let late = Settings::default()
        .power_stays_on()
        .never_stopped()
        .one_instance()
        .thaws_within(VirtualDuration(0));
    let failure = two_answers::check(&late).expect_err("the price came last, after ten years");
    let plan = failure.plan().expect("a run failed");
    assert!(
        matches!(plan.faults[..], [f] if matches!(f.fault, Fault::LateOutcome { .. })),
        "{failure}"
    );
    two_answers::check(&only_freeze().orders(8).faults(2)).unwrap_or_else(|f| panic!("{f}"));
}

#[test]
fn a_freeze_that_reaches_the_end_of_virtual_time_fails_the_test() {
    // The last Command of a batch and one before it.
    for left in [1, LATER] {
        let settings = only_freeze().start(VirtualTime(u64::MAX - left));
        let (_, result) = ends(&settings, batch);
        let failure = result.expect_err("there is no time left");
        assert_eq!(failure.kind(), FailureKind::Instance, "{failure}");
        let text = failure.to_string();
        let ended = format!(
            "Virtual time ended at {} ms, before the application went on.",
            u64::MAX
        );
        assert!(text.contains(&ended), "{text}");
    }
    let settings = only_freeze().start(VirtualTime(u64::MAX - LATER - 1));
    let (_, result) = ends(&settings, batch);
    result.unwrap_or_else(|f| panic!("{f}"));
}
