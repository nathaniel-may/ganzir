//! `messages!` edge cases, moved here from the kernel's `message.rs` unit
//! tests along with the macros.

use ganzir::Messages;

ganzir_macros::messages! { enum Empty {} }
#[derive(Debug, Clone, PartialEq, Eq)]
struct Ping;
ganzir_macros::fact!(Ping);
ganzir_macros::messages! { enum Trailing { Ping(Ping), } }

#[test]
fn an_enum_of_only_lifecycle_messages_is_valid() {
    assert_eq!(
        Empty::NAMES,
        [
            "Starting",
            "Started",
            "ShutdownRequested",
            "Stopping",
            "Cancel",
            "Cancellation"
        ]
    );
    assert_eq!(Empty::Stopping(ganzir::Stopping).index(), 3);
}

#[test]
fn a_trailing_comma_is_accepted() {
    assert_eq!(Trailing::NAMES.len(), 7);
}
