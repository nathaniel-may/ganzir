//! Record a Ganzir instance's Messages, Commands, and adapter events.
//!
//! The format is defined by design-basis:ganzir-log/log-format.
//! Attach a [`LogWitness`] to a runtime to log its Messages and Commands.
//! The runtime-specific log crates supply sinks and collect adapter events.
//!
//! In `[log]`, `level` sets the stdout threshold (default `info`) and
//! `file-level` sets the file threshold (default `debug`). Error, warn and
//! info cover operation. Debug adds detail for finding the root cause of a bug,
//! including every Message and Command at its assigned level. Trace is reserved
//! for developer optimization detail and is unavailable in config.
//!
//! With the config plugin, [`Log`] applies changes to the two levels through
//! its adapter. Edits to `file`, `stdout`, `file-format` and `digest-over`
//! take effect on restart.
//!
//! A record is a [`Head`] plus a [`Payload`]. The head holds what the
//! runtime knows about a delivery: the time, the level, `seq`, `cause`, the
//! plugin, the [`Kind`], the RID, `took` and the instance id. The payload is
//! the Message, Command or adapter line itself, built from any
//! [`serde::Serialize`] value with [`Payload::from_serialize`], or from an
//! adapter line's text and fields with [`Payload::adapter_line`].
//! [`render`] turns the two into one line in the selected [`Format`].
//!
//! # Examples
//!
//! ```
//! use ganzir_log::{Format, Head, Kind, Level, Payload, PluginRef, render};
//!
//! #[derive(serde::Serialize)]
//! enum When {
//!     After(u64),
//! }
//! #[derive(serde::Serialize)]
//! struct TimerRequested {
//!     when: When,
//! }
//! #[derive(serde::Serialize)]
//! enum Msg {
//!     TimerRequested(TimerRequested),
//! }
//!
//! let payload = Payload::from_serialize(&Msg::TimerRequested(TimerRequested {
//!     when: When::After(60_000),
//! }))?;
//! let head = Head {
//!     seq: Some(85),
//!     cause: Some(84),
//!     plugin: Some(PluginRef { order: 3, name: "demo" }),
//!     rid: Some(22),
//!     ..Head::new(1_795_327_837_882, Level::Debug, Kind::Request)
//! };
//! let text = render(Format::Text, &head, &payload, None)?;
//! assert_eq!(
//!     text.line,
//!     "2026-11-22T06:10:37.882Z D #85 84 3:demo → TimerRequested r22 when.After=60000",
//! );
//! let json = render(Format::Json, &head, &payload, None)?;
//! assert_eq!(
//!     json.line,
//!     r#"{"ts":"2026-11-22T06:10:37.882Z","level":"debug","seq":85,"cause":84,"plugin":"3:demo","kind":"request","name":"TimerRequested","rid":22,"msg":{"when":{"After":60000}}}"#,
//! );
//! # Ok::<(), ganzir_log::Error>(())
//! ```
//!
//! The Witness holds the Command registry. The rendering functions are
//! deterministic and free of IO. They take no clock and keep no state.
//! The sink holds the digest history ([`DigestOver`]).
//!
//! # `Result`
//!
//! A `Result` is recognised by serde's own shape: a newtype variant named
//! `Ok` or `Err` of an enum named `Result`. A payload's own enum named
//! `Result` with `Ok` and `Err` newtype variants is treated the same way:
//! `Ok` is transparent, `Err` becomes the key `err`, and NAME's descent stops
//! at either.

#![no_std]
#![forbid(unsafe_code)]
#![deny(dead_code)]
#![warn(missing_docs)]

extern crate alloc;

mod config;
mod digest;
mod format;
mod head;
mod json;
mod live;
mod scalar;
mod ser;
mod startup;
mod text;
mod time;
mod value;
mod witness;

pub use config::{LogConfig, LogLevel, LogLevels};
pub use digest::{DigestOver, DigestReport, report_line};
pub use format::{Format, format_from_args};
pub use head::{Head, Kind, Level, PluginRef};
pub use live::{Log, LogLevelsApplied, plugin};
pub use startup::{LOG_FORMAT, roster_line, run_line};
pub use time::format_time;
pub use value::{Error, Key, Name, Payload, Value};
pub use witness::{AllCommandsSerialize, LogWitness, Sink};

use alloc::string::String;
use alloc::vec::Vec;

/// One rendered line, and the digests it introduced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rendered {
    /// The line, with no trailing newline. A text line is always one line,
    /// and a JSON line is one object.
    pub line: String,
    /// The digests this line used that were not yet in the
    /// [`DigestOver`]'s `seen` set, in the order they appear. Each is now
    /// in `seen`. Log each once, at info, with [`report_line`]. Empty
    /// without a [`DigestOver`].
    pub reports: Vec<DigestReport>,
}

/// Renders one record in `format`.
///
/// With a [`DigestOver`], every string value longer than its limit is
/// written as a digest, and each digest not yet in its `seen` set is
/// added to it and returned in [`Rendered::reports`].
///
/// # Errors
///
/// The current formats do not return errors for a constructed [`Payload`].
/// Invalid serialized inputs are reported by [`Payload::from_serialize`].
pub fn render(
    format: Format,
    head: &Head<'_>,
    payload: &Payload,
    digest: Option<&mut DigestOver>,
) -> Result<Rendered, Error> {
    if let Some(line) = payload.startup_line(format, head) {
        return Ok(Rendered {
            line,
            reports: Vec::new(),
        });
    }
    let mut reports = Vec::new();
    let mut digests = digest::Digests::new(digest, &mut reports);
    let line = match format {
        Format::Text => text::line(head, payload, &mut digests),
        Format::Json => json::line(head, payload, &mut digests),
    }?;
    Ok(Rendered { line, reports })
}
