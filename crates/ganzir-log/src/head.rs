//! The head: what the runtime knows about a record, apart from its payload.

use ganzir_run::InstanceId;

/// A record's head: the fields the runtime supplies around a payload.
///
/// Use [`Head::new`] and struct-update syntax to set the optional fields.
/// Text uses `-` for missing sequence, cause, plugin, or Request number
/// after any Request number inferred from the payload. Duration appears
/// in the tail when present, and the instance id appears in JSON. JSON
/// omits fields with no value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Head<'a> {
    /// Unix time in milliseconds, written as UTC with milliseconds.
    pub time_ms: u64,
    /// How severe the record is.
    pub level: Level,
    /// The Envelope's `seq`, for a delivery.
    pub seq: Option<u64>,
    /// The `seq` of the Message being handled when this one was emitted.
    pub cause: Option<u64>,
    /// The plugin the record is about, or `None`, as for a Fact the kernel
    /// sent.
    pub plugin: Option<PluginRef<'a>>,
    /// What the record is.
    pub kind: Kind,
    /// The Request's number, from the route of a Request, Response, Cancel
    /// or Late answer. It wins over a `Reply` found in the payload.
    pub rid: Option<u64>,
    /// How long the Request was open, in milliseconds, on a Response
    /// (a Cancellation included). Written first in the tail.
    pub took_ms: Option<u64>,
    /// The instance the record comes from. JSON carries it; a text line
    /// does not.
    pub instance: Option<InstanceId>,
}

impl Head<'_> {
    /// Creates a head with the supplied time, level, and kind.
    ///
    /// Every optional field starts unset.
    pub fn new(time_ms: u64, level: Level, kind: Kind) -> Self {
        Self {
            time_ms,
            level,
            seq: None,
            cause: None,
            plugin: None,
            kind,
            rid: None,
            took_ms: None,
            instance: None,
        }
    }
}

/// Identifies a plugin by its position in the App and its name.
///
/// Plain values, so a head can be built outside the kernel. The order is
/// what identifies the plugin, since names need not be unique.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PluginRef<'a> {
    /// The plugin's position, counting from zero.
    pub order: usize,
    /// The plugin's name.
    pub name: &'a str,
}

/// How severe a record is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// Written `T` in text and `trace` in JSON.
    Trace,
    /// Written `D` in text and `debug` in JSON.
    Debug,
    /// Written `I` in text and `info` in JSON.
    Info,
    /// Written `W` in text and `warn` in JSON.
    Warn,
    /// Written `E` in text and `error` in JSON.
    Error,
}

impl Level {
    /// The text head's letter.
    pub fn letter(self) -> char {
        match self {
            Level::Trace => 'T',
            Level::Debug => 'D',
            Level::Info => 'I',
            Level::Warn => 'W',
            Level::Error => 'E',
        }
    }

    /// The JSON `level` word.
    pub fn word(self) -> &'static str {
        match self {
            Level::Trace => "trace",
            Level::Debug => "debug",
            Level::Info => "info",
            Level::Warn => "warn",
            Level::Error => "error",
        }
    }
}

/// What a record is. Wider than the kernel's `Kind`: it also names
/// Commands, Cancels, Late answers and adapter lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A Request. Glyph `→`.
    Request,
    /// A Response, or a Cancellation, which arrives on the Response route.
    /// Glyph `←`.
    Response,
    /// A requester's Cancel. Glyph `⊘` (U+2298).
    Cancel,
    /// A Late answer. Glyph `⇠` (U+21E0).
    Late,
    /// A Command, from logic to its adapter. Glyph `↓`.
    Command,
    /// An Outcome, from an adapter back to its logic. Glyph `↑`.
    Outcome,
    /// A Fact. Glyph `•`.
    Fact,
    /// An adapter line, or one of the log's own lines. Glyph `¶`.
    Log,
}

impl Kind {
    /// The text head's glyph.
    pub fn glyph(self) -> char {
        match self {
            Kind::Request => '\u{2192}',
            Kind::Response => '\u{2190}',
            Kind::Cancel => '\u{2298}',
            Kind::Late => '\u{21E0}',
            Kind::Command => '\u{2193}',
            Kind::Outcome => '\u{2191}',
            Kind::Fact => '\u{2022}',
            Kind::Log => '\u{00B6}',
        }
    }

    /// The JSON `kind` word.
    pub fn word(self) -> &'static str {
        match self {
            Kind::Request => "request",
            Kind::Response => "response",
            Kind::Cancel => "cancel",
            Kind::Late => "late",
            Kind::Command => "command",
            Kind::Outcome => "outcome",
            Kind::Fact => "fact",
            Kind::Log => "log",
        }
    }
}
