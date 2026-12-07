//! [`Derived`]: a config value a command prints, named by the command and
//! run where it is used (design-basis:ganzir-config/secrets-from-commands).

use alloc::string::String;
use core::fmt;
use core::hash::{Hash, Hasher};
use core::marker::PhantomData;

use serde::de::{Deserialize, Deserializer};
use serde::ser::{Serialize, SerializeStruct, Serializer};

use crate::command_table;

/// What a user writes in a config file for a derived value.
const HOW_TO_GIVE_ONE: &str = "a derived value is given as \
    `{ command = \"<command>\" }`, whose command prints it; \
    never as a plain value, and never as `{ secret = … }`: \
    a secret is a `SecretRef` field";

/// A derived value: the command that prints a config value of type `T`,
/// such as a port or a list of hosts, and not the value itself.
///
/// A plugin's config names a field `Derived<T>` when its value comes from
/// a command, and a user gives it as one:
///
/// ```toml
/// [github]
/// owner = { command = "git config github.user" }
/// ```
///
/// A field is either a literal `T` or a `Derived<T>`. The plugin chooses
/// in its types, and nothing in the loader decides whether a value is a
/// command. Only `{ command = "<command>" }` deserializes as a
/// `Derived<T>`: a plain value, any other table, an extra key, a command
/// that isn't a string and a `{ secret = … }` are load errors that say
/// how to give one, and never repeat the value they were given.
///
/// Loading the config runs nothing: the field holds the command's text.
/// The value is derived where it is used, typically when `main` builds
/// the adapter that needs it, with `ganzir-config`'s
/// `ResolveDerived::resolve`, or `resolve_with` and a parser of the
/// plugin's own.
///
/// Which to choose:
///
/// - A **literal `T`** for a value the operator writes in the file.
/// - A **`Derived<T>`** for a value a command prints, which isn't secret.
///   Its output is an ordinary value: a parse error may quote it.
/// - A **[`SecretRef`](crate::SecretRef)** for a command that prints a secret
///   such as a token. `ganzir-config`'s `ResolveSecret::resolve` wraps the value
///   in a `Secret` with redacted Debug output and omits the command's output
///   from resolution errors.
///
/// The command text in a `Derived<T>` is ordinary config. It is
/// recorded as itself, `{ command = "<command>" }`, and compared on reload
/// like any other value. Like a `SecretRef`, it belongs in a plugin's
/// [`Configurable::Config`](crate::Configurable::Config), so a changed
/// command takes effect on restart and a reload runs nothing. Never put
/// one in a [`LiveConfigurable::Live`](crate::LiveConfigurable::Live)
/// type, nor under a top-level key that a `Live` field reads: a live key
/// is applied as a whole, so a changed command there would be reported as
/// live, with no `TakesEffectOnRestart`. Nothing enforces this for you.
///
/// `T` is only a marker: a `Derived<T>` is `Debug`, `Clone`, `Eq`, `Hash`
/// and `Serialize` whatever `T` is.
///
/// ```
/// use ganzir_configurable::{Derived, config_section};
///
/// pub struct Server;
/// config_section! {
///     plugin Server;
///     restart pub struct ServerConfig {
///         pub port: Derived<u16> => "port",
///     }
/// }
///
/// let port = Derived::<u16>::new("printenv PORT");
/// assert_eq!(port.command(), "printenv PORT");
/// ```
pub struct Derived<T> {
    /// The command, serialized under the key the file writes it with.
    command: String,
    _value: PhantomData<T>,
}

impl<T> Derived<T> {
    /// A derived value that `command` prints.
    pub fn new(command: impl Into<String>) -> Self {
        Self {
            command: command.into(),
            _value: PhantomData,
        }
    }

    /// Returns the original command text used to resolve the value.
    pub fn command(&self) -> &str {
        &self.command
    }
}

// By hand rather than derived, so none of them needs a bound on `T`.

impl<T> fmt::Debug for Derived<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Derived")
            .field("command", &self.command)
            .finish()
    }
}

impl<T> Clone for Derived<T> {
    fn clone(&self) -> Self {
        Self::new(self.command.clone())
    }
}

impl<T> PartialEq for Derived<T> {
    fn eq(&self, other: &Self) -> bool {
        self.command == other.command
    }
}

impl<T> Eq for Derived<T> {}

impl<T> Hash for Derived<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.command.hash(state);
    }
}

impl<T> Serialize for Derived<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut table = serializer.serialize_struct("Derived", 1)?;
        table.serialize_field("command", &self.command)?;
        table.end()
    }
}

impl<'de, T> Deserialize<'de> for Derived<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        command_table::deserialize(deserializer, "command", HOW_TO_GIVE_ONE).map(Self::new)
    }
}
