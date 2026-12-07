//! [`FileChanges`]: what one accepted revision of the config file changed.

use alloc::string::String;
use alloc::vec::Vec;

/// What one accepted revision of the config file changed, compared with
/// the one before it by the typed values' own `Eq`, defaults applied
/// (design-basis:ganzir-config/live-config-contract).
///
/// Each changed live section builds an application update of type `U`
/// from the section name and its current live values. Changes to
/// restart-only keys contribute their locations to [`restart`](Self::restart).
/// Declare command references under restart-only keys for location-only
/// reporting.
///
/// An edit that changes no typed value, such as `"60 seconds"` rewritten
/// as `"1 minute"`, a comment, or a key deleted that equalled its default,
/// gives empty changes.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct FileChanges<U> {
    /// One update per registration whose `Live` values changed, in
    /// registration order.
    pub live: Vec<U>,
    /// Each restart-only key that changed, as `(section, key)`: the key's
    /// TOML name at the top level of its section. Sorted by section, then
    /// key. A `[driver]` key is restart-only.
    pub restart: Vec<(String, String)>,
}

impl<U> FileChanges<U> {
    /// No changes.
    pub const fn empty() -> Self {
        Self {
            live: Vec::new(),
            restart: Vec::new(),
        }
    }

    /// Whether the revision changed nothing: no live update and no
    /// restart-only key.
    pub fn is_empty(&self) -> bool {
        self.live.is_empty() && self.restart.is_empty()
    }
}

impl<U> Default for FileChanges<U> {
    fn default() -> Self {
        Self::empty()
    }
}
