//! The Lifecycle and the reasons an instance exits.
// design-basis:holds-gate-phases
// Vocabulary the trusted declarations in verification/ name (`--no-cheating`).
#![cfg_attr(verus_only, verus::trusted)]

use alloc::vec::Vec;
use core::fmt;

use crate::roster::PluginLabel;

/// The Fact the kernel enqueues on entering Starting; only the kernel emits it.
///
/// A plugin handles it to begin setup, placing a Hold with
/// [`Out::hold`](crate::Out::hold) if Running must wait for that setup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Starting;
/// The Fact the kernel enqueues on entering Running; only the kernel emits it.
///
/// [`Starting`], `Started` and [`Stopping`] are routed and handled as Facts,
/// but do not implement [`Fact`](crate::Fact), so
/// [`Out::send`](crate::Out::send) rejects them and no plugin can announce a
/// phase change that has not happened:
///
/// ```compile_fail,E0277
/// use core::convert::Infallible;
/// use ganzir::{Logic, LogicDefinition, Out, Started, Starting, Wiring};
/// ganzir_macros::messages! { pub enum Msg {} }
/// pub struct Forger;
/// impl LogicDefinition for Forger {
///     type Command = Infallible;
///     type Outcome = Infallible;
///     fn name() -> std::borrow::Cow<'static, str> {
///         "forger".into()
///     }
/// }
/// impl Logic<Msg> for Forger {
///     fn wire(w: &mut Wiring<Self, Msg>) {
///         w.on(|_: &mut Self, _: &Starting, out: &mut Out<Msg, Self>| out.send(Started));
///     }
/// }
/// ```
// design-basis:holds-gate-phases#startup-gate
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Started;
/// The Fact that asks the instance to stop; any plugin or the runtime may
/// send it, any number of times.
///
/// It cannot be a confirmation: Preflight reports
/// [`PreflightError::KernelConfirmation`](crate::PreflightError::KernelConfirmation)
/// for a logic that declares it with
/// [`Wiring::confirmation`](crate::Wiring::confirmation), because a
/// confirmation reaches only its sender and would not ask the instance to
/// stop.
///
/// Delivered while Running, it moves the instance to Stopping; later ones
/// change nothing.
///
/// Delivered while Starting, it does not interrupt setup. Every
/// plugin that handles it still gets it, so one that can hurry its setup
/// may; the rest can ignore it. Starting keeps its Holds, and once they are
/// all released the instance goes to Stopping instead of Running, so
/// [`Started`] is never delivered. The wait is bounded by Starting's
/// deadline, or, without one, by Stopping's deadline counted from the
/// request. If that bound passes first, the instance exits with
/// [`ExitReason::StartupDeadlineExceeded`] and [`Stopping`] is never
/// delivered.
// design-basis:holds-gate-phases#startup-gate
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct ShutdownRequested;
/// The Fact the kernel enqueues once, on entering Stopping; only the kernel emits it.
///
/// A plugin handles it to stop bringing in outside work and clean up. A
/// Command alone does not wait for its Outcome, so cleanup that must finish
/// needs a Hold ([`Out::hold`](crate::Out::hold)).
///
/// Providers finish work that fits the remaining time and answer with its
/// Response. If the provider stops work instead, it reports
/// [`Out::stopped`](crate::Out::stopped) once the stop is confirmed. Refuse
/// new work for the stopping instance and continue serving Requests that
/// cleanup needs. A Request still open at exit may remain unanswered.
/// Requesters awaiting cleanup place a Hold and release it on either kind
/// of [`Answer`](crate::Answer).
///
/// It only ever follows a Starting whose Holds were all released, even when
/// shutdown was requested during Starting, so a Stopping handler never
/// meets setup cut off part-way. A Starting that runs out of time exits
/// without it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Stopping;

// The one sendable Lifecycle Fact, written out: the kernel uses none of the
// `ganzir-macros` macros.
impl crate::Message for ShutdownRequested {
    const NAME: &'static str = "ShutdownRequested";
    const KIND: crate::Kind = crate::Kind::Fact;
    type Paired = Self;
}
impl crate::Fact for ShutdownRequested {}

// Facts by `Kind`, but not `Fact`: see `Started`.
macro_rules! core_fact {
    ($($t:ident),+) => {$(
        impl crate::Message for $t {
            const NAME: &'static str = stringify!($t);
            const KIND: crate::Kind = crate::Kind::Fact;
            type Paired = Self;
                }
    )+};
}
core_fact!(Starting, Started, Stopping);

/// Where an instance is in its Lifecycle, in order.
///
/// Starting and Stopping are gated: the instance leaves them only once no
/// Hold remains, the queue is empty, and no Command waits for its adapter,
/// or when the phase's deadline passes. Only the driver reads it: a runtime
/// or test that wants the phase follows the Lifecycle Messages its Witness
/// sees.
// design-basis:holds-gate-phases
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    verus_only,
    vstd::prelude::verus_verify,
    derive(vstd::prelude::Structural)
)]
pub(crate) enum Phase {
    /// Composed but not started; nothing is delivered.
    Building,
    /// Plugins set up; [`Starting`] has been enqueued.
    Starting,
    /// The application runs; [`Started`] has been enqueued.
    Running,
    /// Plugins wind down; [`Stopping`] has been enqueued.
    Stopping,
    /// The instance has stopped and delivers nothing more.
    Exited,
}

/// The key the kernel issued for one Hold, returned by
/// [`Out::hold`](crate::Out::hold) and passed back to
/// [`Out::release`](crate::Out::release).
///
/// Keys count up per plugin and are never reused within an instance, so a
/// stale key releases nothing. Only the kernel creates one; like a
/// [`Reply`](crate::Reply), it means nothing outside the instance.
// design-basis:holds-gate-phases
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(verus_only, vstd::prelude::verus_verify)]
pub struct HoldKey(pub(crate) u64);

/// A Hold still placed when its phase's deadline passed.
///
/// `#[non_exhaustive]`: only the kernel builds one, so a later release may add
/// a field.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct OutstandingHold {
    /// The plugin that placed it.
    pub plugin: PluginLabel,
    /// What the Hold waited for, as given to [`Out::hold`](crate::Out::hold).
    pub label: &'static str,
}

/// Why an instance exited, as a runtime returns it.
///
/// `#[non_exhaustive]`: a later release may add a variant, so a `match` on it
/// needs a `_` arm.
///
/// Exit is not a Message: nothing could observe it. Its
/// [`Display`](fmt::Display) sentence carries the fix, so a test can assert
/// `assert_eq!(exit, ExitReason::Clean, "{exit}")`. A deadline exit names
/// each Hold still outstanding by plugin and label. The kernel has no clock, so
/// it does not say how long the deadline was; the runtime, which chose it,
/// adds that when it reports the exit.
///
/// A plugin appears as its [`PluginLabel`], such as
/// `` `#0 time (ganzir_time::Time)` blocked Starting on "read clock" ``.
///
/// # Examples
///
/// ```
/// use ganzir::ExitReason;
/// let exit = ExitReason::StartupDeadlineExceeded {
///     outstanding: vec![],
/// };
/// assert_ne!(exit, ExitReason::Clean, "{exit}");
/// assert_eq!(
///     exit.to_string(),
///     "Starting's deadline passed with no Hold outstanding"
/// );
/// assert_eq!(
///     ExitReason::Halted.to_string(),
///     "halted by the scheduler at a choice point"
/// );
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ExitReason {
    /// Stopping ended with no Hold outstanding, nothing queued and no
    /// Command waiting.
    Clean,
    /// Starting's deadline, or the bound a shutdown request set on
    /// Starting, passed before setup finished. It never reaches Running or
    /// Stopping.
    // design-basis:holds-gate-phases#startup-gate
    StartupDeadlineExceeded {
        /// The Holds still placed, by plugin order then the order they were
        /// placed.
        outstanding: Vec<OutstandingHold>,
    },
    /// Stopping's deadline passed before the instance could exit cleanly.
    ShutdownDeadlineExceeded {
        /// The Holds still placed, by plugin order then the order they were
        /// placed.
        outstanding: Vec<OutstandingHold>,
    },
    /// A plugin did something its wiring does not allow. The instance stops
    /// before anything that handler emitted is delivered or commanded.
    Miswired(Miswired),
    /// An exploring scheduler returned [`Pick::Halt`](crate::Pick::Halt).
    /// The instance stops before that choice has any effect.
    /// [`PluginOrder`](crate::PluginOrder) cannot cause this exit.
    Halted,
}

/// A wiring mistake Preflight cannot see, caught the first time it happens.
///
/// `#[non_exhaustive]`: a later release may add a variant, so a `match` on it
/// needs a `_` arm.
///
/// Each names the plugin and the Message type, so the first `cargo test`
/// that exercises it says what to fix. Plugins are named by
/// [`PluginLabel`], so two plugins with one name are told apart.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Miswired {
    /// It sent a Request `R` but wires no `Answer<'_, R>` handler
    /// ([`Answer`](crate::Answer)), so its answer would reach nobody.
    UnhandledResponse {
        /// The plugin that sent the Request.
        plugin: PluginLabel,
        /// The Request's type name.
        request: &'static str,
        /// The type name of the Response it does not handle.
        response: &'static str,
    },
    /// It answered a Request that had already been answered.
    AnsweredTwice {
        /// The plugin that answered.
        plugin: PluginLabel,
        /// The Request's type name.
        request: &'static str,
    },
    /// It answered a Request that was delivered to another plugin.
    NotItsRequest {
        /// The plugin that answered.
        plugin: PluginLabel,
        /// The Request's type name.
        request: &'static str,
    },
    /// It answered with a [`Reply`](crate::Reply) the driver did not give
    /// for that Request, such as one an [`Outside`](crate::Outside) minted
    /// in a unit test: its id is open, but for a Request of another type or
    /// requester.
    ForeignReply {
        /// The plugin that answered.
        plugin: PluginLabel,
        /// The Request type the Reply claims to answer.
        request: &'static str,
    },
    /// It [canceled](crate::Out::cancel) a Request another plugin sent.
    /// Only the requester may cancel.
    // design-basis:request-lifecycle
    NotItsCancel {
        /// The plugin that canceled.
        plugin: PluginLabel,
        /// The withdrawn Request's type name.
        request: &'static str,
    },
    /// It ended a Request with [`stopped`](crate::Out::stopped) or
    /// [`detached`](crate::Out::detached) where that is not valid:
    /// `stopped` before its cancel handler ran for the Request, outside
    /// Stopping, or `detached` before its cancel handler ran. Outside
    /// Stopping, a provider that gives up on work its requester never
    /// withdrew is reporting a failure, which belongs in the protocol's own
    /// Response.
    // design-basis:request-lifecycle
    NotCanceled {
        /// The plugin that reported it stopped.
        plugin: PluginLabel,
        /// The Request's type name.
        request: &'static str,
    },
    /// Its Holds were not the ones its own outbox issues in this delivery:
    /// a Hold key outside the keys [`Out::hold`](crate::Out::hold) gives out
    /// from its count, a key placed twice, or a count that went back. Only
    /// an `Out` other than the one the handler was given can produce this,
    /// and the driver accepts none of the delivery.
    // design-basis:holds-gate-phases
    HoldKeyNotIssued {
        /// The plugin whose delivery placed the Holds.
        plugin: PluginLabel,
    },
    /// A plugin named a confirmation with
    /// [`Out::send_then`](crate::Out::send_then) that its logic does not
    /// declare with [`Wiring::confirmation`](crate::Wiring::confirmation),
    /// so Preflight could not check that it handles it.
    // design-basis:one-queue
    UndeclaredConfirmation {
        /// The plugin that sent the confirmed Fact.
        plugin: PluginLabel,
        /// The confirmation's Message name.
        confirmation: &'static str,
        /// Whether it is the kernel's own
        /// [`ShutdownRequested`](crate::ShutdownRequested), which can never
        /// be a confirmation, rather than a Fact that merely shares its
        /// name.
        kernel: bool,
    },
    /// A Request reached delivery with no plugin wired to provide it.
    /// Preflight reports a Request that some plugin sends with no provider
    /// ([`PreflightError::MissingRequestHandler`](crate::PreflightError::MissingRequestHandler)),
    /// and the driver stops a plugin that sends a Request without the
    /// [`Answer`](crate::Answer) handler Preflight learns it from, so
    /// an App that passed Preflight never meets this. The driver checks
    /// rather than count the Request as delivered when nobody handled it.
    // design-basis:fact-confirmation
    NoProvider {
        /// The Request's type name.
        request: &'static str,
    },
}

impl fmt::Display for ExitReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Clean => write!(f, "exited cleanly"),
            Self::StartupDeadlineExceeded { outstanding } => deadline(f, "Starting", outstanding),
            Self::ShutdownDeadlineExceeded { outstanding } => deadline(f, "Stopping", outstanding),
            Self::Miswired(m) => write!(f, "miswired: {m}"),
            Self::Halted => f.write_str("halted by the scheduler at a choice point"),
        }
    }
}

/// `Starting's deadline passed: `A` blocked Starting on "x"; `B` ...`
fn deadline(f: &mut fmt::Formatter<'_>, phase: &str, holds: &[OutstandingHold]) -> fmt::Result {
    write!(f, "{phase}'s deadline passed")?;
    if holds.is_empty() {
        return write!(f, " with no Hold outstanding");
    }
    for (i, h) in holds.iter().enumerate() {
        let sep = if i == 0 { ":" } else { ";" };
        write!(f, "{sep} `{}` blocked {phase} on \"{}\"", h.plugin, h.label)?;
    }
    Ok(())
}

impl fmt::Display for Miswired {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnhandledResponse {
                plugin,
                request,
                response,
            } => write!(
                f,
                "`{plugin}` sent Request `{request}` but wires no `Answer<'_, {request}>` handler for its Response `{response}`, which would reach nobody"
            ),
            Self::AnsweredTwice { plugin, request } => {
                write!(
                    f,
                    "`{plugin}` answered a `{request}` that was already answered; a Request has one Response"
                )
            }
            Self::NotItsRequest { plugin, request } => {
                write!(
                    f,
                    "`{plugin}` answered a `{request}` delivered to another plugin; only its handler may answer"
                )
            }
            Self::ForeignReply { plugin, request } => {
                write!(
                    f,
                    "`{plugin}` answered a `{request}` with a Reply it was never given; answer only with the Reply its handler received"
                )
            }
            Self::NotItsCancel { plugin, request } => {
                write!(
                    f,
                    "`{plugin}` canceled a `{request}` another plugin sent; only its requester may cancel it"
                )
            }
            Self::HoldKeyNotIssued { plugin } => {
                write!(
                    f,
                    "`{plugin}` placed a Hold its outbox did not issue in this delivery; place Holds only with `hold` on the `Out` the handler was given"
                )
            }
            Self::NoProvider { request } => write!(
                f,
                "Request `{request}` reached delivery with no provider; Preflight reports a sent Request no plugin handles"
            ),
            Self::UndeclaredConfirmation {
                plugin,
                confirmation,
                kernel: true,
            } => write!(
                f,
                "`{plugin}` named the kernel's `{confirmation}` as a confirmation in `send_then`, which cannot be one; name a Fact of its own, and send `{confirmation}` with `send` from that Fact's handler"
            ),
            Self::UndeclaredConfirmation {
                plugin,
                confirmation,
                kernel: false,
            } => {
                write!(
                    f,
                    "`{plugin}` named confirmation `{confirmation}` in `send_then` but does not declare it; add `w.confirmation::<{confirmation}>()` to its `wire`"
                )
            }
            Self::NotCanceled { plugin, request } => {
                write!(
                    f,
                    "`{plugin}` ended a `{request}` with `stopped` or `detached` before its cancel handler ran for it; `stopped` is valid after the cancel handler has run or during Stopping, `detached` only after the cancel handler has run, and otherwise answer with `respond`"
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PluginId;
    use alloc::string::ToString;

    /// The label of plugin `i`, named `name`, whose logic is `type_path`.
    fn label(i: usize, name: &'static str, type_path: &'static str) -> PluginLabel {
        PluginLabel {
            id: PluginId(i),
            name: name.into(),
            type_path,
        }
    }

    #[test]
    fn a_deadline_names_every_hold_by_plugin_and_label() {
        let exit = ExitReason::ShutdownDeadlineExceeded {
            outstanding: alloc::vec![
                OutstandingHold {
                    plugin: label(0, "flusher", "a::Flusher"),
                    label: "flush",
                },
                OutstandingHold {
                    plugin: label(2, "closer", "b::Closer"),
                    label: "close",
                },
            ],
        };
        assert_eq!(
            exit.to_string(),
            r#"Stopping's deadline passed: `#0 flusher (a::Flusher)` blocked Stopping on "flush"; `#2 closer (b::Closer)` blocked Stopping on "close""#
        );
        let exit = ExitReason::StartupDeadlineExceeded {
            outstanding: alloc::vec![],
        };
        assert_eq!(
            exit.to_string(),
            "Starting's deadline passed with no Hold outstanding"
        );
    }

    #[test]
    fn display_names_the_fix() {
        let exit = ExitReason::Miswired(Miswired::UnhandledResponse {
            plugin: label(1, "deaf", "x::Deaf"),
            request: "TimerRequested",
            response: "TimerFired",
        });
        assert_eq!(
            exit.to_string(),
            "miswired: `#1 deaf (x::Deaf)` sent Request `TimerRequested` but wires no `Answer<'_, TimerRequested>` handler for its Response `TimerFired`, which would reach nobody"
        );
        let exit = ExitReason::Miswired(Miswired::HoldKeyNotIssued {
            plugin: label(2, "forger", "x::Forger"),
        });
        assert_eq!(
            exit.to_string(),
            "miswired: `#2 forger (x::Forger)` placed a Hold its outbox did not issue in this delivery; place Holds only with `hold` on the `Out` the handler was given"
        );
    }
}
