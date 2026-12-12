//! Preflight reports wiring and composition problems before delivery.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use crate::cancel::{Cancel, Cancellation};
use crate::envelope::PluginId;
use crate::message::{Contains, Kind, Messages};
use crate::ordering::OrderingLevel;
use crate::plugin::Decl;
use crate::roster::PluginLabel;

/// One wiring or composition problem [`AppBuilder::build`](crate::AppBuilder::build) found.
///
/// `#[non_exhaustive]`: a later release may add a variant, so a `match` on it
/// needs a `_` arm.
///
/// Preflight checks that every Request someone sends has exactly one
/// handler, that every adapter-backed plugin handles the Outcome type its
/// [`LogicDefinition`](crate::LogicDefinition) declares and no other, that
/// no plugin wires an input twice, and that the application's ordering level
/// satisfies every plugin. An adapter whose Outcome is not its logic's does
/// not compile ([`AdapterFor`](crate::AdapterFor)), so it never reaches
/// Preflight. Different plugins may share an Outcome type, since the
/// runtime names each Outcome's owner. Mistakes visible only while running are
/// [`Miswired`](crate::Miswired). Plugins can also report composition
/// problems through [`LogicDefinition::check`](crate::LogicDefinition::check).
///
/// Built-in checks accept any plugin name, including duplicates. Plugins can
/// apply their own naming rules through their checks. Plugin wiring errors name their
/// plugins by [`PluginLabel`], whose position tells same-named plugins apart.
/// Built-in wiring diagnostics name Messages by [`Message::NAME`](crate::Message::NAME).
///
/// Its [`Display`](fmt::Display) is one sentence naming the fix:
///
/// ```
/// use std::borrow::Cow;
/// use core::convert::Infallible;
/// use ganzir::{App, LogicDefinition, Logic, Wiring};
/// # use ganzir::{Adapter, Contains, Ecosystem, PluginId};
/// # pub enum AnyEco {}
/// # impl Ecosystem for AnyEco {
/// #     type Cx<O> = ();
/// #     type Hub<M> = ();
/// #     type Instant = u64; type Duration = u64;
/// #     fn after(at: u64, d: u64) -> u64 { at.saturating_add(d) }
/// #     fn execute<A: Adapter<Ecosystem = Self>, M: Contains<A::Outcome> + Send + 'static>(_: &mut (), _: PluginId, _: &mut A, _: A::Command) {}
/// # }
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// pub struct Tick;
/// ganzir_macros::fact!(Tick);
/// ganzir_macros::messages! { pub enum Msg { Tick(Tick) } }
///
/// pub struct Ticker;
/// impl LogicDefinition for Ticker {
///     type Command = Infallible;
///     type Outcome = Infallible;
///     fn name() -> Cow<'static, str> {
///         "ticker".into()
///     }
/// }
/// impl Logic<Msg> for Ticker {
///     fn wire(w: &mut Wiring<Self, Msg>) {
///         w.on(|_: &mut Self, _: &Tick, _: &mut ganzir::Out<Msg, Self>| {})
///             .on(|_: &mut Self, _: &Tick, _: &mut ganzir::Out<Msg, Self>| {});
///     }
/// }
///
/// let report = App::<AnyEco, Msg>::builder()
///     .add_plugin(Ticker)
///     .build()
///     .expect_err("Tick is wired twice");
/// let e = report.errors.first().expect("one error");
/// assert_eq!(
///     e.to_string(),
///     format!(
///         "`#0 ticker ({})` wires two handlers for `Tick`",
///         core::any::type_name::<Ticker>()
///     )
/// );
/// ```
// design-basis:outcomes-re-enter, design-basis:admission
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum PreflightError {
    /// The static variant tables of the application's [`Messages`] enum
    /// disagree with each other, or `PAIRED` pairs a Request with a Response
    /// other than the one its [`Request::Response`](crate::Request::Response)
    /// type names, where a plugin wires an `Answer<'_, R>` handler for it.
    InvalidMessageTable {
        /// Which table lengths or variant pairing need correction.
        reason: String,
    },
    /// A Request is sent but no plugin handles it. A plugin that wires a
    /// handler for a Response is taken to send its Request.
    MissingRequestHandler {
        /// The Request's name.
        request: &'static str,
        /// The plugins that handle its Response, and so send it.
        senders: Vec<PluginLabel>,
    },
    /// More than one plugin handles a Request; it needs exactly one.
    DuplicateRequestHandler {
        /// The Request's name.
        request: &'static str,
        /// Every plugin that handles it.
        handlers: Vec<PluginLabel>,
    },
    /// The application's ordering level is weaker than a plugin requires.
    OrderingTooWeak {
        /// The plugin.
        plugin: PluginLabel,
        /// The plugin's [`LogicDefinition::ORDERING`](crate::LogicDefinition::ORDERING).
        requires: OrderingLevel,
        /// The application's level, set by
        /// [`AppBuilder::with_ordering`](crate::AppBuilder::with_ordering).
        application: OrderingLevel,
    },

    /// Two handlers in one plugin take the same input.
    WiredTwice {
        /// The plugin.
        plugin: PluginLabel,
        /// The input's name.
        message: &'static str,
    },
    /// A Request wired as `&R` without its `Reply<R>`, so it could never be
    /// answered.
    RequestWithoutReply {
        /// The plugin.
        plugin: PluginLabel,
        /// The Request's name.
        request: &'static str,
    },
    /// A plugin's logic declares `outcome` as its
    /// [`LogicDefinition::Outcome`](crate::LogicDefinition::Outcome) and has
    /// an adapter reporting it, but wires no handler for it.
    UnhandledOutcome {
        /// The plugin.
        plugin: PluginLabel,
        /// The Outcome's name.
        outcome: &'static str,
    },
    /// A plugin handles an Outcome type that is not its own
    /// [`LogicDefinition::Outcome`](crate::LogicDefinition::Outcome), or
    /// handles one without an adapter. Only its own adapter's Outcomes ever
    /// reach it.
    NotItsOutcome {
        /// The plugin.
        plugin: PluginLabel,
        /// The Outcome's name.
        outcome: &'static str,
    },
    /// A Response wired as `&T`. A requester takes its Request's one
    /// terminal answer as `Answer<'_, R>, RequestId<R>`
    /// ([`Answer`](crate::Answer)), so it hears a cancellation too and can
    /// tell overlapping Requests apart.
    ResponseWithoutId {
        /// The plugin.
        plugin: PluginLabel,
        /// The Response's name.
        response: &'static str,
    },
    /// A plugin wires a cancel handler for `R`, `fn(&mut self, Reply<R>,
    /// &mut Out<M, Self>)`, but does not handle `R`. Only the plugin doing
    /// the work can stop it.
    // design-basis:request-lifecycle
    CancelWithoutRequest {
        /// The plugin.
        plugin: PluginLabel,
        /// The Request it would cancel.
        request: &'static str,
    },
    /// A plugin wires `&Cancel`, a handler for the kernel's
    /// [`Cancel`](crate::Cancel) Message. The kernel never delivers one to a
    /// plugin as itself, so it would never fire: a provider stops a
    /// canceled `R` in a cancel handler that takes `Reply<R>`.
    // design-basis:request-lifecycle
    CancelHandler {
        /// The plugin.
        plugin: PluginLabel,
    },
    /// A plugin wires `&Cancellation`, a handler for the kernel's
    /// [`Cancellation`](crate::Cancellation) Message. The kernel never
    /// delivers one to a plugin as itself, so it would never fire: a
    /// requester reads it as [`Answer::Canceled`](crate::Answer::Canceled)
    /// in its `Answer<'_, R>` handler.
    // design-basis:request-lifecycle
    CancellationHandler {
        /// The plugin.
        plugin: PluginLabel,
    },
    /// A plugin found a problem with the finished application.
    Rejected {
        /// The plugin that reported the problem.
        plugin: PluginLabel,
        /// What to change, as described by the reporting plugin.
        reason: String,
    },
    /// A logic declares a confirmation with
    /// [`Wiring::confirmation`](crate::Wiring::confirmation) but wires no
    /// handler where it would arrive.
    // design-basis:one-queue
    UnhandledConfirmation {
        /// The plugin that declares it.
        plugin: PluginLabel,
        /// The confirmation's Message name.
        confirmation: &'static str,
    },
    /// A logic declares the kernel's
    /// [`ShutdownRequested`](crate::ShutdownRequested) as a confirmation,
    /// which would reach only that logic and never ask the instance to stop.
    // design-basis:one-queue, design-basis:holds-gate-phases
    KernelConfirmation {
        /// The plugin that declares it.
        plugin: PluginLabel,
        /// The confirmation's Message name.
        confirmation: &'static str,
    },
}

/// Every problem Preflight found, never empty.
///
/// `#[non_exhaustive]`: only the kernel builds one, so a later release may add
/// a field.
///
/// Its [`Display`](fmt::Display) lists one problem per line. Its
/// [`Debug`](fmt::Debug) prints the same list, because that is what `?` in
/// `main` or a test, `unwrap` and `expect` print.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct PreflightReport {
    /// The problems found.
    pub errors: Vec<PreflightError>,
}

/// So an application's `main` can propagate it with `?`.
///
/// ```
/// use core::convert::Infallible;
/// use ganzir::{App, Logic, LogicDefinition, Out, Reply, Wiring};
/// # use ganzir::{Adapter, Contains, Ecosystem, PluginId};
/// # pub enum AnyEco {}
/// # impl Ecosystem for AnyEco {
/// #     type Cx<O> = ();
/// #     type Hub<M> = ();
/// #     type Instant = u64; type Duration = u64;
/// #     fn after(at: u64, d: u64) -> u64 { at.saturating_add(d) }
/// #     fn execute<A: Adapter<Ecosystem = Self>, M: Contains<A::Outcome> + Send + 'static>(_: &mut (), _: PluginId, _: &mut A, _: A::Command) {}
/// # }
///
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// pub struct Ping;
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// pub struct Pong;
/// ganzir_macros::request!(Ping => Pong);
/// ganzir_macros::messages! { pub enum Msg { Ping(Ping), Pong(Pong) } }
///
/// pub struct PongLogic;
/// impl LogicDefinition for PongLogic {
///     type Command = Infallible;
///     type Outcome = Infallible;
///     fn name() -> std::borrow::Cow<'static, str> {
///         "pong-logic".into()
///     }
/// }
/// impl Logic<Msg> for PongLogic {
///     fn wire(w: &mut Wiring<Self, Msg>) {
///         w.on(|_: &mut Self, _: &Ping, reply: Reply<Ping>, out: &mut Out<Msg, Self>| {
///             out.respond(reply, Pong)
///         });
///     }
/// }
///
/// fn main() -> Result<(), Box<dyn core::error::Error>> {
///     let app = App::<AnyEco, Msg>::builder().add_plugin(PongLogic).build()?;
///     // Pass `app` to a runtime here.
/// #   let _ = app;
///     Ok(())
/// }
/// ```
impl core::error::Error for PreflightReport {}

impl fmt::Debug for PreflightReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl fmt::Display for PreflightReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "Preflight found {} problem(s):", self.errors.len())?;
        for e in &self.errors {
            writeln!(f, "  - {e}")?;
        }
        Ok(())
    }
}

impl fmt::Display for PreflightError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use PreflightError::{
            CancelHandler, CancelWithoutRequest, CancellationHandler, DuplicateRequestHandler,
            MissingRequestHandler, NotItsOutcome, OrderingTooWeak, RequestWithoutReply,
            ResponseWithoutId, UnhandledOutcome, WiredTwice,
        };
        match self {
            Self::InvalidMessageTable { reason } => f.write_str(reason),
            Self::Rejected { plugin, reason } => write!(f, "`{plugin}`: {reason}"),
            Self::KernelConfirmation {
                plugin,
                confirmation,
            } => write!(
                f,
                "`{plugin}` declares the kernel's `{confirmation}` as a confirmation, which would reach only it and never stop the instance; name a Fact of its own, and send `{confirmation}` with `send` from its handler"
            ),
            Self::UnhandledConfirmation {
                plugin,
                confirmation,
            } => write!(
                f,
                "`{plugin}` declares confirmation `{confirmation}` but wires no `&{confirmation}` handler; wire one, or the confirmation would reach nobody"
            ),
            MissingRequestHandler { request, senders } => {
                write!(f, "no plugin handles Request `{request}` (sent by ")?;
                list(f, senders)?;
                write!(f, ", which handle its Response)")
            }
            DuplicateRequestHandler { request, handlers } => {
                write!(
                    f,
                    "Request `{request}` has {} handlers, needs exactly one: ",
                    handlers.len()
                )?;
                list(f, handlers)
            }
            OrderingTooWeak {
                plugin,
                requires,
                application,
            } => write!(
                f,
                "`{plugin}` requires {requires:?} but the application runs at {application:?}"
            ),
            WiredTwice { plugin, message } => {
                write!(f, "`{plugin}` wires two handlers for `{message}`")
            }
            RequestWithoutReply { plugin, request } => write!(
                f,
                "`{plugin}` wires Request `{request}` as `&{request}`; take `(&{request}, Reply<{request}>)` to answer it"
            ),
            UnhandledOutcome { plugin, outcome } => write!(
                f,
                "`{plugin}` declares Outcome `{outcome}` but wires no handler for it"
            ),
            NotItsOutcome { plugin, outcome } => write!(
                f,
                "`{plugin}` wires a handler for `{outcome}`, which is not the Outcome it declares"
            ),
            ResponseWithoutId { plugin, response } => write!(
                f,
                "`{plugin}` wires Response `{response}` as `&{response}`; take `(Answer<'_, R>, RequestId<R>)` for its Request `R`, to hear a cancellation too and know which Request it answers"
            ),
            CancelWithoutRequest { plugin, request } => write!(
                f,
                "`{plugin}` wires a cancel handler for `{request}` but does not handle `{request}`; only the plugin doing the work can stop it"
            ),
            CancelHandler { plugin } => write!(
                f,
                "`{plugin}` wires `&Cancel`, which never reaches a plugin; to stop a Request `R` its requester canceled, wire `fn(&mut self, Reply<R>, &mut Out<M, Self>)`"
            ),
            CancellationHandler { plugin } => write!(
                f,
                "`{plugin}` wires `&Cancellation`, which never reaches a plugin; match `Answer::Canceled` in the `Answer<'_, R>` handler for its Request `R` instead"
            ),
        }
    }
}

/// `` `a`, `b` ``: each label in backticks, comma-separated.
fn list(f: &mut fmt::Formatter<'_>, labels: &[PluginLabel]) -> fmt::Result {
    for (i, l) in labels.iter().enumerate() {
        let sep = if i == 0 { "" } else { ", " };
        write!(f, "{sep}`{l}`")?;
    }
    Ok(())
}

/// Routing tables, keyed by message index. Built only by a passing Preflight.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Routes {
    pub(crate) facts: BTreeMap<usize, Vec<PluginId>>,
    pub(crate) requests: BTreeMap<usize, PluginId>,
    /// The Requests whose provider wires a cancel handler.
    pub(crate) cancels: alloc::collections::BTreeSet<usize>,
}

/// Check the table against the pairs the Rust types name.
///
/// Every Request a plugin sends has an `Answer<'_, R>` handler, which
/// records `R`'s and `R::Response`'s indices. A table can pair its entries
/// with each other and still disagree with those types, for example by
/// swapping the Responses of two Requests, so each pair must be the
/// table's own in both directions.
fn check_typed_pairs(
    names: &[&str],
    paired: &[usize],
    pairs: impl Iterator<Item = (usize, usize)>,
    errors: &mut Vec<PreflightError>,
) {
    let name = |i: usize| names.get(i).copied().unwrap_or("<unknown>");
    for (request, response) in pairs.collect::<BTreeSet<_>>() {
        if paired.get(request) != Some(&response) || paired.get(response) != Some(&request) {
            errors.push(PreflightError::InvalidMessageTable {
                reason: alloc::format!(
                    "Messages::PAIRED must pair Request `{}` (index {request}) with its Response type `{}` (index {response}), as Request::Response names it",
                    name(request),
                    name(response)
                ),
            });
        }
    }
}

/// Validate the static tables even for variants that no plugin wires.
fn check_message_table(
    names: &[&str],
    kinds: &[Kind],
    paired: &[usize],
    errors: &mut Vec<PreflightError>,
) {
    if names.len() != kinds.len() || paired.len() != kinds.len() {
        errors.push(PreflightError::InvalidMessageTable {
            reason: alloc::format!(
                "Messages::NAMES, KINDS and PAIRED must have one entry per variant (found {}, {} and {})",
                names.len(), kinds.len(), paired.len()
            ),
        });
        return;
    }
    for (index, ((name, kind), &partner)) in names.iter().zip(kinds).zip(paired).enumerate() {
        let valid = match kind {
            Kind::Request => {
                kinds.get(partner) == Some(&Kind::Response) && paired.get(partner) == Some(&index)
            }
            Kind::Response => {
                kinds.get(partner) == Some(&Kind::Request) && paired.get(partner) == Some(&index)
            }
            Kind::Fact | Kind::Outcome => partner == index,
        };
        if !valid {
            errors.push(PreflightError::InvalidMessageTable {
                reason: alloc::format!(
                    "invalid Messages::PAIRED entry for {kind:?} `{name}` at index {index} (points to {partner}). Requests and Responses must point to each other. Facts and Outcomes must point to themselves"
                ),
            });
        }
    }
}

#[allow(
    clippy::too_many_lines,
    reason = "Keep route construction and its ordered wiring diagnostics in one pass"
)]
pub(crate) fn preflight<M: Messages>(
    decls: &[Decl],
    level: OrderingLevel,
) -> Result<Routes, PreflightReport> {
    use PreflightError::{
        CancelHandler, CancelWithoutRequest, CancellationHandler, DuplicateRequestHandler,
        MissingRequestHandler, NotItsOutcome, OrderingTooWeak, RequestWithoutReply,
        ResponseWithoutId, UnhandledOutcome, WiredTwice,
    };
    let name = |i: usize| M::NAMES.get(i).copied().unwrap_or("<unknown>");
    let kind = |i: usize| M::KINDS.get(i).copied();
    let mut routes = Routes::default();
    let mut handlers: BTreeMap<usize, Vec<(PluginId, PluginLabel)>> = BTreeMap::new();
    let mut senders: BTreeMap<usize, Vec<PluginLabel>> = BTreeMap::new();
    let mut errors = Vec::new();
    check_message_table(M::NAMES, M::KINDS, M::PAIRED, &mut errors);
    check_typed_pairs(
        M::NAMES,
        M::PAIRED,
        decls.iter().flat_map(|d| d.pairs.iter().copied()),
        &mut errors,
    );

    for (i, d) in decls.iter().enumerate() {
        let id = PluginId(i);
        let plugin = || d.label(id);
        let mut seen = Vec::new();
        for &m in d.inputs.iter().chain(&d.requests).chain(&d.responses) {
            if seen.contains(&m) {
                errors.push(WiredTwice {
                    plugin: plugin(),
                    message: name(m),
                });
            }
            seen.push(m);
        }
        // A cancel handler must be the plugin doing the work.
        let mut seen = Vec::new();
        for &r in &d.cancels {
            if seen.contains(&r) {
                errors.push(WiredTwice {
                    plugin: plugin(),
                    message: name(r),
                });
            }
            seen.push(r);
            if d.requests.contains(&r) {
                routes.cancels.insert(r);
            } else {
                errors.push(CancelWithoutRequest {
                    plugin: plugin(),
                    request: name(r),
                });
            }
        }
        for &m in &d.inputs {
            match kind(m) {
                // The kernel's cancellation Messages are Facts by `Kind`, but
                // never delivered to a plugin as themselves.
                _ if m == <M as Contains<Cancel>>::INDEX => {
                    errors.push(CancelHandler { plugin: plugin() });
                }
                _ if m == <M as Contains<Cancellation>>::INDEX => {
                    errors.push(CancellationHandler { plugin: plugin() });
                }
                Some(Kind::Fact) => routes.facts.entry(m).or_default().push(id),
                Some(Kind::Request) => errors.push(RequestWithoutReply {
                    plugin: plugin(),
                    request: name(m),
                }),
                Some(Kind::Outcome) if d.adapter_outcome != Some(m) => errors.push(NotItsOutcome {
                    plugin: plugin(),
                    outcome: name(m),
                }),
                Some(Kind::Response) => errors.push(ResponseWithoutId {
                    plugin: plugin(),
                    response: name(m),
                }),
                _ => {}
            }
        }
        for &r in &d.requests {
            handlers.entry(r).or_default().push((id, plugin()));
        }
        // Handling a Response means sending the Request paired with it in the table.
        for &resp in &d.responses {
            if let Some(&r) = M::PAIRED.get(resp) {
                senders.entry(r).or_default().push(plugin());
            }
        }
        // A confirmation reaches only its sender, through a `&C` handler.
        for &c in &d.confirmations {
            if c == <M as Contains<crate::ShutdownRequested>>::INDEX {
                errors.push(PreflightError::KernelConfirmation {
                    plugin: plugin(),
                    confirmation: name(c),
                });
            } else if !d.inputs.contains(&c) {
                errors.push(PreflightError::UnhandledConfirmation {
                    plugin: plugin(),
                    confirmation: name(c),
                });
            }
        }
        // An adapter-backed plugin must handle the Outcome its logic declares.
        if let Some(o) = d.adapter_outcome
            && !d.inputs.contains(&o)
        {
            errors.push(UnhandledOutcome {
                plugin: plugin(),
                outcome: name(o),
            });
        }
        if level < d.ordering {
            errors.push(OrderingTooWeak {
                plugin: plugin(),
                requires: d.ordering,
                application: level,
            });
        }
    }
    for (req, s) in senders {
        if !handlers.contains_key(&req) {
            errors.push(MissingRequestHandler {
                request: name(req),
                senders: s,
            });
        }
    }
    for (req, hs) in handlers {
        match hs.as_slice() {
            [(id, _)] => {
                routes.requests.insert(req, *id);
            }
            _ => errors.push(DuplicateRequestHandler {
                request: name(req),
                handlers: hs.into_iter().map(|h| h.1).collect(),
            }),
        }
    }
    if errors.is_empty() {
        Ok(routes)
    } else {
        Err(PreflightReport { errors })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_malformed_message_tables() {
        for (names, kinds, paired) in [
            (&["A"][..], &[Kind::Fact][..], &[][..]),
            (&[][..], &[Kind::Fact], &[0][..]),
            (&["A"], &[Kind::Request], &[usize::MAX]),
            (&["A", "B"], &[Kind::Request, Kind::Request], &[1, 0]),
            (&["A", "B"], &[Kind::Response, Kind::Response], &[1, 0]),
            (&["A", "B"], &[Kind::Fact, Kind::Outcome], &[1, 0]),
        ] {
            let mut errors = Vec::new();
            check_message_table(names, kinds, paired, &mut errors);
            assert!(matches!(
                errors.first(),
                Some(PreflightError::InvalidMessageTable { .. })
            ));
        }
    }
    #[test]
    fn rejects_a_typed_pair_the_table_does_not_hold() {
        let names = ["Job", "JobDone", "Ping", "Pong"];
        // Reciprocal, so the structural check passes, but swapped.
        let paired = [3, 2, 1, 0];
        let mut errors = Vec::new();
        check_typed_pairs(&names, &paired, [(0, 3), (2, 1)].into_iter(), &mut errors);
        assert!(errors.is_empty());
        check_typed_pairs(&names, &paired, [(2, 3), (2, 3)].into_iter(), &mut errors);
        assert!(matches!(
            errors.as_slice(),
            [PreflightError::InvalidMessageTable { reason }] if reason.contains("`Ping`")
        ));
    }
}
