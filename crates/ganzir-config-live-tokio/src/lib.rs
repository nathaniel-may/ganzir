//! Reloads the application's config when the watched file changes in a Tokio runtime.
//!
//! Give [`FileWatcher::new`] the startup file's path and its assembled
//! revision, then pair it with [`file_plugin`](ganzir_config_live::file_plugin).
//! When the plugin starts watching, the Adapter registers a filesystem
//! watch and starts a thread to read the file.
//!
//! # Examples
//!
//! Bind a file path to the startup snapshot and pair the watcher with the live-config plugin.
//! The watcher starts on [`ConfigCommand::Watch`].
//!
//! ```
//! use ganzir_config::{Document, config_section, typed::{TypedLoader, restart_only}};
//! use ganzir_config_live::file_plugin;
//! use ganzir_config_live_tokio::FileWatcher;
//! use ganzir_ecosystem_tokio::Tokio;
//!
//! # struct Settings;
//! # config_section! { plugin Settings; restart struct Startup {} }
//! let registration = restart_only::<Settings, ()>("settings");
//! let document = Document::parse(Some("[settings]"))?;
//! let startup = TypedLoader::<Tokio, _>::new(registration)?.start_document(document)?;
//! let ((), file) = startup.assemble(|_| Ok::<_, core::convert::Infallible>(()))?;
//! let _plugin = file_plugin(FileWatcher::new("app.toml", file));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
#![forbid(unsafe_code)]
#![warn(missing_docs)]
#![deny(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use ganzir::{Adapter, Outcome};
use ganzir_config::Document;
use ganzir_config::typed::{BoundFile, Routes};
use ganzir_config_live::{ConfigCommand, FileOutcome};
use ganzir_ecosystem_tokio::{Tokio, TokioCx};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};

/// The quiet period after relevant filesystem events before a reload.
///
/// This groups bursts of events from one save into a single read.
pub const SETTLE: Duration = Duration::from_millis(100);

/// Watches one config file for every registration bound at startup.
///
/// On the first [`ConfigCommand::Watch`], registers a watch on the
/// parent directory so it can observe file replacement as well as writes.
/// It reloads once to pick up changes since startup and again after each
/// burst of relevant events settles for [`SETTLE`]. A failed reload
/// reports a typed [`FileOutcome`]. A failed watch registration is logged
/// and leaves the file unwatched. [`ConfigCommand::Unwatch`] stops watching.
///
/// # Panics
///
/// Executing the watch Command panics if the operating system refuses to
/// start the reload thread.
pub struct FileWatcher<R: Routes> {
    directory: DirectoryWatch,
    file: Option<BoundFile<Tokio, R>>,
}

impl<R: Routes> FileWatcher<R> {
    /// Binds the startup file's `path` to its assembled revision without opening it.
    ///
    /// # Examples
    ///
    /// Pass the application's config path and its assembled startup revision.
    ///
    /// ```
    /// use std::path::Path;
    /// use ganzir_config_live_tokio::FileWatcher;
    /// # use ganzir_config::{config_section, typed::{TypedLoader, restart_only}};
    /// # use ganzir_ecosystem_tokio::Tokio;
    /// # struct Settings;
    /// # config_section! { plugin Settings; restart struct Startup {} }
    /// # let startup = TypedLoader::<Tokio, _>::new(restart_only::<Settings, ()>("settings"))?
    /// #     .start(None)?;
    /// # let ((), file) = startup.assemble(|_| Ok::<_, core::convert::Infallible>(()))?;
    ///
    /// let path = Path::new("app.toml");
    /// let _watcher = FileWatcher::new(path, file);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn new(path: impl Into<PathBuf>, file: BoundFile<Tokio, R>) -> Self {
        Self {
            directory: DirectoryWatch::new(path.into()),
            file: Some(file),
        }
    }
}

impl<R> Adapter for FileWatcher<R>
where
    R: Routes + Send + 'static,
    R::Snapshot: Send + 'static,
    R::Update: Clone + std::fmt::Debug + Eq + Send + 'static,
{
    type Ecosystem = Tokio;
    type Command = ConfigCommand;
    type Outcome = FileOutcome<R::Update>;
    /// Starts or stops the filesystem watch and reports each reload to the runtime.
    ///
    /// # Panics
    ///
    /// Panics if watch registration succeeds but the operating system
    /// refuses to start the reload thread.
    fn execute(&mut self, cmd: ConfigCommand, cx: &mut TokioCx<Self::Outcome>) {
        match cmd {
            ConfigCommand::Watch => {
                if let Some(mut file) = self.file.take() {
                    self.directory.start(cx, move |path| {
                        FileOutcome(file.reload(Document::read(Some(path))))
                    });
                }
            }
            ConfigCommand::Unwatch => self.directory.stop(),
        }
    }
}

struct DirectoryWatch {
    path: PathBuf,
    watcher: Option<RecommendedWatcher>,
}

impl DirectoryWatch {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            watcher: None,
        }
    }

    fn start<O: Outcome + Send>(
        &mut self,
        cx: &mut TokioCx<O>,
        mut read: impl FnMut(&Path) -> O + Send + 'static,
    ) {
        // The watcher's thread only signals; a thread of our own
        // waits for the file to settle, then reloads it, so the
        // blocking read never runs on the runtime's workers.
        let (tx, rx) = mpsc::channel();
        let path = self.path.clone();
        let watched =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| match event {
                Ok(event) if concerns(&event, &path) => drop(tx.send(())),
                Ok(_) => {}
                Err(e) => {
                    tracing::error!(error = %e, "watching the config file failed")
                }
            })
            .and_then(|mut watcher| {
                watcher.watch(directory(&self.path), RecursiveMode::NonRecursive)?;
                Ok(watcher)
            });
        match watched {
            Ok(watcher) => self.watcher = Some(watcher),
            Err(e) => {
                tracing::error!(
                    path = %self.path.display(),
                    error = %e,
                    "cannot watch the config file; live config will not change"
                );
                return;
            }
        }
        let path = self.path.clone();
        let reporter = cx.reporter();
        // Ends when the watcher is dropped, which closes the
        // channel.
        std::thread::spawn(move || {
            // Once at once, for an edit made since `main` loaded
            // the file; an unchanged file reports no change.
            reporter.report(read(&path));
            while rx.recv().is_ok() {
                // A save is often several events, and a write that
                // is not atomic can be read half done: reload once
                // the file has been quiet for `SETTLE`.
                loop {
                    match rx.recv_timeout(SETTLE) {
                        Ok(()) => {}
                        Err(mpsc::RecvTimeoutError::Timeout) => break,
                        Err(mpsc::RecvTimeoutError::Disconnected) => return,
                    }
                }
                reporter.report(read(&path));
            }
        });
    }
    fn stop(&mut self) {
        self.watcher = None;
    }
}

/// The directory holding `path`: `.` for a bare file name.
fn directory(path: &Path) -> &Path {
    match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    }
}

/// Whether `event` may have changed the file at `path`: its contents, or
/// whether it exists. Access alone changes nothing.
fn concerns(event: &notify::Event, path: &Path) -> bool {
    !matches!(event.kind, EventKind::Access(_))
        && event
            .paths
            .iter()
            .any(|p| p.file_name() == path.file_name())
}
