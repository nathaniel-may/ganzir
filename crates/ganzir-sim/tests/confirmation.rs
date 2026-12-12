//! A Fact sent with `Out::send_then`, and the confirmation the driver
//! delivers back to its sender once every handler has run and everything
//! they sent while handling it has been delivered. Every sim case runs under
//! many seeds and checks the order the Witness saw.
// design-basis:one-queue, design-basis:flows-served-in-turn, design-basis:order-independence
#![allow(clippy::expect_used, clippy::panic, reason = "tests")]

extern crate alloc;

use alloc::borrow::Cow;
use core::convert::Infallible;

use ganzir::{
    Adapter, Answer, App, AppBuilder, Envelope, ExitReason, HoldKey, Logic, LogicDefinition,
    Miswired, Out, Plugins, PreflightError, Reply, RequestId, Route, ShutdownRequested, Started,
    Stopping, Wiring,
};
use ganzir_ecosystem_sim::{Sim, SimCx, VirtualTime};
use ganzir_sim::{Recorder, Replay, SimConfig, SimExit, run, run_replay};

const SEEDS: u64 = 64;

/// Fact: the one sent with `send_then`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ask;
/// Fact: the sender's confirmation of [`Ask`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked;
/// Fact: a handler's answer to [`Ask`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Echo;
/// Fact: what a listener sends on hearing an [`Echo`], one level further.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heard;
/// Fact: sent by a plugin that also handles `Asked`, if it ever hears one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leaked;
/// Fact: sent with `send_then`, and handled by nobody.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unheard;
ganzir_macros::fact!(Ask, Asked, Echo, Heard, Leaked, Unheard);

/// Request: answered once the provider's adapter has waited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ping;
/// Response to [`Ping`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pong;
ganzir_macros::request!(Ping => Pong);

/// The provider's adapter Outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waited(Reply<Ping>);
ganzir_macros::outcome!(Waited);

/// A plugin's own Fact that happens to share the kernel's name.
pub mod local {
    /// Fact: unrelated to the kernel's `ShutdownRequested`.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct ShutdownRequested;
    ganzir_macros::fact!(ShutdownRequested);
}

ganzir_macros::messages! {
    pub enum Msg {
        LocalShutdown(local::ShutdownRequested),
        Ask(Ask),
        Asked(Asked),
        Echo(Echo),
        Heard(Heard),
        Leaked(Leaked),
        Unheard(Unheard),
        Ping(Ping),
        Pong(Pong),
        Waited(Waited),
    }
}

// ----------------------------------------------------------------- plugins

/// When the sender sends.
#[derive(Clone, Copy)]
enum When {
    Started,
    /// On `Stopping`, under a Hold released by the confirmation.
    Stopping,
}

/// Sends `Ask` (or `Unheard`), naming `Asked` as its confirmation.
struct Asker {
    when: When,
    unheard: bool,
    hold: Option<HoldKey>,
}
impl Asker {
    fn new(when: When) -> Self {
        Self {
            when,
            unheard: false,
            hold: None,
        }
    }
    fn ask(&mut self, out: &mut Out<Msg, Self>) {
        if self.unheard {
            out.send_then(Unheard, Asked);
        } else {
            out.send_then(Ask, Asked);
        }
    }
    fn on_started(&mut self, _: &Started, out: &mut Out<Msg, Self>) {
        if matches!(self.when, When::Started) {
            self.ask(out);
        }
    }
    fn on_stopping(&mut self, _: &Stopping, out: &mut Out<Msg, Self>) {
        if matches!(self.when, When::Stopping) {
            self.hold = out.hold("waiting for the confirmation");
            self.ask(out);
        }
    }
    fn on_asked(&mut self, _: &Asked, out: &mut Out<Msg, Self>) {
        if let Some(key) = self.hold.take() {
            out.release(key);
        }
    }
}
impl LogicDefinition for Asker {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> Cow<'static, str> {
        "asker".into()
    }
}
impl Logic<Msg> for Asker {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(Self::on_started)
            .on(Self::on_stopping)
            .on(Self::on_asked);
        // A logic's wiring cannot read its state, so the undeclared case
        // is its own type below.
        w.confirmation::<Asked>();
    }
}

/// The same sender, without the declaration.
struct Undeclared;
impl LogicDefinition for Undeclared {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> Cow<'static, str> {
        "undeclared".into()
    }
}
impl Logic<Msg> for Undeclared {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Started, out: &mut Out<Msg, Self>| out.send_then(Ask, Asked))
            .on(|_: &mut Self, _: &Asked, _: &mut Out<Msg, Self>| {});
    }
}

/// Declares a confirmation and wires no handler for it.
struct Deaf;
impl LogicDefinition for Deaf {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> Cow<'static, str> {
        "deaf".into()
    }
}
impl Logic<Msg> for Deaf {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.confirmation::<Asked>();
    }
}

/// Answers each `Ask` with `echoes` Echoes, and a `Ping` if `ping`.
struct Echoer {
    echoes: u8,
    ping: bool,
}
impl Echoer {
    fn on_ask(&mut self, _: &Ask, out: &mut Out<Msg, Self>) {
        for _ in 0..self.echoes {
            out.send(Echo);
        }
        if self.ping {
            let _ = out.request(Ping);
        }
    }
    fn on_pong(&mut self, _: Answer<'_, Ping>, _: RequestId<Ping>, _: &mut Out<Msg, Self>) {}
}
impl LogicDefinition for Echoer {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> Cow<'static, str> {
        "echoer".into()
    }
}
impl Logic<Msg> for Echoer {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(Self::on_ask).on(Self::on_pong);
    }
}

/// Hears every `Echo` and sends `Heard`, one level past `Ask`.
struct Listener;
impl LogicDefinition for Listener {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> Cow<'static, str> {
        "listener".into()
    }
}
impl Logic<Msg> for Listener {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Echo, out: &mut Out<Msg, Self>| out.send(Heard))
            .on(|_: &mut Self, _: &Heard, _: &mut Out<Msg, Self>| {});
    }
}

/// Handles `Asked` as an ordinary Fact, and says so if one reaches it.
struct Bystander;
impl LogicDefinition for Bystander {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> Cow<'static, str> {
        "bystander".into()
    }
}
impl Logic<Msg> for Bystander {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Asked, out: &mut Out<Msg, Self>| out.send(Leaked))
            .on(|_: &mut Self, _: &Leaked, _: &mut Out<Msg, Self>| {});
    }
}

/// Answers each `Ping` once its adapter has waited 10 ms.
struct Provider;
impl Provider {
    fn on_ping(&mut self, _: &Ping, reply: Reply<Ping>, out: &mut Out<Msg, Self>) {
        out.command(reply);
    }
    fn on_waited(&mut self, w: &Waited, out: &mut Out<Msg, Self>) {
        out.respond(w.0, Pong);
    }
}
impl LogicDefinition for Provider {
    type Command = Reply<Ping>;
    type Outcome = Waited;
    fn name() -> Cow<'static, str> {
        "provider".into()
    }
}
impl Logic<Msg> for Provider {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(Self::on_ping).on(Self::on_waited);
    }
}
struct Wait;
impl Adapter for Wait {
    type Ecosystem = Sim;
    type Command = Reply<Ping>;
    type Outcome = Waited;
    fn execute(&mut self, reply: Reply<Ping>, cx: &mut SimCx<Waited>) {
        cx.schedule_at(VirtualTime(cx.now().0 + 10), Waited(reply));
    }
}

// ----------------------------------------------------------------- helpers

fn cfg(seed: u64) -> SimConfig {
    SimConfig {
        seed,
        shutdown_at: Some(VirtualTime(1_000)),
        ..SimConfig::default()
    }
}

/// The deliveries a run's Witness saw, in order.
fn delivered(rec: &Recorder<Msg>) -> Vec<Envelope<Msg>> {
    rec.delivered().cloned().collect()
}

/// The position of the one confirmation, its route, and the confirmed Fact's seq.
fn confirmation(log: &[Envelope<Msg>]) -> (usize, Route) {
    let found: Vec<_> = log
        .iter()
        .enumerate()
        .filter(|(_, e)| matches!(e.route, Route::Confirmation { .. }))
        .collect();
    let [(at, env)] = found.as_slice() else {
        panic!("expected exactly one confirmation, got {found:?}");
    };
    assert_eq!(env.msg, Msg::Asked(Asked));
    (*at, env.route)
}

fn position(log: &[Envelope<Msg>], seq: u64) -> usize {
    log.iter()
        .position(|e| e.seq == seq)
        .unwrap_or_else(|| panic!("seq {seq} was never delivered"))
}

fn echoers<P: Plugins<Sim, Msg>>(
    app: AppBuilder<Sim, Msg, P>,
) -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>> {
    app.add_plugin_as(
        "two",
        Echoer {
            echoes: 2,
            ping: false,
        },
    )
    .add_plugin_as(
        "silent",
        Echoer {
            echoes: 0,
            ping: false,
        },
    )
    .add_plugin_as(
        "one",
        Echoer {
            echoes: 1,
            ping: true,
        },
    )
    .add_plugin(Listener)
    .add_plugin((Provider, Wait))
}

// ------------------------------------------------------------------- tests

#[test]
fn the_confirmation_follows_every_handler_and_everything_they_sent() {
    for seed in 0..SEEDS {
        let mut rec = Recorder::new();
        let app = echoers(App::builder().add_plugin(Asker::new(When::Started)))
            .build()
            .expect("preflight");
        let out = run(app, cfg(seed), &mut rec);
        assert_eq!(
            out.exit,
            SimExit::Exited(ExitReason::Clean),
            "seed {seed}: {out}"
        );
        let log = delivered(&rec);
        let (at, route) = confirmation(&log);
        let Route::Confirmation { to, of } = route else {
            unreachable!()
        };
        assert_eq!(to.index(), 0, "seed {seed}: only the sender is confirmed");
        assert_eq!(
            log.get(position(&log, of)).map(|e| &e.msg),
            Some(&Msg::Ask(Ask))
        );
        assert!(position(&log, of) < at, "seed {seed}");
        // Every Message sent while handling `Ask`: three Echoes and
        // one Ping, each delivered before the confirmation.
        let answers: Vec<_> = log.iter().filter(|e| e.cause == Some(of)).collect();
        assert_eq!(answers.len(), 4, "seed {seed}");
        for a in answers {
            assert!(position(&log, a.seq) < at, "seed {seed}: {a:?} after it");
        }
        // The Ping's Pong is not waited for: the provider's adapter is still
        // waiting when the confirmation arrives.
        let pong = log
            .iter()
            .position(|e| e.msg == Msg::Pong(Pong))
            .expect("the Pong");
        assert!(at < pong, "seed {seed}");
    }
}

#[test]
fn only_what_the_handlers_sent_is_waited_for_not_what_it_causes() {
    // `Heard` is sent by the listener while handling an `Echo`, one level
    // past `Ask`. Some seeds deliver the confirmation before a
    // `Heard`; the confirmation never promised otherwise.
    let mut early = 0;
    for seed in 0..SEEDS {
        let mut rec = Recorder::new();
        let app = echoers(App::builder().add_plugin(Asker::new(When::Started)))
            .build()
            .expect("preflight");
        let _ = run(app, cfg(seed), &mut rec);
        let log = delivered(&rec);
        let (at, _) = confirmation(&log);
        let last_heard = log
            .iter()
            .rposition(|e| e.msg == Msg::Heard(Heard))
            .expect("a Heard");
        if at < last_heard {
            early += 1;
        }
    }
    assert!(early > 0, "no seed confirmed before a second-level Message");
}

#[test]
fn a_fact_nobody_handles_is_confirmed_once_it_is_delivered() {
    for seed in 0..SEEDS {
        let mut rec = Recorder::new();
        let app = echoers(App::builder().add_plugin(Asker {
            unheard: true,
            ..Asker::new(When::Started)
        }))
        .build()
        .expect("preflight");
        let out = run(app, cfg(seed), &mut rec);
        assert_eq!(
            out.exit,
            SimExit::Exited(ExitReason::Clean),
            "seed {seed}: {out}"
        );
        let log = delivered(&rec);
        let (at, route) = confirmation(&log);
        let Route::Confirmation { of, .. } = route else {
            unreachable!()
        };
        assert_eq!(
            log.get(position(&log, of)).map(|e| &e.msg),
            Some(&Msg::Unheard(Unheard))
        );
        assert!(position(&log, of) < at);
        // Only the confirmation itself, which that delivery settled, names
        // the confirmed Fact as its cause.
        assert_eq!(
            log.iter().filter(|e| e.cause == Some(of)).count(),
            1,
            "seed {seed}"
        );
    }
}

#[test]
fn the_confirmation_reaches_only_its_sender() {
    for seed in 0..SEEDS {
        let mut rec = Recorder::new();
        let app = echoers(
            App::builder()
                .add_plugin(Bystander)
                .add_plugin(Asker::new(When::Started)),
        )
        .build()
        .expect("preflight");
        let out = run(app, cfg(seed), &mut rec);
        assert_eq!(
            out.exit,
            SimExit::Exited(ExitReason::Clean),
            "seed {seed}: {out}"
        );
        let log = delivered(&rec);
        let (_, route) = confirmation(&log);
        assert!(matches!(route, Route::Confirmation { to, .. } if to.index() == 1));
        assert!(
            log.iter().all(|e| e.msg != Msg::Leaked(Leaked)),
            "seed {seed}: the bystander heard the confirmation"
        );
    }
}

#[test]
fn a_hold_released_by_the_confirmation_drains_stopping() {
    for seed in 0..SEEDS {
        let mut rec = Recorder::new();
        let app = echoers(App::builder().add_plugin(Asker::new(When::Stopping)))
            .build()
            .expect("preflight");
        let out = run(app, cfg(seed), &mut rec);
        assert_eq!(
            out.exit,
            SimExit::Exited(ExitReason::Clean),
            "seed {seed}: {out}"
        );
        let log = delivered(&rec);
        let (at, _) = confirmation(&log);
        let stopping = log
            .iter()
            .position(|e| matches!(e.msg, Msg::Stopping(_)))
            .expect("Stopping");
        assert!(stopping < at, "seed {seed}");
    }
}

#[test]
fn a_recorded_run_with_a_confirmation_replays_exactly() {
    for seed in 0..16 {
        let mut rec = Recorder::new();
        let app = || {
            echoers(App::builder().add_plugin(Asker::new(When::Started)))
                .build()
                .expect("preflight")
        };
        let _ = run(app(), cfg(seed), &mut rec);
        let mut again = Recorder::new();
        let out = run_replay(
            app(),
            &mut Replay::from(rec.runs().expect("a recording").first().expect("a run")),
            &(),
            &mut again,
        );
        assert_eq!(out.exit, SimExit::Exited(ExitReason::Clean), "{out}");
        assert_eq!(again.records, rec.records, "seed {seed}");
    }
}

#[test]
fn a_declared_confirmation_without_a_handler_fails_preflight() {
    let report = App::<Sim, Msg>::builder()
        .add_plugin(Deaf)
        .build()
        .expect_err("preflight");
    assert!(
        matches!(
            report.errors.as_slice(),
            [PreflightError::UnhandledConfirmation { plugin, confirmation: "Asked" }]
                if plugin.name == "deaf"
        ),
        "{report}"
    );
    assert!(
        report
            .to_string()
            .contains("declares confirmation `Asked` but wires no `&Asked` handler"),
        "{report}"
    );
}

#[test]
fn an_undeclared_confirmation_stops_the_instance_the_first_time() {
    let app = echoers(App::builder().add_plugin(Undeclared))
        .build()
        .expect("preflight");
    let mut rec = Recorder::new();
    let out = run(app, cfg(0), &mut rec);
    let SimExit::Exited(ExitReason::Miswired(Miswired::UndeclaredConfirmation {
        plugin,
        confirmation,
        kernel: false,
    })) = out.exit
    else {
        panic!("expected UndeclaredConfirmation, got {out}");
    };
    assert_eq!(plugin.name, "undeclared");
    assert_eq!(confirmation, "Asked");
    assert!(delivered(&rec).iter().all(|e| e.msg != Msg::Ask(Ask)));
}

/// Names the kernel's `ShutdownRequested` as its confirmation.
struct ShutdownAsker;
impl LogicDefinition for ShutdownAsker {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> Cow<'static, str> {
        "shutdown-asker".into()
    }
}
impl Logic<Msg> for ShutdownAsker {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
            out.send_then(Ask, ShutdownRequested);
        })
        .on(|_: &mut Self, _: &ShutdownRequested, _: &mut Out<Msg, Self>| {})
        .confirmation::<ShutdownRequested>();
    }
}

#[test]
fn shutdown_requested_cannot_be_a_confirmation() {
    // As a confirmation it would reach only its sender and never stop the
    // instance, so Preflight refuses it rather than let it stall Running.
    let report = App::<Sim, Msg>::builder()
        .add_plugin(ShutdownAsker)
        .build()
        .expect_err("preflight");
    assert!(
        matches!(
            report.errors.as_slice(),
            [PreflightError::KernelConfirmation { plugin, confirmation: "ShutdownRequested" }]
                if plugin.name == "shutdown-asker"
        ),
        "{report}"
    );
}

/// Names `ShutdownRequested` as its confirmation without declaring it.
struct UndeclaredShutdownAsker;
impl LogicDefinition for UndeclaredShutdownAsker {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> Cow<'static, str> {
        "undeclared-shutdown-asker".into()
    }
}
impl Logic<Msg> for UndeclaredShutdownAsker {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
            out.send_then(Ask, ShutdownRequested);
        })
        .on(|_: &mut Self, _: &ShutdownRequested, _: &mut Out<Msg, Self>| {});
    }
}

#[test]
fn an_undeclared_shutdown_confirmation_points_to_a_fact_of_its_own() {
    let app = App::<Sim, Msg>::builder()
        .add_plugin(UndeclaredShutdownAsker)
        .build()
        .expect("preflight");
    let out = run(app, cfg(0), &mut Recorder::new());
    let SimExit::Exited(ExitReason::Miswired(m)) = out.exit else {
        panic!("expected Miswired, got {out}");
    };
    let text = m.to_string();
    assert!(
        text.contains("cannot be one; name a Fact of its own"),
        "{text}"
    );
    assert!(!text.contains("w.confirmation::<"), "{text}");
}

/// Names its own Fact called `ShutdownRequested`, undeclared.
struct LocalShutdownAsker;
impl LogicDefinition for LocalShutdownAsker {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> Cow<'static, str> {
        "local-shutdown-asker".into()
    }
}
impl Logic<Msg> for LocalShutdownAsker {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
            out.send_then(Ask, local::ShutdownRequested);
        })
        .on(|_: &mut Self, _: &local::ShutdownRequested, _: &mut Out<Msg, Self>| {});
    }
}

#[test]
fn a_fact_that_shares_the_kernels_name_is_told_to_declare_itself() {
    let app = App::<Sim, Msg>::builder()
        .add_plugin(LocalShutdownAsker)
        .build()
        .expect("preflight");
    let out = run(app, cfg(0), &mut Recorder::new());
    let SimExit::Exited(ExitReason::Miswired(m)) = out.exit else {
        panic!("expected Miswired, got {out}");
    };
    assert!(
        matches!(m, Miswired::UndeclaredConfirmation { kernel: false, .. }),
        "{m:?}"
    );
    assert!(
        m.to_string()
            .contains("add `w.confirmation::<ShutdownRequested>()`"),
        "{m}"
    );
}

/// Answers each `Ask` with a `Ping` it cancels at once. The provider wires
/// no cancel handler, so the driver answers `Detached` itself.
struct Withdrawer;
impl LogicDefinition for Withdrawer {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> Cow<'static, str> {
        "withdrawer".into()
    }
}
impl Logic<Msg> for Withdrawer {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Ask, out: &mut Out<Msg, Self>| {
            let id = out.request(Ping);
            out.cancel(id);
        })
        .on(|_: &mut Self, _: Answer<'_, Ping>, _: RequestId<Ping>, _: &mut Out<Msg, Self>| {});
    }
}

#[test]
fn an_automatic_detached_answer_to_a_handlers_cancel_is_waited_for() {
    for seed in 0..SEEDS {
        let mut rec = Recorder::new();
        let app = App::<Sim, Msg>::builder()
            .add_plugin(Asker::new(When::Started))
            .add_plugin(Withdrawer)
            .add_plugin((Provider, Wait))
            .build()
            .expect("preflight");
        let out = run(app, cfg(seed), &mut rec);
        assert_eq!(
            out.exit,
            SimExit::Exited(ExitReason::Clean),
            "seed {seed}: {out}"
        );
        let log = delivered(&rec);
        let (at, _) = confirmation(&log);
        let detached = log
            .iter()
            .position(|e| {
                matches!(e.route, Route::Response { .. }) && matches!(e.msg, Msg::Cancellation(_))
            })
            .expect("the Detached answer");
        assert!(detached < at, "seed {seed}");
    }
}

#[test]
fn audit_shutdown_requested_while_a_confirmed_fact_waits() {
    let app = App::<Sim, Msg>::builder()
        .add_plugin(Asker {
            unheard: true,
            ..Asker::new(When::Started)
        })
        .build()
        .expect("valid app");
    let mut driver = app.into_driver();
    let mut witness = Recorder::new();
    let mut scheduler = ganzir::PluginOrder;
    driver.start(
        &mut witness,
        ganzir::DriverSettings {
            starting_deadline: None,
            stopping_deadline: None,
            quantum: core::num::NonZeroU32::MIN,
        },
    );
    let mut requested = false;
    for _ in 0..32 {
        let r = driver.step(VirtualTime(0), [], &mut witness, &mut scheduler);
        if !requested
            && witness
                .delivered()
                .any(|e| matches!(e.msg, Msg::Started(_)))
        {
            driver.request_shutdown();
            requested = true;
        }
        if matches!(r, ganzir::Progress::Exited(_)) {
            break;
        }
    }
    assert!(requested);
    let log = delivered(&witness);
    let seq = log
        .iter()
        .find(|e| matches!(e.msg, Msg::Unheard(_)))
        .expect("unhandled Fact arrived")
        .seq;
    assert_eq!(
        log.iter()
            .filter(|e| matches!(e.route, Route::Confirmation { of, .. } if of == seq))
            .count(),
        1
    );
}

struct Twice;
impl LogicDefinition for Twice {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> Cow<'static, str> {
        "twice".into()
    }
}
impl Logic<Msg> for Twice {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
            out.send_then(Unheard, Asked);
            out.send_then(Unheard, Asked);
        })
        .on(|_: &mut Self, _: &Asked, _: &mut Out<Msg, Self>| {});
        w.confirmation::<Asked>();
    }
}

#[test]
fn audit_two_identical_sends_have_two_distinct_confirmations() {
    let mut rec = Recorder::new();
    let out = run(
        App::<Sim, Msg>::builder()
            .add_plugin(Twice)
            .build()
            .expect("valid app"),
        cfg(0),
        &mut rec,
    );
    assert_eq!(out.exit, SimExit::Exited(ExitReason::Clean));
    let facts: Vec<_> = rec
        .delivered()
        .filter(|e| matches!(e.msg, Msg::Unheard(_)))
        .map(|e| e.seq)
        .collect();
    let confirmed: Vec<_> = rec
        .delivered()
        .filter_map(|e| match e.route {
            Route::Confirmation { of, .. } => Some(of),
            _ => None,
        })
        .collect();
    assert_eq!(facts.len(), 2);
    assert_ne!(facts.first(), facts.last());
    assert_eq!(confirmed, facts);
}

#[test]
fn audit_each_reported_delivery_has_an_envelope() {
    let app = App::<Sim, Msg>::builder()
        .add_plugin(Asker::new(When::Stopping))
        .build()
        .expect("valid app");
    let mut driver = app.into_driver();
    let mut witness = Recorder::new();
    let mut scheduler = ganzir::PluginOrder;
    driver.start(
        &mut witness,
        ganzir::DriverSettings {
            starting_deadline: None,
            stopping_deadline: None,
            quantum: core::num::NonZeroU32::MIN,
        },
    );
    let mut reported = 0;
    for _ in 0..8 {
        let pre = witness.delivered().count();
        match driver.step(VirtualTime(0), [], &mut witness, &mut scheduler) {
            ganzir::Progress::Delivered { seq } => {
                assert_eq!(witness.delivered().count(), pre + 1);
                assert_eq!(witness.delivered().nth(pre).map(|e| e.seq), Some(seq));
                reported += 1;
            }
            // Starting and Started are delivered before the instance can
            // idle, so the comparison above must have run.
            ganzir::Progress::Idle { .. } => {
                assert!(reported >= 2, "idle after {reported} deliveries");
                return;
            }
            _ => panic!("unexpected exit"),
        }
    }
    panic!("never idle")
}
