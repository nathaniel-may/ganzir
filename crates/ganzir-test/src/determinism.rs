//! Checking that an application's logic is deterministic: [`check_determinism`]
//! and the one-line [`determinism_test!`](crate::determinism_test), moved
//! here from `ganzir-sim`, whose public API they use.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::{self, Debug};

use ganzir::{AppBuilder, Messages, Plugins, PreflightReport};
use ganzir_ecosystem_sim::Sim;

use ganzir_sim::{Record, Recorder, SimConfig, SimExit, SimRun, run};

/// How many consecutive seeds [`check_determinism`] runs an application under,
/// starting at [`SimConfig::seed`].
pub const DETERMINISM_SEEDS: u64 = 16;

/// How many times [`check_determinism`] runs an application under each seed,
/// unless the caller passes another count. Right for almost every application:
/// the sim's clock is virtual, so a run is cheap.
pub const DEFAULT_RUNS_PER_SEED: u32 = 8;

/// Why [`check_determinism`] found an application not deterministic, or could not
/// check it.
///
/// `#[non_exhaustive]`: a later release may add a variant, so a `match` on it
/// needs a `_` arm.
///
/// The variants that hold two [`SimRun`]s or [`SimExit`]s box them, so the
/// report stays small enough to return in a `Result`.
///
/// Its [`Display`](fmt::Display) is the failure message: what differed and
/// what it means. [`determinism_test!`](crate::determinism_test) prints a
/// [`DeterminismHeader`] above it, saying how to recreate the failure.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum DeterminismReport {
    /// The application failed Preflight, so nothing ran.
    Preflight {
        /// The seed of the run that failed it.
        seed: u64,
        /// What Preflight found.
        report: PreflightReport,
    },
    /// The first run did not reach [`SimExit::Exited`], so the runs could
    /// not be compared to an end.
    NotExited {
        /// The seed of the first run.
        seed: u64,
        /// How it ended instead.
        run: SimRun,
        /// How many choices its trace holds.
        // design-basis:choice-points
        choices: usize,
    },
    /// A run under one seed recorded something different from that seed's
    /// first run.
    RecordDiffers {
        /// The seed both runs used.
        seed: u64,
        /// The index of the run that differed; run 0 is the one it is
        /// compared to.
        run: u32,
        /// The index of the first [`Record`] that differs.
        index: usize,
        /// Run 0's record at `index`, as `Debug` text.
        expected: String,
        /// This run's record at `index`, as `Debug` text.
        actual: String,
        /// How many choices run 0's trace holds.
        // design-basis:choice-points
        choices: usize,
    },
    /// A run under one seed recorded the same things as that seed's first
    /// run, but a different number of them.
    RecordCount {
        /// The seed both runs used.
        seed: u64,
        /// The index of the run that differed.
        run: u32,
        /// How many records run 0 has.
        expected: usize,
        /// How many records this run has.
        actual: usize,
        /// How many choices run 0's trace holds.
        // design-basis:choice-points
        choices: usize,
    },
    /// A run under one seed recorded the same things as that seed's first
    /// run but ended differently.
    RunDiffers {
        /// The seed both runs used.
        seed: u64,
        /// The index of the run that differed.
        run: u32,
        /// How run 0 ended.
        expected: Box<SimRun>,
        /// How this run ended.
        actual: Box<SimRun>,
        /// How many choices run 0's trace holds.
        // design-basis:choice-points
        choices: usize,
    },
    /// Two seeds replayed exactly, each on its own, but exited differently.
    ExitDiffers {
        /// The first seed, whose exit every other seed's is compared to.
        first_seed: u64,
        /// The seed that exited differently.
        seed: u64,
        /// How the first seed exited.
        expected: Box<SimExit>,
        /// How this seed exited.
        actual: Box<SimExit>,
        /// How many choices this seed's trace holds.
        // design-basis:choice-points
        choices: usize,
    },
}

impl DeterminismReport {
    /// The seed to rerun to see this failure.
    #[must_use]
    pub fn seed(&self) -> u64 {
        match self {
            Self::Preflight { seed, .. }
            | Self::NotExited { seed, .. }
            | Self::RecordDiffers { seed, .. }
            | Self::RecordCount { seed, .. }
            | Self::RunDiffers { seed, .. }
            | Self::ExitDiffers { seed, .. } => *seed,
        }
    }

    /// How many choices the trace of the run to rerun holds: the length of
    /// what [`Recorder::choices`] gives, which
    /// [`Replay`](ganzir_sim::Replay) reruns. `None` when nothing
    /// ran.
    #[must_use]
    pub fn choices(&self) -> Option<usize> {
        match self {
            Self::Preflight { .. } => None,
            Self::NotExited { choices, .. }
            | Self::RecordDiffers { choices, .. }
            | Self::RecordCount { choices, .. }
            | Self::RunDiffers { choices, .. }
            | Self::ExitDiffers { choices, .. } => Some(*choices),
        }
    }
}

/// What a within-seed mismatch means, for whoever reads the failure.
const OUTSIDE_WORLD: &str = "\
This is the application's logic, or one of its simulated adapters, depending on \
something it was not given (a real clock, randomness, `HashMap` iteration, \
threads, files or the environment), not a flaky test. Logic takes the time from \
Messages, and a simulated adapter from `cx.now()`. Take random numbers from a \
seeded generator, and use ordered collections such as `BTreeMap`. An adapter \
around something real, such as a database server, is not a simulated adapter: \
test it on the Tokio runtime. It may not fail on every run, so a passing rerun proves \
nothing: rerun the command a few times to watch it fail, then remove the source.";

impl fmt::Display for DeterminismReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Preflight { report, .. } => write!(f, "{report}"),
            Self::NotExited { seed, run, choices } => {
                let reached = match run.exit {
                    SimExit::Exited(_) => "`Exited`",
                    SimExit::Stalled => "`Stalled`",
                    SimExit::StepLimit => "`StepLimit`",
                    SimExit::Diverged(_) => "`Diverged`",
                    _ => "another way",
                };
                write!(
                    f,
                    "the first run, under seed {seed}, ended {reached} instead of exiting ({run}), \
                     after {choices} scheduling choices.\n\n\
                     The application must exit by itself, so its runs can be compared to an end: \
                     set `SimConfig::shutdown_at`, or add a plugin that shuts it down, such as \
                     the signal plugin with `SimSignal`."
                )
            }
            Self::RecordDiffers {
                seed,
                run,
                index,
                expected,
                actual,
                choices,
            } => write!(
                f,
                "seed {seed}, run {run} differs from run 0 at record {index}:\n  \
                 expected: {expected}\n  \
                 actual:   {actual}\n\
                 Run 0 made {choices} scheduling choices.\n\n{OUTSIDE_WORLD}"
            ),
            Self::RecordCount {
                seed,
                run,
                expected,
                actual,
                choices,
            } => write!(
                f,
                "seed {seed}, run {run} recorded {actual} records where run 0 recorded \
                 {expected}; the records they share are equal. Run 0 made {choices} \
                 scheduling choices.\n\n{OUTSIDE_WORLD}"
            ),
            Self::RunDiffers {
                seed,
                run,
                expected,
                actual,
                choices,
            } => write!(
                f,
                "seed {seed}, run {run} recorded the same as run 0 but ended differently:\n  \
                 expected: {expected}\n  \
                 actual:   {actual}\n\
                 Run 0 made {choices} scheduling choices.\n\n{OUTSIDE_WORLD}"
            ),
            Self::ExitDiffers {
                first_seed,
                seed,
                expected,
                actual,
                choices,
            } => write!(
                f,
                "seed {seed} exited differently from seed {first_seed}:\n  \
                 expected: {expected:?}\n  \
                 actual:   {actual:?}\n\
                 Seed {seed}'s run made {choices} scheduling choices.\n\n\
                 Each seed replays exactly, so this is not the outside world: the application \
                 exits differently depending on the order a Fact reaches its handlers, the \
                 order the flows deliver in, or the order plugins' Commands run in, all of \
                 which the seed chooses. The order may change which valid answer a plugin \
                 gets, never how the application ends (design-basis:order-independence, design-basis:choice-points)."
            ),
        }
    }
}

impl core::error::Error for DeterminismReport {}

/// How to recreate a [`check_determinism`] failure: the first lines of the
/// message [`determinism_test!`](crate::determinism_test) panics with, above
/// the [`DeterminismReport`].
///
/// The macro fills it in from its own arguments, so the command and snippet
/// can be pasted as they are. It builds the header in the caller's crate, so
/// the struct is exhaustive and a field added later is a breaking change.
///
/// ```
/// use ganzir_test::DeterminismHeader;
///
/// let header = DeterminismHeader {
///     package: "my-plugin",
///     test: "the_application_is_deterministic",
///     application: "application()",
///     config: "cfg()",
///     seed: 3,
/// };
/// let text = header.to_string();
/// assert!(text.starts_with("application is not deterministic: the_application_is_deterministic\n"));
/// assert!(text.contains("cargo test -p my-plugin the_application_is_deterministic\n"));
/// assert!(text.contains("run(application().build().unwrap(), SimConfig { seed: 3, ..cfg() }, &mut Recorder::new())"));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeterminismHeader<'a> {
    /// The package the test is in, for `cargo test -p`.
    pub package: &'a str,
    /// The test's name.
    pub test: &'a str,
    /// The source text of the expression that builds the application.
    pub application: &'a str,
    /// The source text of the expression that gives the [`SimConfig`].
    pub config: &'a str,
    /// The seed that failed.
    pub seed: u64,
}

impl fmt::Display for DeterminismHeader<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            package,
            test,
            application,
            config,
            seed,
        } = self;
        writeln!(f, "application is not deterministic: {test}")?;
        writeln!(f)?;
        writeln!(f, "Recreate it:")?;
        writeln!(f, "    cargo test -p {package} {test}")?;
        writeln!(f, "Or run the failing seed alone:")?;
        writeln!(
            f,
            "    run({application}.build().unwrap(), SimConfig {{ seed: {seed}, ..{config} }}, &mut Recorder::new())"
        )?;
        writeln!(f)
    }
}

/// A run under one seed, kept to compare that seed's other runs against.
struct Observed<M> {
    run: SimRun,
    records: Vec<Record<M>>,
    /// How many choices the run made: the length of its trace.
    choices: usize,
}

/// Runs `make()` once under `seed`.
fn observe<M, P>(
    make: &impl Fn() -> AppBuilder<Sim, M, P>,
    cfg: SimConfig,
    seed: u64,
) -> Result<Observed<M>, DeterminismReport>
where
    M: Messages,
    P: Plugins<Sim, M>,
{
    let mut rec = Recorder::new();
    let app = make()
        .build()
        .map_err(|report| DeterminismReport::Preflight { seed, report })?;
    let run = run(app, SimConfig { seed, ..cfg }, &mut rec);
    let choices = rec.choices().count();
    Ok(Observed {
        run,
        records: rec.records,
        choices,
    })
}

/// Compares run `index` of `seed` to that seed's first run.
fn compare<M: Debug + PartialEq>(
    seed: u64,
    index: u32,
    first: &Observed<M>,
    this: &Observed<M>,
) -> Result<(), DeterminismReport> {
    let differs = first
        .records
        .iter()
        .zip(&this.records)
        .enumerate()
        .find(|(_, (a, b))| a != b);
    if let Some((at, (expected, actual))) = differs {
        return Err(DeterminismReport::RecordDiffers {
            seed,
            run: index,
            index: at,
            expected: format!("{expected:?}"),
            actual: format!("{actual:?}"),
            choices: first.choices,
        });
    }
    if first.records.len() != this.records.len() {
        return Err(DeterminismReport::RecordCount {
            seed,
            run: index,
            expected: first.records.len(),
            actual: this.records.len(),
            choices: first.choices,
        });
    }
    if first.run != this.run {
        return Err(DeterminismReport::RunDiffers {
            seed,
            run: index,
            expected: Box::new(first.run.clone()),
            actual: Box::new(this.run.clone()),
            choices: first.choices,
        });
    }
    Ok(())
}

/// Checks that the application `make` builds is deterministic under simulation.
///
/// Runs it under each of the [`DETERMINISM_SEEDS`] seeds from
/// [`cfg.seed`](SimConfig::seed) on, `runs_per_seed` times each, calling
/// `make` once per run because [`run`] takes the application by value. `make`
/// gives an [`AppBuilder`], not a built [`App`](ganzir::App), so this reports
/// a wiring mistake as [`DeterminismReport::Preflight`].
/// `runs_per_seed` below 2 is treated as 2: comparing needs two runs.
///
/// - The first run, under the first seed, must end in
///   [`SimExit::Exited`], or nothing else runs.
/// - Within a seed, every run's [`Record`]s (all of them, in order) and
///   [`SimRun`] must equal that seed's first run's. The seed fixes every
///   scheduling choice, so any difference came from outside the Messages.
/// - Across seeds, only the [`SimExit`] must be the same: the choices
///   legitimately change the records.
///
/// A failure names the seed to rerun and how many choices its trace holds
/// ([`DeterminismReport::choices`]). Passing shows only that the run
/// repeats, not that it is right: every run can end in the same
/// [`Miswired`](ganzir::Miswired) exit.
///
/// Prefer [`determinism_test!`](crate::determinism_test), which turns this
/// into a test with a message that says how to recreate a failure.
///
/// # Errors
///
/// Returns the first difference found, as a [`DeterminismReport`]; or
/// [`DeterminismReport::Preflight`] if the application fails Preflight, or
/// [`DeterminismReport::NotExited`] if the first run does not exit.
///
/// # Examples
///
/// ```
/// use ganzir::App;
/// use ganzir_ecosystem_sim::{Sim, VirtualTime};
/// use ganzir_sim::SimConfig;
/// use ganzir_test::{DEFAULT_RUNS_PER_SEED, check_determinism};
/// use ganzir_signal::SignalOutcome;
/// use ganzir_signal_sim::SimSignal;
///
/// ganzir_macros::messages! {
///     pub enum Msg { SignalOutcome(SignalOutcome) }
/// }
///
/// let application = || App::<Sim, Msg>::builder()
///     .add_plugin(ganzir_signal::plugin(SimSignal::at(VirtualTime(1_000))));
/// assert_eq!(check_determinism(application, SimConfig::default(), DEFAULT_RUNS_PER_SEED), Ok(()));
/// ```
// design-basis:order-independence, design-basis:choice-points, design-basis:simulation-replay
pub fn check_determinism<M, P>(
    make: impl Fn() -> AppBuilder<Sim, M, P>,
    cfg: SimConfig,
    runs_per_seed: u32,
) -> Result<(), DeterminismReport>
where
    M: Messages + Debug + PartialEq,
    P: Plugins<Sim, M>,
{
    let runs_per_seed = runs_per_seed.max(2);
    // The first seed and how it exited, once it has run.
    let mut first_exit: Option<(u64, SimExit)> = None;
    for offset in 0..DETERMINISM_SEEDS {
        let seed = cfg.seed.wrapping_add(offset);
        let first = observe(&make, cfg, seed)?;
        if first_exit.is_none() && !matches!(first.run.exit, SimExit::Exited(_)) {
            return Err(DeterminismReport::NotExited {
                seed,
                run: first.run,
                choices: first.choices,
            });
        }
        let (first_seed, expected) =
            first_exit.get_or_insert_with(|| (seed, first.run.exit.clone()));
        // Within the seed first: a seed that does not replay exactly may
        // exit differently for that reason, not because of delivery order.
        for index in 1..runs_per_seed {
            compare(seed, index, &first, &observe(&make, cfg, seed)?)?;
        }
        if *expected != first.run.exit {
            return Err(DeterminismReport::ExitDiffers {
                first_seed: *first_seed,
                seed,
                expected: Box::new(expected.clone()),
                actual: Box::new(first.run.exit),
                choices: first.choices,
            });
        }
    }
    Ok(())
}

/// Generates a `#[test]` named `$name` that checks the application `$application`
/// builds is deterministic, with [`check_determinism`].
///
/// - `$application` is an expression evaluating to an [`AppBuilder`], evaluated
///   again for each run, so pass a constructor call such as `application()`.
/// - `$cfg` is a [`SimConfig`] under which the application exits by itself. Its
///   [`seed`](SimConfig::seed) is the first of the [`DETERMINISM_SEEDS`].
/// - `runs_per_seed = N` overrides how many times each seed runs. The
///   default, [`DEFAULT_RUNS_PER_SEED`], is right for almost every application;
///   lower it only when the test is measurably slow.
///
/// It covers the simulated adapters as well as the logic, so they must be
/// repeatable too. Take the time from `cx.now()`, take random numbers from a
/// seeded generator in the adapter's state, and use ordered collections such as
/// `BTreeMap`. An adapter around something real, such as a database server or a
/// subprocess, isn't a simulated adapter: test it on the Tokio runtime.
///
/// ```text
/// ganzir_test::determinism_test!(the_application_is_deterministic, application(), cfg());
/// ganzir_test::determinism_test!(the_application_is_deterministic, application(), cfg(), runs_per_seed = 2);
/// ```
///
/// # Panics
///
/// The generated test panics when the check fails, with a
/// [`DeterminismHeader`] (the `cargo test -p` command and a snippet that
/// runs the failing seed alone) followed by the [`DeterminismReport`]. If the
/// application fails Preflight, nothing ran, so it panics with only the
/// [`PreflightReport`]'s list. The `panic!` expands in the caller's test crate,
/// never in this one.
///
/// # Examples
///
/// ```
/// use ganzir::{App, AppBuilder, Plugins};
/// use ganzir_ecosystem_sim::{Sim, VirtualTime};
/// use ganzir_sim::SimConfig;
/// use ganzir_test::{DEFAULT_RUNS_PER_SEED, check_determinism};
/// use ganzir_signal::SignalOutcome;
/// use ganzir_signal_sim::SimSignal;
///
/// ganzir_macros::messages! {
///     pub enum Msg { SignalOutcome(SignalOutcome) }
/// }
///
/// fn application() -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>> {
///     App::builder().add_plugin(ganzir_signal::plugin(SimSignal::at(VirtualTime(1_000))))
/// }
///
/// ganzir_test::determinism_test!(the_application_is_deterministic, application(), SimConfig::default());
/// # fn main() {
/// // The generated test passes exactly when this does.
/// assert_eq!(check_determinism(|| application(), SimConfig::default(), DEFAULT_RUNS_PER_SEED), Ok(()));
/// # }
/// ```
#[macro_export]
macro_rules! determinism_test {
    ($name:ident, $application:expr, $cfg:expr, runs_per_seed = $runs:expr $(,)?) => {
        #[test]
        fn $name() {
            if let ::core::result::Result::Err(report) =
                $crate::check_determinism(|| $application, $cfg, $runs)
            {
                // Nothing ran, so there is no seed to rerun.
                if let $crate::DeterminismReport::Preflight { report, .. } = &report {
                    ::core::panic!("{report}");
                }
                let header = $crate::DeterminismHeader {
                    package: ::core::env!("CARGO_PKG_NAME"),
                    test: ::core::stringify!($name),
                    application: ::core::stringify!($application),
                    config: ::core::stringify!($cfg),
                    seed: report.seed(),
                };
                ::core::panic!("{header}{report}");
            }
        }
    };
    ($name:ident, $application:expr, $cfg:expr $(,)?) => {
        $crate::determinism_test!(
            $name,
            $application,
            $cfg,
            runs_per_seed = $crate::DEFAULT_RUNS_PER_SEED
        );
    };
}
