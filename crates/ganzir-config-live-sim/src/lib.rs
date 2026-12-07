//! The config plugin's simulation adapter: a config file whose edits are
//! scripted on the virtual timeline.
//!
//! A watcher serves the registrations bound to one file at startup.
//!
//! ```compile_fail
//! use ganzir_config_live_sim::SimConfigFile;
//! ```
//!
//! # Examples
//!
//! Script a full file revision for one second into the simulation.
//!
//! ```
//! use ganzir_config::{config_section, typed::{TypedLoader, restart_only}};
//! use ganzir_config_live_sim::SimFile;
//! use ganzir_ecosystem_sim::{Sim, VirtualTime};
//!
//! # struct Settings;
//! # config_section! {
//! #     plugin Settings;
//! #     restart struct Startup { port: u16 => "port" default = u16::default }
//! # }
//! let startup = TypedLoader::<Sim, _>::new(restart_only::<Settings, ()>("settings"))?
//!     .start(None)?;
//! let ((), file) = startup.assemble(|_| Ok::<_, core::convert::Infallible>(()))?;
//! let adapter = SimFile::new(file, [(VirtualTime(1_000), Some("[settings]\nport = 8080".into()))]);
//! let _plugin = ganzir_config_live::file_plugin(adapter);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
#![forbid(unsafe_code)]
#![warn(missing_docs)]
#![deny(dead_code)]

use ganzir::Adapter;
use ganzir_config::Document;
use ganzir_config::typed::{BoundFile, Routes};
use ganzir_config_live::{ConfigCommand, FileOutcome};
use ganzir_ecosystem_sim::{Sim, SimCx, VirtualTime};

/// Reloads scripted revisions of one file on the virtual timeline.
pub struct SimFile<R: Routes> {
    file: BoundFile<Sim, R>,
    edits: Vec<(VirtualTime, Option<String>)>,
}

impl<R: Routes> SimFile<R> {
    /// Binds edits to the startup revision without parsing them.
    ///
    /// Each edit gives the full file text, or `None` for a deletion. On
    /// Watch the edits are loaded in time order and scheduled as Outcomes.
    /// An edit already due arrives when watching starts.
    ///
    /// # Examples
    ///
    /// Use `None` to script removal of the file.
    ///
    /// ```
    /// use ganzir_config_live_sim::SimFile;
    /// use ganzir_ecosystem_sim::VirtualTime;
    /// # use ganzir_config::{Document, config_section, typed::{TypedLoader, restart_only}};
    /// # use ganzir_ecosystem_sim::Sim;
    /// # struct Settings;
    /// # config_section! {
    /// #     plugin Settings;
    /// #     restart struct Startup { port: u16 => "port" default = u16::default }
    /// # }
    /// # let document = Document::parse(Some("[settings]\nport = 8080"))?;
    /// # let startup = TypedLoader::<Sim, _>::new(restart_only::<Settings, ()>("settings"))?
    /// #     .start_document(document)?;
    /// # let ((), file) = startup.assemble(|_| Ok::<_, core::convert::Infallible>(()))?;
    ///
    /// let _adapter = SimFile::new(file, [(VirtualTime(2_000), None)]);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn new(
        file: BoundFile<Sim, R>,
        edits: impl IntoIterator<Item = (VirtualTime, Option<String>)>,
    ) -> Self {
        Self {
            file,
            edits: edits.into_iter().collect(),
        }
    }
}

impl<R> Adapter for SimFile<R>
where
    R: Routes,
    R::Update: Clone + std::fmt::Debug + Eq + 'static,
{
    type Ecosystem = Sim;
    type Command = ConfigCommand;
    type Outcome = FileOutcome<R::Update>;

    fn execute(&mut self, cmd: ConfigCommand, cx: &mut SimCx<Self::Outcome>) {
        if cmd == ConfigCommand::Watch {
            self.edits.sort_by_key(|(at, _)| *at);
            for (at, text) in self.edits.drain(..) {
                let document = Document::parse(text.as_deref());
                cx.schedule_at(at, FileOutcome(self.file.reload(document)));
            }
        }
    }
}
