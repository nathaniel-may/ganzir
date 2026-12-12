//! A suspend-like example, written twice: a coordinator asks every
//! participant to quiet down, each answers with a hold (with a label) or no
//! hold, a holder later releases, and the coordinator announces `Suspended`
//! once nothing is held.
//!
//! - [`Confirmed`] broadcasts with `Out::send_then` and waits for the
//!   confirmation, then only for the holds it heard about.
//! - [`Counting`] needs no kernel change: it is built with the number of
//!   participants, checks that number against the roster at Preflight, and
//!   counts answers.
//!
//! Both use the same participants, so the tests compare the coordinators
//! alone. A participant's hold is part of this example's protocol, not a
//! kernel Hold: kernel Holds exist only while Starting and Stopping.
// design-basis:one-queue, design-basis:plugin-preflight
#![allow(dead_code, reason = "each test file uses its own subset")]

use alloc::borrow::Cow;
use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;
use core::convert::Infallible;

use ganzir::{Adapter, Logic, LogicDefinition, Out, PluginId, Roster, Started, Wiring};
use ganzir_ecosystem_sim::{Sim, SimCx, VirtualTime};

// ---------------------------------------------------------------- protocol

/// Fact, from the coordinator: quiet down and say whether you hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuietDown;
/// Fact, a participant's answer: it holds the suspend until it sends
/// [`Released`] with the same label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub label: &'static str,
}
/// Fact, a participant's answer: it has nothing to finish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotHeld;
/// Fact, from a holder: its work is done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Released {
    pub label: &'static str,
}
/// Fact, from the coordinator: nothing holds the application any more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suspended;
/// Fact: the [`Confirmed`] coordinator's own confirmation of `QuietDown`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuietConfirmed;
ganzir_macros::fact!(
    QuietDown,
    Held,
    NotHeld,
    Released,
    Suspended,
    QuietConfirmed
);

/// What a participant asks its adapter to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Chore {
    /// Finish the current work after `ms`.
    Finish { ms: u64 },
    /// Report new work arriving at `at`.
    ArriveAt { at: u64 },
}
/// What a participant's adapter reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChoreDone {
    Finished,
    Arrived,
}
ganzir_macros::outcome!(ChoreDone);

ganzir_macros::uses!(pub trait SuspendMessages:
    QuietDown, Held, NotHeld, Released, Suspended, QuietConfirmed, ChoreDone);

ganzir_macros::messages! {
    pub enum Msg {
        QuietDown(QuietDown),
        Held(Held),
        NotHeld(NotHeld),
        Released(Released),
        Suspended(Suspended),
        QuietConfirmed(QuietConfirmed),
        ChoreDone(ChoreDone),
    }
}

/// The holds a coordinator has heard of and not yet seen released, as a
/// count per label: two participants may use the same label.
#[derive(Debug, Default)]
pub struct OpenHolds(BTreeMap<&'static str, u32>);
impl OpenHolds {
    fn held(&mut self, label: &'static str) {
        *self.0.entry(label).or_default() += 1;
    }
    fn released(&mut self, label: &'static str) {
        if let Some(n) = self.0.get_mut(label) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                self.0.remove(label);
            }
        }
    }
    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

// ------------------------------------------------- with the confirmation

/// Asks with `send_then`. Once the confirmation arrives, every participant
/// has handled `QuietDown` and every hold placed in answer has arrived, so
/// only the open holds are left to wait for.
#[derive(Debug, Default)]
pub struct Confirmed {
    confirmed: bool,
    holds: OpenHolds,
    done: bool,
}
impl LogicDefinition for Confirmed {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> Cow<'static, str> {
        "suspend-confirmed".into()
    }
}
impl<M: SuspendMessages> Logic<M> for Confirmed {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(Self::on_started)
            .on(Self::on_confirmed)
            .on(Self::on_held)
            .on(Self::on_released)
            .confirmation::<QuietConfirmed>();
    }
}
impl Confirmed {
    fn on_started<M: SuspendMessages>(&mut self, _: &Started, out: &mut Out<M, Self>) {
        out.send_then(QuietDown, QuietConfirmed);
    }
    fn on_confirmed<M: SuspendMessages>(&mut self, _: &QuietConfirmed, out: &mut Out<M, Self>) {
        self.confirmed = true;
        self.finish(out);
    }
    fn on_held<M: SuspendMessages>(&mut self, h: &Held, _: &mut Out<M, Self>) {
        self.holds.held(h.label);
    }
    fn on_released<M: SuspendMessages>(&mut self, r: &Released, out: &mut Out<M, Self>) {
        self.holds.released(r.label);
        self.finish(out);
    }
    fn finish<M: SuspendMessages>(&mut self, out: &mut Out<M, Self>) {
        if self.confirmed && self.holds.is_empty() && !self.done {
            self.done = true;
            out.send(Suspended);
        }
    }
}

// ------------------------------------------------- without Ganzir changes

/// Counts answers. Built with the number of participants, which its
/// Preflight check compares with the plugins that handle `QuietDown`.
#[derive(Debug)]
pub struct Counting {
    participants: usize,
    answers: usize,
    holds: OpenHolds,
    done: bool,
}
impl Counting {
    pub fn new(participants: usize) -> Self {
        Self {
            participants,
            answers: 0,
            holds: OpenHolds::default(),
            done: false,
        }
    }
}
impl LogicDefinition for Counting {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> Cow<'static, str> {
        "suspend-counting".into()
    }
    fn check(&self, id: PluginId, roster: &Roster) -> Vec<String> {
        let found = roster
            .labels()
            .filter(|l| l.id != id && roster.handles::<QuietDown>(l.id))
            .count();
        if found == self.participants {
            return Vec::new();
        }
        alloc::vec![alloc::format!(
            "built for {} participant(s) but {found} plugin(s) handle `QuietDown`; build it with `Counting::new({found})`",
            self.participants
        )]
    }
}
impl<M: SuspendMessages> Logic<M> for Counting {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(Self::on_started)
            .on(Self::on_held)
            .on(Self::on_not_held)
            .on(Self::on_released);
    }
}
impl Counting {
    fn on_started<M: SuspendMessages>(&mut self, _: &Started, out: &mut Out<M, Self>) {
        out.send(QuietDown);
    }
    fn on_held<M: SuspendMessages>(&mut self, h: &Held, out: &mut Out<M, Self>) {
        self.answers += 1;
        self.holds.held(h.label);
        self.finish(out);
    }
    fn on_not_held<M: SuspendMessages>(&mut self, _: &NotHeld, out: &mut Out<M, Self>) {
        self.answers += 1;
        self.finish(out);
    }
    fn on_released<M: SuspendMessages>(&mut self, r: &Released, out: &mut Out<M, Self>) {
        self.holds.released(r.label);
        self.finish(out);
    }
    fn finish<M: SuspendMessages>(&mut self, out: &mut Out<M, Self>) {
        if self.answers >= self.participants && self.holds.is_empty() && !self.done {
            self.done = true;
            out.send(Suspended);
        }
    }
}

// ------------------------------------------------------------ participants

/// How a participant answers `QuietDown`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answers {
    /// Holds for `ms`, then releases.
    Work { ms: u64 },
    /// Answers no hold.
    Idle,
    /// A bug: answers no hold twice.
    Twice,
    /// A bug: answers `Held` twice for one piece of work, and releases once.
    HeldTwice { ms: u64 },
    /// A bug: handles `QuietDown` and answers nothing.
    Never,
    /// Answers no hold, then gets work at `at` and holds for `ms` from then.
    JoinsAt { at: u64, ms: u64 },
}

/// One participant, labelled by the application.
#[derive(Debug)]
pub struct Participant {
    pub label: &'static str,
    pub answers: Answers,
    holding: bool,
}
impl Participant {
    pub fn new(label: &'static str, answers: Answers) -> Self {
        Self {
            label,
            answers,
            holding: false,
        }
    }
}
impl LogicDefinition for Participant {
    type Command = Chore;
    type Outcome = ChoreDone;
    fn name() -> Cow<'static, str> {
        "participant".into()
    }
}
impl<M: SuspendMessages> Logic<M> for Participant {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(Self::on_quiet).on(Self::on_chore);
    }
}
impl Participant {
    fn on_quiet<M: SuspendMessages>(&mut self, _: &QuietDown, out: &mut Out<M, Self>) {
        match self.answers {
            Answers::Work { ms } => {
                self.holding = true;
                out.send(Held { label: self.label });
                out.command(Chore::Finish { ms });
            }
            Answers::Idle => out.send(NotHeld),
            Answers::Twice => {
                out.send(NotHeld);
                out.send(NotHeld);
            }
            Answers::HeldTwice { ms } => {
                self.holding = true;
                out.send(Held { label: self.label });
                out.send(Held { label: self.label });
                out.command(Chore::Finish { ms });
            }
            Answers::Never => {}
            Answers::JoinsAt { at, .. } => {
                out.send(NotHeld);
                out.command(Chore::ArriveAt { at });
            }
        }
    }
    fn on_chore<M: SuspendMessages>(&mut self, done: &ChoreDone, out: &mut Out<M, Self>) {
        match (done, self.answers) {
            (ChoreDone::Arrived, Answers::JoinsAt { ms, .. }) => {
                self.holding = true;
                out.send(Held { label: self.label });
                out.command(Chore::Finish { ms });
            }
            (ChoreDone::Finished, _) if self.holding => {
                self.holding = false;
                out.send(Released { label: self.label });
            }
            _ => {}
        }
    }
}

/// A participant's adapter: finishes work and brings new work on a timer.
pub struct Chores;
impl Adapter for Chores {
    type Ecosystem = Sim;
    type Command = Chore;
    type Outcome = ChoreDone;
    fn execute(&mut self, c: Chore, cx: &mut SimCx<ChoreDone>) {
        match c {
            Chore::Finish { ms } => {
                cx.schedule_at(VirtualTime(cx.now().0 + ms), ChoreDone::Finished);
            }
            Chore::ArriveAt { at } => cx.schedule_at(VirtualTime(at), ChoreDone::Arrived),
        }
    }
}
