//! The sim's `Seeded` scheduler varies the order a Fact reaches its handlers
//! and the order the flows deliver in, from its seed and on by default.
// design-basis:order-independence, design-basis:choice-points
#![allow(clippy::expect_used, clippy::panic, reason = "tests")]

extern crate alloc;

use core::convert::Infallible;

use ganzir::{
    App, AppBuilder, Logic, LogicDefinition, Out, Plugins, ShutdownRequested, Started, Wiring,
};
use ganzir_ecosystem_sim::Sim;
use ganzir_sim::{Recorder, SimConfig, SimExit, run};

/// Fact: listener `N` heard `Started`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heard(u8);
ganzir_macros::fact!(Heard);

ganzir_macros::messages! {
    pub enum Msg {
        Heard(Heard),
    }
}

ganzir_macros::uses!(trait Uses: Heard);

/// Says it heard `Started`; listener 0 also asks to shut down, so the run
/// ends.
struct Listener<const N: u8>;
impl<const N: u8> LogicDefinition for Listener<N> {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> alloc::borrow::Cow<'static, str> {
        format!("listener-{N}").into()
    }
}
impl<M: Uses, const N: u8> Logic<M> for Listener<N> {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(Self::on_started);
    }
}
impl<const N: u8> Listener<N> {
    fn on_started<M: Uses>(&mut self, _: &Started, out: &mut Out<M, Self>) {
        out.send(Heard(N));
        if N == 0 {
            out.send(ShutdownRequested);
        }
    }
}

fn application() -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>> {
    App::builder()
        .add_plugin(Listener::<0>)
        .add_plugin(Listener::<1>)
        .add_plugin(Listener::<2>)
        .add_plugin(Listener::<3>)
        .add_plugin(Listener::<4>)
}

/// The order the listeners heard `Started` in under `seed`. Each handler's
/// `Heard` is numbered as its handler returns, so `seq` order is the order
/// they ran in, whatever order the flows then deliver them in.
fn heard(seed: u64) -> Vec<u8> {
    let mut rec = Recorder::new();
    let cfg = SimConfig {
        seed,
        ..SimConfig::default()
    };
    let out = run(application().build().expect("preflight"), cfg, &mut rec);
    assert!(matches!(out.exit, SimExit::Exited(_)), "{out}");
    let mut heard: Vec<_> = rec
        .delivered()
        .filter_map(|e| match &e.msg {
            Msg::Heard(Heard(n)) => Some((e.seq, *n)),
            _ => None,
        })
        .collect();
    heard.sort_unstable();
    heard.into_iter().map(|(_, n)| n).collect()
}

#[test]
fn every_handler_hears_a_fact_once_in_every_order() {
    for seed in 0..64 {
        let mut order = heard(seed);
        order.sort_unstable();
        assert_eq!(order, [0, 1, 2, 3, 4], "seed {seed}");
    }
}

#[test]
fn the_same_seed_gives_the_same_order() {
    for seed in 0..16 {
        assert_eq!(heard(seed), heard(seed), "seed {seed}");
    }
}

#[test]
fn handler_order_is_shuffled_by_default_and_varies_with_the_seed() {
    // Seed 0, the default, explores like any other: not plugin order.
    assert_eq!(SimConfig::default().seed, 0);
    let orders: Vec<_> = (0..64).map(heard).collect();
    assert!(
        orders.iter().any(|o| o.as_slice() != [0, 1, 2, 3, 4]),
        "{orders:?}"
    );
    let mut distinct = orders.clone();
    distinct.sort_unstable();
    distinct.dedup();
    // 120 orders of five handlers; 64 seeds should reach many of them.
    assert!(distinct.len() > 20, "only {} orders", distinct.len());
    // And every listener goes first under some seed.
    for first in 0..5 {
        assert!(
            orders.iter().any(|o| o.first() == Some(&first)),
            "{first} never first"
        );
    }
}

/// The order the listeners' `Heard` Facts were delivered in under `seed`.
/// Each waits alone in its listener's flow, so this is the order those
/// flows' turns came in, whatever order the handlers ran in.
fn turns(seed: u64) -> Vec<u8> {
    let mut rec = Recorder::new();
    let cfg = SimConfig {
        seed,
        ..SimConfig::default()
    };
    let out = run(application().build().expect("preflight"), cfg, &mut rec);
    assert!(matches!(out.exit, SimExit::Exited(_)), "{out}");
    rec.delivered()
        .filter_map(|e| match &e.msg {
            Msg::Heard(Heard(n)) => Some(*n),
            _ => None,
        })
        .collect()
}

#[test]
fn the_turn_order_between_flows_varies_with_the_seed_and_replays_from_it() {
    let orders: Vec<_> = (0..64).map(turns).collect();
    for (seed, order) in (0..).zip(&orders) {
        assert_eq!(*order, turns(seed), "seed {seed} replays exactly");
        let mut sorted = order.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, [0, 1, 2, 3, 4], "seed {seed}: every flow served");
    }
    let mut distinct = orders.clone();
    distinct.sort_unstable();
    distinct.dedup();
    assert!(distinct.len() > 20, "only {} turn orders", distinct.len());
    // Every listener's flow is served first under some seed.
    for first in 0..5 {
        assert!(
            orders.iter().any(|o| o.first() == Some(&first)),
            "{first}'s flow never first"
        );
    }
}
