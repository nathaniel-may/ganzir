//! [`RejectReason`]: why a reloaded config file was rejected, in a form
//! that keeps the file's structural names and omits its values and any
//! deserializer's message.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use serde::{Serialize, Serializer};

/// A config file section's name: a table key of the file.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SectionName(String);

impl SectionName {
    /// The section named by `key`, a top-level table key of the file.
    ///
    /// For a config loader only: build it from a table key, never from a
    /// value or a message.
    #[doc(hidden)]
    pub fn from_table_key(key: &str) -> Self {
        Self(String::from(key))
    }

    /// The section's name.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SectionName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Serialize for SectionName {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

/// One structural step into a section: a table key or an array index.
///
/// Nothing else is a step, so a [`FieldPath`] can't hold a value, an enum
/// variant's label or a message.
#[doc(hidden)]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum PathStep {
    /// A table key of the file.
    Key(String),
    /// An index into an array of the file.
    Index(usize),
}

/// Where in a section something is: its table keys and array indices,
/// dotted. Empty for the section itself.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct FieldPath(Vec<PathStep>);

impl FieldPath {
    /// The path made of `steps`.
    ///
    /// For a config loader only. A loader ends the path at the first step
    /// that isn't a table key or array index.
    #[doc(hidden)]
    pub fn from_steps(steps: impl IntoIterator<Item = PathStep>) -> Self {
        Self(steps.into_iter().collect())
    }

    /// Whether it names the section itself.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Display for FieldPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, step) in self.0.iter().enumerate() {
            if i > 0 {
                f.write_str(".")?;
            }
            match step {
                PathStep::Key(key) => f.write_str(key)?,
                PathStep::Index(index) => write!(f, "{index}")?,
            }
        }
        Ok(())
    }
}

impl Serialize for FieldPath {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

/// Why a config file was rejected, as the config plugin's `ConfigRejected`
/// Fact carries it.
///
/// It holds only locations: line and column numbers, and the file's
/// structural names, its section names, table keys and array indices. It
/// never holds a value from the file, a command's output or a
/// deserializer's message, which could quote a pasted secret into the
/// queue (design-basis:plugins-are-trusted). Its wording is fixed, in its
/// `Display`. The operator sees serde's own message when the application next
/// starts with the file.
///
/// A registration error cannot appear as a reload rejection.
///
/// ```compile_fail
/// use ganzir_configurable::RejectReason::NotLive;
/// ```
///
/// ```
/// use ganzir_configurable::RejectReason::UnknownKey;
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub enum RejectReason {
    /// The file exists but could not be read.
    Unreadable,
    /// The file is not valid TOML.
    Parse {
        /// The line, from 1, if the parser gave one.
        line: Option<usize>,
        /// The column, from 1, if the parser gave one.
        column: Option<usize>,
    },
    /// A section no plugin claims.
    UnknownSection {
        /// The section.
        section: SectionName,
    },
    /// A key the section's config does not have.
    UnknownKey {
        /// The section it is in.
        section: SectionName,
        /// The key.
        key: FieldPath,
    },
    /// A value its field's type rejected, or a required field left out.
    Invalid {
        /// The section.
        section: SectionName,
        /// Where in the section, as far as it is structural: the path ends
        /// before any step that isn't a table key or array index.
        at: FieldPath,
    },
}

impl fmt::Display for RejectReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreadable => f.write_str("the config file could not be read"),
            Self::Parse { line, column } => {
                f.write_str("config file is not valid TOML")?;
                match (line, column) {
                    (Some(line), Some(column)) => write!(f, ": line {line}, column {column}"),
                    _ => Ok(()),
                }
            }
            Self::UnknownSection { section } => {
                write!(
                    f,
                    "[{section}] is not a section any registered plugin reads"
                )
            }
            Self::UnknownKey { section, key } => write!(f, "[{section}] has no key `{key}`"),
            Self::Invalid { section, at } if at.is_empty() => {
                write!(
                    f,
                    "[{section}]: a value in this section is not valid for its field"
                )
            }
            Self::Invalid { section, at } => write!(
                f,
                "[{section}.{at}]: the value at or under `{section}.{at}` is not valid for its field"
            ),
        }
    }
}
