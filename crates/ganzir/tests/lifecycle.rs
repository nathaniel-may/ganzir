//! Every Lifecycle Message can be handled, though a plugin can send none
//! but `ShutdownRequested`. Moved here from `lifecycle.rs`'s unit tests: a
//! unit test would see the macros' expansions target a second copy of the
//! kernel, the one `ganzir-macros` depends on.

extern crate alloc;

use core::convert::Infallible;

use ganzir::{
    Logic, LogicDefinition, Out, Outside, ShutdownRequested, Started, Starting, Stopping, Wiring,
};

ganzir_macros::messages! { enum Msg {} }

/// Wires a handler for every Lifecycle Message, though it can send none
/// but `ShutdownRequested`.
struct Watcher;
impl LogicDefinition for Watcher {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> alloc::borrow::Cow<'static, str> {
        "watcher".into()
    }
}
impl Logic<Msg> for Watcher {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|_: &mut Self, _: &Starting, _: &mut Out<Msg, Self>| {})
            .on(|_: &mut Self, _: &Started, _: &mut Out<Msg, Self>| {})
            .on(|_: &mut Self, _: &ShutdownRequested, _: &mut Out<Msg, Self>| {})
            .on(|_: &mut Self, _: &Stopping, out: &mut Out<Msg, Self>| out.send(ShutdownRequested));
    }
}

#[test]
fn handlers_can_take_every_lifecycle_message() {
    for msg in [
        Msg::Starting(Starting),
        Msg::Started(Started),
        Msg::ShutdownRequested(ShutdownRequested),
        Msg::Stopping(Stopping),
    ] {
        assert!(
            Outside::new()
                .deliver(&mut Watcher, msg, None, false)
                .is_some()
        );
    }
}
