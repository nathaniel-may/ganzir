//! The config plugin: edits to the application's config file while it runs
//! become Facts (design-basis:ganzir-config/live-config-contract).
//!
//! Startup config never comes from here: `main` loads it with
//! `ganzir-config` and passes each plugin its section through its
//! constructor. This plugin watches the same file afterwards, from
//! Started until Stopping, and reports each edit:
//!
//! - a change to one of a [`LiveConfigurable`] plugin's live keys sends
//!   [`LiveConfig<P>`] with all of that plugin's new live values, which the
//!   plugin handles like any other Fact;
//! - a change to any other key sends [`TakesEffectOnRestart`], naming the
//!   section and key, so no edit is silently ignored;
//! - an edit that fails to load sends [`ConfigRejected`], and the old
//!   values stay in force.
//!
//! No plugin needs this one to start (design-basis:admission): without it a
//! application runs on its startup config, and live values never change. Its
//! Facts never arrive during Starting, since it starts watching only once
//! the application has Started (design-basis:ganzir-config/live-config-contract).
//!
//! Register declared sections with `ganzir-config`'s typed loader, then
//! load and assemble startup in `main`. Give the resulting bound file to
//! the sim or tokio adapter and add it with [`file_plugin`]. Add one
//! instance named `config` per file. The application's update enum implements
//! [`Publish`] to send each variant's typed Fact. List those Facts,
//! [`TakesEffectOnRestart`], [`ConfigRejected`] and the update enum's
//! [`FileOutcome`] in `messages!`. Restart notices and rejections are
//! reported once per file. Each distinct rejection reason is reported
//! once until a revision loads successfully.
//!
//! # Examples
//!
//! Register a live section and read the values for that section after a reload.
//!
//! ```
//! use ganzir_config::{Document, config_section, typed::{TypedLoader, section}};
//! use ganzir_config_live::LiveConfig;
//! use ganzir_ecosystem_sim::Sim;
//!
//! struct Mirror;
//! config_section! {
//!     plugin Mirror;
//!     restart struct Startup {}
//!     live struct Settings { paused: bool => "paused" default = bool::default }
//! }
//!
//! let registration = section::<Mirror, _>("mirror", |section, values| {
//!     LiveConfig::<Mirror> { section, values }
//! });
//! let startup = TypedLoader::<Sim, _>::new(registration)?.start(None)?;
//! let ((), mut file) = startup.assemble(|_| Ok::<_, core::convert::Infallible>(()))?;
//! let changes = file.reload(Document::parse(Some("[mirror]\npaused = true")))
//!     .map_err(|reason| reason.to_string())?;
//! let paused = changes.live.first()
//!     .and_then(|update| update.values_for("mirror"))
//!     .map(|settings| settings.paused);
//! assert_eq!(paused, Some(true));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Features
//!
//! The optional `serde` feature adds encode-only `serde::Serialize`
//! for the protocol's Messages and Commands. For [`LiveConfig`],
//! the plugin's live values must implement
//! `serde::Serialize`. For [`FileOutcome`], the update enum implements it.
//!
//! The config plugin reports each reload as a file-wide Outcome.
//!
//! ```compile_fail
//! use ganzir_config_live::ConfigOutcome;
//! ```
//!
//! ```
//! use ganzir_config_live::{ConfigRejected, FileOutcome, RejectReason};
//!
//! // An Adapter reports the failed reload to the logic.
//! let edit = FileOutcome::<()>(Err(RejectReason::Unreadable));
//! // The logic can turn its typed reason into a Fact without file contents.
//! let rejected = edit.0.err().map(|reason| ConfigRejected { reason });
//! assert_eq!(rejected, Some(ConfigRejected { reason: RejectReason::Unreadable }));
//! ```
#![no_std]
#![forbid(unsafe_code)]
#![warn(missing_docs)]
#![deny(dead_code)]

extern crate alloc;

mod file;

pub use file::{FileLogic, FileOutcome, Publish, file_plugin};

use alloc::string::String;
use core::fmt;

use ganzir::{Fact, Kind, Message};
pub use ganzir_configurable::{LiveConfigurable, RejectReason, SectionName};

/// Reports a section's complete live values after an edit changes any of them.
///
/// It carries every live value, changed or not, so the plugin replaces
/// what it has. A plugin handles it like any other Fact. Its starting
/// values came through its constructor; this Fact never arrives in a
/// application without the config plugin.
///
/// It is a Fact: every instance of `P` in the application hears
/// every section's. So a plugin binds its section once, at construction
/// (its plugin name, or the name `main` gave it with `add_plugin_as`),
/// and ignores a `LiveConfig<P>` for any other section. Read the values
/// through [`values_for`](Self::values_for), which makes that check:
///
/// ```
/// # use ganzir_configurable::{Configurable, LiveConfigurable};
/// use ganzir_config_live::LiveConfig;
///
/// # #[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
/// # struct MirrorLive { paused: bool }
/// struct Mirror {
///     /// The section bound at construction.
///     section: String,
///     paused: bool,
/// }
/// # impl Configurable for Mirror { type Config = (); }
/// # impl LiveConfigurable for Mirror { type Live = MirrorLive; }
///
/// impl Mirror {
///     fn on_live(&mut self, live: &LiveConfig<Mirror>) {
///         if let Some(values) = live.values_for(&self.section) {
///             self.paused = values.paused;
///         }
///     }
/// }
///
/// let mut fork = Mirror { section: "mirror-fork".into(), paused: false };
/// // Another instance's edit leaves this one as it was.
/// fork.on_live(&LiveConfig { section: "mirror".into(), values: MirrorLive { paused: true } });
/// assert!(!fork.paused);
/// fork.on_live(&LiveConfig { section: "mirror-fork".into(), values: MirrorLive { paused: true } });
/// assert!(fork.paused);
/// ```
pub struct LiveConfig<P: LiveConfigurable> {
    /// The section the values were read from, which tells two instances of
    /// one plugin apart.
    pub section: String,
    /// The plugin's live values, defaults filled in.
    pub values: P::Live,
}

impl<P: LiveConfigurable> LiveConfig<P> {
    /// Returns the live values when `section` matches the Fact's section name.
    ///
    /// Pass the section name the receiving plugin bound at construction.
    ///
    /// # Examples
    ///
    /// ```
    /// use ganzir_config_live::LiveConfig;
    /// # use ganzir_configurable::{Configurable, LiveConfigurable};
    /// # struct Mirror;
    /// # impl Configurable for Mirror { type Config = (); }
    /// # impl LiveConfigurable for Mirror { type Live = bool; }
    ///
    /// let update = LiveConfig::<Mirror> { section: "mirror-fork".into(), values: true };
    /// assert_eq!(update.values_for("mirror-fork"), Some(&true));
    /// assert_eq!(update.values_for("mirror"), None);
    /// ```
    pub fn values_for(&self, section: &str) -> Option<&P::Live> {
        (self.section == section).then_some(&self.values)
    }
}

// By hand rather than derived: a derive would also require `P` to be
// `Debug`, `Clone` and `Eq`, and `P` is only the plugin's name for its
// config.
impl<P: LiveConfigurable> fmt::Debug for LiveConfig<P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LiveConfig")
            .field("section", &self.section)
            .field("values", &self.values)
            .finish()
    }
}
impl<P: LiveConfigurable> Clone for LiveConfig<P> {
    fn clone(&self) -> Self {
        Self {
            section: self.section.clone(),
            values: self.values.clone(),
        }
    }
}
impl<P: LiveConfigurable> PartialEq for LiveConfig<P> {
    fn eq(&self, other: &Self) -> bool {
        self.section == other.section && self.values == other.values
    }
}
impl<P: LiveConfigurable> Eq for LiveConfig<P> {}

#[cfg(feature = "serde")]
impl<P: LiveConfigurable> serde::Serialize for LiveConfig<P>
where
    P::Live: serde::Serialize,
{
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;

        let mut state = serializer.serialize_struct("LiveConfig", 2)?;
        state.serialize_field("section", &self.section)?;
        state.serialize_field("values", &self.values)?;
        state.end()
    }
}

// `fact!` takes one concrete type; this is the same impl, generic over `P`.
impl<P: LiveConfigurable + 'static> Message for LiveConfig<P> {
    const NAME: &'static str = "LiveConfig";
    const KIND: Kind = Kind::Fact;
    type Paired = Self;
}
impl<P: LiveConfigurable + 'static> Fact for LiveConfig<P> {}

/// Reports a changed key whose value takes effect when the instance restarts.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct TakesEffectOnRestart {
    /// The section the key is in.
    pub section: String,
    /// The key, at the top level of its section.
    pub key: String,
}

/// Reports a rejected config file revision while the previous values stay in effect.
///
/// Each distinct reason is reported once until a revision loads successfully.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct ConfigRejected {
    /// Why it failed: only locations (the file's section names, table keys
    /// and array indices, and a line and column), with fixed wording in its
    /// `Display`.
    ///
    /// It keeps those structural names from the file, but never a value or
    /// free-form text, such as serde's or a deserializer's message, which
    /// may quote a pasted secret: a Fact
    /// enters the queue (design-basis:plugins-are-trusted). An adapter builds it with
    /// the bound file. The operator sees
    /// serde's own message when the application next starts with the file.
    pub reason: RejectReason,
}

ganzir_macros::fact!(TakesEffectOnRestart, ConfigRejected);

/// What the config logic asks its adapter to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum ConfigCommand {
    /// Start watching the file, reporting each edit as a
    /// [`FileOutcome`]. Given once, on Started. An edit made since
    /// `main` loaded the file is reported then.
    Watch,
    /// Stop watching. Given on Stopping.
    Unwatch,
}
