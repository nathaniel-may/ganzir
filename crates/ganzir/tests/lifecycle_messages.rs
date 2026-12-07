//! The evidence behind the kernel verification's assumptions C6 and C7: an enum
//! `ganzir_macros::messages!` generates keeps the kernel's Lifecycle and
//! cancellation Messages distinct. Each one injected is recognized as
//! itself and as none of the others, so the driver never takes the
//! `Started` it delivers on entering Running for a `ShutdownRequested`.
// design-basis:kernel-verification

use ganzir::{
    Cancel, Canceled, Cancellation, Contains, ShutdownRequested, Started, Starting, Stopping,
};

/// Fact: a plugin's own Message, so the enum has more than the kernel's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ping;
ganzir_macros::fact!(Ping);

ganzir_macros::messages! {
    enum Msg { Ping(Ping) }
}

/// Which of the kernel's Messages `m` is recognized as, by name.
fn recognized(m: &Msg) -> Vec<&'static str> {
    let mut names = Vec::new();
    if <Msg as Contains<Starting>>::project(m).is_some() {
        names.push("Starting");
    }
    if <Msg as Contains<Started>>::project(m).is_some() {
        names.push("Started");
    }
    if <Msg as Contains<ShutdownRequested>>::project(m).is_some() {
        names.push("ShutdownRequested");
    }
    if <Msg as Contains<Stopping>>::project(m).is_some() {
        names.push("Stopping");
    }
    if <Msg as Contains<Cancel>>::project(m).is_some() {
        names.push("Cancel");
    }
    if <Msg as Contains<Cancellation>>::project(m).is_some() {
        names.push("Cancellation");
    }
    names
}

#[test]
fn each_lifecycle_message_is_recognized_as_itself_alone() {
    let cases: [(Msg, &str); 6] = [
        (<Msg as Contains<Starting>>::inject(Starting), "Starting"),
        (<Msg as Contains<Started>>::inject(Started), "Started"),
        (
            <Msg as Contains<ShutdownRequested>>::inject(ShutdownRequested),
            "ShutdownRequested",
        ),
        (<Msg as Contains<Stopping>>::inject(Stopping), "Stopping"),
        (
            <Msg as Contains<Cancel>>::inject(Cancel { request: 0 }),
            "Cancel",
        ),
        (
            <Msg as Contains<Cancellation>>::inject(Cancellation {
                request: 0,
                how: Canceled::Stopped,
            }),
            "Cancellation",
        ),
    ];
    for (m, name) in cases {
        assert_eq!(recognized(&m), [name], "{m:?}");
    }
    // A plugin's own Message is none of the kernel's.
    assert!(recognized(&Msg::Ping(Ping)).is_empty());
}

#[test]
fn started_is_never_a_shutdown_request() {
    // C7, the case the driver relies on: what it injects as `Started` on
    // entering Running is not recognized as a `ShutdownRequested`.
    let started = <Msg as Contains<Started>>::inject(Started);
    assert!(<Msg as Contains<ShutdownRequested>>::project(&started).is_none());
    // And injecting is a function of its input (C7's `injected`).
    assert_eq!(started, <Msg as Contains<Started>>::inject(Started));
}
