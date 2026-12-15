//! A deterministic simulation runtime: one thread, a virtual clock, and
//! Commands executed right after each delivery.
//!
//! [`run`] drives an [`App`] for the [`Sim`] Ecosystem to completion. The
//! same application and config always produce the same run, so a test
//! can assert on its [`ExitReason`] and on what a [`Recorder`] saw. Its
//! Witness is a [`RunWitness`], told the instance id and the settings and
//! config the run used before the first delivery.
//!
//! Wherever the kernel offers more than one valid next step, the
//! [`Seeded`] scheduler picks one from [`SimConfig::seed`], so a plugin that
//! depends on plugin order fails a sim test. A
//! [`Recorder`] records each choice. [`Recorder::runs`] parses a recording
//! into its [`RecordedRun`]s, and [`run_replay`] reruns one from its runtime
//! config and choices with a [`Replay`], stopping before the first choice
//! the recording does not give.
//!
//! `ganzir-test`'s `check_determinism` and its one-line test,
//! `determinism_test!`, check the other half of that promise, using only
//! this crate's public API: that the application's logic gives the same run
//! every time, so replay and the Witness's record are true.
// design-basis:instance-id, design-basis:order-independence, design-basis:choice-points, design-basis:pure-logic
#![no_std]
#![forbid(unsafe_code)]
#![warn(missing_docs)]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::{self, Debug};

use ganzir::{
    App, ChoicePoint, DriverSettings, Envelope, ExitReason, Messages, Pick, PluginId, Plugins,
    Progress, Roster, Scheduler, Start, Witness,
};
use ganzir_ecosystem_sim::{Sim, SimHub, VirtualDuration, VirtualTime};
use ganzir_run::{DriverDefaults, InstanceId, RunStart, RunWitness, passed_deadline, start_run};

/// Bootstrap config for a simulated instance.
///
/// The default starts at virtual time 0, never requests shutdown itself,
/// and makes every choice with [`Seeded`] from seed 0. Its deadlines and
/// quantum are the [`Sim`] Ecosystem's
/// [`DriverDefaults::default_settings`]: a quantum of 1 and ten
/// virtual seconds for each gated phase. The sim never runs in plugin
/// order.
///
/// A run gives it to its Witness as [`RunStart::runtime`], and a
/// [`Recorder`] keeps it typed for each run, so a recording replays the run
/// ([`RecordedRun::config`]).
///
/// Exhaustive, so it is built with a struct literal that ends
/// `..SimConfig::default()`; a field added later is a breaking change.
// design-basis:instance-id, design-basis:order-independence
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SimConfig {
    /// The settings used by the driver and recorded for replay.
    pub driver: DriverSettings<Sim>,
    /// The virtual time the clock starts at.
    pub start: VirtualTime,
    /// When this runtime enqueues `ShutdownRequested` itself, through
    /// `Driver::request_shutdown`, so a test can stop an application that would
    /// otherwise run forever. Signals are the signal plugin's job,
    /// not this. `None`: never.
    ///
    /// The clock moves only when the application is idle, so a plugin that
    /// stays busy can put off a later time forever. Once the time has come,
    /// staying busy does not put the request off: see [`run`] for what goes
    /// before it.
    // design-basis:holds-gate-phases
    pub shutdown_at: Option<VirtualTime>,
    /// The most driver steps a run may take before it ends with
    /// [`SimExit::StepLimit`], a guard against an application that never goes
    /// idle.
    pub max_steps: u64,
    /// The seed [`Seeded`] draws every choice from: which eligible flow
    /// delivers next, which of a Fact's handlers sees it next, and which
    /// plugin's Command runs next. So a plugin that depends on the order
    /// plugins were added in fails a sim test. The same seed
    /// always gives the same run; run a test under several to cover more
    /// orders. Defaults to 0, which explores like any other seed. During
    /// [`run_replay`], the recorded choices drive scheduling and the seed
    /// supplies the default instance id.
    // design-basis:order-independence, design-basis:choice-points
    pub seed: u64,
    /// An explicit instance id. With `None`, the id comes from [`Self::seed`].
    pub instance: Option<InstanceId>,
}

impl SimConfig {
    /// Returns the explicit instance id or derives it from the seed.
    #[must_use]
    pub fn instance(&self) -> InstanceId {
        self.instance
            .unwrap_or_else(|| InstanceId::from_seed(self.seed))
    }
}

impl Default for SimConfig {
    fn default() -> Self {
        Self {
            driver: Sim::default_settings(),
            start: VirtualTime(0),
            shutdown_at: None,
            max_steps: 1_000_000,
            seed: 0,
            instance: None,
        }
    }
}

/// How a simulated run ended.
///
/// `#[non_exhaustive]`: a later release may add a variant, so a `match` on it
/// needs a `_` arm.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SimExit {
    /// The instance exited, for this reason.
    Exited(ExitReason),
    /// Nothing queued, nothing scheduled, and no deadline to wait for: a
    /// real runtime would wait forever. Usually Running with nothing to stop
    /// it, but also Starting or Stopping held by a Hold that is never
    /// released when that phase has no deadline.
    Stalled,
    /// [`SimConfig::max_steps`] steps passed without the instance exiting.
    StepLimit,
    /// Under [`run_replay`], the run stopped matching its recording. The
    /// run ends at the step that diverged, and nothing from the choice the
    /// recording does not give reaches the Witness; see [`run_replay`].
    Diverged(Divergence),
}

/// The kind of a [`ChoicePoint`], as a [`Record::Chose`] keeps it.
///
/// Exhaustive, like [`ChoicePoint`]: a new kind of choice is a breaking
/// change, so code that matches on it fails to compile rather than mishandle
/// the new kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ChoiceKind {
    /// [`ChoicePoint::Flow`]: which flow delivers next.
    Flow,
    /// [`ChoicePoint::Recipient`]: which of a Fact's handlers sees it next.
    Recipient,
    /// [`ChoicePoint::Command`]: which plugin's Command runs next.
    Command,
}

impl ChoiceKind {
    /// The kind of `point`.
    #[must_use]
    pub fn of(point: &ChoicePoint<'_>) -> Self {
        match point {
            ChoicePoint::Flow { .. } => Self::Flow,
            ChoicePoint::Recipient { .. } => Self::Recipient,
            ChoicePoint::Command { .. } => Self::Command,
        }
    }
}

impl fmt::Display for ChoiceKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Flow => "a flow",
            Self::Recipient => "a recipient",
            Self::Command => "a Command",
        })
    }
}

/// One choice a scheduler made: what a [`Record::Chose`] holds and what a
/// [`Replay`] follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Choice {
    /// The kind of choice point.
    pub kind: ChoiceKind,
    /// How many options it had.
    pub options: u32,
    /// The option picked, counted from 0.
    pub picked: u32,
}

impl Choice {
    /// The choice of `picked` at `point`. A count too big for a `u32`
    /// saturates, which no application reaches.
    #[must_use]
    pub fn new(point: &ChoicePoint<'_>, picked: usize) -> Self {
        Self {
            kind: ChoiceKind::of(point),
            options: u32::try_from(point.len()).unwrap_or(u32::MAX),
            picked: u32::try_from(picked).unwrap_or(u32::MAX),
        }
    }
}

/// Where and how a replayed run stopped matching its recording:
/// [`SimExit::Diverged`].
///
/// `#[non_exhaustive]`: only this runtime builds one, so a later release may
/// add a field.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Divergence {
    /// The driver step, counted from 0, whose delivery or Commands asked for
    /// the choice. For a run that ended with recorded choices left over,
    /// the number of steps it took.
    pub step: u64,
    /// The choice, counted from 0 in the run's sequence of choices.
    pub choice: usize,
    /// What the recording has at that choice; `None` if it had run out.
    pub recorded: Option<Choice>,
    /// The kind and option count the run offered there; `None` if the run
    /// ended without asking for it.
    pub offered: Option<(ChoiceKind, u32)>,
}

impl fmt::Display for Divergence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "replay diverged at step {}, choice {}: ",
            self.step, self.choice
        )?;
        match (self.recorded, self.offered) {
            (Some(c), Some(offered)) if offered == (c.kind, c.options) => {
                return write!(
                    f,
                    "recorded option {} at {} with {} options, which is out of range",
                    c.picked, c.kind, c.options
                );
            }
            _ => {}
        }
        match self.recorded {
            Some(c) => write!(f, "recorded {} of {} options", c.kind, c.options)?,
            None => write!(f, "the recording had no more choices")?,
        }
        match self.offered {
            Some((kind, options)) => write!(f, ", but the run offered {kind} of {options} options"),
            None => write!(f, ", but the run ended without asking for it"),
        }
    }
}

/// One thing a [`Recorder`] saw.
///
/// `#[non_exhaustive]`: a later release may add a variant, so a `match` on it
/// needs a `_` arm.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Record<M> {
    /// The Plugin roster the instance started with, before the
    /// [`RunStarted`](Self::RunStarted) record: each plugin's id and name.
    Started {
        /// The plugins, with their names and type paths, in plugin order.
        roster: Roster,
    },
    /// What the run started with, once, after [`Started`](Self::Started)
    /// and before the first delivery. Each value but the id is
    /// its `Debug` text, so a recording shows what ran and two runs can be
    /// compared; [`RecordedRun::config`] keeps the sim's config typed.
    // design-basis:instance-id
    RunStarted {
        /// The instance's id.
        instance: InstanceId,
        /// The driver's settings as the runtime resolved them.
        settings: String,
        /// The runtime's own config: under this runtime, the [`SimConfig`].
        runtime: String,
        /// The config `main` gave the runtime: `()` for [`run`].
        config: String,
    },
    /// An Envelope, just before it was delivered.
    Delivered(Envelope<M>),
    /// A Command a plugin's logic gave its adapter.
    Commanded {
        /// The plugin whose logic gave it.
        plugin: PluginId,
        /// The Command's `Debug` text. Commands follow from logic, so replay
        /// never needs them back.
        cmd: String,
    },
    /// A choice the scheduler made, where the kernel offered more than one
    /// option ([`Witness::chose`]): just before the driver acted on it.
    Chose {
        /// The kind of choice point.
        kind: ChoiceKind,
        /// How many options it had.
        options: u32,
        /// The option picked, counted from 0.
        picked: u32,
    },
}

/// How a simulated instance ended, and the virtual time it ended at.
///
/// Its [`Display`](fmt::Display) is the [`ExitReason`]'s sentence plus what
/// only the runtime knows: when the run ended and, for a deadline exit, how
/// long the deadline was.
///
/// `#[non_exhaustive]`: only a runtime builds one, so it can report more
/// without breaking callers that read it.
///
/// ```
/// use ganzir::{App, ExitReason};
/// use ganzir_ecosystem_sim::{Sim, VirtualTime};
/// use ganzir_run::NoWitness;
/// use ganzir_sim::{SimConfig, SimExit, run};
///
/// ganzir_macros::messages! { pub enum Msg {} }
///
/// let cfg = SimConfig {
///     shutdown_at: Some(VirtualTime(500)),
///     ..SimConfig::default()
/// };
/// let run = run(App::<Sim, Msg>::builder().build()?, cfg, &mut NoWitness);
/// assert_eq!(run.exit, SimExit::Exited(ExitReason::Clean), "{run}");
/// assert_eq!(run.to_string(), "at 500 ms: exited cleanly");
/// # Ok::<(), ganzir::PreflightReport>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
#[must_use = "a SimRun holds how the run ended, which a test should check"]
pub struct SimRun {
    /// How it ended.
    pub exit: SimExit,
    /// The virtual time when it ended.
    pub now: VirtualTime,
    /// The duration of the deadline that caused the driver to exit, if any.
    pub deadline: Option<VirtualDuration>,
}

impl fmt::Display for SimRun {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "at {} ms: ", self.now.0)?;
        match &self.exit {
            SimExit::Exited(reason) => write!(f, "{reason}")?,
            SimExit::Stalled => write!(f, "stalled, with nothing queued or scheduled")?,
            SimExit::StepLimit => write!(f, "reached the step limit without exiting")?,
            SimExit::Diverged(d) => write!(f, "{d}")?,
        }
        match self.deadline {
            Some(VirtualDuration(ms)) => write!(f, " (deadline {ms} ms)"),
            None => Ok(()),
        }
    }
}

/// A Witness that records everything it sees, in order. Pass one to [`run`]
/// to inspect a run afterward, or pass your own Witness instead.
///
/// `#[non_exhaustive]`, so a later release may add a public field.
///
/// One Recorder can watch several runs: each begins with a
/// [`Record::Started`]. Besides the [`records`](Self::records), it keeps the
/// [`SimConfig`] each run started with, typed, when the runtime was this
/// one, so [`runs`](Self::runs) can replay a run from its records with no
/// parsing of `Debug` text.
// design-basis:instance-id, design-basis:simulation-replay
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Recorder<M> {
    /// Everything seen, in order, across every run.
    pub records: Vec<Record<M>>,
    /// Each run's [`RunStart::runtime`] that was a [`SimConfig`], with the
    /// index in `records` its [`Record::RunStarted`] had when it was
    /// recorded.
    sim_configs: Vec<(usize, SimConfig)>,
}
impl<M> Recorder<M> {
    /// A Recorder that has seen nothing.
    #[must_use]
    pub fn new() -> Self {
        Self {
            records: Vec::new(),
            sim_configs: Vec::new(),
        }
    }
    /// The delivered Envelopes, in delivery order, across every run.
    pub fn delivered(&self) -> impl Iterator<Item = &Envelope<M>> {
        self.records.iter().filter_map(|r| match r {
            Record::Delivered(e) => Some(e),
            Record::Started { .. }
            | Record::RunStarted { .. }
            | Record::Commanded { .. }
            | Record::Chose { .. } => None,
        })
    }
    /// Every choice the scheduler made, in order, across every run. To
    /// replay a run, take it from [`runs`](Self::runs).
    pub fn choices(&self) -> impl Iterator<Item = Choice> + '_ {
        choices(&self.records)
    }

    /// Parses the records into the runs they hold, in order: the way to
    /// replay a recording ([`Replay::from`]).
    ///
    /// A run is the records from one [`Record::Started`] up to the next.
    /// Its [`Record::RunStarted`] must come right after its `Started`, and
    /// only once. A [`RecordedRun`] keeps what those two records hold, and
    /// the [`SimConfig`] the run started with, as fields of its own, and the
    /// rest as [`RunEvent`]s, which cannot hold another start. A Recorder that
    /// has seen nothing holds no runs.
    ///
    /// # Errors
    ///
    /// A [`RecordingError`] naming what is wrong: records before the first
    /// [`Record::Started`], a run whose `RunStarted` is missing or repeated,
    /// or a run with no [`SimConfig`] because it ran under another runtime.
    ///
    /// # Examples
    ///
    /// ```
    /// use ganzir::App;
    /// use ganzir_ecosystem_sim::{Sim, VirtualTime};
    /// use ganzir_sim::{Recorder, SimConfig, run};
    ///
    /// ganzir_macros::messages! { pub enum Msg {} }
    ///
    /// let mut recorder = Recorder::new();
    /// for seed in [1, 2] {
    ///     let cfg = SimConfig { seed, shutdown_at: Some(VirtualTime(10)), ..SimConfig::default() };
    ///     run(App::<Sim, Msg>::builder().build()?, cfg, &mut recorder);
    /// }
    /// let runs = recorder.runs()?;
    /// assert_eq!(runs.len(), 2);
    /// assert_eq!(runs[1].config().seed, 2);
    /// # Ok::<(), Box<dyn core::error::Error>>(())
    /// ```
    // design-basis:simulation-replay, design-basis:parse-once
    pub fn runs(&self) -> Result<Vec<RecordedRun<'_, M>>, RecordingError> {
        let starts: Vec<usize> = self
            .records
            .iter()
            .enumerate()
            .filter_map(|(i, r)| matches!(r, Record::Started { .. }).then_some(i))
            .collect();
        let first = starts.first().copied().unwrap_or(self.records.len());
        if first > 0 {
            return Err(RecordingError::BeforeStart { records: first });
        }
        let ends = starts.iter().skip(1).copied().chain([self.records.len()]);
        starts
            .iter()
            .zip(ends)
            .enumerate()
            .map(|(run, (&start, end))| self.run_at(run, start, end))
            .collect()
    }

    /// Parses run `run`, the records from index `start` (its `Started`) up
    /// to `end`.
    fn run_at(
        &self,
        run: usize,
        start: usize,
        end: usize,
    ) -> Result<RecordedRun<'_, M>, RecordingError> {
        let records = self.records.get(start..end).unwrap_or_default();
        let (
            Some(Record::Started { roster }),
            Some(Record::RunStarted {
                instance,
                settings,
                runtime,
                config,
            }),
        ) = (records.first(), records.get(1))
        else {
            return Err(RecordingError::MissingRunStarted { run });
        };
        // A typed config belongs to this run only if it is the one its
        // `RunStarted` reports. `records` is public, so a caller can move or
        // remove records under the index a config was kept at: look there
        // first, then at every config kept, and never take one whose text
        // differs.
        let at = start.saturating_add(1);
        let reported = |cfg: &SimConfig| format!("{cfg:?}") == *runtime;
        let sim = self
            .sim_configs
            .iter()
            .find(|(i, cfg)| *i == at && reported(cfg))
            .or_else(|| self.sim_configs.iter().find(|(_, cfg)| reported(cfg)))
            .map(|(_, cfg)| *cfg)
            .ok_or(RecordingError::NoSimConfig { run })?;
        let events = records
            .get(2..)
            .unwrap_or_default()
            .iter()
            .map(|r| match r {
                Record::Delivered(env) => Ok(RunEvent::Delivered(env)),
                Record::Commanded { plugin, cmd } => Ok(RunEvent::Commanded {
                    plugin: *plugin,
                    cmd,
                }),
                Record::Chose {
                    kind,
                    options,
                    picked,
                } => Ok(RunEvent::Chose(Choice {
                    kind: *kind,
                    options: *options,
                    picked: *picked,
                })),
                // `runs` split at every `Started`, so only `RunStarted`
                // can repeat here.
                Record::Started { .. } | Record::RunStarted { .. } => {
                    Err(RecordingError::RepeatedRunStarted { run })
                }
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(RecordedRun {
            roster,
            instance: *instance,
            settings,
            runtime,
            main_config: config,
            config: sim,
            events,
        })
    }
}

/// The choices among `records`, in order.
fn choices<M>(records: &[Record<M>]) -> impl Iterator<Item = Choice> + '_ {
    records.iter().filter_map(|r| match *r {
        Record::Chose {
            kind,
            options,
            picked,
        } => Some(Choice {
            kind,
            options,
            picked,
        }),
        _ => None,
    })
}

/// One run out of a [`Recorder`], from [`Recorder::runs`]. Replay it with
/// [`Replay::from`].
///
/// What a run has exactly once is a field of its own: the roster from its
/// [`Record::Started`], what its [`Record::RunStarted`] holds, and the
/// [`SimConfig`] it started with. Everything after is a [`RunEvent`], which
/// has no variant for a start, so a run with two starts cannot be built.
// design-basis:simulation-replay, design-basis:parse-once
#[derive(Debug, PartialEq, Eq)]
pub struct RecordedRun<'a, M> {
    roster: &'a Roster,
    instance: InstanceId,
    settings: &'a str,
    runtime: &'a str,
    main_config: &'a str,
    config: SimConfig,
    events: Vec<RunEvent<'a, M>>,
}

impl<M> Clone for RecordedRun<'_, M> {
    fn clone(&self) -> Self {
        Self {
            events: self.events.clone(),
            ..*self
        }
    }
}

impl<'a, M> RecordedRun<'a, M> {
    /// The Plugin roster the run started with, from its [`Record::Started`].
    #[must_use]
    pub fn roster(&self) -> &'a Roster {
        self.roster
    }

    /// The instance id the run reported in its [`Record::RunStarted`].
    #[must_use]
    pub fn instance(&self) -> InstanceId {
        self.instance
    }

    /// The driver's settings, as the `Debug` text its
    /// [`Record::RunStarted`] holds.
    #[must_use]
    pub fn settings_text(&self) -> &'a str {
        self.settings
    }

    /// The runtime's own config, as the `Debug` text its
    /// [`Record::RunStarted`] holds. [`config`](Self::config) is the same
    /// config, typed.
    #[must_use]
    pub fn runtime_text(&self) -> &'a str {
        self.runtime
    }

    /// The config `main` gave the runtime, as the `Debug` text its
    /// [`Record::RunStarted`] holds: `()` for [`run`].
    #[must_use]
    pub fn config_text(&self) -> &'a str {
        self.main_config
    }

    /// The [`SimConfig`] the run started with.
    #[must_use]
    pub fn config(&self) -> &SimConfig {
        &self.config
    }

    /// What the run's Witness saw after it started, in order.
    #[must_use]
    pub fn events(&self) -> &[RunEvent<'a, M>] {
        &self.events
    }

    /// Every choice the scheduler made in the run, in order: what a
    /// [`Replay`] follows.
    pub fn choices(&self) -> impl Iterator<Item = Choice> + '_ {
        self.events.iter().filter_map(|e| match *e {
            RunEvent::Chose(c) => Some(c),
            RunEvent::Delivered(_) | RunEvent::Commanded { .. } => None,
        })
    }
}

/// One thing a run's Witness saw after the run started: the kinds of
/// [`Record`] a run can hold any number of. Borrowed from the [`Recorder`].
///
/// `#[non_exhaustive]`: a later release may add a variant, so a `match` on it
/// needs a `_` arm.
// design-basis:parse-once
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RunEvent<'a, M> {
    /// [`Record::Delivered`]: an Envelope, just before it was delivered.
    Delivered(&'a Envelope<M>),
    /// [`Record::Commanded`]: a Command a plugin's logic gave its adapter.
    Commanded {
        /// The plugin whose logic gave it.
        plugin: PluginId,
        /// The Command's `Debug` text.
        cmd: &'a str,
    },
    /// [`Record::Chose`]: a choice the scheduler made.
    Chose(Choice),
}

impl<M> Clone for RunEvent<'_, M> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<M> Copy for RunEvent<'_, M> {}

/// What [`Recorder::runs`] found wrong with a recording.
///
/// `#[non_exhaustive]`: a later release may add a variant, so a `match` on it
/// needs a `_` arm.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum RecordingError {
    /// Records came before the first [`Record::Started`], so they belong to
    /// no run.
    BeforeStart {
        /// How many records came before it.
        records: usize,
    },
    /// The record right after the run's [`Record::Started`] is not its
    /// [`Record::RunStarted`], or there is none.
    MissingRunStarted {
        /// The run, counted from 0.
        run: usize,
    },
    /// The run has a second [`Record::RunStarted`].
    RepeatedRunStarted {
        /// The run, counted from 0.
        run: usize,
    },
    /// The run has no [`SimConfig`]: it ran under another runtime, or the
    /// Recorder kept none that its [`Record::RunStarted`] reports.
    NoSimConfig {
        /// The run, counted from 0.
        run: usize,
    },
}

impl fmt::Display for RecordingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BeforeStart { records } => write!(
                f,
                "the recording has {records} records before its first Started, in no run"
            ),
            Self::MissingRunStarted { run } => write!(
                f,
                "run {run} of the recording has no RunStarted right after its Started"
            ),
            Self::RepeatedRunStarted { run } => {
                write!(f, "run {run} of the recording has a second RunStarted")
            }
            Self::NoSimConfig { run } => write!(
                f,
                "run {run} of the recording has no SimConfig: it ran under another runtime"
            ),
        }
    }
}

impl core::error::Error for RecordingError {}
impl<M> Default for Recorder<M> {
    fn default() -> Self {
        Self::new()
    }
}
impl<M: Clone> Witness<M> for Recorder<M> {
    fn started(&mut self, start: &Start<'_>) {
        self.records.push(Record::Started {
            roster: start.roster.clone(),
        });
    }
    fn delivered(&mut self, env: &Envelope<M>) {
        self.records.push(Record::Delivered(env.clone()));
    }
    fn commanded<C: Debug>(&mut self, plugin: PluginId, cmd: &C) {
        self.records.push(Record::Commanded {
            plugin,
            cmd: format!("{cmd:?}"),
        });
    }
    fn chose(&mut self, point: &ChoicePoint<'_>, picked: usize) {
        let Choice {
            kind,
            options,
            picked,
        } = Choice::new(point, picked);
        self.records.push(Record::Chose {
            kind,
            options,
            picked,
        });
    }
}
impl<M: Clone> RunWitness<M> for Recorder<M> {
    fn run_started(&mut self, run: &RunStart<'_>) {
        // Kept even if the caller later moves or removes records: `runs`
        // binds a config only to a run whose `RunStarted` reports it.
        if let Some(cfg) = run.runtime.as_any().downcast_ref::<SimConfig>() {
            self.sim_configs.push((self.records.len(), *cfg));
        }
        self.records.push(Record::RunStarted {
            instance: run.instance,
            settings: format!("{:?}", run.settings),
            runtime: format!("{:?}", run.runtime),
            config: format!("{:?}", run.config),
        });
    }
}

/// The sim's [`Scheduler`]: at each choice point, an option drawn from a
/// splitmix64 stream seeded by [`SimConfig::seed`].
///
/// [`run`] and [`run_with`] use it. The stream depends only on the seed and
/// how many choices came before, so the same application, config and seed give
/// the same run. Changing the stream changes every seeded run, but not its
/// recording: [`run_replay`] reruns a recording from its choices.
// design-basis:order-independence, design-basis:choice-points
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seeded {
    state: u64,
}

impl Seeded {
    /// The stream for `seed`.
    #[must_use]
    pub fn new(seed: u64) -> Self {
        Self {
            state: splitmix64(seed),
        }
    }
}

impl Scheduler for Seeded {
    fn choose(&mut self, point: &ChoicePoint<'_>) -> Pick {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let r = splitmix64(self.state);
        // A slight modulo bias is harmless: only determinism matters.
        let options = u64::try_from(point.len()).unwrap_or(u64::MAX);
        Pick::Index(
            r.checked_rem(options)
                .and_then(|i| usize::try_from(i).ok())
                .unwrap_or(0),
        )
    }
}

/// splitmix64's output function: mixes `x` into a well-spread word.
fn splitmix64(x: u64) -> u64 {
    let mut z = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// The config and [`Scheduler`] for replaying a recorded simulation.
///
/// Build it from a run of a recording with [`From`]: `Replay::from(&run)`,
/// where `run` comes from [`Recorder::runs`]. [`Replay::new`] builds one
/// from any config and choices, such as a trace edited by hand.
///
/// It picks each recorded option in turn, and only while the run asks for
/// the same kind of choice with the same number of options as the recording
/// has there. The first time the run asks for anything else, or for more
/// choices than were recorded, or the recording names an option out of
/// range, it keeps the [`Divergence`] and returns [`Pick::Halt`].
/// [`run_replay`] reports [`SimExit::Diverged`] at that step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replay {
    cfg: SimConfig,
    choices: Vec<Choice>,
    next: usize,
    /// The first divergence: the choice, what was recorded there, and what
    /// the run offered.
    diverged: Option<(usize, Option<Choice>, (ChoiceKind, u32))>,
}

impl Replay {
    /// Replays `choices` in order under the supplied runtime config.
    pub fn new(cfg: SimConfig, choices: impl IntoIterator<Item = Choice>) -> Self {
        Self {
            cfg,
            choices: choices.into_iter().collect(),
            next: 0,
            diverged: None,
        }
    }

    /// Returns the runtime config this replay uses.
    #[must_use]
    pub fn config(&self) -> &SimConfig {
        &self.cfg
    }

    /// How the run diverged from the recording, as of step `step`: a choice
    /// that did not match, or, once the run has `ended`, recorded choices it
    /// never asked for.
    fn divergence(&self, step: u64, ended: bool) -> Option<Divergence> {
        match self.diverged {
            Some((choice, recorded, offered)) => Some(Divergence {
                step,
                choice,
                recorded,
                offered: Some(offered),
            }),
            None if ended && self.next < self.choices.len() => Some(Divergence {
                step,
                choice: self.next,
                recorded: self.choices.get(self.next).copied(),
                offered: None,
            }),
            None => None,
        }
    }
}

impl<M> From<&RecordedRun<'_, M>> for Replay {
    /// Replays `run` under the [`SimConfig`] it started with, following its
    /// choices.
    fn from(run: &RecordedRun<'_, M>) -> Self {
        Self::new(run.config, run.choices())
    }
}

impl Scheduler for Replay {
    fn choose(&mut self, point: &ChoicePoint<'_>) -> Pick {
        if self.diverged.is_some() {
            return Pick::Halt;
        }
        let offered = Choice::new(point, 0);
        let recorded = self.choices.get(self.next).copied();
        match recorded {
            Some(c)
                if c.kind == offered.kind
                    && c.options == offered.options
                    && c.picked < c.options =>
            {
                self.next = self.next.saturating_add(1);
                Pick::Index(usize::try_from(c.picked).unwrap_or(0))
            }
            _ => {
                self.diverged = Some((self.next, recorded, (offered.kind, offered.options)));
                Pick::Halt
            }
        }
    }
}

/// Runs `app` under simulation until it exits, stalls or hits the step
/// limit.
///
/// [`SimConfig::instance()`] resolves the id a plugin can use before the run
/// and the runtime reports to the Witness. `witness` hears [`run_started`](RunWitness::run_started) once,
/// after the roster and before the first delivery, with that id, the
/// settings in `cfg.driver`, `cfg` as the runtime's config, and
/// `()` as `main`'s. Then it sees every Envelope and Command. Each
/// step takes in every Outcome due by then. When idle, the runtime moves
/// the virtual clock to whichever comes first: the next scheduled Outcome,
/// [`SimConfig::shutdown_at`], or the current phase's deadline. An Outcome
/// goes before the shutdown on a tie, but a deadline reached at the same
/// instant as either wins: the driver checks the deadline before it takes
/// anything in.
///
/// A shutdown that is due is also requested while Messages are still being
/// delivered, so a plugin that stays busy cannot hold it off. Everything
/// waiting when it came due goes first, and so does the next Message after
/// that, such as the `Started` that follows the Outcome setup waited on. If
/// Messages are still waiting in Starting when it is requested, the
/// instance skips Running: once setup finishes it goes to Stopping, and if
/// it reaches the deadline that applies first it exits without Stopping. The
/// request does not make a plugin stop sending: one that keeps on after it
/// can still use up [`SimConfig::max_steps`].
///
/// Starting can't fail, since an [`App`] is already checked. Check
/// [`SimRun::exit`] for how the run ended.
///
/// # Examples
///
/// The time and signal plugins, with a simulated Ctrl+C at one second:
///
/// ```
/// use ganzir::{App, ExitReason};
/// use ganzir_ecosystem_sim::{Sim, VirtualTime};
/// use ganzir_sim::{Recorder, SimConfig, SimExit, run};
/// use ganzir_signal::SignalOutcome;
/// use ganzir_signal_sim::SimSignal;
/// use ganzir_time::{TimeIs, TimeOutcome, TimerFired, TimerRequested};
/// use ganzir_time_sim::SimTime;
///
/// ganzir_macros::messages! {
///     pub enum Msg {
///         TimeIs(TimeIs),
///         TimerRequested(TimerRequested),
///         TimerFired(TimerFired),
///         TimeOutcome(TimeOutcome),
///         SignalOutcome(SignalOutcome),
///     }
/// }
///
/// fn main() -> Result<(), Box<dyn core::error::Error>> {
///     let app = App::<Sim, Msg>::builder()
///         .add_plugin(ganzir_time::plugin(SimTime))
///         .add_plugin(ganzir_signal::plugin(SimSignal::at(VirtualTime(1_000))))
///         .build()?;
///     let mut recorder = Recorder::new();
///     let result = run(app, SimConfig::default(), &mut recorder);
///     assert_eq!(result.exit, SimExit::Exited(ExitReason::Clean), "{result}");
///     assert_eq!(result.now, VirtualTime(1_000));
///     Ok(())
/// }
/// ```
///
/// It takes only a built [`App`]. Forgetting
/// [`build`](ganzir::AppBuilder::build) doesn't compile:
///
/// ```compile_fail,E0308
/// use ganzir::App;
/// use ganzir_ecosystem_sim::Sim;
/// use ganzir_run::NoWitness;
/// use ganzir_sim::{SimConfig, run};
///
/// ganzir_macros::messages! { pub enum Msg {} }
///
/// let application = App::<Sim, Msg>::builder();
/// run(application, SimConfig::default(), &mut NoWitness);
/// ```
// design-basis:flows-served-in-turn
pub fn run<M, P, W>(app: App<Sim, M, P>, cfg: SimConfig, witness: &mut W) -> SimRun
where
    M: Messages,
    P: Plugins<Sim, M>,
    W: RunWitness<M>,
{
    run_with(app, cfg, &(), witness)
}

/// Runs a seeded simulation and reports `config` as the bootstrap config.
///
/// The supplied `config` is what the Witness records as `main`'s config.
/// The runtime settings, seed and instance id all come from `cfg`.
/// See [`run`] for how the simulation advances.
pub fn run_with<M, P, W, C>(
    app: App<Sim, M, P>,
    cfg: SimConfig,
    config: &C,
    witness: &mut W,
) -> SimRun
where
    M: Messages,
    P: Plugins<Sim, M>,
    W: RunWitness<M>,
    C: Debug + ?Sized,
{
    run_scheduled(app, cfg, config, witness, &mut Seeded::new(cfg.seed))
}

/// [`run_with`], with `scheduler` making every choice in place of
/// [`Seeded`], such as an adversarial scheduler in a test. If the scheduler
/// returns [`Pick::Halt`], the run ends with [`ExitReason::Halted`] on that step.
///
/// `scheduler` must explore ([`Scheduler::EXPLORES`]), so no caller runs
/// the sim in plugin order by passing
/// [`PluginOrder`](ganzir::PluginOrder):
///
/// ```compile_fail,E0080
/// use ganzir_ecosystem_sim::Sim;
/// use ganzir::{App, PluginOrder};
/// use ganzir_run::NoWitness;
/// use ganzir_sim::{SimConfig, run_scheduled};
///
/// ganzir_macros::messages! { pub enum Msg {} }
///
/// let cfg = SimConfig::default();
/// let app = App::<Sim, Msg>::builder().build().unwrap();
/// let _ = run_scheduled(app, cfg, &(), &mut NoWitness, &mut PluginOrder);
/// ```
// design-basis:order-independence
pub fn run_scheduled<M, P, W, C, S>(
    app: App<Sim, M, P>,
    cfg: SimConfig,
    config: &C,
    witness: &mut W,
    scheduler: &mut S,
) -> SimRun
where
    M: Messages,
    P: Plugins<Sim, M>,
    W: RunWitness<M>,
    C: Debug + ?Sized,
    S: Scheduler,
{
    const {
        assert!(
            S::EXPLORES,
            "run_scheduled needs a scheduler that explores: the sim never runs in plugin order"
        );
    }
    drive(
        app,
        Run {
            cfg,
            config,
            scheduler,
        },
        witness,
        |_, _, _| None,
    )
}

/// Reruns a simulation under the runtime config and choices in `replay`.
///
/// Pass the same application and bootstrap `config` that the original run
/// used. Build `replay` from a [`RecordedRun`] to use that run's settings
/// and instance id.
///
/// A replay fails loudly. If the run asks for a choice whose kind or
/// option count differs from the recording's, for more choices than were
/// recorded, or for an option out of range, it ends with
/// [`SimExit::Diverged`] at that step. So does a run that ends with
/// recorded choices left over.
///
/// Replay halts at the diverged choice before it takes effect. The Witness
/// sees every hook up to the divergence. It sees no [`chose`](Witness::chose)
/// for the diverged choice and no deliveries or Commands from that choice on.
/// No remaining handler or adapter for the step runs after the divergence.
///
/// Replay relies on
/// [simulated adapters having no effects](mod@ganzir_ecosystem_sim#simulated-adapters-have-no-effects).
///
/// # Examples
///
/// ```
/// use ganzir_ecosystem_sim::{Sim, VirtualTime};
/// use ganzir::{App, AppBuilder};
/// use ganzir_sim::{Recorder, Replay, SimConfig, run, run_replay};
/// use ganzir_signal::SignalOutcome;
/// use ganzir_signal_sim::SimSignal;
/// use ganzir_time::{TimeIs, TimeOutcome, TimerFired, TimerRequested};
/// use ganzir_time_sim::SimTime;
///
/// ganzir_macros::messages! {
///     pub enum Msg {
///         TimeIs(TimeIs),
///         TimerRequested(TimerRequested),
///         TimerFired(TimerFired),
///         TimeOutcome(TimeOutcome),
///         SignalOutcome(SignalOutcome),
///     }
/// }
///
/// fn application() -> AppBuilder<Sim, Msg, impl ganzir::Plugins<Sim, Msg>> {
///     App::builder()
///         .add_plugin(ganzir_time::plugin(SimTime))
///         .add_plugin(ganzir_signal::plugin(SimSignal::at(VirtualTime(1_000))))
/// }
///
/// fn main() -> Result<(), Box<dyn core::error::Error>> {
///     let cfg = SimConfig { seed: 7, ..SimConfig::default() };
///     let mut recorded = Recorder::new();
///     run(application().build()?, cfg, &mut recorded);
///
///     let runs = recorded.runs()?;
///     let mut again = Recorder::new();
///     let mut replay = Replay::from(&runs[0]);
///     run_replay(application().build()?, &mut replay, &(), &mut again);
///     assert_eq!(again.runs()?, runs);
///     Ok(())
/// }
/// ```
pub fn run_replay<M, P, W, C>(
    app: App<Sim, M, P>,
    replay: &mut Replay,
    config: &C,
    witness: &mut W,
) -> SimRun
where
    M: Messages,
    P: Plugins<Sim, M>,
    W: RunWitness<M>,
    C: Debug + ?Sized,
{
    drive(
        app,
        Run {
            cfg: *replay.config(),
            config,
            scheduler: replay,
        },
        witness,
        Replay::divergence,
    )
}

/// The Messages that go before a due shutdown: those waiting when it came
/// due.
struct Ahead {
    /// One past the last one's [`seq`](Envelope::seq).
    end: u64,
    /// How many are not delivered yet.
    left: u64,
}

impl Ahead {
    /// Notes the delivery of `seq`. Returns whether the shutdown's turn has
    /// come: all of these went before, and `seq` is a later Message.
    ///
    /// The later one matters on a tie. When the last of these lets the phase
    /// change, the driver delivers `Started` next, before the shutdown.
    fn delivered(&mut self, seq: u64) -> bool {
        if seq < self.end {
            self.left = self.left.saturating_sub(1);
            return false;
        }
        self.left == 0
    }
}

struct Run<'a, C: ?Sized, S> {
    cfg: SimConfig,
    config: &'a C,
    scheduler: &'a mut S,
}

/// Drives the instance and translates replay halts and leftover choices
/// into divergences.
fn drive<M, P, W, C, S>(
    app: App<Sim, M, P>,
    run: Run<'_, C, S>,
    witness: &mut W,
    diverged: impl Fn(&S, u64, bool) -> Option<Divergence>,
) -> SimRun
where
    M: Messages,
    P: Plugins<Sim, M>,
    W: RunWitness<M>,
    C: Debug + ?Sized,
    S: Scheduler,
{
    let Run {
        cfg,
        config,
        scheduler,
    } = run;
    let instance = cfg.instance();
    let span = tracing::trace_span!(target: "ganzir::runtime", "instance", instance = %instance);
    let _entered = span.enter();
    let mut driver = start_run(app, cfg.driver, instance, &cfg, config, witness);
    let mut hub = SimHub::new(cfg.start);
    let mut shutdown_at = cfg.shutdown_at;
    let mut ahead: Option<Ahead> = None;
    // One past the highest `seq` delivered. While the queue is empty, the
    // next Message queued gets it.
    let mut next_seq: u64 = 0;

    let mut passed = None;
    let mut steps = 0;
    let halted = |scheduler: &S, step| {
        diverged(scheduler, step, false)
            .map_or(SimExit::Exited(ExitReason::Halted), SimExit::Diverged)
    };
    let exit = 'run: {
        for step in 0..cfg.max_steps {
            steps = step.saturating_add(1);
            // `now` is the virtual clock; `arrived` is every Outcome due at
            // or before it, in the order scheduled. The driver takes them all
            // in before it delivers, so a busy queue cannot starve the Hub.
            let arrived = hub.take_due();
            if ahead.is_none() && shutdown_at.is_some_and(|s| s <= hub.now()) {
                // The shutdown just came due. The clock moves only when the
                // queue is empty, so all that can be waiting is `arrived`
                // and, on the first step, `Starting`.
                let left = u64::try_from(arrived.len())
                    .unwrap_or(u64::MAX)
                    .saturating_add(u64::from(step == 0));
                ahead = Some(Ahead {
                    end: next_seq.saturating_add(left),
                    left,
                });
            }
            match driver.step(hub.now(), arrived, witness, scheduler) {
                Progress::Delivered { seq } => {
                    next_seq = next_seq.max(seq.saturating_add(1));
                    driver.execute(&mut hub, witness, scheduler);
                    if matches!(driver.exit_reason(), Some(ExitReason::Halted)) {
                        break 'run halted(scheduler, step);
                    }
                    // A busy queue never goes idle, so a due shutdown is
                    // requested here too.
                    if shutdown_at.is_some() && ahead.as_mut().is_some_and(|a| a.delivered(seq)) {
                        shutdown_at = None;
                        driver.request_shutdown();
                    }
                }
                Progress::Exited(ExitReason::Halted) => break 'run halted(scheduler, step),
                Progress::Exited(r) => {
                    passed = passed_deadline(&r, &cfg.driver);
                    break 'run SimExit::Exited(r);
                }
                // Nothing to deliver. `wake_at` is the phase's deadline, if
                // it has one. Move the clock to whichever comes first: the
                // next Outcome, the shutdown, or the deadline. The next step
                // checks the deadline before it takes in the Outcome, so a
                // deadline at the same instant wins either tie.
                Progress::Idle { wake_at } => {
                    let not_after =
                        |t: VirtualTime, other: Option<VirtualTime>| other.is_none_or(|o| t <= o);
                    match (hub.next_at(), shutdown_at, wake_at) {
                        (Some(at), s, d) if not_after(at, s) && not_after(at, d) => {
                            hub.advance_to(at);
                        }
                        (_, Some(s), d) if not_after(s, d) => {
                            hub.advance_to(s);
                            shutdown_at = None;
                            driver.request_shutdown();
                        }
                        (_, _, Some(d)) => hub.advance_to(d),
                        // Nothing scheduled, no shutdown, no deadline: the
                        // run is stuck.
                        (_, _, None) => break 'run SimExit::Stalled,
                    }
                }
            }
        }
        SimExit::StepLimit
    };
    // A run that ended with recorded choices left over diverged too.
    let exit = if matches!(exit, SimExit::Diverged(_)) {
        exit
    } else {
        diverged(scheduler, steps, true).map_or(exit, SimExit::Diverged)
    };
    SimRun {
        exit,
        now: hub.now(),
        deadline: passed,
    }
}

#[cfg(test)]
mod tests {
    use alloc::string::ToString;
    use alloc::vec::Vec;

    use ganzir::ExitReason;
    use ganzir_ecosystem_sim::{VirtualDuration, VirtualTime};

    use super::{SimExit, SimRun};

    #[test]
    fn a_deadline_exit_names_the_deadline() {
        let run = SimRun {
            exit: SimExit::Exited(ExitReason::StartupDeadlineExceeded {
                outstanding: Vec::new(),
            }),
            now: VirtualTime(500),
            deadline: Some(VirtualDuration(500)),
        };
        assert_eq!(
            run.to_string(),
            "at 500 ms: Starting's deadline passed with no Hold outstanding (deadline 500 ms)"
        );
    }
}
