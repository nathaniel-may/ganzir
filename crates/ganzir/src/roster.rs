//! The Plugin roster: each plugin's id with its label.
// design-basis:plugin-names, design-basis:admission
// Vocabulary the trusted declarations in verification/ name (`--no-cheating`).
#![cfg_attr(verus_only, verus::trusted)]

use alloc::borrow::Cow;
use alloc::vec::Vec;
use core::fmt;
#[cfg(verus_only)]
use vstd::prelude::*;

use crate::envelope::PluginId;
use crate::plugin::Decl;

/// How the kernel's reports and the [`Roster`] name one plugin: its
/// position, its declared name and its logic's type path.
///
/// The position identifies the plugin, the name labels it, and the type
/// path says which logic it runs, which tells apart two same-named plugins
/// of different types. The kernel guarantees
/// nothing about a name: it may be empty, `core`, have capitals or `_`, or
/// be another plugin's too. So a report never relies on the name
/// alone.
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
    /// [`App::add_plugin_as`](crate::App::add_plugin_as).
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

/// The Plugin roster: the application's plugins, in plugin order, each with its
/// name and type path, as every Witness gets it when an instance starts
/// ([`Witness::started`](crate::Witness::started)).
///
/// Each name is as declared ([`LogicDefinition::name`](crate::LogicDefinition::name),
/// or the one [`App::add_plugin_as`](crate::App::add_plugin_as) gave it),
/// and guarantees nothing: two plugins may share one, and any string is a
/// name. A Witness that sees only a [`PluginId`], in a
/// [`Route`](crate::Route) or a Command, looks the plugin up here, and
/// prints [`label`](Self::label) to say exactly what the kernel's own
/// reports say. The roster is fixed once Building ends, so it never changes
/// while the instance runs.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(verus_only, verus_verify)]
pub struct Roster {
    /// Each plugin's label, indexed by [`PluginId`].
    labels: Vec<PluginLabel>,
}

impl Roster {
    #[cfg_attr(verus_only, verus_verify)]
    #[cfg_attr(verus_only, verus::untrusted)]
    pub(crate) fn new(decls: &[Decl]) -> Self {
        Self {
            labels: decls
                .iter()
                .enumerate()
                .map(|(i, d)| d.label(PluginId(i)))
                .collect(),
        }
    }

    /// The name of plugin `id`, or `None` if the application has no such
    /// plugin.
    #[must_use]
    pub fn name(&self, id: PluginId) -> Option<&str> {
        self.labels.get(id.0).map(|l| l.name.as_ref())
    }

    /// The label of plugin `id`, exactly as the kernel's reports print it,
    /// or `None` if the application has no such plugin.
    #[cfg_attr(verus_only, verus_verify)]
    #[cfg_attr(verus_only, verus::untrusted)]
    #[must_use]
    pub fn label(&self, id: PluginId) -> Option<PluginLabel> {
        self.labels.get(id.0).cloned()
    }

    /// Every plugin's id and name, in plugin order.
    pub fn iter(&self) -> impl Iterator<Item = (PluginId, &str)> {
        self.labels.iter().map(|l| (l.id, l.name.as_ref()))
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
    /// The application's plugins, with their names and type paths.
    pub roster: &'a Roster,
}

impl<'a> Start<'a> {
    #[cfg_attr(verus_only, verus_verify)]
    #[cfg_attr(verus_only, verus::untrusted)]
    pub(crate) fn new(roster: &'a Roster) -> Self {
        Self { roster }
    }
}
