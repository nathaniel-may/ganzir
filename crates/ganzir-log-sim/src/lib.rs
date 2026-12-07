//! Capture deterministic log lines from the simulation runtime.
//!
//! [`install`] scopes the subscriber to the current thread. Give each
//! Witness a sink from [`Installed::capture`], then read the lines from its
//! [`Capture`]. Each capture has its own clock, starting at zero and
//! advancing one millisecond per read. It is independent of virtual time.
//!
//! # Examples
//!
//! ```
//! use ganzir_log::{Format, LogLevels};
//!
//! let logging = ganzir_log_sim::install(LogLevels::default(), Format::Text, None);
//! tracing::info!("ready");
//! assert!(logging.default_capture().lines()[0].contains("ready"));
//! ```
#![forbid(unsafe_code)]
#![deny(dead_code)]
#![warn(missing_docs)]

use std::io::{self, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use ganzir::Adapter;
use ganzir_ecosystem_sim::{Sim, SimCx};
use ganzir_log::{Format, LogLevels, LogLevelsApplied};
use ganzir_log_tokio::{LevelHandle, Logging};
use tracing::dispatcher::DefaultGuard;

#[doc(inline)]
pub use ganzir_log_tokio::LogSink;

/// Installs the scoped subscriber with a stdout capture for untagged events.
///
/// The levels are shared with all instance captures.
pub fn install(levels: LogLevels, format: Format, digest_over: Option<usize>) -> Installed {
    let capture = Capture::default();
    let logging = Logging::with_outputs(
        levels,
        clock(),
        (format, capture.writer()),
        None,
        digest_over,
    );
    let guard = logging.set_default();
    Installed {
        _guard: guard,
        logging,
        capture,
    }
}

/// A scoped subscriber and the capture for events outside any instance.
pub struct Installed {
    _guard: DefaultGuard,
    logging: Logging,
    capture: Capture,
}

impl Installed {
    /// Creates an instance sink and a handle to read its stdout capture.
    pub fn capture(&self, format: Format, digest_over: Option<usize>) -> (LogSink, Capture) {
        let capture = Capture::default();
        let sink =
            self.logging
                .sink_with_outputs(clock(), (format, capture.writer()), None, digest_over);
        (sink, capture)
    }

    /// Creates an instance sink and separate stdout and file captures.
    pub fn capture_with_file(
        &self,
        stdout_format: Format,
        file_format: Format,
        digest_over: Option<usize>,
    ) -> (LogSink, Capture, Capture) {
        let stdout = Capture::default();
        let file = Capture::default();
        let sink = self.logging.sink_with_outputs(
            clock(),
            (stdout_format, stdout.writer()),
            Some((file_format, file.writer())),
            digest_over,
        );
        (sink, stdout, file)
    }

    /// Reads the buffer for events outside any instance.
    pub fn default_capture(&self) -> &Capture {
        &self.capture
    }
}

/// Applies live log levels to a scoped simulation subscriber.
pub struct SimLog(LevelHandle);

impl SimLog {
    /// Connects the adapter to the installed subscriber and its captures.
    pub fn new(installed: &Installed) -> Self {
        Self(installed.logging.levels())
    }
}

impl Adapter for SimLog {
    type Ecosystem = Sim;
    type Command = LogLevels;
    type Outcome = LogLevelsApplied;

    fn execute(&mut self, levels: LogLevels, cx: &mut SimCx<LogLevelsApplied>) {
        self.0.set(levels);
        cx.submit_now(LogLevelsApplied);
    }
}

fn clock() -> impl Fn() -> u64 {
    let counter = AtomicU64::new(0);
    move || counter.fetch_add(1, Ordering::Relaxed)
}

/// The in-memory lines of one log output.
#[derive(Clone, Default)]
pub struct Capture(Arc<Mutex<Vec<String>>>);

impl Capture {
    /// Copies the captured lines in the order they were written.
    pub fn lines(&self) -> Vec<String> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn writer(&self) -> Box<dyn Write + Send> {
        Box::new(CaptureWriter(self.clone()))
    }
}

struct CaptureWriter(Capture);

impl Write for CaptureWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let line = std::str::from_utf8(buf).map_err(io::Error::other)?;
        let line = line
            .strip_suffix('\n')
            .ok_or_else(|| io::Error::other("incomplete log line"))?;
        self.0
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(line.to_owned());
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
