//! What travels on the queue, and how a Response finds its way back.
// Vocabulary the trusted declarations in verification/ name (`--no-cheating`).
#![cfg_attr(verus_only, verus::trusted)]

use core::fmt;
use core::marker::PhantomData;

/// A plugin's position in its application, counting `.add_plugin()` calls from
/// zero.
///
/// Instance-local: it names a plugin to Witnesses, in [`Route`], and as the
/// owner an Outcome travels with from
/// [`Ecosystem::execute`](crate::Ecosystem::execute) to
/// [`Driver::step`](crate::Driver::step), and names the plugin's flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize), serde(transparent))]
#[cfg_attr(verus_only, vstd::prelude::verus_verify)]
pub struct PluginId(pub(crate) usize);
impl PluginId {
    /// The plugin's position: `0` for the first plugin added.
    #[must_use]
    pub fn index(self) -> usize {
        self.0
    }
}

/// How the driver delivers an [`Envelope`].
///
/// Exhaustive on purpose: a Witness that silently ignored a new route would
/// drop records, so adding a route is a breaking change, and a Witness that
/// matches on it is told at compile time.
///
/// A Request and its Response carry the same `id`, so a Witness can pair
/// them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// To every handler wired for the Fact's type, whoever sent it.
    Fact {
        /// The plugin whose flow the Fact was sent from, or `None` for
        /// the kernel's own flow: the Lifecycle Facts and anything else
        /// enqueued on it. How to print `None` is the Witness's choice; no
        /// plugin name is reserved for it, so a Witness that prints a plugin
        /// by [`Roster::label`](crate::Roster::label) never confuses the two.
        from: Option<PluginId>,
    },
    /// To the single handler wired for the Request's type.
    Request {
        /// The plugin that sent it, which its Response goes back to.
        from: PluginId,
        /// Unique per Request within an instance; its Response carries it too.
        /// The same number as the Request's [`RequestId::as_u64`].
        id: u64,
    },
    /// Only to the plugin that sent the Request: the Request's one terminal
    /// answer, its Response or a [`Cancellation`](crate::Cancellation).
    /// Each Request has exactly one.
    // design-basis:request-lifecycle
    Response {
        /// The plugin that sent the Request.
        to: PluginId,
        /// The `id` of the Request this answers.
        id: u64,
    },
    /// A requester withdrew its Request `id` with
    /// [`Out::cancel`](crate::Out::cancel). The Message is a
    /// [`Cancel`](crate::Cancel), and it waits in the requester's flow. It
    /// reaches the provider's cancel handler only if it was the first Cancel
    /// the driver absorbed for the Request while the Request was open, and
    /// the provider wires one; otherwise it goes to nobody.
    // design-basis:request-lifecycle
    Cancel {
        /// The requester.
        from: PluginId,
        /// The `id` of the Request withdrawn.
        id: u64,
    },
    /// A provider's answer to a Request the driver had already answered
    /// [`Detached`](crate::Canceled::Detached): its Response, or a
    /// [`Cancellation`](crate::Cancellation) saying it stopped. Delivered to
    /// nobody, so a Witness sees it without the requester getting a second
    /// terminal answer. It waits in the provider's flow.
    // design-basis:request-lifecycle
    Late {
        /// The plugin that sent the Request.
        to: PluginId,
        /// The `id` of the Request this answers.
        id: u64,
    },
    /// Only to the plugin whose adapter reported it.
    // design-basis:outcomes-re-enter
    Outcome {
        /// The plugin whose adapter reported it.
        to: PluginId,
    },
    /// The confirmation a plugin named with
    /// [`Out::send_then`](crate::Out::send_then), only to that plugin, once
    /// the Fact it confirms has been delivered, and every Message the driver
    /// tracked for it: those the Fact's handlers sent while handling it,
    /// including the automatic `Detached` answer to a Cancel they sent, as
    /// [`Out::send_then`](crate::Out::send_then) says. Its
    /// [`cause`](Envelope::cause) is the last of these delivered. It waits
    /// in that plugin's flow.
    // design-basis:one-queue, design-basis:flows-served-in-turn
    Confirmation {
        /// The plugin that sent the confirmed Fact.
        to: PluginId,
        /// The `seq` of the Fact this confirms.
        of: u64,
    },
}

/// One item on the single queue, as a [`Witness`](crate::Witness) sees it.
///
/// `#[non_exhaustive]`: only the kernel builds one, so a later release may add
/// a field.
///
/// Plain data, so it can be recorded and compared.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
// Marked for Verus directly, not through a proxy in `verification/proof/types.rs`:
// a proxy cannot show Verus a field less visible than its type, and
// `provider` is crate-private.
#[cfg_attr(
    verus_only,
    vstd::prelude::verus_verify,
    verifier::reject_recursive_types(M)
)]
pub struct Envelope<M> {
    /// Enqueue order: unique per Envelope within an instance, increasing in
    /// the order Envelopes were enqueued. Not delivery order: Messages wait
    /// in per-sender flows served in turn, so each sender's
    /// Envelopes are delivered in `seq` order, but two senders' may not be.
    /// A Witness sees the order that actually happened.
    // design-basis:flows-served-in-turn
    pub seq: u64,
    /// The Message being handled when this one was emitted; `None` for
    /// Outcomes and for Messages from the runtime. A driver-built Message
    /// names what caused it: an automatic `Detached` answer names its
    /// Cancel, and a confirmation names the last tracked delivery it
    /// waited for: the confirmed Fact itself, or the last Message sent while
    /// handling it, which can be an automatic `Detached` answer,
    /// while [`Route::Confirmation::of`](Route::Confirmation) always names
    /// the confirmed Fact.
    pub cause: Option<u64>,
    /// Who it is delivered to.
    pub route: Route,
    /// The Message itself, as the application's message enum.
    pub msg: M,
    /// On a [`Route::Request`], the provider admission selected from the
    /// sender's validated route, which delivery hands it to; `None` on
    /// every other route.
    // design-basis:request-lifecycle, design-basis:messages-contract
    pub(crate) provider: Option<PluginId>,
}

/// The right to answer one Request of type `R`, passed to its handler.
///
/// Plain `Copy` data, so logic can keep it, or put it in a Command and get
/// it back in an Outcome, then answer with
/// [`Out::respond`](crate::Out::respond). The driver lets each Request be
/// answered once, by the plugin it was delivered to; anything else stops
/// the instance with [`Miswired`](crate::Miswired).
///
/// Only the driver creates a `Reply`, and its id is meaningful only within
/// the instance that issued it.
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize),
    serde(rename = "$ganzir::Reply", bound = "")
)]
pub struct Reply<R>(ReplyFields<R>);

#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize),
    serde(transparent, bound = "")
)]
struct ReplyFields<R> {
    id: u64,
    // The driver checks that the Response goes back to the Request's own requester.
    #[cfg_attr(feature = "serde", serde(skip))]
    from: PluginId,
    #[cfg_attr(feature = "serde", serde(skip))]
    _r: PhantomData<fn() -> R>,
}

// Copy the fields without requiring R: Copy.
impl<R> Clone for ReplyFields<R> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<R> Copy for ReplyFields<R> {}

impl<R> Reply<R> {
    pub(crate) fn new(id: u64, from: PluginId) -> Self {
        Self(ReplyFields {
            id,
            from,
            _r: PhantomData,
        })
    }
    /// The [`RequestId`] of the Request this answers: the same one
    /// [`Out::request`](crate::Out::request) returned to the requester, so a
    /// provider can put it in a progress Fact the requester can match.
    #[must_use]
    pub fn id(self) -> RequestId<R> {
        RequestId::new(self.0.id, self.0.from)
    }
}
// Derives would require `R: Clone` etc.; a Reply is just an id.
impl<R> Clone for Reply<R> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<R> Copy for Reply<R> {}
impl<R> PartialEq for Reply<R> {
    fn eq(&self, other: &Self) -> bool {
        self.0.id == other.0.id
    }
}
impl<R> Eq for Reply<R> {}
impl<R> fmt::Debug for Reply<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Reply({})", self.0.id)
    }
}

/// The kernel's name for one Request of type `R`, unique within an instance.
///
/// [`Out::request`](crate::Out::request) returns it, the requester's
/// Response handler receives it, and the provider reads it from its
/// [`Reply::id`]. Use it to tell overlapping Requests apart, to cancel one
/// with [`Out::cancel`](crate::Out::cancel), and to correlate progress Facts.
///
/// IDs count up within an instance and are never reused, but they are not
/// GUIDs: like gRPC stream IDs, they mean nothing outside the instance that
/// issued them, and the next instance issues the same ones again. Never
/// persist one; anything that outlives the instance needs a domain ID
/// minted by a plugin.
///
/// Only the kernel mints one, and it records the plugin that sent the Request, so
/// the driver can tell, for as long as the instance runs, whether a
/// [`Cancel`](crate::Cancel) comes from that plugin.
// design-basis:request-lifecycle#request-correlation
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize),
    serde(transparent, bound = "")
)]
pub struct RequestId<R> {
    id: u64,
    #[cfg_attr(feature = "serde", serde(skip))]
    from: PluginId,
    #[cfg_attr(feature = "serde", serde(skip))]
    _r: PhantomData<fn() -> R>,
}
impl<R> RequestId<R> {
    pub(crate) fn new(id: u64, from: PluginId) -> Self {
        Self {
            id,
            from,
            _r: PhantomData,
        }
    }
    /// The number the kernel gave this Request, for diagnostics, logs and
    /// Witnesses.
    ///
    /// It is the `id` in the [`Route::Request`] that carried the Request and
    /// in the [`Route::Response`] that answers it, so a Witness can join a
    /// [`Route::Cancel`] to the Request it
    /// withdraws, and a log line can print the id a Message carries.
    ///
    /// The number is instance-local: it identifies the Request only within
    /// the instance that issued it, and the next instance issues the same
    /// numbers again. Never persist it beyond the instance, and never use it
    /// as, or in, a key in a protocol. A plugin correlates by the
    /// `RequestId` itself, and anything that outlives the instance needs a
    /// domain ID minted by a plugin.
    ///
    /// Ids count up in send order across all plugins, so comparing the ids
    /// of Requests from different senders depends on plugin order, which
    /// no logic may depend on.
    ///
    // design-basis:request-lifecycle#request-correlation, design-basis:order-independence
    #[must_use]
    pub fn as_u64(self) -> u64 {
        self.id
    }
    pub(crate) fn from(self) -> PluginId {
        self.from
    }
}
// Derives would require `R: Clone` etc.; a RequestId is just an id.
impl<R> Clone for RequestId<R> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<R> Copy for RequestId<R> {}
impl<R> PartialEq for RequestId<R> {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}
impl<R> Eq for RequestId<R> {}
impl<R> PartialOrd for RequestId<R> {
    fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl<R> Ord for RequestId<R> {
    fn cmp(&self, other: &Self) -> core::cmp::Ordering {
        self.id.cmp(&other.id)
    }
}
impl<R> fmt::Debug for RequestId<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "RequestId({})", self.id)
    }
}
