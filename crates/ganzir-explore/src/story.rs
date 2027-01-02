//! What a run did, told in numbered lines that a reader can follow.

use alloc::borrow::ToOwned;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;

use ganzir_ecosystem_sim::{VirtualDuration, VirtualTime};

use crate::report::length;

/// The numbered lines that tell one run so far.
///
/// The copies of the application are numbered in the order they start, from 1.
/// Each start after a stop or a power loss is the same copy again.
#[derive(Debug, Default)]
pub(crate) struct Story {
    pub(crate) steps: Vec<Step>,
    /// How many copies there were.
    copies: u64,
    /// The one that is at work now, if one is.
    running: Option<u64>,
    /// How often the last line starts the application again.
    again: u64,
    /// Whether the last line is a freeze.
    frozen: bool,
}

/// One numbered line of a report, without its full stop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Step {
    pub(crate) text: String,
    /// What would rule it out, if it is a fault or the time the power is off.
    /// An assume statement with a length in it bounds it.
    pub(crate) rule_out: Option<&'static str>,
    /// Whether it sets a copy going, so what that copy does next can follow in
    /// the same sentence.
    goes: bool,
}

impl Story {
    fn push(&mut self, text: String, rule_out: Option<&'static str>, goes: bool) {
        self.frozen = false;
        self.steps.push(Step {
            text,
            rule_out,
            goes,
        });
    }
    /// How a line names a copy.
    fn it(&self, copy: u64) -> String {
        if self.copies <= 1 {
            "it".to_owned()
        } else {
            format!("the {}", self.name(copy))
        }
    }
    /// How a failure names a copy, without its article.
    pub(crate) fn name(&self, copy: u64) -> String {
        if self.copies <= 1 {
            "application".to_owned()
        } else {
            format!("{} copy", ordinal(copy))
        }
    }

    /// `order` is the order of Ganzir's own choices, if several are tried.
    pub(crate) fn start(&mut self, at: VirtualTime, order: Option<u64>) {
        self.copies = 1;
        self.running = Some(1);
        let order = order.map_or_else(String::new, |order| {
            format!(" under order {order} of Ganzir's own choices")
        });
        self.push(
            format!("Start the application{}{order}", ms(at)),
            None,
            false,
        );
    }
    /// The first copy starts again after it was off for so long, or after it
    /// ended by itself.
    pub(crate) fn start_again(&mut self, off: Option<VirtualDuration>) {
        let (when, rule_out) = match off {
            None => (String::new(), None),
            Some(VirtualDuration(0)) => (" at once".to_owned(), None),
            Some(off) => (
                format!(" {} later", length(off)),
                Some("`assume(PowerBackWithin(..))` with the longest time the power is off"),
            ),
        };
        // It was paused or froze after its stop, and went on.
        if off.is_none() && (self.frozen || self.steps.last().is_some_and(|step| step.goes)) {
            self.does(1, "finish");
        }
        self.running = Some(1);
        self.again = 1;
        let it = self.it(1);
        self.push(
            format!("Start {it} again{when} on the same World"),
            rule_out,
            true,
        );
    }
    /// The start that the last line tells was cut short by a deadline too, and
    /// the first copy starts once more.
    pub(crate) fn start_once_more(&mut self) {
        self.again = self.again.saturating_add(1);
        let (it, again) = (self.it(1), self.again);
        if let Some(last) = self.steps.last_mut() {
            last.text = format!(
                "Start {it} again on the same World each time that a deadline ends it, {again} \
                 times in all"
            );
        }
    }
    /// Pauses `copy` at a place, given in words, and starts another one.
    /// Returns the new one's number.
    pub(crate) fn start_copy(&mut self, copy: u64, place: &str) -> u64 {
        let it = self.it(copy);
        self.push(format!("Pause {it} {place}"), None, false);
        self.copies = self.copies.saturating_add(1);
        self.running = Some(self.copies);
        self.push(
            format!("Start a {} on the same World", self.name(self.copies)),
            Some("`assume(OneInstance)`"),
            true,
        );
        self.copies
    }
    pub(crate) fn go_on(&mut self, copy: u64, at: VirtualTime) {
        self.running = Some(copy);
        let it = self.it(copy);
        self.push(format!("Let {it} go on{}", ms(at)), None, true);
    }
    pub(crate) fn stop(&mut self, copy: u64, place: &str) {
        let it = self.it(copy);
        self.push(
            format!("Stop {it} {place}"),
            Some("`assume(NeverStopped)`"),
            false,
        );
    }
    pub(crate) fn cut_power(&mut self, copy: u64, place: &str) {
        let of = if self.copies <= 1 {
            String::new()
        } else {
            format!(" of {}", self.it(copy))
        };
        self.running = None;
        self.push(
            format!("Cut the power{of} {place}"),
            Some("`assume(PowerStaysOn)`"),
            false,
        );
    }
    /// `copy` stands still for so long at a place, given in words.
    pub(crate) fn freeze(&mut self, copy: u64, lasts: VirtualDuration, place: &str) {
        let (name, lasts) = (self.name(copy), length(lasts));
        self.push(
            format!("Freeze the {name} for {lasts} {place}"),
            Some(
                "`assume(ThawsWithin(..))` with the longest time that the application can stand \
                 still",
            ),
            false,
        );
        self.frozen = true;
    }
    pub(crate) fn hold_back(&mut self, copy: u64, answer: &str, to: &str, due: VirtualTime) {
        let copy = if self.copies <= 1 {
            "Hold".to_owned()
        } else {
            format!("In {}, hold", self.it(copy))
        };
        let due = match due {
            VirtualTime(0) => String::new(),
            VirtualTime(due) => format!(", which is due at {due} ms,"),
        };
        self.push(
            format!(
                "{copy} back {answer}{due} and every later answer to {to} until that one has \
                 arrived"
            ),
            Some("`assume(OutcomesOnTime)`"),
            false,
        );
    }
    pub(crate) fn arrives(&mut self, answer: &str, when: &str) {
        self.push(format!("Let {answer} arrive {when}"), None, false);
    }
    /// `copy` does this until it ends.
    pub(crate) fn ends(&mut self, copy: u64, how: &str) {
        self.running = None;
        self.does(copy, how);
    }
    fn does(&mut self, copy: u64, what: &str) {
        let it = self.it(copy);
        match self.steps.last_mut().filter(|step| step.goes) {
            Some(last) => {
                last.text.push_str(", and let it ");
                last.text.push_str(what);
                last.goes = false;
            }
            None => self.push(format!("Let {it} {what}"), None, false),
        }
    }
    /// The run failed while a copy was at work, if one was.
    pub(crate) fn breaks_off(&mut self) {
        if let Some(copy) = self.running.take() {
            self.does(copy, "run");
        }
    }
}

/// What one instance has done, to name a place in it.
#[derive(Debug, Default)]
pub(crate) struct Past {
    carried: Vec<Carried>,
    /// The `Debug` text of each Message that was delivered.
    delivered: Vec<Rc<str>>,
    /// Whether the last Message has led to a Command that was carried out.
    led: bool,
    /// Whether the instance has stood still since the last Command.
    thawed: bool,
}

#[derive(Debug)]
struct Carried {
    by: Rc<str>,
    command: Rc<str>,
    /// When each Outcome that it reported is due.
    answers: Vec<VirtualTime>,
    /// How many of them came up already.
    due: usize,
}

impl Past {
    pub(crate) fn delivered(&mut self, message: Rc<str>) {
        self.delivered.push(message);
        self.led = false;
        self.thawed = false;
    }
    pub(crate) fn carried(&mut self, by: Rc<str>, command: Rc<str>, answers: Vec<VirtualTime>) {
        self.carried.push(Carried {
            by,
            command,
            answers,
            due: 0,
        });
        self.led = true;
        self.thawed = false;
    }
    /// The instance stood still after the last Command, and goes on.
    pub(crate) fn thawed(&mut self) {
        self.thawed = true;
    }
    /// Counts an Outcome of Command `number` as due. Returns the plugin, the
    /// Command, and which one of its Outcomes it is.
    pub(crate) fn due(&mut self, number: u64) -> (Rc<str>, Rc<str>, usize) {
        let index = usize::try_from(number).ok();
        match index.and_then(|index| self.carried.get_mut(index)) {
            Some(c) => {
                c.due = c.due.saturating_add(1);
                (Rc::clone(&c.by), Rc::clone(&c.command), c.due)
            }
            None => ("an adapter".into(), "a Command".into(), 1),
        }
    }
    /// When the answer number `nth` to Command `number` was due. The clock can
    /// be past it, when a second instance took time.
    pub(crate) fn due_at(&self, number: u64, nth: usize) -> Option<VirtualTime> {
        let carried = self.carried.get(usize::try_from(number).ok()?)?;
        carried.answers.get(nth.checked_sub(1)?).copied()
    }
    /// How often `command` was carried out for `by`, up to Command `number`.
    fn count(&self, by: &str, command: &str, number: usize) -> usize {
        let until = self.carried.iter().take(number.saturating_add(1));
        until
            .filter(|c| *c.by == *by && *c.command == *command)
            .count()
    }
    /// The answer number `nth` to Command `number`, in words. `others` says
    /// whether other instances came before.
    pub(crate) fn answer(&self, number: u64, nth: usize, others: bool) -> String {
        let index = usize::try_from(number).unwrap_or(usize::MAX);
        let Some(c) = self.carried.get(index) else {
            return "an answer".to_owned();
        };
        let all = self.count(&c.by, &c.command, usize::MAX);
        let which = which(
            &c.command,
            self.count(&c.by, &c.command, index),
            all > 1,
            &from(&c.by),
            others,
        );
        if c.answers.len() > 1 {
            format!("the {} answer to {which}", ordinal(wide(nth)))
        } else {
            format!("the answer to {which}")
        }
    }
    /// Whether the last Command that was carried out reported an Outcome.
    pub(crate) fn answered(&self) -> bool {
        self.carried.last().is_some_and(|c| !c.answers.is_empty())
    }
    /// The place right after the last thing that happened, in words.
    pub(crate) fn now(&self, at: VirtualTime, others: bool) -> String {
        if self.thawed {
            // The Command was carried out long before.
            return format!("as soon as it goes on{}", ms(at));
        }
        let last = if self.led
            && let Some(c) = self.carried.last()
        {
            let nth = self.count(&c.by, &c.command, usize::MAX);
            let which = which(&c.command, nth, nth > 1, &from(&c.by), others);
            format!("{which} is carried out")
        } else {
            format!("{} is delivered", self.message(others))
        };
        format!("right after {last}{}", ms(at))
    }
    /// The last Message, in words.
    fn message(&self, others: bool) -> String {
        let Some(last) = self.delivered.last() else {
            return "the start".to_owned();
        };
        let nth = self.delivered.iter().filter(|m| *m == last).count();
        which(last, nth, nth > 1, "", others)
    }
    /// The place right before a batch, in words. `batch` holds its Commands,
    /// each after its plugin. Several plugins can take turns in any order, so
    /// none of their Commands is sure to be the first.
    pub(crate) fn before(
        &self,
        batch: &[(Rc<str>, Rc<str>)],
        at: VirtualTime,
        others: bool,
    ) -> String {
        let at = match at {
            VirtualTime(0) => String::new(),
            VirtualTime(at) => format!("at {at} ms, "),
        };
        match batch.split_first() {
            Some(((by, command), rest)) if rest.iter().all(|(other, _)| other == by) => {
                let nth = self.count(by, command, usize::MAX).saturating_add(1);
                let which = which(command, nth, nth > 1, &from(by), others);
                format!("{at}right before {which} is carried out")
            }
            _ => format!(
                "{at}right after {} is delivered, before any Command that it leads to is carried \
                 out",
                self.message(others)
            ),
        }
    }
}

fn from(by: &str) -> String {
    format!(" from {by}")
}

/// The `nth` of several things with the same text, or the only one so far.
fn which(text: &str, nth: usize, several: bool, from: &str, others: bool) -> String {
    if !several {
        return format!("`{text}`{from}");
    }
    let since = if others {
        " (counted since its last start)"
    } else {
        ""
    };
    format!("the {} `{text}`{from}{since}", ordinal(wide(nth)))
}

fn wide(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

/// ` at 5 ms`, or nothing at 0 ms.
pub(crate) fn ms(at: VirtualTime) -> String {
    match at {
        VirtualTime(0) => String::new(),
        VirtualTime(at) => format!(" at {at} ms"),
    }
}

/// `first`, `second`, `11th`.
pub(crate) fn ordinal(n: u64) -> String {
    let word = match n {
        1 => "first",
        2 => "second",
        3 => "third",
        4 => "fourth",
        5 => "fifth",
        _ => {
            let end = match (n % 10, n % 100) {
                (_, 11..=13) => "th",
                (1, _) => "st",
                (2, _) => "nd",
                (3, _) => "rd",
                _ => "th",
            };
            return format!("{n}{end}");
        }
    };
    word.to_owned()
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;

    const START: VirtualTime = VirtualTime(0);

    #[test]
    fn a_place_is_told_from_others_like_it() {
        let mut past = Past::default();
        past.delivered("Go".into());
        assert_eq!(past.now(START, false), "right after `Go` is delivered");
        past.carried("`a`".into(), "Pay".into(), vec![START]);
        let first = "right after `Pay` from `a` is carried out";
        assert_eq!(past.now(START, false), first);
        past.carried("`b`".into(), "Pay".into(), Vec::new());
        let other = "right after `Pay` from `b` is carried out at 7 ms";
        assert_eq!(past.now(VirtualTime(7), false), other);
        past.carried("`a`".into(), "Pay".into(), vec![START, VirtualTime(3)]);
        let second = "right after the second `Pay` from `a` is carried out";
        assert_eq!(past.now(START, false), second);
        assert_eq!(
            past.now(START, true),
            "right after the second `Pay` from `a` (counted since its last start) is carried out"
        );

        // Which Command, and which of its answers.
        let first = "the answer to the first `Pay` from `a`";
        assert_eq!(past.answer(0, 1, false), first);
        assert_eq!(past.answer(1, 1, false), "the answer to `Pay` from `b`");
        let last = "the second answer to the second `Pay` from `a`";
        assert_eq!(past.answer(2, 2, false), last);
        assert_eq!(past.due_at(2, 2), Some(VirtualTime(3)));

        past.delivered("Go".into());
        let again = "right after the second `Go` is delivered";
        assert_eq!(past.now(START, false), again);
    }

    #[test]
    fn a_batch_of_several_plugins_is_told_by_its_message() {
        let mut past = Past::default();
        past.delivered("Go".into());
        let batch: [(Rc<str>, Rc<str>); 2] =
            [("`a`".into(), "Pay".into()), ("`b`".into(), "Log".into())];
        assert_eq!(
            past.before(&batch[..1], START, false),
            "right before `Pay` from `a` is carried out"
        );
        assert_eq!(
            past.before(&batch, START, false),
            "right after `Go` is delivered, before any Command that it leads to is carried out"
        );
    }

    #[test]
    fn a_stopped_copy_that_was_paused_finishes_before_it_starts_again() {
        let mut story = Story::default();
        story.start(START, None);
        story.stop(1, "here");
        let second = story.start_copy(1, "there");
        story.ends(second, "finish");
        story.go_on(1, START);
        story.start_again(None);
        let last: Vec<_> = story.steps.iter().rev().take(2).map(|s| &*s.text).collect();
        assert_eq!(
            last,
            [
                "Start the first copy again on the same World",
                "Let the first copy go on, and let it finish"
            ]
        );
    }

    #[test]
    fn numbers_become_ordinals() {
        let told = [1, 2, 6, 11, 21, 112, 33_333].map(ordinal);
        assert_eq!(
            told,
            ["first", "second", "6th", "11th", "21st", "112th", "33333rd"]
        );
    }
}
