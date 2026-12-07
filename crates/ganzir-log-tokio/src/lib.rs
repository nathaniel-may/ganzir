//! Send Witness lines and tracing events to stdout and an optional file.
//!
//! [`install`] sets up the subscriber. Give each instance a [`LogSink`]
//! from the returned [`Logging`]. The same sink receives its Witness lines
//! and its adapter events, with a level, format and digest history for each
//! output. Error, warn and info support operation. Debug adds detail for
//! diagnosing bugs, including Messages and Commands at their assigned level.
//! Trace is reserved for developer optimization detail and is unavailable
//! in config.
//!
//! # Examples
//!
//! ```
//! use ganzir_log::LogConfig;
//!
//! let config = LogConfig::default();
//! let logging = ganzir_log_tokio::install(&config)?;
//! let _sink = logging.sink(&config)?;
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
#![forbid(unsafe_code)]
#![deny(dead_code)]
#![warn(missing_docs)]

mod layer;
mod levels;
mod output;

use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use ganzir::Adapter;
use ganzir_ecosystem_tokio::{Tokio, TokioCx};
use ganzir_log::{
    Format, Head, Kind, Level, LogConfig, LogLevels, LogLevelsApplied, Payload, Sink,
};
use ganzir_run::InstanceId;
use tracing::dispatcher::{self, DefaultGuard, Dispatch, SetGlobalDefaultError};
use tracing_subscriber::{Registry, prelude::*};

use layer::{LogLayer, Registration, Routing};
use levels::lock_interest_cache;
use output::Output;

#[doc(inline)]
pub use levels::LevelHandle;

/// Format and writer for one output.
pub type OutputWriter = (Format, Box<dyn Write + Send>);

/// Installs the global subscriber with the configured default outputs.
///
/// The log config sets stdout and file levels. The presence of the legacy
/// environment variable `RUST_LOG` triggers a startup warning. If neither
/// configured output admits warn, the warning goes to stderr.
///
/// # Errors
///
/// Returns [`InstallError::File`] if the file cannot be opened, or
/// [`InstallError::Subscriber`] if the global subscriber is already set.
pub fn install(config: &LogConfig) -> Result<Logging, InstallError> {
    let levels = LevelHandle::new(config.levels(), config.file.is_some());
    let output = production_output(config, levels.clone()).map_err(InstallError::File)?;
    let logging = Logging::new(levels, output);
    dispatcher::set_global_default(logging.dispatch.clone()).map_err(InstallError::Subscriber)?;
    logging.routing.levels.refresh();
    if std::env::var_os("RUST_LOG").is_some() {
        const MESSAGE: &str = "RUST_LOG is ignored. Set [log] level and file-level.";
        let output = &logging.routing.default;
        if output.enabled(Level::Warn) {
            let head = Head::new(output.now_ms(), Level::Warn, Kind::Log);
            output.write(&head, &Payload::adapter_line(MESSAGE, Vec::new()));
        } else {
            let _ = writeln!(io::stderr().lock(), "WARN {MESSAGE}");
        }
    }
    Ok(logging)
}

/// Why the global log could not be installed.
#[derive(Debug)]
pub enum InstallError {
    /// The configured file could not be opened.
    File(io::Error),
    /// The process already has a global subscriber.
    Subscriber(SetGlobalDefaultError),
}

impl std::fmt::Display for InstallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::File(err) => write!(f, "could not open the log file: {err}"),
            Self::Subscriber(err) => write!(f, "could not install the log subscriber: {err}"),
        }
    }
}

impl std::error::Error for InstallError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::File(err) => Some(err),
            Self::Subscriber(err) => Some(err),
        }
    }
}

/// The subscriber and its instance routing table.
pub struct Logging {
    dispatch: Dispatch,
    routing: Arc<Routing>,
}

impl Logging {
    fn new(levels: LevelHandle, default: Output) -> Self {
        let routing = Arc::new(Routing {
            default: Arc::new(default),
            instances: Mutex::new(HashMap::new()),
            levels,
        });
        let dispatch = {
            let _cache = lock_interest_cache();
            Dispatch::new(Registry::default().with(LogLayer {
                routing: Arc::clone(&routing),
            }))
        };
        Self { dispatch, routing }
    }

    /// Builds a subscriber with custom stdout and optional file writers.
    ///
    /// Install it on the current thread with [`Self::set_default`].
    pub fn with_outputs(
        levels: LogLevels,
        clock: impl Fn() -> u64 + Send + Sync + 'static,
        stdout: OutputWriter,
        file: Option<OutputWriter>,
        digest_over: Option<usize>,
    ) -> Self {
        let levels = LevelHandle::new(levels, file.is_some());
        let output = Output::new(clock, stdout, file, digest_over, levels.clone());
        let logging = Self::new(levels, output);
        logging.routing.levels.attach_scoped(&logging.dispatch);
        logging
    }

    /// Returns a handle that applies live levels to this subscriber and its sinks.
    pub fn levels(&self) -> LevelHandle {
        self.routing.levels.clone()
    }

    /// Uses this subscriber on the current thread until the guard is dropped.
    pub fn set_default(&self) -> DefaultGuard {
        let guard = dispatcher::set_default(&self.dispatch);
        self.routing.levels.refresh();
        guard
    }

    /// Opens stdout and the configured file for one instance's Witness.
    ///
    /// The sink shares the subscriber's levels. The config supplies its
    /// writers, formats and digest limit.
    ///
    /// # Errors
    ///
    /// Returns the IO error if the configured file cannot be opened.
    pub fn sink(&self, config: &LogConfig) -> io::Result<LogSink> {
        production_output(config, self.levels()).map(|output| self.make_sink(output))
    }

    /// Builds a sink for one instance with a custom clock and outputs.
    pub fn sink_with_outputs(
        &self,
        clock: impl Fn() -> u64 + Send + Sync + 'static,
        stdout: OutputWriter,
        file: Option<OutputWriter>,
        digest_over: Option<usize>,
    ) -> LogSink {
        self.make_sink(Output::new(clock, stdout, file, digest_over, self.levels()))
    }

    fn make_sink(&self, output: Output) -> LogSink {
        if output.has_file {
            self.routing.levels.add_file();
        }
        LogSink {
            output: Arc::new(output),
            routing: Arc::clone(&self.routing),
            registration: None,
        }
    }
}

fn wall_time_ms() -> u64 {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
}

fn production_output(config: &LogConfig, levels: LevelHandle) -> io::Result<Output> {
    let stdout: OutputWriter = (config.stdout, Box::new(io::stdout()));
    let file: Option<OutputWriter> = if let Some(path) = &config.file {
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        Some((config.file_format, Box::new(file)))
    } else {
        None
    };
    Ok(Output::new(
        wall_time_ms,
        stdout,
        file,
        config.digest_over,
        levels,
    ))
}

/// Applies the log plugin's live levels on tokio.
pub struct TokioLog(LevelHandle);

impl TokioLog {
    /// Connects the adapter to the subscriber and its sinks.
    pub fn new(logging: &Logging) -> Self {
        Self(logging.levels())
    }
}

impl Adapter for TokioLog {
    type Ecosystem = Tokio;
    type Command = LogLevels;
    type Outcome = LogLevelsApplied;

    fn execute(&mut self, levels: LogLevels, cx: &mut TokioCx<LogLevelsApplied>) {
        self.0.set(levels);
        cx.reporter().report(LogLevelsApplied);
    }
}

/// A sink that a log Witness registers for one instance at a time.
pub struct LogSink {
    output: Arc<Output>,
    routing: Arc<Routing>,
    registration: Option<InstanceId>,
}

impl Sink for LogSink {
    fn enabled(&self, level: Level) -> bool {
        self.routing.levels.enabled(level)
    }

    fn now_ms(&self) -> u64 {
        self.output.now_ms()
    }

    fn register(&mut self, instance: InstanceId, roster: &[(usize, &str)]) {
        self.deregister();
        let roster = roster
            .iter()
            .map(|&(id, name)| (id, name.to_owned()))
            .collect();
        let entry = Registration {
            roster,
            output: Arc::clone(&self.output),
        };
        self.routing
            .instances
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(instance, Arc::new(entry));
        self.registration = Some(instance);
    }

    fn deregister(&mut self) {
        if let Some(id) = self.registration.take() {
            let mut table = self
                .routing
                .instances
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if table
                .get(&id)
                .is_some_and(|entry| Arc::ptr_eq(&entry.output, &self.output))
            {
                table.remove(&id);
            }
        }
    }

    fn write(&mut self, head: &Head<'_>, payload: &Payload) {
        self.output.write(head, payload);
    }
}

impl Drop for LogSink {
    fn drop(&mut self) {
        self.deregister();
        if self.output.has_file {
            self.routing.levels.remove_file();
        }
    }
}
