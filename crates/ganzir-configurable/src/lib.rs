//! The [`Configurable`] trait: how a plugin says it takes config
//! (design-basis:ganzir-config/config-file).
//!
//! This crate holds only what a plugin's config needs, so a plugin's pure
//! logic crate can implement it and stay `no_std`: it needs this crate and
//! serde's `derive` with `alloc`, nothing that reads files. Besides the
//! trait, that is [`TimeLimit`], the length of time a config file writes as
//! `"25 seconds"` or `"none"`, for a plugin's own timeouts. The
//! `ganzir-config` crate re-exports both and does the loading in `main`.
//!
//! A secret, such as a token, is a [`SecretRef`] field. The user gives it in
//! the file as a secret reference, `{ secret = "<command>" }`, and loading
//! the config runs nothing: the secret is resolved once, at startup, where
//! it is used (design-basis:ganzir-config/secrets-from-commands).
//!
//! A value a command prints that isn't secret, such as a port, is a
//! [`Derived<T>`](Derived) field, given as `{ command = "<command>" }`.
//! It is read the same way, as the command's text, and derived where it is
//! used. A field is a literal `T`, a `Derived<T>` or a `SecretRef`: the
//! plugin chooses in its types, and a derived value that is secret is a
//! `SecretRef`.
//!
//! The plugin's section is its plugin name, `LogicDefinition::name()` in
//! `ganzir` (design-basis:plugin-names), so this crate needs no name of its own.
//!
//! # Declaring a section
//!
//! A new section is declared once, key by key, with [`config_section!`]:
//! each top-level key's TOML name, its Rust type, whether it is
//! restart-only or live, and an optional default. From that one list the
//! macro generates the plugin's `Config` and `Live` types, under names the
//! plugin chooses (or [`NoLive`] if there is no `live` struct), and implements [`Configurable`], [`LiveConfigurable`]
//! and [`SectionSchema`] for it, so `ganzir-config`'s typed loader reads
//! the section whole (design-basis:ganzir-config/config-file). Each key has exactly one owner, live or
//! restart-only is decided per top-level key as declared, only named
//! tables can be declared, and every field type is `Eq`; the macro's docs
//! give the rules in full.
//!
//! What one accepted revision of the file changed is a [`FileChanges`]:
//! the application's own typed live updates and the locations of the
//! restart-only keys that changed. `ganzir-config`'s bound file returns
//! it, and it lives here so a `no_std` config plugin can carry it.
#![no_std]
#![forbid(unsafe_code)]
#![warn(missing_docs)]
#![deny(dead_code)]

extern crate alloc;

mod command_table;
mod derived;
mod file_changes;
mod reject;
mod secret_ref;
mod section;
mod time_limit;

use core::fmt::Debug;

/// What [`config_section!`]'s expansion names, so a plugin crate needs no
/// path of its own to serde or `alloc`.
#[doc(hidden)]
pub mod __private {
    pub use crate::section::distinct;
    pub use alloc::string::String;
    pub use serde;
}

use serde::de::DeserializeOwned;

pub use derived::Derived;
pub use file_changes::FileChanges;
#[doc(hidden)]
pub use reject::PathStep;
pub use reject::{FieldPath, RejectReason, SectionName};
pub use secret_ref::SecretRef;
pub use section::SectionSchema;
pub use time_limit::{InvalidTimeLimit, TimeLimit};

/// A plugin that takes config: its typed config.
///
/// Implement it on the plugin's logic. Its section is the plugin's name,
/// its `LogicDefinition::name()` (design-basis:plugin-names). The application's `main` loads
/// the file, reads this plugin's section as [`Config`](Self::Config), and
/// passes it to the plugin's constructor, so the plugin never sees a file.
/// A section with no plugin behind it, such as an application's own settings,
/// is declared in the same way and registered by name with
/// `ganzir_config::typed::plugin_as` or `ganzir_config::typed::restart_only`.
/// Declare a section with [`config_section!`].
pub trait Configurable {
    /// The plugin's typed config, read from its section.
    ///
    /// Each field either has a serde default, which a key left out of the
    /// file takes, or none, which makes it required: leaving it out is a
    /// load error. Use a required field only when no default makes sense,
    /// such as a repository address.
    type Config: DeserializeOwned + Debug + Clone + 'static;
}

/// A plugin with config values that may change while the application runs:
/// the type of those live values.
///
/// A plugin's section has two halves. [`Configurable::Config`] is read
/// once and passed to the constructor. [`Live`](Self::Live) holds the live
/// keys. `main` passes their starting values to the constructor too, and
/// the config plugin sends a Fact with the new values whenever the file
/// changes them. In a [`SectionSchema`], each declared top-level key belongs
/// to exactly one half. Keys in [`Live`](Self::Live) update on reload, keys in
/// [`Config`](Configurable::Config) take effect at startup, and undeclared keys
/// cause load errors.
///
/// Live is decided per top-level key, since a live key is applied as a
/// whole: if a `Live` field reads anything under a top-level key, a change
/// anywhere under it is live. So put a restart-only setting, a `SecretRef`
/// or a `Derived<T>` included, under a top-level key that no `Live` field reads.
///
/// Declare the section with [`config_section!`]. A declaration without a
/// `live` struct uses [`NoLive`].
pub trait LiveConfigurable: Configurable {
    /// The plugin's live values, read from the same section as its
    /// [`Config`](Configurable::Config).
    ///
    /// They travel in a Message, so they are a plain value: `Eq` and
    /// `Send` as well as `Clone` and `Debug`. Give every field a default
    /// unless no default makes sense.
    type Live: DeserializeOwned + Debug + Clone + Eq + Send + 'static;
}

/// The [`Live`](LiveConfigurable::Live) type of a section with no live keys.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct NoLive {}
