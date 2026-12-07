//! Resolving a [`SecretRef`] where the secret is used, into a [`Secret`]
//! that keeps its value out of everything that persists (design-basis:plugins-are-trusted,
//! design-basis:ganzir-config/secrets-from-commands).

use std::fmt;
use std::io;

use ganzir_configurable::SecretRef;

use crate::run::{RunFailure, run};

/// A value that can overwrite itself with zeros, which a [`Secret`]
/// holding it does when it is dropped.
///
/// Each impl writes over all of its memory, spare capacity included, so a
/// value that was ever longer leaves no tail. The writes are kept with
/// `std::hint::black_box`, which is best effort: safe code has no volatile
/// write.
pub trait Wipe {
    /// Overwrites the value with zeros and leaves it empty.
    fn wipe(&mut self);
}

impl Wipe for Vec<u8> {
    fn wipe(&mut self) {
        // Growing within the capacity never reallocates, so this writes
        // zeros over every byte the buffer owns, spare ones included.
        self.resize(self.capacity(), 0);
        self.fill(0);
        // Keeps the writes: the buffer is freed right after, and without
        // this the compiler may drop them as dead.
        std::hint::black_box(&mut *self);
        self.clear();
    }
}

impl Wipe for String {
    fn wipe(&mut self) {
        let mut bytes = std::mem::take(self).into_bytes();
        bytes.wipe();
    }
}

impl Wipe for Box<str> {
    fn wipe(&mut self) {
        let mut bytes = String::from(std::mem::take(self)).into_bytes();
        bytes.wipe();
    }
}

/// A secret value, such as a token or a private key, resolved from a
/// [`SecretRef`] with [`ResolveSecret::resolve`].
///
/// Its traits limit where the wrapped value can appear:
///
/// - Debug redacts the wrapped value and prints the original command when
///   present. Keep sensitive literals out of that command.
/// - It has no `Serialize` and no `Deserialize`: no config holds one.
/// - It is neither `Clone` nor `Eq`, which every Message must be, so it can
///   never be put in one, and so never reaches the queue (design-basis:plugins-are-trusted).
/// - Dropping it overwrites the value with zeros, as far as safe code can
///   ([`Wipe`]). The wipe covers only the `Secret`'s own buffer.
///
/// The value is read only through [`expose_secret`](Self::expose_secret),
/// so every read is explicit. Resolve it where it is used, typically when
/// `main` builds the adapter that needs it, and pass it to the adapter's
/// constructor.
///
/// ```
/// use ganzir_config::Secret;
///
/// let token = Secret::new(String::from("ghp_fake"));
/// assert_eq!(token.expose_secret(), "ghp_fake");
/// assert_eq!(format!("{token:?}"), "Secret(<redacted>)");
/// ```
pub struct Secret<T: Wipe> {
    value: T,
    /// The command that printed it, when it was resolved from a reference.
    reference: Option<String>,
}

impl<T: Wipe> Secret<T> {
    /// Wraps a value that came from somewhere other than a secret reference,
    /// such as a fake one in a test. It has no reference.
    pub fn new(value: T) -> Self {
        Self {
            value,
            reference: None,
        }
    }

    /// The secret value.
    pub fn expose_secret(&self) -> &T {
        &self.value
    }

    /// Returns the recorded command, or `None` for [`Secret::new`].
    ///
    /// This is the original text, so the caller must keep sensitive literals
    /// out of the command when creating the reference.
    pub fn reference(&self) -> Option<&str> {
        self.reference.as_deref()
    }
}

impl<T: Wipe> Drop for Secret<T> {
    fn drop(&mut self) {
        self.value.wipe();
    }
}

impl<T: Wipe> fmt::Debug for Secret<T> {
    /// A redaction, and the reference if there is one: never the value.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.reference {
            None => f.write_str("Secret(<redacted>)"),
            Some(reference) => write!(f, "Secret(<redacted> from `{reference}`)"),
        }
    }
}

/// Reports which command failed to resolve a secret and why.
///
/// The error carries the original command text. Keep sensitive literals
/// out of that text so the error can be reported without revealing a secret.
#[derive(Debug)]
pub struct ResolveError {
    /// The original command text, which may be displayed when reporting the error.
    pub command: String,
    /// What went wrong.
    pub failure: ResolveFailure,
}

/// What went wrong resolving a secret reference.
#[derive(Debug)]
#[non_exhaustive]
pub enum ResolveFailure {
    /// `sh` could not be started.
    Spawn(io::Error),
    /// The command exited with a non-zero status, or was ended by a signal
    /// (`code` is `None`). Its stdout and stderr are dropped unread: a
    /// secret provider's diagnostics may hold the secret.
    Exit {
        /// The exit code, or `None` if a signal ended it.
        code: Option<i32>,
    },
    /// The command succeeded, but its output is not UTF-8.
    NotUtf8,
    /// The output is not a valid value of the secret's type. The type's own
    /// error is dropped, since it may repeat the value.
    Invalid {
        /// The secret's type.
        type_name: &'static str,
    },
}

impl fmt::Display for ResolveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let command = &self.command;
        match &self.failure {
            ResolveFailure::Spawn(error) => {
                write!(f, "secret `{command}`: could not run `sh`: {error}")
            }
            ResolveFailure::Exit { code } => {
                write!(f, "secret `{command}` ")?;
                match code {
                    Some(code) => write!(f, "exited with status {code}")?,
                    None => write!(f, "was ended by a signal")?,
                }
                write!(
                    f,
                    "; its output isn't kept, since it may hold the secret: \
                     run the command by hand to see why"
                )
            }
            ResolveFailure::NotUtf8 => {
                write!(f, "secret `{command}` printed output that is not UTF-8")
            }
            ResolveFailure::Invalid { type_name } => write!(
                f,
                "secret `{command}` printed a value that is not a valid `{type_name}`"
            ),
        }
    }
}

impl std::error::Error for ResolveError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match &self.failure {
            ResolveFailure::Spawn(error) => Some(error),
            _ => None,
        }
    }
}

/// Resolves a [`SecretRef`]: `ganzir-config`'s half of it, which needs
/// `std`.
///
/// ```
/// use ganzir_config::{ResolveSecret, SecretRef};
///
/// let token = SecretRef::new("printf '%s\\n' ghp_fake");
/// let secret = token.resolve::<String>()?;
/// assert_eq!(secret.expose_secret(), "ghp_fake");
/// assert_eq!(format!("{secret:?}"), "Secret(<redacted> from `printf '%s\\n' ghp_fake`)");
/// # Ok::<(), ganzir_config::ResolveError>(())
/// ```
pub trait ResolveSecret {
    /// Runs the reference's command once through `sh -c`, and gives its
    /// stdout, with the trailing newline trimmed, as a `T`.
    ///
    /// Call it once, at startup, where the secret is used: typically when
    /// `main` builds the adapter that takes it. A reload never calls it.
    ///
    /// # Errors
    ///
    /// A [`ResolveError`] if `sh` can't start, the command fails or is
    /// ended by a signal, its output isn't UTF-8, or `T` rejects it. The
    /// error never holds the command's stdout or stderr.
    ///
    /// The output stays in a buffer `resolve` owns, which it overwrites
    /// with zeros on every path. `T` is built from a borrowed `&str`, so a
    /// conversion never takes the buffer and can't drop it unwiped.
    fn resolve<T: for<'a> TryFrom<&'a str> + Wipe>(&self) -> Result<Secret<T>, ResolveError>;
}

impl ResolveSecret for SecretRef {
    fn resolve<T: for<'a> TryFrom<&'a str> + Wipe>(&self) -> Result<Secret<T>, ResolveError> {
        let failed = |failure| ResolveError {
            command: self.command().to_owned(),
            failure,
        };
        // The type's error is dropped here, since it may repeat the value.
        let value = run(self.command(), |text| T::try_from(text).ok())
            .map_err(|failure| {
                failed(match failure {
                    RunFailure::Spawn(e) => ResolveFailure::Spawn(e),
                    RunFailure::Exit { code } => ResolveFailure::Exit { code },
                    RunFailure::NotUtf8 => ResolveFailure::NotUtf8,
                })
            })?
            .ok_or_else(|| {
                failed(ResolveFailure::Invalid {
                    type_name: std::any::type_name::<T>(),
                })
            })?;
        Ok(Secret {
            value,
            reference: Some(self.command().to_owned()),
        })
    }
}
