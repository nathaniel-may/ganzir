//! The world that the simulated adapters of every instance share.

use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::{self, Debug};
use core::hash::{Hash, Hasher};
use core::panic::AssertUnwindSafe;
use std::hash::DefaultHasher;
use std::panic::{catch_unwind, resume_unwind};

use ganzir_ecosystem_sim::SimCx;
use ganzir_run::InstanceId;

/// The one `RefCell` that Ganzir allows itself.
// design-basis:fault-exploration
#[expect(
    clippy::disallowed_types,
    reason = "design-basis:fault-exploration grants this one use: simulated adapters share a world"
)]
type Cell<W> = core::cell::RefCell<Opened<W>>;

/// One instance's handle to the world, for its simulated adapters.
///
/// The world is a type of your own that holds everything outside the
/// application, such as a bank's payments or a lease. It lives longer than an
/// instance. Each adapter that needs it keeps a clone of the handle, and opens
/// it with [`change`](Self::change) while it carries out a Command.
///
/// Logic can hold a handle but can't look inside, because it never has a
/// [`SimCx`]:
///
/// ```compile_fail,E0308
/// use ganzir::Out;
/// use ganzir_explore::Shared;
/// # use std::{borrow::Cow, convert::Infallible};
/// # ganzir_macros::messages! { enum Msg {} }
///
/// struct Peek { world: Shared<Vec<u8>> }
/// # impl ganzir::LogicDefinition for Peek {
/// #     type Command = Infallible;
/// #     type Outcome = Infallible;
/// #     fn name() -> Cow<'static, str> { "peek".into() }
/// # }
///
/// impl Peek {
///     fn on_started(&mut self, out: &mut Out<Msg, Self>) {
///         self.world.change(out, |w| w.push(1));
///     }
/// }
/// ```
pub struct Shared<W> {
    cell: Rc<Cell<W>>,
    instance: InstanceId,
}

impl<W> Shared<W> {
    /// The id that this instance starts with.
    ///
    /// Give it to a constructor that needs one, such as the owner of a lease.
    /// In production `main` passes the same id.
    #[must_use]
    pub fn instance(&self) -> InstanceId {
        self.instance
    }

    /// Opens the world while a Command is carried out, and returns what `f`
    /// returns.
    ///
    /// Use it to look at the world as well as to change it. `cx` is what the
    /// adapter got for the Command. Take what you need from it before, such as
    /// [`SimCx::now`], and report Outcomes after.
    ///
    /// # Panics
    ///
    /// Panics if `f` runs another simulation whose adapters open the same
    /// world, or if `f` does. What `f` changed before it panicked stays changed,
    /// and an adapter that catches the panic goes on with that world.
    ///
    /// Also panics if the world's [`Hash`] or `Debug` does. Both run once `f` has
    /// returned or panicked, so what `f` changed stays changed. That is so even
    /// if `f` only looked at the world. The test fails even if the adapter
    /// catches such a panic, because the world can't be compared then.
    ///
    /// # Examples
    ///
    /// ```
    /// use ganzir::Adapter;
    /// use ganzir_ecosystem_sim::{Sim, SimCx};
    /// use ganzir_explore::Shared;
    ///
    /// #[derive(Debug, Hash)]
    /// struct World { released: Vec<&'static str> }
    ///
    /// struct SimReleases { world: Shared<World> }
    ///
    /// impl Adapter for SimReleases {
    ///     type Ecosystem = Sim;
    ///     type Command = &'static str;
    ///     type Outcome = Released;
    ///     fn execute(&mut self, candidate: &'static str, cx: &mut SimCx<Released>) {
    ///         self.world.change(cx, |w| w.released.push(candidate));
    ///         cx.submit_now(Released);
    ///     }
    /// }
    /// # #[derive(Debug, Clone, PartialEq, Eq)]
    /// # struct Released;
    /// # ganzir_macros::outcome!(Released);
    /// ```
    ///
    /// Opening it twice at once doesn't compile, because `cx` is in use:
    ///
    /// ```compile_fail,E0501
    /// use ganzir_ecosystem_sim::SimCx;
    /// use ganzir_explore::Shared;
    ///
    /// fn twice(world: &Shared<Vec<u8>>, cx: &mut SimCx<()>) {
    ///     world.change(cx, |w| {
    ///         world.change(cx, |again| again.push(1));
    ///         w.push(2);
    ///     });
    /// }
    /// ```
    pub fn change<O, R>(&self, cx: &mut SimCx<O>, f: impl FnOnce(&mut W) -> R) -> R
    where
        W: Debug + Hash,
    {
        let mut opened = self.cell.borrow_mut();
        // An adapter may catch the panic and go on, so what `f` changed until
        // then is recorded like any other change.
        let result = catch_unwind(AssertUnwindSafe(|| f(&mut opened.world)));
        let recorded = catch_unwind(AssertUnwindSafe(|| {
            opened.record(cx.command());
        }));
        if recorded.is_err() {
            opened.missed.get_or_insert(cx.command());
        }
        match (result, recorded) {
            (Ok(result), Ok(())) => result,
            (Ok(_), Err(payload)) | (Err(payload), Ok(())) => resume_unwind(payload),
            (Err(payload), Err(later)) => {
                // The first panic is the cause. Dropping the other's payload
                // could panic again.
                core::mem::forget(later);
                resume_unwind(payload)
            }
        }
    }
}

impl<W> Clone for Shared<W> {
    fn clone(&self) -> Self {
        Self {
            cell: Rc::clone(&self.cell),
            instance: self.instance,
        }
    }
}

/// Shows only the instance, so logic that holds a handle can't look at the
/// world through it.
impl<W> Debug for Shared<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Shared")
            .field("instance", &self.instance)
            .finish_non_exhaustive()
    }
}

struct Opened<W> {
    world: W,
    /// Each world that a Command made, or the one that it left as it was.
    left: Vec<Left>,
    /// The number of the first Command that `left` may lack a world of,
    /// because the world's `Hash` or `Debug` panicked.
    missed: Option<u64>,
    /// What the world was when it was last looked at.
    last: Option<Snapshot>,
}

/// A world that a Command left.
struct Left {
    /// The Command's number.
    command: u64,
    world: Snapshot,
    /// Whether the Command had changed it by then.
    changed: bool,
}

impl<W: Debug + Hash> Opened<W> {
    /// Keeps the world as `command` has just left it. While the command hasn't
    /// changed it, only the newest text is kept.
    fn record(&mut self, command: u64) {
        let before = self.last.clone();
        let world = self.snapshot();
        let changed = before.as_ref() != Some(&world);
        match self.left.last_mut().filter(|left| left.command == command) {
            Some(left) if !(changed && left.changed) => {
                left.world = world;
                left.changed |= changed;
            }
            _ => self.left.push(Left {
                command,
                world,
                changed,
            }),
        }
    }
    /// The world as it is now.
    fn snapshot(&mut self) -> Snapshot {
        let mut now = Snapshot::of(&self.world);
        // This only saves memory. Whether the world has changed is for the
        // digest to say.
        if let Some(last) = self.last.as_ref().filter(|last| last.text == now.text) {
            now.text = Rc::clone(&last.text);
        }
        self.last.insert(now).clone()
    }
}

/// What a world was at one point of a run. Two are equal if their digests are.
#[derive(Debug, Clone)]
pub(crate) struct Snapshot {
    /// A digest of everything it gives to a [`Hasher`].
    ///
    /// 64 bits are enough. Only the restarts of one test are each compared with
    /// every other, so they set the chance that two different worlds share a
    /// digest. With n = 100,000 of them it is about 1 in 4 billion (n² / 2⁶⁵).
    /// Every other comparison is of two worlds.
    pub(crate) digest: u64,
    /// Its `Debug` text, for reports. It never decides whether two worlds are
    /// the same.
    pub(crate) text: Rc<str>,
}

impl PartialEq for Snapshot {
    fn eq(&self, other: &Self) -> bool {
        self.digest == other.digest
    }
}

impl Snapshot {
    fn of<W: Debug + Hash>(world: &W) -> Self {
        let mut hasher = DefaultHasher::new();
        world.hash(&mut hasher);
        Self {
            digest: hasher.finish(),
            text: format!("{world:?}").into(),
        }
    }
}

/// The world as the run loop holds it. The adapters get [`Shared`] handles.
pub(crate) struct Kept<W>(Rc<Cell<W>>);

impl<W: Debug + Hash> Kept<W> {
    pub(crate) fn new(world: W) -> Self {
        Self(Rc::new(Cell::new(Opened {
            world,
            left: Vec::new(),
            missed: None,
            last: None,
        })))
    }
    pub(crate) fn handle(&self, instance: InstanceId) -> Shared<W> {
        Shared {
            cell: Rc::clone(&self.0),
            instance,
        }
    }
    pub(crate) fn snapshot(&self) -> Snapshot {
        self.0.borrow_mut().snapshot()
    }
    /// Its `Debug` text for a report.
    pub(crate) fn text(&self) -> String {
        format!("{:#?}", self.0.borrow().world)
    }
    /// The number of the first Command whose change couldn't be recorded.
    pub(crate) fn missed(&self) -> Option<u64> {
        self.0.borrow().missed
    }
    /// Each world that a Command made, or the one that it left as it was, after
    /// the Command's number. A Command that never opened it has none.
    pub(crate) fn take_left(&self) -> Vec<(u64, Snapshot)> {
        let left = core::mem::take(&mut self.0.borrow_mut().left);
        left.into_iter().map(|l| (l.command, l.world)).collect()
    }
    /// The world itself, or `None` while a handle to it is still alive.
    pub(crate) fn into_world(self) -> Option<W> {
        Rc::try_unwrap(self.0)
            .ok()
            .map(|cell| cell.into_inner().world)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Shows both numbers, and gives only the first to a [`Hasher`].
    struct Partial(u8, u8);
    impl Debug for Partial {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "{} {}", self.0, self.1)
        }
    }
    impl Hash for Partial {
        fn hash<H: Hasher>(&self, state: &mut H) {
            self.0.hash(state);
        }
    }

    #[test]
    fn a_report_shows_the_world_that_each_command_left() {
        let kept = Kept::new(Partial(0, 0));
        kept.snapshot();
        for (command, world) in [
            (0, Partial(0, 7)),
            (1, Partial(0, 8)),
            (1, Partial(1, 8)),
            (1, Partial(1, 9)),
            (1, Partial(2, 9)),
        ] {
            let mut opened = kept.0.borrow_mut();
            opened.world = world;
            opened.record(command);
        }
        let left = kept.take_left();
        let left: Vec<_> = left.iter().map(|(c, w)| (*c, &*w.text)).collect();
        assert_eq!(left, [(0, "0 7"), (1, "1 9"), (1, "2 9")]);
    }
}
