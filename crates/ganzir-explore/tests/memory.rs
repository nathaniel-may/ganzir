//! What piles up while an Outcome is as late as it can be fails the test before
//! the memory runs out.
#![allow(clippy::expect_used, reason = "tests")]

extern crate alloc;

use alloc::borrow::Cow;

use ganzir::{
    Adapter, App, HoldKey, Logic, LogicDefinition, Out, ShutdownRequested, Starting, Wiring,
};
use ganzir_ecosystem_sim::{Sim, SimCx, VirtualTime};
use ganzir_explore::{Coverage, Failure, FailureKind, Settings, Shared, explore};

/// Large blocks of zeros, which take almost no time to make.
#[derive(Hash)]
struct Blocks {
    blocks: Vec<Vec<u8>>,
    /// Whether nothing may ask for its text once it is large.
    unread: bool,
}

impl core::fmt::Debug for Blocks {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        assert!(
            !self.unread || self.blocks.is_empty(),
            "copied a large world"
        );
        self.blocks.fmt(f)
    }
}

const BLOCK: usize = 16 << 20;

/// So many ticks pass before anything grows, so that the run is past the counts
/// that it records.
const QUIET: u32 = 40;

ganzir_macros::fact!(Tick, Copied);
ganzir_macros::outcome!(Ticked, Page);
ganzir_macros::messages! { pub enum Msg { Tick(Tick), Copied(Copied), Ticked(Ticked), Page(Page) } }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tick(u32);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ticked(u32);

/// Its text is as long as it says.
#[derive(Clone, PartialEq, Eq)]
pub struct Page(usize);

impl core::fmt::Debug for Page {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&"x".repeat(self.0))
    }
}

/// Each one sends two more. Its text is as long as a [`Page`]'s.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Copied(Page);

/// What grows once the quiet ticks are over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Grows {
    World,
    /// The World, by so many blocks in all, and then no more.
    WorldUpTo(u32),
    Outcomes,
    Messages,
}

/// Ticks every millisecond until the application ends.
struct Clock(Grows);
struct SimClock {
    world: Shared<Blocks>,
    grows: Grows,
}

impl LogicDefinition for Clock {
    type Command = u32;
    type Outcome = Ticked;
    fn name() -> Cow<'static, str> {
        "clock".into()
    }
}

impl Logic<Msg> for Clock {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Starting, out: &mut Out<Msg, Self>| out.command(1))
            .on(
                |this: &mut Self, ticked: &Ticked, out: &mut Out<Msg, Self>| {
                    out.send(Tick(ticked.0));
                    out.command(ticked.0 + 1);
                    if this.0 == Grows::Messages && ticked.0 == QUIET {
                        out.send(Copied(Page(BLOCK)));
                    }
                },
            )
            .on(|_: &mut Self, copied: &Copied, out: &mut Out<Msg, Self>| {
                out.send(copied.clone());
                out.send(copied.clone());
            });
    }
}

impl Adapter for SimClock {
    type Ecosystem = Sim;
    type Command = u32;
    type Outcome = Ticked;
    fn execute(&mut self, tick: u32, cx: &mut SimCx<Ticked>) {
        let last = match self.grows {
            Grows::World => u32::MAX,
            Grows::WorldUpTo(blocks) => QUIET + blocks,
            Grows::Outcomes | Grows::Messages => 0,
        };
        if tick > QUIET && tick <= last {
            self.world
                .change(cx, |world| world.blocks.push(vec![0; BLOCK]));
        }
        cx.schedule_at(VirtualTime(cx.now().0 + 1), Ticked(tick));
    }
}

/// Ends the application with the first page. Until then it may ask for another
/// with each tick, or hold the start.
struct Reader {
    asks: bool,
    holds: bool,
    held: Option<HoldKey>,
}
struct SimPages;

impl LogicDefinition for Reader {
    type Command = usize;
    type Outcome = Page;
    fn name() -> Cow<'static, str> {
        "reader".into()
    }
}

impl Logic<Msg> for Reader {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|this: &mut Self, _: &Starting, out: &mut Out<Msg, Self>| {
            if this.holds {
                this.held = out.hold("read the first page");
            }
            out.command(1);
        })
        .on(|this: &mut Self, tick: &Tick, out: &mut Out<Msg, Self>| {
            if this.asks && tick.0 > QUIET {
                out.command(BLOCK);
            }
        })
        .on(|this: &mut Self, _: &Page, out: &mut Out<Msg, Self>| {
            if let Some(key) = this.held.take() {
                out.release(key);
            }
            out.send(ShutdownRequested);
        });
    }
}

impl Adapter for SimPages {
    type Ecosystem = Sim;
    type Command = usize;
    type Outcome = Page;
    fn execute(&mut self, size: usize, cx: &mut SimCx<Page>) {
        cx.submit_now(Page(size));
    }
}

/// Explores the application with late Outcomes only.
fn explored(grows: Grows, holds: bool) -> Result<Coverage, Failure> {
    let settings = Settings::default()
        .power_stays_on()
        .never_stopped()
        .one_instance();
    explore("the_test", &settings, |trial| {
        let world = Blocks {
            blocks: Vec::new(),
            unread: holds,
        };
        trial.run(world, |world| {
            let reader = Reader {
                asks: grows == Grows::Outcomes,
                holds,
                held: None,
            };
            App::<Sim, Msg>::builder()
                .add_plugin((Clock(grows), SimClock { world, grows }))
                .add_plugin((reader, SimPages))
        });
    })
}

fn report(grows: Grows) -> String {
    let failure = explored(grows, false).expect_err("the recording limit");
    assert_eq!(failure.kind(), FailureKind::Instance);
    let text = failure.to_string();
    assert!(text.contains("as late as it can be, until"), "{text:.2000}");
    text
}

#[test]
fn a_world_that_grows_in_the_longest_wait_fails_the_test() {
    let text = report(Grows::World);
    // The world takes 1 GiB, and its text would take many times that.
    assert!(text.contains("(cut here, after 1 MiB)"));
    assert!(text.len() < 4 << 20, "{}", text.len());
}

#[test]
fn outcomes_held_back_in_the_longest_wait_fail_the_test() {
    report(Grows::Outcomes);
}

#[test]
fn messages_that_pile_up_in_the_longest_wait_fail_the_test() {
    report(Grows::Messages);
}

/// The late Outcome makes the first instance miss the deadline of its start.
/// The next one finds a world of 960 MiB, and nothing may copy it.
#[test]
fn a_restart_in_the_longest_wait_copies_no_world() {
    explored(Grows::WorldUpTo(60), true).expect("each instance ends");
}
