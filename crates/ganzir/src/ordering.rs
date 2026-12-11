//! Ordering levels.
// design-basis:fair-delivery
// Vocabulary the trusted declarations in verification/ name (`--no-cheating`).
#![cfg_attr(verus_only, verus::trusted)]

/// How strongly the driver must order deliveries for a plugin to be
/// correct.
///
/// `#[non_exhaustive]`: a later release may add a level, so a `match` on it
/// needs a `_` arm. How the weaker levels deliver today is not promised.
///
/// Variants are declared weakest to strongest, so `application >= plugin` means
/// the application's level satisfies the plugin. A plugin declares its level in
/// [`LogicDefinition::ORDERING`](crate::LogicDefinition::ORDERING); an application weakens its own
/// with [`AppBuilder::with_ordering`](crate::AppBuilder::with_ordering), and Preflight
/// rejects an application weaker than any of its plugins.
///
/// The driver delivers at strict serializable whatever the level, which
/// satisfies them all: Messages wait in per-sender flows served in turn,
/// keeping each sender's order and real-time order between
/// Messages that never waited together.
// design-basis:admission, design-basis:flows-served-in-turn
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
#[non_exhaustive]
pub enum OrderingLevel {
    /// Only happens-before is preserved, transitively.
    Causal,
    /// One global order seen by every handler, not tied to arrival order.
    Serializable,
    /// One global order, seen identically by every handler, that keeps each
    /// sender's order and puts a Message delivered before another was
    /// enqueued first. The default.
    // design-basis:flows-served-in-turn
    #[default]
    StrictSerializable,
}
