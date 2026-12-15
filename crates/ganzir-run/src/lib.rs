//! Shared startup, deadline reporting and Witness hooks for Ganzir runtimes.
//!
//! - [`start_run`] starts an application's driver and reports what the runtime
//!   started with.
//! - [`passed_deadline`] reports the duration of the deadline that ended a run.
//! - [`InstanceId`], the label of one application instance. An application's `main`
//!   makes it once, hands it to any plugin that wants it, and passes it to
//!   the runtime.
//! - [`RunWitness`], a [`Witness`] that also hears
//!   [`run_started`](RunWitness::run_started): the instance id, the
//!   [`DriverSettings`] the runtime actually
//!   used, the runtime's own config, and `main`'s config, in a [`RunStart`].
//!   Every first-party runtime takes one.
//! - [`NoWitness`], the Witness that sees nothing.
//! - [`DriverDefaults`], the defaults a first-party Ecosystem gives the
//!   driver's settings, which the kernel requires and does not supply.
//!
//! The kernel has no part in this: no plugin breaks if two runtimes make
//! ids, report their settings or choose their defaults differently, so it
//! all lives here.
//!
//! ```
//! use ganzir_run::InstanceId;
//!
//! // Under the sim, the id comes from the seed, so a run replays exactly.
//! let id = InstanceId::from_seed(7);
//! assert_eq!(id, InstanceId::from_seed(7));
//! assert_ne!(id, InstanceId::from_seed(8));
//! assert_eq!(id.as_uuid().get_version_num(), 4);
//! ```
// design-basis:admission
#![no_std]
#![forbid(unsafe_code)]
#![warn(missing_docs)]

use core::any::Any;
use core::fmt::{self, Debug};
use core::num::NonZeroU32;

use ganzir::{
    App, ChoicePoint, Driver, DriverSettings, Ecosystem, Envelope, ExitReason, Messages, PluginId,
    Plugins, Start, Witness,
};
use uuid::{Builder, Uuid};

/// The identifier of one application instance: a version 4 UUID. It means
/// nothing except as a label.
///
/// An application's `main` makes it once before it builds the application, passes it
/// to every plugin constructor that wants it, and passes it to the runtime,
/// which gives it to every [`RunWitness`] in [`RunStart::instance`]. In
/// production that is `InstanceId::random()` (with the `random` feature),
/// so every start gets a fresh id, a restart included. The sim derives it
/// from its seed with [`from_seed`](Self::from_seed), so the same seed
/// always gives the same id. Any other id, such as a v7 UUID or a ULID's
/// 128 bits, comes in through [`from_uuid`](Self::from_uuid).
///
/// Its [`Display`](fmt::Display) is the lowercase hyphenated form, such as
/// `67e55044-10b1-426f-9247-bb680e5fe0c8`. It is not `Ord`: ids are
/// labels, and their order means nothing.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct InstanceId(Uuid);

/// What [`InstanceId::from_seed`] XORs into the seed before expanding it:
/// the ASCII bytes of `"instance"`. It keeps the id independent of anything
/// else derived from the same seed, such as the sim's `Seeded` scheduler.
const SEED_TAG: u64 = 0x696E_7374_616E_6365;

impl InstanceId {
    /// The id for `uuid`, whatever its version.
    #[must_use]
    pub fn from_uuid(uuid: Uuid) -> Self {
        Self(uuid)
    }

    /// The id as a [`Uuid`].
    #[must_use]
    pub fn as_uuid(self) -> Uuid {
        self.0
    }

    /// A version 4 id derived from `seed` alone, as the sim's `run` makes
    /// one from `SimConfig::seed`.
    ///
    /// `seed` is combined by XOR with a fixed tag, `0x696E_7374_616E_6365` (the ASCII
    /// bytes of `"instance"`), so the id is independent of the sim's
    /// `Seeded` scheduler from the same seed. It is then expanded to 16 bytes
    /// with the PCG32 stream `rand_core`'s default
    /// `SeedableRng::seed_from_u64` uses, reimplemented here, and only the
    /// version and variant bits are set, as `uuid`'s
    /// [`Builder::from_random_bytes`] does.
    ///
    /// A recording keeps the id, and replay derives it again from the seed,
    /// so **changing what this returns for any seed breaks replay of every
    /// old recording**. Test vectors pin it.
    #[must_use]
    pub fn from_seed(seed: u64) -> Self {
        let mut state = seed ^ SEED_TAG;
        // Four 32-bit outputs, each written little-endian in turn: the same
        // 16 bytes `seed_from_u64` fills a `[u8; 16]` seed with.
        let mut bits = 0u128;
        for word in 0..4 {
            bits |= u128::from(pcg32(&mut state)) << (32 * word);
        }
        Self(Builder::from_random_bytes(bits.to_le_bytes()).into_uuid())
    }

    /// A fresh version 4 id from the operating system's random-number
    /// generator, through `getrandom`, as `uuid`'s `Uuid::new_v4` makes
    /// one. What an application's `main` normally passes the tokio runtime.
    ///
    /// # Errors
    ///
    /// [`RandomError`] if the generator fails. It never panics.
    #[cfg(feature = "random")]
    pub fn random() -> Result<Self, RandomError> {
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes).map_err(RandomError)?;
        Ok(Self(Builder::from_random_bytes(bytes).into_uuid()))
    }
}

// Adapted from `rand_core` (The Rand Project Developers, MIT OR Apache-2.0),
// used here under its MIT license, whose notice follows:
//
// Copyright (c) 2018-2026 The Rand Project Developers
//
// Permission is hereby granted, free of charge, to any person obtaining a
// copy of this software and associated documentation files (the "Software"),
// to deal in the Software without restriction, including without limitation
// the rights to use, copy, modify, merge, publish, distribute, sublicense,
// and/or sell copies of the Software, and to permit persons to whom the
// Software is furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in
// all copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL
// THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
// FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
// DEALINGS IN THE SOFTWARE.
/// One step of `rand_core`'s `seed_from_u64` expansion: advance the PCG32
/// state, then apply PCG's XSH RR output function.
fn pcg32(state: &mut u64) -> u32 {
    const MUL: u64 = 0x5851_F42D_4C95_7F2D;
    const INC: u64 = 0xA176_54E4_6FBE_17F3;
    *state = state.wrapping_mul(MUL).wrapping_add(INC);
    let s = *state;
    // Truncation to the low 32 bits is the output function's.
    #[allow(clippy::cast_possible_truncation, reason = "PCG's output function")]
    let xorshifted = (((s >> 18) ^ s) >> 27) as u32;
    #[allow(clippy::cast_possible_truncation, reason = "the top five bits")]
    let rot = (s >> 59) as u32;
    xorshifted.rotate_right(rot)
}

impl fmt::Display for InstanceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

/// [`InstanceId::random`] failed: the operating system's random-number
/// generator could not be read.
///
/// Opaque: its [`Display`](fmt::Display) says why, and nothing else about
/// the generator is part of this crate's API.
#[cfg(feature = "random")]
#[derive(Debug)]
pub struct RandomError(getrandom::Error);

#[cfg(feature = "random")]
impl fmt::Display for RandomError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "could not make a random instance id: {}", self.0)
    }
}

#[cfg(feature = "random")]
impl core::error::Error for RandomError {}

/// A runtime's own resolved config, as [`RunStart::runtime`] carries it:
/// anything `Debug` and `'static`.
///
/// A Witness that knows which runtime it runs under reads the typed value
/// back through [`as_any`](Self::as_any), for replay, instead of parsing
/// its `Debug` text, which has no stable format. The blanket impl covers
/// every `T: Debug + Any`, so a runtime implements nothing.
///
/// ```
/// use ganzir_run::RuntimeConfig;
///
/// #[derive(Debug, PartialEq)]
/// struct MyRuntimeConfig { workers: u32 }
///
/// let cfg = MyRuntimeConfig { workers: 4 };
/// let runtime: &dyn RuntimeConfig = &cfg;
/// assert_eq!(
///     runtime.as_any().downcast_ref::<MyRuntimeConfig>(),
///     Some(&MyRuntimeConfig { workers: 4 }),
/// );
/// ```
pub trait RuntimeConfig: Debug + Any {
    /// The config as [`Any`], to downcast to the runtime's config type.
    fn as_any(&self) -> &dyn Any;
}

impl<T: Debug + Any> RuntimeConfig for T {
    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// What a runtime gives every [`RunWitness`] once, through
/// [`run_started`](RunWitness::run_started), when a run starts.
///
/// It is for runtimes: `#[non_exhaustive]`, so only
/// [`new`](Self::new) builds one, and a field can be added without breaking
/// a Witness. Every value in it is what the runtime actually used, after its
/// own overrides, so a recording of it replays the run.
// design-basis:instance-id
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct RunStart<'a> {
    /// The instance's id, as `main` made it, or as the sim derived it from
    /// its seed.
    pub instance: InstanceId,
    /// The [`DriverSettings`] the runtime
    /// passed to [`Driver::start`](ganzir::Driver::start), after its
    /// own overrides.
    pub settings: &'a dyn Debug,
    /// The runtime's own resolved config, such as the sim's `SimConfig` or
    /// tokio's `TokioConfig`. A Witness that knows the runtime reads it
    /// back typed through [`RuntimeConfig::as_any`].
    pub runtime: &'a dyn RuntimeConfig,
    /// The config `main` loaded and gave the runtime, or `&()`.
    pub config: &'a dyn Debug,
}

impl<'a> RunStart<'a> {
    /// What a runtime passes [`RunWitness::run_started`]: the instance id,
    /// the settings it gave the driver, its own config, and `main`'s.
    pub fn new(
        instance: InstanceId,
        settings: &'a dyn Debug,
        runtime: &'a dyn RuntimeConfig,
        config: &'a dyn Debug,
    ) -> Self {
        Self {
            instance,
            settings,
            runtime,
            config,
        }
    }
}

/// A [`Witness`] that also hears what a runtime resolved when a run starts.
/// Every first-party runtime takes one.
///
/// The order a runtime follows is:
///
/// 1. The runtime turns its [`App`] into a [`Driver`] (`App::into_driver`).
/// 2. [`Driver::start`](ganzir::Driver::start) calls
///    [`Witness::started`] with the roster.
/// 3. The runtime calls [`run_started`](Self::run_started) once.
/// 4. The first step runs, and with it the first
///    [`delivered`](Witness::delivered).
///
/// `run_started` has no default body, so every Witness writes one, even an
/// empty one. That is what makes a wrapper Witness forward it: a Witness
/// that wraps others, such as one that tees to two, must call
/// `run_started` on each, or the record of what ran never reaches them.
/// Every hook of the kernel's [`Witness`] is required for the same reason,
/// since a default hook once let a wrapper drop a record silently, so a
/// wrapper forwards the roster, every Envelope, every Command and every
/// choice too.
///
/// ```
/// use ganzir::{ChoicePoint, Envelope, PluginId, Start, Witness};
/// use ganzir_run::{RunStart, RunWitness};
///
/// /// Shows every run's id and the Messages it delivers.
/// struct Log;
/// impl<M: core::fmt::Debug> Witness<M> for Log {
///     // Every hook is required: an ignored one is `{}`.
///     fn started(&mut self, _: &Start<'_>) {}
///     fn delivered(&mut self, env: &Envelope<M>) {
///         println!("{:?}", env.msg);
///     }
///     fn commanded<C: core::fmt::Debug>(&mut self, _: PluginId, _: &C) {}
///     // Production never explores, so this hears nothing there.
///     fn chose(&mut self, _: &ChoicePoint<'_>, _: usize) {}
/// }
/// impl<M: core::fmt::Debug> RunWitness<M> for Log {
///     fn run_started(&mut self, run: &RunStart<'_>) {
///         println!("instance {} with {:?}", run.instance, run.settings);
///     }
/// }
/// ```
pub trait RunWitness<M>: Witness<M> {
    /// Called once by the runtime, after
    /// [`Driver::start`](ganzir::Driver::start) has called
    /// [`Witness::started`] and before the first step, with what the
    /// runtime resolved.
    fn run_started(&mut self, run: &RunStart<'_>);
}

/// Starts the application's driver and reports the run to its Witness.
///
/// The Witness receives the roster and then [`RunWitness::run_started`]
/// with the same settings given to the driver. Pass the runtime's own
/// config as `runtime` and the bootstrap config from `main` as `config`.
/// The caller drives the first step.
///
/// # Examples
///
/// ```
/// # use ganzir::{Adapter, ChoicePoint, Contains, Envelope, PluginId, Start, Witness};
/// # use ganzir_run::{RunStart, RunWitness};
/// # struct Here;
/// # impl ganzir::Ecosystem for Here {
/// #     type Cx<O> = ();
/// #     type Hub<M> = ();
/// #     type Instant = u64;
/// #     type Duration = u64;
/// #     fn after(at: u64, d: u64) -> u64 { at.saturating_add(d) }
/// # }
/// # impl<M: 'static> ganzir::Executes<M> for Here {
/// #     fn execute<A: Adapter<Ecosystem = Self>>(_: &mut (), _: PluginId, _: &mut A, _: A::Command) where M: Contains<A::Outcome> {}
/// # }
/// # ganzir_macros::messages! { pub enum Msg {} }
/// # #[derive(Default)]
/// # struct Log(Vec<&'static str>);
/// # impl Witness<Msg> for Log {
/// #     fn started(&mut self, _: &Start<'_>) { self.0.push("roster"); }
/// #     fn delivered(&mut self, _: &Envelope<Msg>) { self.0.push("delivery"); }
/// #     fn commanded<C: core::fmt::Debug>(&mut self, _: PluginId, _: &C) { self.0.push("command"); }
/// #     fn chose(&mut self, _: &ChoicePoint<'_>, _: usize) { self.0.push("choice"); }
/// # }
/// # impl RunWitness<Msg> for Log {
/// #     fn run_started(&mut self, _: &RunStart<'_>) { self.0.push("run_started"); }
/// # }
/// use core::num::NonZeroU32;
/// use ganzir::{App, DriverSettings};
/// use ganzir_run::{InstanceId, start_run};
///
/// let app = App::<Here, Msg>::builder().build()?;
/// let settings = DriverSettings {
///     starting_deadline: None,
///     stopping_deadline: Some(250),
///     quantum: NonZeroU32::MIN,
/// };
/// let mut witness = Log::default();
/// let mut driver = start_run(app, settings, InstanceId::from_seed(0), &(), &(), &mut witness);
/// assert_eq!(witness.0, ["roster", "run_started"]);
/// let _ = driver.step(0, [], &mut witness, &mut ganzir::PluginOrder);
/// # Ok::<(), ganzir::PreflightReport>(())
/// ```
pub fn start_run<E, M, P, W, R, C>(
    app: App<E, M, P>,
    settings: DriverSettings<E>,
    instance: InstanceId,
    runtime: &R,
    config: &C,
    witness: &mut W,
) -> Driver<E, M, P>
where
    E: Ecosystem,
    M: Messages,
    P: Plugins<E, M>,
    W: RunWitness<M>,
    R: RuntimeConfig,
    C: Debug + ?Sized,
{
    let mut driver = app.into_driver();
    driver.start(witness, settings);
    witness.run_started(&RunStart::new(instance, &settings, runtime, &config));
    driver
}

/// Returns the duration of the deadline that ended the run, if any.
///
/// Pass the settings given to the driver at startup. If Starting had no
/// deadline, a shutdown request may have bounded it with Stopping's deadline.
pub fn passed_deadline<E: Ecosystem>(
    exit: &ExitReason,
    settings: &DriverSettings<E>,
) -> Option<E::Duration> {
    match exit {
        ExitReason::StartupDeadlineExceeded { .. } => {
            settings.starting_deadline.or(settings.stopping_deadline)
        }
        ExitReason::ShutdownDeadlineExceeded { .. } => settings.stopping_deadline,
        // Every other reason ends without a deadline.
        _ => None,
    }
}

/// The Witness that sees nothing: pass `&mut NoWitness` to a runtime when
/// you have none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NoWitness;

impl<M> Witness<M> for NoWitness {
    fn started(&mut self, start: &Start<'_>) {
        let _ = start;
    }
    fn delivered(&mut self, env: &Envelope<M>) {
        let _ = env;
    }
    fn commanded<C: Debug>(&mut self, plugin: PluginId, cmd: &C) {
        let _ = (plugin, cmd);
    }
    fn chose(&mut self, point: &ChoicePoint<'_>, picked: usize) {
        let _ = (point, picked);
    }
}

impl<M> RunWitness<M> for NoWitness {
    fn run_started(&mut self, run: &RunStart<'_>) {
        let _ = run;
    }
}

/// The defaults an Ecosystem gives the driver's settings, and the
/// conversion from milliseconds a config loader needs to state them.
///
/// The kernel requires a complete [`DriverSettings`] at
/// [`Driver::start`](ganzir::Driver::start) and supplies no value of
/// its own: a default is policy, not mechanism, so it belongs to the
/// Ecosystem or the runtime. This trait is where a first-party
/// Ecosystem states its policy, and where a config loader and the
/// first-party runtimes read it. An Ecosystem that never uses
/// them need not implement it.
///
/// Every item is required except [`default_settings`](Self::default_settings),
/// which is built from the others and adds no value of its own. The
/// deadlines are in milliseconds, so a config loader can resolve every
/// default to a plain value before the instance starts and record it.
///
/// # Examples
///
/// ```
/// # use ganzir::{Adapter, Contains, Ecosystem, PluginId};
/// # pub enum Here {}
/// # impl Ecosystem for Here {
/// #     type Cx<O> = ();
/// #     type Hub<M> = ();
/// #     type Instant = u64; type Duration = u64;
/// #     fn after(at: u64, d: u64) -> u64 { at.saturating_add(d) }
/// # }
/// # impl<M: 'static> ganzir::Executes<M> for Here {
/// #     fn execute<A: Adapter<Ecosystem = Self>>(_: &mut (), _: PluginId, _: &mut A, _: A::Command) where M: Contains<A::Outcome> {}
/// # }
/// use core::num::NonZeroU32;
///
/// use ganzir::DriverSettings;
/// use ganzir_run::DriverDefaults;
///
/// /// `Here`'s clock counts milliseconds.
/// impl DriverDefaults for Here {
///     const QUANTUM: NonZeroU32 = NonZeroU32::MIN;
///     const STARTING_DEADLINE_MS: Option<u64> = None;
///     const STOPPING_DEADLINE_MS: Option<u64> = Some(5_000);
///     fn from_millis(ms: u64) -> u64 {
///         ms
///     }
/// }
///
/// let settings: DriverSettings<Here> = Here::default_settings();
/// assert_eq!(settings.stopping_deadline, Some(5_000));
/// ```
// design-basis:admission, design-basis:instance-id
pub trait DriverDefaults: Ecosystem {
    /// The default [`DriverSettings::quantum`].
    const QUANTUM: NonZeroU32;
    /// The default [`DriverSettings::starting_deadline`], in milliseconds.
    /// `None`: Starting waits as long as Holds remain.
    const STARTING_DEADLINE_MS: Option<u64>;
    /// The default [`DriverSettings::stopping_deadline`], in milliseconds.
    /// `None`: Stopping waits as long as Holds remain.
    const STOPPING_DEADLINE_MS: Option<u64>;

    /// The duration of `ms` milliseconds on this Ecosystem's clock, so a
    /// config loader can turn a length it read into a deadline.
    fn from_millis(ms: u64) -> Self::Duration;

    /// Every driver setting at its default: the consts above, with each
    /// deadline converted by [`from_millis`](Self::from_millis).
    fn default_settings() -> DriverSettings<Self>
    where
        Self: Sized,
    {
        DriverSettings {
            starting_deadline: Self::STARTING_DEADLINE_MS.map(Self::from_millis),
            stopping_deadline: Self::STOPPING_DEADLINE_MS.map(Self::from_millis),
            quantum: Self::QUANTUM,
        }
    }
}

#[cfg(test)]
mod tests {
    extern crate alloc;

    use alloc::borrow::Cow;
    use core::convert::Infallible;

    use super::*;
    use ganzir::{Adapter, Contains, Logic, LogicDefinition, Miswired, PluginLabel, Wiring};

    ganzir_macros::messages! { pub enum Msg {} }

    struct Here;

    impl Ecosystem for Here {
        type Cx<O> = ();
        type Hub<M> = ();
        type Instant = u64;
        type Duration = u64;

        fn after(at: u64, duration: u64) -> u64 {
            at.saturating_add(duration)
        }
    }

    impl<M: 'static> ganzir::Executes<M> for Here {
        fn execute<A: Adapter<Ecosystem = Self>>(_: &mut (), _: PluginId, _: &mut A, _: A::Command)
        where
            M: Contains<A::Outcome>,
        {
        }
    }

    #[cfg(feature = "random")]
    #[test]
    fn random_errors_report_the_generator_failure() {
        let cause = getrandom::Error::UNSUPPORTED;
        assert_eq!(
            alloc::format!("{}", RandomError(cause)),
            alloc::format!("could not make a random instance id: {cause}")
        );
    }

    #[test]
    fn attributes_deadlines_to_the_phase_that_bounded_the_run() {
        let settings = DriverSettings::<Here> {
            starting_deadline: Some(100),
            stopping_deadline: Some(250),
            quantum: NonZeroU32::MIN,
        };
        let startup = ExitReason::StartupDeadlineExceeded {
            outstanding: Default::default(),
        };
        let shutdown = ExitReason::ShutdownDeadlineExceeded {
            outstanding: Default::default(),
        };

        assert_eq!(passed_deadline(&startup, &settings), Some(100));
        assert_eq!(
            passed_deadline(
                &startup,
                &DriverSettings {
                    starting_deadline: None,
                    ..settings
                }
            ),
            Some(250)
        );
        assert_eq!(passed_deadline(&shutdown, &settings), Some(250));
        assert_eq!(passed_deadline(&ExitReason::Clean, &settings), None);
    }

    #[test]
    #[allow(clippy::expect_used, reason = "test fixture")]
    fn a_miswired_exit_has_no_deadline() {
        let settings = DriverSettings::<Here> {
            starting_deadline: Some(100),
            stopping_deadline: Some(250),
            quantum: NonZeroU32::MIN,
        };
        let app = App::<Here, Msg>::builder()
            .add_plugin(Empty)
            .build()
            .expect("preflight");
        let mut driver = app.into_driver();
        let mut witness = FirstLabel(None);
        driver.start(&mut witness, settings);
        let exit = ExitReason::Miswired(Miswired::HoldKeyNotIssued {
            plugin: witness.0.expect("the roster contains Empty"),
        });
        assert_eq!(passed_deadline(&exit, &settings), None);
    }

    struct Empty;

    impl LogicDefinition for Empty {
        type Command = Infallible;
        type Outcome = Infallible;

        fn name() -> Cow<'static, str> {
            "empty".into()
        }
    }

    impl Logic<Msg> for Empty {
        fn wire(_: &mut Wiring<'_, Self, Msg>) {}
    }

    struct FirstLabel(Option<PluginLabel>);

    impl Witness<Msg> for FirstLabel {
        fn started(&mut self, start: &Start<'_>) {
            self.0 = start
                .roster
                .iter()
                .next()
                .and_then(|(id, _)| start.roster.label(id));
        }

        fn delivered(&mut self, _: &Envelope<Msg>) {}
        fn commanded<C: Debug>(&mut self, _: PluginId, _: &C) {}
        fn chose(&mut self, _: &ChoicePoint<'_>, _: usize) {}
    }
}
