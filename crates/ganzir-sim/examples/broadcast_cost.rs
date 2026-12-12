//! Measures what a confirmed broadcast (`Out::send_then`) costs next to a
//! plain one (`Out::send`), under simulation.
//!
//! A sender broadcasts `ROUNDS` times, one after the other: each broadcast
//! goes out when the previous one has been handled. With `send_then` the
//! sender learns that from the confirmation. With `send` it cannot, so the
//! plain run has every handler send a `Done` Fact when it has answered and
//! the sender counts them: one counting design, not necessarily the
//! cheapest (a sender that knows how many Echoes to expect could count
//! those instead). Each of
//! `H` handlers answers each broadcast with `A` Facts.
//!
//! Run it with `cargo run --release -p ganzir-sim --example broadcast_cost`.
//! It prints, per configuration, the Messages delivered per round and the
//! wall time per round for each variant, the fastest of five runs.
#![allow(clippy::print_stdout, reason = "a measurement prints its table")]

extern crate alloc;

use alloc::borrow::Cow;
use core::convert::Infallible;
use std::time::Instant;

use core::any::Any;
use core::fmt::Debug;

use ganzir::{
    App, ChoicePoint, Envelope, Logic, LogicDefinition, Out, PluginId, Start, Started, Wiring,
    Witness,
};
use ganzir_ecosystem_sim::Sim;
use ganzir_run::{RunStart, RunWitness};
use ganzir_sim::{SimConfig, SimExit, run};

const ROUNDS: u32 = 2_000;

/// Fact: the broadcast.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ask;
/// Fact: the sender's confirmation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked;
/// Fact: a handler's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Echo;
/// Fact: a handler is done answering, for the plain variant's count.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Done;
ganzir_macros::fact!(Ask, Asked, Echo, Done);
ganzir_macros::messages! {
    pub enum Msg { Ask(Ask), Asked(Asked), Echo(Echo), Done(Done) }
}

/// Broadcasts `ROUNDS` times, each after the previous one was handled.
struct Sender {
    confirmed: bool,
    handlers: u32,
    done: u32,
    left: u32,
}
impl Sender {
    fn ask(&mut self, out: &mut Out<Msg, Self>) {
        if self.left == 0 {
            return;
        }
        self.left -= 1;
        self.done = 0;
        if self.confirmed {
            out.send_then(Ask, Asked);
        } else {
            out.send(Ask);
        }
    }
    fn on_started(&mut self, _: &Started, out: &mut Out<Msg, Self>) {
        self.ask(out);
    }
    fn on_asked(&mut self, _: &Asked, out: &mut Out<Msg, Self>) {
        self.ask(out);
    }
    fn on_done(&mut self, _: &Done, out: &mut Out<Msg, Self>) {
        self.done += 1;
        if self.done == self.handlers {
            self.ask(out);
        }
    }
}
impl LogicDefinition for Sender {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> Cow<'static, str> {
        "sender".into()
    }
}
impl Logic<Msg> for Sender {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(Self::on_started)
            .on(Self::on_asked)
            .on(Self::on_done)
            .confirmation::<Asked>();
    }
}

/// Answers each `Ask` with `answers` Echoes, and `Done` in the plain run.
struct Handler {
    answers: u32,
    plain: bool,
}
impl LogicDefinition for Handler {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> Cow<'static, str> {
        "handler".into()
    }
}
impl Logic<Msg> for Handler {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|h: &mut Self, _: &Ask, out: &mut Out<Msg, Self>| {
            for _ in 0..h.answers {
                out.send(Echo);
            }
            if h.plain {
                out.send(Done);
            }
        })
        .on(|_: &mut Self, _: &Echo, _: &mut Out<Msg, Self>| {});
    }
}

/// Counts completed rounds: a delivered confirmation, or the last `Done`
/// of a round in the plain run. A run that stops early, including before
/// its final confirmation, is caught.
#[derive(Default)]
struct Rounds {
    handlers: u32,
    dones: u32,
    completed: u32,
}
impl Witness<Msg> for Rounds {
    fn started(&mut self, _: &Start<'_>) {}
    fn delivered(&mut self, env: &Envelope<Msg>) {
        match env.msg {
            Msg::Asked(Asked) => self.completed += 1,
            Msg::Done(Done) => {
                self.dones += 1;
                if self.dones == self.handlers {
                    self.dones = 0;
                    self.completed += 1;
                }
            }
            _ => {}
        }
    }
    fn commanded<C: Debug + Any>(&mut self, _: PluginId, _: &C) {}
    fn chose(&mut self, _: &ChoicePoint<'_>, _: usize) {}
}
impl RunWitness<Msg> for Rounds {
    fn run_started(&mut self, _: &RunStart<'_>) {}
}

macro_rules! measure {
    ($confirmed:expr, $answers:expr; $($h:literal),+) => {{
        let handlers = [$($h),+].len() as u32;
        let build = || {
            let app = App::<Sim, Msg>::builder().add_plugin(Sender {
                confirmed: $confirmed,
                handlers,
                done: 0,
                left: ROUNDS,
            });
            $(let app = app.add_plugin_as($h, Handler { answers: $answers, plain: !$confirmed });)+
            app.build()
        };
        let mut best = u128::MAX;
        for _ in 0..5 {
            let app = build()?;
            let cfg = SimConfig { max_steps: u64::MAX, ..SimConfig::default() };
            let start = Instant::now();
            let mut rounds = Rounds { handlers, ..Rounds::default() };
            let out = run(app, cfg, &mut rounds);
            best = best.min(start.elapsed().as_nanos());
            if out.exit != SimExit::Stalled || rounds.completed != ROUNDS {
                return Err(format!("{} of {ROUNDS} rounds, then: {out}", rounds.completed).into());
            }
        }
        // Per round: the broadcast (one delivery to every handler), H x A
        // echoes, then H `Done`s (plain) or one confirmation (confirmed).
        let per_round = 1 + handlers * $answers + if $confirmed { 1 } else { handlers };
        (handlers, per_round, best / u128::from(ROUNDS))
    }};
}

macro_rules! row {
    ($answers:expr; $($h:literal),+) => {{
        let (h, plain_msgs, plain_ns) = measure!(false, $answers; $($h),+);
        let (_, conf_msgs, conf_ns) = measure!(true, $answers; $($h),+);
        println!(
            "| {h} | {} | {plain_msgs} | {plain_ns} | {conf_msgs} | {conf_ns} | {} |",
            $answers,
            // Tracked at once by the confirmed run: one broadcast entry and
            // at most H x A answer entries.
            1 + h * $answers,
        );
    }};
}

fn main() -> Result<(), Box<dyn core::error::Error>> {
    println!("{ROUNDS} broadcasts, one at a time, on the Sim Ecosystem with its seeded scheduler.");
    println!();
    println!(
        "| handlers | answers each | plain: Messages per round | plain: ns per round | confirmed: Messages per round | confirmed: ns per round | confirmed: entries tracked at most |"
    );
    println!("| --- | --- | --- | --- | --- | --- | --- |");
    row!(0; "h0");
    row!(1; "h0");
    row!(0; "h0", "h1", "h2", "h3");
    row!(1; "h0", "h1", "h2", "h3");
    row!(4; "h0", "h1", "h2", "h3");
    row!(0; "h0", "h1", "h2", "h3", "h4", "h5", "h6", "h7", "h8", "h9", "h10", "h11", "h12", "h13", "h14", "h15");
    row!(1; "h0", "h1", "h2", "h3", "h4", "h5", "h6", "h7", "h8", "h9", "h10", "h11", "h12", "h13", "h14", "h15");
    row!(4; "h0", "h1", "h2", "h3", "h4", "h5", "h6", "h7", "h8", "h9", "h10", "h11", "h12", "h13", "h14", "h15");
    Ok(())
}
