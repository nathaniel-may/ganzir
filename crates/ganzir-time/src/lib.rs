//! Supply clock readings and timers as Messages through the time plugin.
//!
//! The time plugin is the application's only source of the current time.
//! While Starting it reads the clock and announces it as [`TimeIs`], holding
//! Starting until it has. Afterwards any plugin asks for a [`TimerRequested`]
//! and gets a [`TimerFired`] back; [`TimerRequested`] says what a requester
//! sees when it cancels and on [`Stopping`]. This crate is the logic half
//! (pure, `no_std`) and the types its adapters use: any
//! [`Adapter`](ganzir::Adapter) taking [`TimeCommand`] and reporting
//! [`TimeOutcome`] is an [`AdapterFor<TimeLogic>`](ganzir::AdapterFor), and
//! [`TimeCommand::Settle`] says what it owes on Stopping.
//!
//! Add it with [`plugin`], and list [`TimeIs`], [`TimerRequested`],
//! [`TimerFired`] and [`TimeOutcome`] in the application's [`messages!`](ganzir_macros::messages).
//!
//! # Examples
//!
//! Read the clock during Starting. With `SimTime`, the Fact carries the
//! simulation's starting time.
//!
//! ```
//! use ganzir::App;
//! use ganzir_ecosystem_sim::VirtualTime;
//! use ganzir_sim::{Recorder, SimConfig};
//! use ganzir_time::{Instant, TimeIs, TimeOutcome, TimerFired, TimerRequested};
//! use ganzir_time_sim::SimTime;
//!
//! ganzir_macros::messages! {
//!     enum Msg {
//!         TimeIs(TimeIs),
//!         TimerRequested(TimerRequested),
//!         TimerFired(TimerFired),
//!         TimeOutcome(TimeOutcome),
//!     }
//! }
//!
//! # fn main() -> Result<(), ganzir::PreflightReport> {
//! let app = App::builder().add_plugin(ganzir_time::plugin(SimTime)).build()?;
//! let config = SimConfig {
//!     start: VirtualTime(42),
//!     shutdown_at: Some(VirtualTime(43)),
//!     ..SimConfig::default()
//! };
//! let mut trace = Recorder::new();
//! ganzir_sim::run(app, config, &mut trace);
//!
//! assert!(trace.delivered().any(|e| matches!(
//!     e.msg, Msg::TimeIs(TimeIs { now: Instant(42) })
//! )));
//! # Ok(())
//! # }
//! ```
//!
//! # Features
//!
//! The optional `serde` feature adds encode-only `serde::Serialize`
//! for the protocol's Messages and Commands.
#![no_std]
#![forbid(unsafe_code)]
#![warn(missing_docs)]
#![deny(dead_code)]

extern crate alloc;

use alloc::borrow::Cow;
use ganzir::{
    AdapterFor, HoldKey, Logic, LogicDefinition, OrderingLevel, Out, Reply, RequestId, Starting,
    Stopping, Wiring,
};
use ganzir_requests::OpenRequests;

/// Milliseconds since an epoch the adapter chooses (wall clock or virtual).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Instant(pub u64);
impl Instant {
    /// This instant plus `ms` milliseconds, saturating at the end of time.
    #[must_use]
    pub fn plus_ms(self, ms: u64) -> Self {
        Self(self.0.saturating_add(ms))
    }
}

/// When a timer fires.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum When {
    /// At or after this instant; at once if it has passed.
    At(Instant),
    /// This many milliseconds after the adapter's clock when it runs the
    /// Command, so a delay is measured from when it was asked for, not from
    /// the last time logic heard. `After(0)` reads the current time.
    After(u64),
}

/// Fact: the current time, read by the adapter once, while Starting.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct TimeIs {
    /// The adapter's clock when it was read.
    pub now: Instant,
}
/// Request: answer with [`TimerFired`] once `when` arrives.
///
/// This is the one description of what a requester sees.
/// A requester tells its timers apart by the
/// [`RequestId`] the kernel returned when it asked.
///
/// - **Canceled**, a timer is detached: the requester gets
///   [`Canceled::Detached`](ganzir::Canceled::Detached) at once, the adapter still fires it, and the late
///   [`TimerFired`] reaches no handler, only Witnesses, on [`Route::Late`](ganzir::Route::Late).
/// - **Open when [`Stopping`] is delivered**, a timer belonged to the work
///   being stopped, and is settled. If it is due (its instant has passed, as
///   an `After(0)`'s always has), it fires as usual; a due timer costs
///   nothing to finish, so it is finished. If it is still in the future, it
///   ends [`Canceled::Stopped`](ganzir::Canceled::Stopped), which is valid during Stopping without a
///   Cancel. Only
///   waiting is cut short.
/// - **Requested during Stopping**, a timer is served as usual and can fire
///   during Stopping, so cleanup can wait for a grace period. If it is still
///   open when the instance exits, it stays unanswered. A requester that
///   needs the answer places a Hold, which keeps Stopping open until the
///   timer fires or Stopping's deadline passes, whichever comes first.
///
/// To learn the current time later on, ask for [`When::After(0)`](When::After).
// design-basis:ganzir-time/time-contract, design-basis:request-lifecycle, design-basis:request-lifecycle#one-terminal-answer, design-basis:holds-gate-phases#stopping-drain
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct TimerRequested {
    /// When the timer fires.
    pub when: When,
}
/// Response to [`TimerRequested`], delivered only to the requester with the
/// [`RequestId`] of the timer it answers.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct TimerFired {
    /// The adapter's clock when the timer fired.
    pub now: Instant,
}

/// What the time logic asks its adapter to do. Never in [`messages!`](ganzir_macros::messages).
///
/// It belongs to the adapter boundary, not the plugin's protocol, and may
/// change in any release.
// design-basis:ganzir-time/time-contract
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum TimeCommand {
    /// Report the current time as [`TimeOutcome::ClockRead`].
    ReadClock,
    /// Report [`TimeOutcome::Elapsed`] once `when` arrives, carrying
    /// `reply` back.
    Sleep {
        /// When to report.
        when: When,
        /// The right to answer the [`TimerRequested`].
        reply: Reply<TimerRequested>,
    },
    /// Settle every timer this adapter is running, for [`Stopping`]: report
    /// [`TimeOutcome::Elapsed`] for each one that is due (its instant has
    /// passed), drop each one still in the future, then report
    /// [`TimeOutcome::Settled`].
    ///
    /// The timers to settle are those whose `Sleep` ran before this Command.
    /// Every `Elapsed` for a due timer comes before `Settled`, and none of
    /// the dropped timers is reported after it. An adapter that cannot drop
    /// a timer may still report it later, and that firing answers nobody.
    Settle,
}

/// What the time adapter reports back. Listed in [`messages!`](ganzir_macros::messages)
/// and delivered only to this plugin.
///
/// It belongs to the adapter boundary: its contents may change in any
/// release, but its name, as the application's enum lists it, does not.
// design-basis:ganzir-time/time-contract
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum TimeOutcome {
    /// The answer to [`TimeCommand::ReadClock`].
    ClockRead {
        /// The adapter's clock when it was read.
        now: Instant,
    },
    /// The answer to [`TimeCommand::Sleep`], once its time arrived.
    Elapsed {
        /// The adapter's clock when the timer fired.
        now: Instant,
        /// The `reply` the Command carried.
        reply: Reply<TimerRequested>,
    },
    /// The answer to [`TimeCommand::Settle`], once every due timer has been
    /// reported as [`TimeOutcome::Elapsed`] and the rest dropped.
    Settled,
}

ganzir_macros::fact!(TimeIs);
ganzir_macros::request!(TimerRequested => TimerFired);
ganzir_macros::outcome!(TimeOutcome);
ganzir_macros::uses!(
    /// Every message enum the time plugin can join: one that lists
    /// [`TimeIs`], [`TimerRequested`], [`TimerFired`] and [`TimeOutcome`].
    pub trait TimeMessages: TimeIs, TimerRequested, TimerFired, TimeOutcome
);

/// Pairs the time logic with `adapter` for [`AppBuilder::add_plugin`](ganzir::AppBuilder::add_plugin).
///
/// # Examples
///
/// See the [crate example](crate#examples) for composing and running the plugin.
pub fn plugin<A: AdapterFor<TimeLogic>>(adapter: A) -> (TimeLogic, A) {
    (TimeLogic::default(), adapter)
}

/// The time plugin's logic. Build the plugin with [`plugin`].
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct TimeLogic {
    /// The Hold on Starting until the clock is read, while it is placed.
    reading: Option<HoldKey>,
    /// Every timer asked for and not yet answered, except those being
    /// settled. Each is answered through its table, so a timer is answered
    /// at most once, and an id is in at most one table.
    timers: OpenRequests<TimerRequested>,
    /// The timers being settled, from Stopping until the adapter has
    /// settled; `None` before Stopping, after `Settled`, and when Stopping
    /// found nothing to settle.
    settling: Option<Settling>,
}

/// The timers open when Stopping was delivered, while the adapter settles
/// them.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Settling {
    /// The Hold on Stopping until the adapter has settled, while it is
    /// placed.
    hold: Option<HoldKey>,
    /// The timers open when Stopping arrived and not yet answered.
    timers: OpenRequests<TimerRequested>,
}

impl LogicDefinition for TimeLogic {
    type Command = TimeCommand;
    type Outcome = TimeOutcome;
    fn name() -> Cow<'static, str> {
        "time".into()
    }
    /// Timers commute, so any order that keeps happens-before is fine.
    const ORDERING: OrderingLevel = OrderingLevel::Causal;
}

impl<M: TimeMessages> Logic<M> for TimeLogic {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(Self::on_starting)
            .on(Self::on_timer)
            .on(Self::on_outcome)
            .on(Self::on_stopping);
    }
}

impl TimeLogic {
    /// Setup needs IO: hold Starting until the adapter reports the time.
    #[allow(
        clippy::trivially_copy_pass_by_ref,
        reason = "Fact and Outcome handlers take &mut self and borrow the Message"
    )]
    fn on_starting<M: TimeMessages>(&mut self, _: &Starting, out: &mut Out<M, Self>) {
        self.reading = out.hold("read clock");
        out.command(TimeCommand::ReadClock);
    }

    fn on_timer<M: TimeMessages>(
        &mut self,
        t: &TimerRequested,
        reply: Reply<TimerRequested>,
        out: &mut Out<M, Self>,
    ) {
        // Served during Stopping too: cleanup under a Hold may need a timer.
        self.timers.insert(reply, ());
        out.command(TimeCommand::Sleep {
            when: t.when,
            reply,
        });
    }

    fn on_outcome<M: TimeMessages>(&mut self, o: &TimeOutcome, out: &mut Out<M, Self>) {
        match *o {
            TimeOutcome::ClockRead { now } => {
                out.send(TimeIs { now });
                if let Some(key) = self.reading.take() {
                    out.release(key);
                }
            }
            // Through the table: a timer already stopped on Stopping is in
            // neither, so its late firing answers nobody.
            TimeOutcome::Elapsed { now, reply } => {
                if let Some(timers) = self.open_mut(reply.id()) {
                    let _ = timers.respond(out, reply.id(), TimerFired { now });
                }
            }
            // Every due timer has fired, so each one being settled and still
            // open is in the future: stop it, oldest first.
            TimeOutcome::Settled => {
                if let Some(mut settling) = self.settling.take() {
                    settling.timers.stopped_all(out);
                    if let Some(key) = settling.hold {
                        out.release(key);
                    }
                }
            }
        }
    }

    /// Settle every timer open now: move it to its own table, hold Stopping,
    /// and ask the adapter which are due. The kernel delivers Stopping once,
    /// so a timer requested after this is never settled.
    #[allow(
        clippy::trivially_copy_pass_by_ref,
        reason = "Fact and Outcome handlers take &mut self and borrow the Message"
    )]
    fn on_stopping<M: TimeMessages>(&mut self, _: &Stopping, out: &mut Out<M, Self>) {
        if self.timers.is_empty() {
            return;
        }
        self.settling = Some(Settling {
            hold: out.hold("settle timers"),
            timers: core::mem::take(&mut self.timers),
        });
        out.command(TimeCommand::Settle);
    }

    /// The table that holds the open timer `id`, or `None` if it is not
    /// open.
    fn open_mut(
        &mut self,
        id: RequestId<TimerRequested>,
    ) -> Option<&mut OpenRequests<TimerRequested>> {
        match &mut self.settling {
            Some(s) if s.timers.contains(id) => Some(&mut s.timers),
            _ => self.timers.contains(id).then_some(&mut self.timers),
        }
    }
}

/// Unit tests: one handler at a time, through the wiring, with no application,
/// runtime or adapter.
#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic, reason = "tests")]
mod tests {
    use alloc::vec::Vec;

    use ganzir::Canceled;
    use ganzir_test::{Seed, deliver};

    use super::*;

    ganzir_macros::messages! {
        enum Msg { TimeIs(TimeIs), TimerRequested(TimerRequested), TimerFired(TimerFired), TimeOutcome(TimeOutcome) }
    }

    #[test]
    fn starting_holds_until_the_clock_is_read() {
        let mut time = TimeLogic::default();
        let out = deliver(&mut time, Msg::Starting(Starting)).expect("wired");
        assert_eq!(out.commands(), [TimeCommand::ReadClock]);
        let placed: Vec<_> = out.placed().collect();
        let [(key, "read clock")] = *placed else {
            panic!("{placed:?}")
        };
        assert_eq!(time.reading, Some(key));

        let out = deliver(
            &mut time,
            Msg::TimeOutcome(TimeOutcome::ClockRead { now: Instant(4) }),
        )
        .expect("wired");
        assert_eq!(
            out.sent().collect::<Vec<_>>(),
            [&Msg::TimeIs(TimeIs { now: Instant(4) })]
        );
        assert_eq!(out.released().collect::<Vec<_>>(), [key]);
        assert_eq!(time.reading, None);
    }

    #[test]
    fn a_second_clock_reading_releases_nothing() {
        let mut time = TimeLogic::default();
        deliver(&mut time, Msg::Starting(Starting)).expect("wired");
        let read = Msg::TimeOutcome(TimeOutcome::ClockRead { now: Instant(4) });
        deliver(&mut time, read.clone()).expect("wired");
        let out = deliver(&mut time, read).expect("wired");
        assert_eq!(out.released().count(), 0);
    }

    #[test]
    fn a_timer_is_answered_when_the_adapter_reports_it_elapsed() {
        for when in [When::At(Instant(9)), When::After(5)] {
            let mut time = TimeLogic::default();
            let out =
                deliver(&mut time, Msg::TimerRequested(TimerRequested { when })).expect("wired");
            let [TimeCommand::Sleep { when: w, reply }] = *out.commands() else {
                panic!("{:?}", out.commands())
            };
            assert_eq!(w, when);
            let out = deliver(
                &mut time,
                Msg::TimeOutcome(TimeOutcome::Elapsed {
                    now: Instant(9),
                    reply,
                }),
            )
            .expect("wired");
            assert_eq!(
                out.sent().collect::<Vec<_>>(),
                [&Msg::TimerFired(TimerFired { now: Instant(9) })]
            );
        }
    }

    /// Asks `time` for a timer and returns the `reply` its `Sleep` carries.
    fn sleep(seed: &mut Seed<Msg>, time: &mut TimeLogic, when: When) -> Reply<TimerRequested> {
        let out = seed
            .deliver(time, Msg::TimerRequested(TimerRequested { when }))
            .expect("wired");
        let [TimeCommand::Sleep { reply, .. }] = *out.commands() else {
            panic!("{:?}", out.commands())
        };
        reply
    }

    fn elapsed(now: u64, reply: Reply<TimerRequested>) -> Msg {
        Msg::TimeOutcome(TimeOutcome::Elapsed {
            now: Instant(now),
            reply,
        })
    }

    #[test]
    fn stopping_settles_open_timers_firing_the_due_and_stopping_the_rest() {
        let mut seed = Seed::<Msg>::new();
        let mut time = TimeLogic::default();
        let fired = sleep(&mut seed, &mut time, When::After(5));
        let due = sleep(&mut seed, &mut time, When::After(0));
        let first = sleep(&mut seed, &mut time, When::After(60_000));
        let second = sleep(&mut seed, &mut time, When::At(Instant(90_000)));

        // A timer that fires before Stopping is answered as before.
        let out = deliver(&mut time, elapsed(5, fired)).expect("wired");
        assert_eq!(
            out.sent().collect::<Vec<_>>(),
            [&Msg::TimerFired(TimerFired { now: Instant(5) })]
        );

        // Stopping stops nothing yet: it holds Stopping and asks the
        // adapter to settle.
        let out = deliver(&mut time, Msg::Stopping(Stopping)).expect("wired");
        assert_eq!(out.commands(), [TimeCommand::Settle]);
        let placed: Vec<_> = out.placed().collect();
        let [(key, "settle timers")] = *placed else {
            panic!("{placed:?}")
        };
        assert_eq!(time.settling.as_ref().and_then(|s| s.hold), Some(key));
        assert_eq!(out.stops::<TimerRequested>().count(), 0);
        assert_eq!(out.sent().count(), 0);

        // The adapter reports the due one, which is answered as usual.
        let out = deliver(&mut time, elapsed(7, due)).expect("wired");
        assert_eq!(
            out.sent().collect::<Vec<_>>(),
            [&Msg::TimerFired(TimerFired { now: Instant(7) })]
        );

        // A timer requested while settling is not settled.
        let late = sleep(&mut seed, &mut time, When::After(250));

        // Settled: the two still in the future end, oldest first, and the
        // Hold is released.
        let out = deliver(&mut time, Msg::TimeOutcome(TimeOutcome::Settled)).expect("wired");
        assert_eq!(
            out.stops::<TimerRequested>().collect::<Vec<_>>(),
            [(first, Canceled::Stopped), (second, Canceled::Stopped)]
        );
        assert_eq!(out.released().collect::<Vec<_>>(), [key]);
        assert!(time.settling.is_none());
        assert_eq!(out.sent().count(), 0);
        assert!(out.commands().is_empty());
        assert!(time.timers.contains(late.id()));
        assert_eq!(time.timers.len(), 1);

        // The adapter fires a settled one anyway: the plugin no longer has
        // it, so it answers nothing, and the driver never sees
        // `AnsweredTwice`.
        for reply in [first, second, fired, due] {
            let out = deliver(&mut time, elapsed(60_000, reply)).expect("wired");
            assert_eq!(out.sent().count(), 0);
            assert_eq!(out.stops::<TimerRequested>().count(), 0);
        }
    }

    #[test]
    fn a_timer_requested_while_settling_can_fire_before_settled() {
        let mut seed = Seed::<Msg>::new();
        let mut time = TimeLogic::default();
        let original = sleep(&mut seed, &mut time, When::After(60_000));
        let out = seed
            .deliver(&mut time, Msg::Stopping(Stopping))
            .expect("wired");
        assert_eq!(out.commands(), [TimeCommand::Settle]);
        let placed: Vec<_> = out.placed().collect();
        let [(key, "settle timers")] = *placed else {
            panic!("{placed:?}")
        };

        // A timer requested while settling fires before `Settled`, and is
        // answered as usual.
        let late = sleep(&mut seed, &mut time, When::After(0));
        let out = seed.deliver(&mut time, elapsed(3, late)).expect("wired");
        assert_eq!(
            out.sent().collect::<Vec<_>>(),
            [&Msg::TimerFired(TimerFired { now: Instant(3) })]
        );
        assert_eq!(out.stops::<TimerRequested>().count(), 0);

        // `Settled` stops only the original.
        let out = seed
            .deliver(&mut time, Msg::TimeOutcome(TimeOutcome::Settled))
            .expect("wired");
        assert_eq!(
            out.stops::<TimerRequested>().collect::<Vec<_>>(),
            [(original, Canceled::Stopped)]
        );
        assert_eq!(out.released().collect::<Vec<_>>(), [key]);
        assert_eq!(out.sent().count(), 0);
        assert!(time.timers.is_empty());
    }

    #[test]
    fn settled_without_a_settle_changes_nothing() {
        let mut seed = Seed::<Msg>::new();
        let mut time = TimeLogic::default();
        let open = sleep(&mut seed, &mut time, When::After(60_000));
        let before = time.clone();
        let out = seed
            .deliver(&mut time, Msg::TimeOutcome(TimeOutcome::Settled))
            .expect("wired");
        assert_eq!(out.stops::<TimerRequested>().count(), 0);
        assert_eq!(out.released().count(), 0);
        assert_eq!(out.sent().count(), 0);
        assert!(out.commands().is_empty());
        assert_eq!(time, before);

        // The timer is still open, and fires as usual.
        let out = seed.deliver(&mut time, elapsed(9, open)).expect("wired");
        assert_eq!(
            out.sent().collect::<Vec<_>>(),
            [&Msg::TimerFired(TimerFired { now: Instant(9) })]
        );
    }

    #[test]
    fn with_no_timer_open_stopping_settles_nothing() {
        let mut time = TimeLogic::default();
        let out = deliver(&mut time, Msg::Stopping(Stopping)).expect("wired");
        assert!(out.commands().is_empty());
        assert_eq!(out.placed().count(), 0);
        assert!(time.settling.is_none());
    }

    #[test]
    fn a_timer_requested_after_stopping_is_served() {
        let mut time = TimeLogic::default();
        deliver(&mut time, Msg::Stopping(Stopping)).expect("wired");
        let out = deliver(
            &mut time,
            Msg::TimerRequested(TimerRequested {
                when: When::After(5),
            }),
        )
        .expect("wired");
        let [TimeCommand::Sleep { when, reply }] = *out.commands() else {
            panic!("{:?}", out.commands())
        };
        assert_eq!(when, When::After(5));
        assert_eq!(out.stops::<TimerRequested>().count(), 0);
        assert_eq!(out.sent().count(), 0);
        assert!(!time.timers.is_empty());

        // It fires during Stopping and is answered as usual.
        let out = deliver(
            &mut time,
            Msg::TimeOutcome(TimeOutcome::Elapsed {
                now: Instant(5),
                reply,
            }),
        )
        .expect("wired");
        assert_eq!(
            out.sent().collect::<Vec<_>>(),
            [&Msg::TimerFired(TimerFired { now: Instant(5) })]
        );
        assert!(time.timers.is_empty());
    }
}
