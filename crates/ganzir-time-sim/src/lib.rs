//! Run the time plugin's clock and timers in virtual time.
//!
//! Choose [`SimTime`] for repeatable clock readings and timer firings in
//! simulation. For real clock readings and timers on Tokio, use
//! `ganzir-time-tokio`. [`When::After`] measures a delay from the virtual
//! time at which the adapter runs the Command.
//!
//! # Examples
//!
//! Request a timer from a [`Started`](ganzir::Started) handler and send
//! [`ShutdownRequested`](ganzir::ShutdownRequested) when its answer arrives.
//!
//! ```
//! # use std::{borrow::Cow, convert::Infallible};
//! # use ganzir::LogicDefinition;
//! use ganzir::{Answer, App, ExitReason, Logic, Out, RequestId, ShutdownRequested, Started, Wiring};
//! use ganzir_ecosystem_sim::VirtualTime;
//! use ganzir_run::NoWitness;
//! use ganzir_sim::{SimConfig, SimExit};
//! use ganzir_time::{Instant, TimeIs, TimeOutcome, TimerFired, TimerRequested, When};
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
//! struct Alarm;
//! # impl LogicDefinition for Alarm {
//! #     type Command = Infallible;
//! #     type Outcome = Infallible;
//! #     fn name() -> Cow<'static, str> { "alarm".into() }
//! # }
//!
//! impl Logic<Msg> for Alarm {
//!     fn wire(w: &mut Wiring<Self, Msg>) {
//!         w.on(Self::on_started).on(Self::on_timer);
//!     }
//! }
//!
//! impl Alarm {
//!     fn on_started(&mut self, _: &Started, out: &mut Out<Msg, Self>) {
//!         let _ = out.request(TimerRequested { when: When::At(Instant(250)) });
//!     }
//!
//!     fn on_timer(
//!         &mut self,
//!         answer: Answer<'_, TimerRequested>,
//!         _: RequestId<TimerRequested>,
//!         out: &mut Out<Msg, Self>,
//!     ) {
//!         assert!(matches!(answer, Answer::Response(TimerFired { now: Instant(250) })));
//!         out.send(ShutdownRequested);
//!     }
//! }
//!
//! # fn main() -> Result<(), ganzir::PreflightReport> {
//! let app = App::builder()
//!     .add_plugin(ganzir_time::plugin(SimTime))
//!     .add_plugin(Alarm)
//!     .build()?;
//! let run = ganzir_sim::run(app, SimConfig::default(), &mut NoWitness);
//!
//! assert_eq!(run.now, VirtualTime(250));
//! assert_eq!(run.exit, SimExit::Exited(ExitReason::Clean));
//! # Ok(())
//! # }
//! ```
#![no_std]
#![forbid(unsafe_code)]
#![warn(missing_docs)]

use ganzir::Adapter;
use ganzir_ecosystem_sim::{Sim, SimCx, VirtualTime};
use ganzir_time::{Instant, TimeCommand, TimeOutcome, When};

/// The time plugin's simulation adapter: reads the virtual clock and fires
/// timers on the virtual timeline.
///
/// Inert to construct. A timer whose time has passed fires at once, and its
/// [`TimerFired::now`](ganzir_time::TimerFired::now) says when it fired.
///
/// It keeps no state. Each timer's `Elapsed` goes on the virtual timeline at
/// its firing instant when its `Sleep` runs. So [`TimeCommand::Settle`] only
/// submits `Settled` now: a due timer's `Elapsed` is due at or before now and
/// was scheduled earlier, so it leaves first, and a future one's arrives
/// later and answers nobody.
///
/// # Examples
///
/// See the [crate example](crate#examples) for firing a timer in virtual time.
// design-basis:ganzir-time/time-contract
#[derive(Debug, Default, Clone, Copy)]
pub struct SimTime;

impl Adapter for SimTime {
    type Ecosystem = Sim;
    type Command = TimeCommand;
    type Outcome = TimeOutcome;

    fn execute(&mut self, cmd: TimeCommand, cx: &mut SimCx<TimeOutcome>) {
        let now = Instant(cx.now().0);
        match cmd {
            TimeCommand::ReadClock => cx.submit_now(TimeOutcome::ClockRead { now }),
            TimeCommand::Sleep { when, reply } => {
                // A time already passed fires now, and says so.
                let fires = match when {
                    When::At(at) => at.max(now),
                    When::After(ms) => now.plus_ms(ms),
                };
                cx.schedule_at(
                    VirtualTime(fires.0),
                    TimeOutcome::Elapsed { now: fires, reply },
                );
            }
            // Outcomes due at the same time leave in the order they were
            // scheduled, so every due `Elapsed` leaves before this.
            TimeCommand::Settle => cx.submit_now(TimeOutcome::Settled),
        }
    }
}
