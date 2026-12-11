//! The Plugin roster describes each plugin's label and declared wiring.
// design-basis:plugin-names, design-basis:admission
// Vocabulary the trusted declarations in verification/ name (`--no-cheating`).
#![cfg_attr(verus_only, verus::trusted)]

use alloc::borrow::Cow;
use alloc::vec::Vec;
use core::{any::TypeId, fmt};
#[cfg(verus_only)]
use vstd::prelude::*;

use crate::envelope::PluginId;
use crate::message::{Kind, Message};
use crate::plugin::Decl;

/// How the kernel's reports and the [`Roster`] name one plugin: its
/// position, its declared name and its logic's type path.
///
/// The position identifies the plugin. The declared name and logic type path
/// provide diagnostic context. A name may be any string, and several plugins
/// may share a name or type path. Use [`Roster::is_logic`] to compare logic types.
///
/// Its [`Display`](fmt::Display) is `#{index} {name} ({type_path})`, such
/// as `#3 work-orders (my_app::WorkOrders)`, where `{index}` is the
/// zero-based [`PluginId::index`], the same number a [`Route`](crate::Route)
/// carries, so a log line joins to the roster.
///
/// `#[non_exhaustive]`, so only the kernel builds one, and every label a
/// Witness or a test sees matches the roster. A Witness gets one from
/// [`Roster::label`].
// design-basis:admission
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct PluginLabel {
    /// The plugin's position in its application: what identifies it.
    pub id: PluginId,
    /// The plugin's name, as declared by
    /// [`LogicDefinition::name`](crate::LogicDefinition::name) or given by
    /// [`AppBuilder::add_plugin_as`](crate::AppBuilder::add_plugin_as).
    pub name: Cow<'static, str>,
    /// The type path of the plugin's logic, from
    /// [`core::any::type_name`]: for people reading a report, never parsed.
    pub type_path: &'static str,
}

impl fmt::Display for PluginLabel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{} {} ({})", self.id.index(), self.name, self.type_path)
    }
}

/// The finished application's plugin labels, logic identities and declared Message inputs.
///
/// Every plugin check sees the full roster during Preflight. Every Witness
/// receives it when an instance starts ([`Witness::started`](crate::Witness::started)).
///
/// Each name is as declared ([`LogicDefinition::name`](crate::LogicDefinition::name),
/// or the one [`AppBuilder::add_plugin_as`](crate::AppBuilder::add_plugin_as) gave it),
/// and guarantees nothing: two plugins may share one, and any string is a
/// name. A Witness that sees only a [`PluginId`], in a
/// [`Route`](crate::Route) or a Command, looks the plugin up here, and
/// prints [`label`](Self::label) to say exactly what the kernel's own
/// reports say. The roster is fixed once Building ends, so it never changes
/// while the instance runs.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(verus_only, verus_verify)]
pub struct Roster {
    entries: Vec<Entry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(verus_only, verus_verify)]
struct Entry {
    label: PluginLabel,
    logic_type: TypeId,
    handled: Vec<DeclaredInput>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(verus_only, verus_verify)]
pub(crate) struct DeclaredInput {
    pub(crate) type_id: TypeId,
    pub(crate) name: &'static str,
    pub(crate) kind: Kind,
}

impl Roster {
    #[cfg_attr(verus_only, verus_verify)]
    #[cfg_attr(verus_only, verus::untrusted)]
    pub(crate) fn new(decls: &[Decl]) -> Self {
        Self {
            entries: decls
                .iter()
                .enumerate()
                .map(|(i, d)| Entry {
                    label: d.label(PluginId(i)),
                    logic_type: d.logic_type,
                    handled: d.handled.clone(),
                })
                .collect(),
        }
    }

    /// The name of plugin `id`, or `None` if the application has no such
    /// plugin.
    #[must_use]
    pub fn name(&self, id: PluginId) -> Option<&str> {
        self.entries.get(id.0).map(|e| e.label.name.as_ref())
    }

    /// The label of plugin `id`, exactly as the kernel's reports print it,
    /// or `None` if the application has no such plugin.
    #[cfg_attr(verus_only, verus_verify)]
    #[cfg_attr(verus_only, verus::untrusted)]
    #[must_use]
    pub fn label(&self, id: PluginId) -> Option<PluginLabel> {
        self.entries.get(id.0).map(|e| e.label.clone())
    }

    /// Every plugin's id and name, in plugin order.
    pub fn iter(&self) -> impl Iterator<Item = (PluginId, &str)> {
        self.labels().map(|l| (l.id, l.name.as_ref()))
    }

    /// Returns every plugin's label in plugin order.
    pub fn labels(&self) -> impl Iterator<Item = &PluginLabel> {
        self.entries.iter().map(|e| &e.label)
    }

    /// Lists the names and kinds of the Message inputs declared by plugin `id`.
    ///
    /// Includes Lifecycle Messages and each answer handler's Response.
    /// Items follow wiring order, including duplicate declarations that
    /// Preflight reports. Cancel handlers belong to their Request's protocol.
    /// The iterator is empty for an absent plugin.
    pub fn inputs(&self, id: PluginId) -> impl Iterator<Item = (&'static str, Kind)> {
        self.entries
            .get(id.0)
            .into_iter()
            .flat_map(|entry| &entry.handled)
            .map(|input| (input.name, input.kind))
    }

    /// Tests whether the plugin at `id` declares a handler for Message `T`.
    ///
    /// The query covers Facts, including Lifecycle Messages, Requests,
    /// Responses (through their answer handlers), and Outcomes. Cancel
    /// handlers are part of their Request's protocol. Explicitly wired inputs
    /// appear even when Preflight rejects their wiring. An absent plugin or
    /// undeclared input returns false.
    #[must_use]
    pub fn handles<T: Message>(&self, id: PluginId) -> bool {
        let type_id = TypeId::of::<T>();
        self.entries
            .get(id.0)
            .is_some_and(|entry| entry.handled.iter().any(|input| input.type_id == type_id))
    }

    pub(crate) fn has_logic_type(&self, id: PluginId, logic_type: TypeId) -> bool {
        self.entries
            .get(id.0)
            .is_some_and(|e| e.logic_type == logic_type)
    }
}

/// What every Witness is given once when an instance starts, through
/// [`Witness::started`](crate::Witness::started).
///
/// `#[non_exhaustive]`, so the kernel can give Witnesses more at start without
/// breaking one; only the kernel builds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Start<'a> {
    /// The finished application's roster, as seen by plugins in Preflight.
    pub roster: &'a Roster,
}

impl<'a> Start<'a> {
    #[cfg_attr(verus_only, verus_verify)]
    #[cfg_attr(verus_only, verus::untrusted)]
    pub(crate) fn new(roster: &'a Roster) -> Self {
        Self { roster }
    }
}
