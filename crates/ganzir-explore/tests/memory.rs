//! What piles up while an Outcome is as late as it can be fails the test before
//! the memory runs out.
#![allow(clippy::expect_used, reason = "tests")]

extern crate alloc;

use alloc::borrow::Cow;

use ganzir::{Adapter, App, Logic, LogicDefinition, Out, ShutdownRequested, Started, Wiring};
use ganzir_ecosystem_sim::{Sim, SimCx, VirtualTime};
use ganzir_explore::{FailureKind, Settings, Shared, explore};

/// Large blocks of zeros, which take almost no time to make.
type Blocks = Vec<Vec<u8>>;

const BLOCK: usize = 16 << 20;

/// So many ticks pass before anything grows, so that the run is past the counts
/// that it records.
const QUIET: u32 = 40;

ganzir_macros::fact!(Tick);
ganzir_macros::outcome!(Ticked, Page);
ganzir_macros::messages! { pub enum Msg { Tick(Tick), Ticked(Ticked), Page(Page) } }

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

/// Ticks every millisecond until the application ends.
struct Clock;
struct SimClock {
    world: Shared<Blocks>,
    grows: bool,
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
        w.on(|_: &mut Self, _: &Started, out: &mut Out<Msg, Self>| out.command(1))
            .on(|_: &mut Self, ticked: &Ticked, out: &mut Out<Msg, Self>| {
                out.send(Tick(ticked.0));
                out.command(ticked.0 + 1);
            });
    }
}

impl Adapter for SimClock {
    type Ecosystem = Sim;
    type Command = u32;
    type Outcome = Ticked;
    fn execute(&mut self, tick: u32, cx: &mut SimCx<Ticked>) {
        if self.grows && tick > QUIET {
            self.world.change(cx, |blocks| blocks.push(vec![0; BLOCK]));
        }
        cx.schedule_at(VirtualTime(cx.now().0 + 1), Ticked(tick));
    }
}

/// Ends the application with the first page. Until then it may ask for another
/// with each tick.
struct Reader {
    asks: bool,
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
        w.on(|_: &mut Self, _: &Started, out: &mut Out<Msg, Self>| out.command(1))
            .on(|this: &mut Self, tick: &Tick, out: &mut Out<Msg, Self>| {
                if this.asks && tick.0 > QUIET {
                    out.command(BLOCK);
                }
            })
            .on(|_: &mut Self, _: &Page, out: &mut Out<Msg, Self>| out.send(ShutdownRequested));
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

/// The report, when only one of the two grows.
fn report(world_grows: bool) -> String {
    let settings = Settings::default()
        .power_stays_on()
        .never_stopped()
        .one_instance();
    let failure = explore("the_test", &settings, |trial| {
        trial.run(Blocks::new(), |world| {
            let clock = SimClock {
                world,
                grows: world_grows,
            };
            let reader = Reader { asks: !world_grows };
            App::<Sim, Msg>::builder()
                .add_plugin((Clock, clock))
                .add_plugin((reader, SimPages))
        });
    })
    .expect_err("the recording limit");
    assert_eq!(failure.kind(), FailureKind::Instance, "{failure}");
    failure.to_string()
}

#[test]
fn a_world_that_grows_in_the_longest_wait_fails_the_test() {
    let text = report(true);
    assert!(text.contains("as late as it can be, until"), "{text:.2000}");
    // The world takes 1 GiB, and its text would take many times that.
    assert!(text.contains("(cut here, after 1 MiB)"));
    assert!(text.len() < 4 << 20, "{}", text.len());
}

#[test]
fn outcomes_held_back_in_the_longest_wait_fail_the_test() {
    let text = report(false);
    assert!(text.contains("as late as it can be, until"), "{text}");
}
