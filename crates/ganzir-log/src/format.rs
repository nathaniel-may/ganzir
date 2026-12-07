//! Which of the two outputs a line is rendered in.

/// The two ways a line is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    /// The text line: a fixed head and a `key=value` tail. The default
    /// for stdout.
    #[default]
    Text,
    /// One JSON object per line. The default for a file.
    Json,
}

/// `Some(Format::Json)` when `args` holds `--json`, `None` otherwise.
///
/// Takes `main`'s arguments as they come, so `std::env::args()` passes
/// directly. It looks for the flag only: the caller applies the result to
/// stdout's format, and the rest of the arguments are its own.
///
/// ```
/// use ganzir_log::{Format, format_from_args};
///
/// assert_eq!(format_from_args(["app", "--json"]), Some(Format::Json));
/// assert_eq!(format_from_args(["app"]), None);
/// ```
pub fn format_from_args<I>(args: I) -> Option<Format>
where
    I: IntoIterator,
    I::Item: AsRef<str>,
{
    args.into_iter()
        .any(|arg| arg.as_ref() == "--json")
        .then_some(Format::Json)
}
