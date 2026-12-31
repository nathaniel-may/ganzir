//! The world that the simulated adapters of every instance share.

use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::{self, Debug, Write};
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
    /// if `f` only looked at the world. They run after each call. In the later
    /// part of a run that nothing repeats only [`Hash`] runs, to measure the
    /// world, and not after each call. The test fails even if the
    /// adapter catches such a panic, because the world can't be compared then.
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
            if opened.recording {
                opened.record(cx.command());
            } else {
                opened.measure();
            }
        }));
        opened.missed |= recorded.is_err();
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
    /// Whether `changes` is kept.
    recording: bool,
    changes: Vec<Change>,
    /// Whether `changes` lacks one, because the world's `Hash` or `Debug`
    /// panicked.
    missed: bool,
    /// How many bytes the world gave to a `Hasher` when it was last measured.
    /// That is done only while `changes` isn't kept.
    size: usize,
    /// How many more calls go by before it is measured again.
    unmeasured: usize,
    /// How many more bytes `changes` may take.
    room: usize,
    /// What the world was when it was last looked at.
    last: Option<Snapshot>,
}

impl<W: Debug + Hash> Opened<W> {
    /// Keeps the world as `command` has just left it, while there is room.
    ///
    /// One batch can hold any number of Commands, and the run loop sees what
    /// they changed only after the last. So this stops after the Command that
    /// takes more than the room. Counting what is kept then fails the run
    /// before it gets to a Command whose change is missing.
    fn record(&mut self, command: u64) {
        let before = self.last.clone();
        let world = self.snapshot();
        let changed = !before
            .as_ref()
            .is_some_and(|before| Rc::ptr_eq(&before.bytes, &world.bytes));
        match self.changes.last_mut().filter(|c| c.command == command) {
            Some(_) if !changed => {}
            Some(change) => {
                let before = core::mem::replace(&mut change.world, world);
                // The world that the Command found isn't one that it made,
                // unless it came back to it.
                if core::mem::replace(&mut change.changed, true) || !change.way.is_empty() {
                    change.way.pass(&before);
                }
                // Back to the world that it found: share that one, so that it
                // takes no more memory and counts for none, as in the run loop.
                if let Some(found) = change.found.as_ref().filter(|f| **f == change.world) {
                    change.world = found.clone();
                    change.changed = false;
                    self.last = Some(found.clone());
                }
            }
            None => {
                // The Command before is done, so what it takes is known.
                let taken = self.changes.last().map_or(0, Change::size);
                let Some(room) = self.room.checked_sub(taken) else {
                    return;
                };
                self.room = room;
                self.changes.push(Change {
                    command,
                    found: before,
                    changed,
                    way: Way::default(),
                    world,
                });
            }
        }
    }
    /// Measures the world, but a large one only now and then: that takes time
    /// with every part of it, and a wait can have hundreds of thousands of
    /// Commands.
    fn measure(&mut self) {
        if let Some(fewer) = self.unmeasured.checked_sub(1) {
            self.unmeasured = fewer;
            return;
        }
        let mut count = Count::default();
        self.world.hash(&mut count);
        self.size = count.bytes;
        self.unmeasured = (count.writes / WRITES_PER_CALL).min(MOST_UNMEASURED);
    }
    /// The world as it is now. One that hasn't changed shares its text and
    /// bytes with the last one, so it takes no more memory.
    fn snapshot(&mut self) -> Snapshot {
        let now = Snapshot::of(&self.world);
        match &self.last {
            Some(last) if *last == now => last.clone(),
            _ => self.last.insert(now).clone(),
        }
    }
}

/// How many writes to a `Hasher` measuring the world may cost for each call, on
/// average. A world of up to so many parts is measured after every call.
const WRITES_PER_CALL: usize = 256;

/// The most calls in a row after which the world isn't measured. A world that
/// starts to grow by 16 MiB with each goes over a limit by 1 GiB at most.
const MOST_UNMEASURED: usize = 63;

/// What a Command did to the world, in every time that it opened it.
pub(crate) struct Change {
    pub(crate) command: u64,
    /// The world that the Command found.
    found: Option<Snapshot>,
    /// Whether `world` is another one than the Command found.
    changed: bool,
    pub(crate) way: Way,
    /// The world after it.
    pub(crate) world: Snapshot,
}

impl Change {
    /// How many bytes it takes that the world before it doesn't.
    fn size(&self) -> usize {
        let world = if self.changed { self.world.size() } else { 0 };
        world.saturating_add(self.way.text_len())
    }
}

/// The worlds that one Command made on the way to its last one.
///
/// No instance ever starts from one of them, so they are only compared. A
/// Command can make thousands, each as large as the world, so only the first
/// keeps its text. All of them are in the digest.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Way {
    /// The first one's `Debug` text.
    first: Option<Rc<str>>,
    /// How many came after the first.
    more: u64,
    /// Two digests of 64 bits, so that two ways that differ don't pass for one.
    digest: [u64; 2],
}

impl Way {
    fn pass(&mut self, world: &Snapshot) {
        for (seed, digest) in (0_u8..).zip(&mut self.digest) {
            // Its keys are fixed, so every run gets the same digest.
            let mut hasher = DefaultHasher::new();
            (seed, *digest, &world.bytes, &world.text).hash(&mut hasher);
            *digest = hasher.finish();
        }
        if self.first.is_none() {
            self.first = Some(Rc::clone(&world.text));
        } else {
            self.more = self.more.saturating_add(1);
        }
    }
    fn is_empty(&self) -> bool {
        self.first.is_none()
    }
    /// How many bytes of text it holds.
    pub(crate) fn text_len(&self) -> usize {
        self.first.as_ref().map_or(0, |text| text.len())
    }
    /// In words, to stand before the world that it led to.
    pub(crate) fn describe(&self) -> String {
        let Some(first) = &self.first else {
            return String::new();
        };
        let [a, b] = self.digest;
        match self.more {
            0 => format!("{first}, then "),
            more => format!("{first}, then {more} more (digest {a:016x}{b:016x}), then "),
        }
    }
}

/// What a world was at one moment. Two are equal if they show the same world.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Snapshot {
    /// Everything it gives to a [`Hasher`].
    pub(crate) bytes: Rc<[u8]>,
    /// Its `Debug` text, for reports. It also tells worlds apart that give a
    /// [`Hasher`] the same bytes.
    pub(crate) text: Rc<str>,
}

impl Snapshot {
    /// Stands for a world that nothing looks at. A copy of the real one would
    /// take many times its memory.
    pub(crate) fn unread() -> Self {
        Self {
            bytes: Rc::new([]),
            text: "".into(),
        }
    }
    /// How many bytes it takes.
    pub(crate) fn size(&self) -> usize {
        self.bytes.len().saturating_add(self.text.len())
    }
    fn of<W: Debug + Hash>(world: &W) -> Self {
        let mut bytes = Collect(Vec::new());
        world.hash(&mut bytes);
        Self {
            bytes: bytes.0.into(),
            text: format!("{world:?}").into(),
        }
    }
}

/// A [`Hasher`] that keeps every byte it is given, where a digest would lose
/// some. Comparing two [`Snapshot`]s compares the worlds.
struct Collect(Vec<u8>);

impl Hasher for Collect {
    fn finish(&self) -> u64 {
        0
    }
    fn write(&mut self, bytes: &[u8]) {
        // Each write keeps its length, so writes can't run into each other.
        self.0.extend_from_slice(&bytes.len().to_le_bytes());
        self.0.extend_from_slice(bytes);
    }
}

/// A [`Hasher`] that only counts what it is given.
#[derive(Default)]
struct Count {
    bytes: usize,
    writes: usize,
}

impl Hasher for Count {
    fn finish(&self) -> u64 {
        0
    }
    fn write(&mut self, bytes: &[u8]) {
        self.bytes = self.bytes.saturating_add(bytes.len());
        self.writes = self.writes.saturating_add(1);
    }
}

/// The most bytes of the world's text that a report shows: 1 MiB.
///
/// Nobody reads more, and the text of a world can take many times the memory
/// that the world does.
const MOST_SHOWN: usize = 1 << 20;

/// Text up to [`MOST_SHOWN`]. Whatever writes more gets an error, and so ends.
struct Cut {
    text: String,
    full: bool,
}

impl Write for Cut {
    fn write_str(&mut self, more: &str) -> fmt::Result {
        let room = MOST_SHOWN.saturating_sub(self.text.len());
        if self.full || more.len() > room {
            if !self.full {
                let ends = (0..=room).rev().find(|end| more.is_char_boundary(*end));
                let shown = ends.and_then(|end| more.get(..end));
                self.text.push_str(shown.unwrap_or_default());
                self.full = true;
            }
            return Err(fmt::Error);
        }
        self.text.push_str(more);
        Ok(())
    }
}

/// The world as the run loop holds it. The adapters get [`Shared`] handles.
pub(crate) struct Kept<W>(Rc<Cell<W>>);

impl<W: Debug + Hash> Kept<W> {
    pub(crate) fn new(world: W) -> Self {
        Self(Rc::new(Cell::new(Opened {
            world,
            recording: true,
            changes: Vec::new(),
            missed: false,
            size: 0,
            unmeasured: 0,
            room: 0,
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
    /// Its `Debug` text for a report, cut after [`MOST_SHOWN`] bytes.
    pub(crate) fn text(&self) -> String {
        let mut cut = Cut {
            text: String::new(),
            full: false,
        };
        // An error says that it was cut, or comes from the author's `Debug`.
        let whole = write!(cut, "{:#?}", self.0.borrow().world).is_ok() && !cut.full;
        if !whole {
            cut.text.push_str(if cut.full {
                "\n... (cut here, after 1 MiB)"
            } else {
                "\n... (its `Debug` returned an error here)"
            });
        }
        cut.text
    }
    /// How many bytes the world took when it was last measured, which is only
    /// after [`stop_recording`](Self::stop_recording).
    pub(crate) fn size(&self) -> usize {
        self.0.borrow().size
    }
    /// Keeps no more changes. Each one holds the whole world, so a world that
    /// grows would take ever more time and memory. The world is measured
    /// instead.
    pub(crate) fn stop_recording(&self) {
        self.0.borrow_mut().recording = false;
    }
    /// Takes over `known` as the world it is now, if they are equal, and so
    /// lets go of a copy.
    pub(crate) fn share(&self, known: &Snapshot) {
        let last = &mut self.0.borrow_mut().last;
        if last.as_ref() == Some(known) {
            *last = Some(known.clone());
        }
    }
    /// Sets how many bytes the changes may take until they are taken.
    pub(crate) fn set_room(&self, room: usize) {
        self.0.borrow_mut().room = room;
    }
    /// Whether a change couldn't be recorded.
    pub(crate) fn missed(&self) -> bool {
        self.0.borrow().missed
    }
    pub(crate) fn take_changes(&self) -> Vec<Change> {
        core::mem::take(&mut self.0.borrow_mut().changes)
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
    use alloc::borrow::ToOwned;

    use super::*;

    #[test]
    fn a_batch_keeps_no_more_than_there_is_room_for() {
        let kept = Kept::new(0_u64);
        let size = kept.snapshot().size();
        kept.set_room(size * 3);
        for command in 0..1_000 {
            let mut opened = kept.0.borrow_mut();
            // One on the way, too: its text counts.
            for _ in 0..2 {
                opened.world += 1;
                opened.record(command);
            }
        }
        let changes = kept.take_changes();
        let taken: usize = changes.iter().map(Change::size).sum();
        // It goes over, so that the run fails, but by one Command only.
        assert!(taken > size * 3, "{taken}");
        assert!(changes.len() <= 4, "{}", changes.len());
    }

    #[test]
    fn a_command_that_undoes_its_change_keeps_no_copy() {
        let kept = Kept::new(0_u64);
        let found = kept.snapshot();
        kept.set_room(usize::MAX);
        for command in 0..10 {
            let mut opened = kept.0.borrow_mut();
            // The later Commands open it once more, and come back twice.
            let worlds: &[u64] = if command < 5 { &[1, 0] } else { &[1, 0, 1, 0] };
            for &world in worlds {
                opened.world = world;
                opened.record(command);
            }
        }
        let changes = kept.take_changes();
        assert_eq!(changes.len(), 10);
        for change in &changes {
            assert!(Rc::ptr_eq(&change.world.bytes, &found.bytes));
            assert_eq!(change.size(), change.way.text_len());
            // Coming back is a world that it made on the way, too.
            assert_eq!(change.way.more, if change.command < 5 { 0 } else { 2 });
        }
    }

    #[test]
    fn a_world_is_measured_once_nothing_is_recorded() {
        let kept = Kept::new(Vec::<u64>::new());
        kept.stop_recording();
        for parts in 1..=100_000_usize {
            let mut opened = kept.0.borrow_mut();
            opened.world.push(0);
            opened.measure();
            // The last measure is at most so many calls old.
            let least = parts.saturating_sub(MOST_UNMEASURED) * size_of::<u64>();
            assert!(opened.size >= least, "{parts}: {}", opened.size);
        }
    }

    #[test]
    fn a_long_text_is_cut_between_characters() {
        let whole = Kept::new("é".to_owned());
        assert_eq!(whole.text(), "\"é\"");
        let text = Kept::new("é".repeat(MOST_SHOWN)).text();
        let shown = text.strip_suffix("\n... (cut here, after 1 MiB)");
        // After the quote each character takes two bytes, so one byte is left.
        assert_eq!(shown.map(str::len), Some(MOST_SHOWN - 1));
    }

    #[test]
    fn writes_never_run_into_each_other() {
        let bytes = |world: &(&[u8], &[u8])| {
            let mut all = Collect(Vec::new());
            all.write(world.0);
            all.write(world.1);
            all.0
        };
        assert_ne!(bytes(&(&[1], &[2, 3])), bytes(&(&[1, 2], &[3])));
        assert_eq!(bytes(&(&[1], &[2, 3])), bytes(&(&[1], &[2, 3])));
    }
}
