//! What `cargo run` prints when an application's `main` passes a failed
//! Preflight on with `?`: one problem per line.
//!
//! The harness is off, so this `main` is a real one. Run as a test, it runs
//! itself again as the application and reads what that printed.
// design-basis:actionable-failures

#![deny(dead_code)]

extern crate alloc;

use alloc::borrow::Cow;
use core::convert::Infallible;
use core::error::Error;
use std::process::Command;

use ganzir::{
    Adapter, App, Contains, Ecosystem, Logic, LogicDefinition, Out, PluginId, Started, Stopping,
    Wiring,
};

/// Set for the run that is the application.
const AS_APPLICATION: &str = "GANZIR_TEST_AS_APPLICATION";

enum Here {}

impl Ecosystem for Here {
    type Cx<O> = ();
    type Hub<M> = ();
    type Instant = u64;
    type Duration = u64;

    fn after(at: u64, duration: u64) -> u64 {
        at.saturating_add(duration)
    }
}

impl<M: 'static> ganzir::Executes<M> for Here {
    fn execute<A: Adapter<Ecosystem = Self>>(_: &mut (), _: PluginId, _: &mut A, _: A::Command)
    where
        M: Contains<A::Outcome>,
    {
    }
}

ganzir_macros::messages! { enum Msg {} }

/// Wires two inputs twice each.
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
        w.on(|_: &mut Self, _: &Started, _: &mut Out<Msg, Self>| {})
            .on(|_: &mut Self, _: &Started, _: &mut Out<Msg, Self>| {})
            .on(|_: &mut Self, _: &Stopping, _: &mut Out<Msg, Self>| {})
            .on(|_: &mut Self, _: &Stopping, _: &mut Out<Msg, Self>| {});
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    if std::env::var_os(AS_APPLICATION).is_some() {
        let _ = App::<Here, Msg>::builder().add_plugin(Twice).build()?;
        return Ok(());
    }
    let out = Command::new(std::env::current_exe()?)
        .env(AS_APPLICATION, "1")
        .output()?;
    assert_eq!(out.status.code(), Some(1));
    let twice = core::any::type_name::<Twice>();
    assert_eq!(
        String::from_utf8(out.stderr)?.trim_end(),
        format!(
            "Error: Preflight found 2 problem(s):\n  \
             - `#0 twice ({twice})` wires two handlers for `Started`\n  \
             - `#0 twice ({twice})` wires two handlers for `Stopping`"
        )
    );
    Ok(())
}
