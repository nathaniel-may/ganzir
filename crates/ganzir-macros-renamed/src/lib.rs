//! An application that names `ganzir-macros` `fm` and the kernel `fk`, and
//! never `ganzir`. Every macro reaches the kernel through
//! `fm`'s hidden re-export, so the enum it declares passes `fk`'s Preflight.
#![no_std]
#![forbid(unsafe_code)]
#![deny(dead_code)]

extern crate alloc;

use fk::{Adapter, Contains, Ecosystem, Logic, LogicDefinition, Out, PluginId, Reply, Wiring};

/// An Ecosystem that never runs anything: Preflight runs nothing either.
pub enum Here {}
impl Ecosystem for Here {
    type Cx<O> = ();
    type Hub<M> = ();
    type Instant = u64;
    type Duration = u64;
    fn after(at: u64, d: u64) -> u64 {
        at.saturating_add(d)
    }
}

impl<M: 'static> fk::Executes<M> for Here {
    fn execute<A: Adapter<Ecosystem = Self>>((): &mut (), _: PluginId, _: &mut A, _: A::Command)
    where
        M: Contains<A::Outcome>,
    {
    }
}

/// Request: ring the bell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ring;
/// Response to [`Ring`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rung;
/// Fact: the bell rang.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rang;
/// The bell adapter's Outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BellOutcome(pub Reply<Ring>);

fm::request!(Ring => Rung);
fm::fact!(Rang);
fm::outcome!(BellOutcome);
fm::uses!(
    /// Every message enum a [`Bell`] can join.
    pub trait BellMessages: Ring, Rung, Rang, BellOutcome
);
fm::messages! {
    /// The application's message enum.
    pub enum Msg { Ring(Ring), Rung(Rung), Rang(Rang), BellOutcome(BellOutcome) }
}

/// Rings its adapter's bell for each [`Ring`], and answers once it has.
pub struct Bell;
impl LogicDefinition for Bell {
    type Command = Reply<Ring>;
    type Outcome = BellOutcome;
    fn name() -> alloc::borrow::Cow<'static, str> {
        "bell".into()
    }
}
impl<M: BellMessages> Logic<M> for Bell {
    fn wire(w: &mut Wiring<Self, M>) {
        w.on(Self::on_ring).on(Self::on_rang);
    }
}
#[allow(
    clippy::unused_self,
    reason = "Handlers take mutable access to their logic"
)]
impl Bell {
    fn on_ring<M: BellMessages>(&mut self, _: &Ring, reply: Reply<Ring>, out: &mut Out<M, Self>) {
        out.command(reply);
    }
    fn on_rang<M: BellMessages>(&mut self, rang: &BellOutcome, out: &mut Out<M, Self>) {
        out.respond(rang.0, Rung);
        out.send(Rang);
    }
}

/// The adapter that rings nothing.
pub struct Silent;
impl Adapter for Silent {
    type Ecosystem = Here;
    type Command = Reply<Ring>;
    type Outcome = BellOutcome;
    fn execute(&mut self, _: Reply<Ring>, (): &mut ()) {}
}

/// The one-plugin application.
pub fn application() -> fk::AppBuilder<Here, Msg, impl fk::Plugins<Here, Msg>> {
    fk::App::builder().add_plugin((Bell, Silent))
}

#[cfg(test)]
mod tests {
    use fk::{Kind, Messages};

    use super::*;

    #[test]
    fn an_application_using_renamed_crates_passes_preflight() {
        assert_eq!(application().build().err(), None);
    }

    #[test]
    fn every_macro_implemented_the_renamed_kernels_traits() {
        assert_eq!(
            Msg::NAMES,
            [
                "Starting",
                "Started",
                "ShutdownRequested",
                "Stopping",
                "Cancel",
                "Cancellation",
                "Ring",
                "Rung",
                "Rang",
                "BellOutcome"
            ]
        );
        assert_eq!(
            Msg::KINDS.get(6..),
            Some(&[Kind::Request, Kind::Response, Kind::Fact, Kind::Outcome][..])
        );
    }
}
