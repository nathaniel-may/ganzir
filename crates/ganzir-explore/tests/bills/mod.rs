//! Programs that pay bills through an outside bank: correct ones, and ones
//! with a planted bug. [`Rules`] says which.
#![allow(
    clippy::missing_panics_doc,
    clippy::panic,
    dead_code,
    reason = "each test target uses a part of this test code"
)]

use alloc::borrow::Cow;

use ganzir::{
    Adapter, Answer, App, AppBuilder, Logic, LogicDefinition, Out, Plugins, RequestId,
    ShutdownRequested, Started, Wiring,
};
use ganzir_ecosystem_sim::{Sim, SimCx, VirtualTime};
use ganzir_explore::Shared;
use ganzir_run::InstanceId;
use ganzir_time::{TimeIs, TimeOutcome, TimerFired, TimerRequested, When};
use ganzir_time_sim::SimTime;

pub const DAY: u64 = 24 * 60 * 60 * 1_000;
const WEEK: u64 = 7 * DAY;
/// How long a lease on the work lasts.
const LEASE: u64 = 60_000;
/// How long the bank takes to answer.
const BANK: u64 = 5_000;
/// How long a program waits for the bank before it does something else.
const TIMEOUT: u64 = 30_000;

/// Everything outside the application: the books, and the bank.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct World {
    pub bills: Vec<Bill>,
    pub payments: Vec<Payment>,
    /// Who may work on the bills, and until when.
    pub lease: Option<(InstanceId, u64)>,
    /// When the login at the bank runs out.
    pub login: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Bill {
    pub id: u32,
    pub settled: bool,
    pub given_up: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Payment {
    pub bill: u32,
    pub reference: Option<String>,
    /// Whether the lease on the work had run out.
    pub too_late: bool,
}

/// A world with `bills` open bills and nothing paid.
pub fn open_bills(bills: u32) -> World {
    World {
        bills: (1..=bills)
            .map(|id| Bill {
                id,
                settled: false,
                given_up: false,
            })
            .collect(),
        payments: vec![],
        lease: None,
        login: None,
    }
}

/// Asserts that each bill was paid once, in time, and is settled.
#[track_caller]
pub fn assert_paid_once(world: &World) {
    for bill in &world.bills {
        let paid = world.payments.iter().filter(|p| p.bill == bill.id).count();
        assert_eq!(paid, 1, "bill {} was paid {paid} times", bill.id);
        assert!(bill.settled, "bill {} was never settled", bill.id);
    }
    assert!(
        world.payments.iter().all(|p| !p.too_late),
        "a bill was paid after the lease had run out"
    );
}

/// How a program pays. The default is correct.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rules {
    /// Pays with the bill's reference, so the bank ignores a repeat.
    pub reference: bool,
    /// Looks whether the bill is paid before it pays.
    pub look: bool,
    /// Settles the bill before it pays.
    pub settle_first: bool,
    /// What it does when the bank doesn't answer in time.
    pub timeout: Timeout,
    pub lease: Lease,
    /// Uses a login that lasts a week, whether or not it has run out.
    pub login: bool,
    /// Gives up on a bill that is older than a day.
    pub give_up: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Timeout {
    /// It waits as long as it takes.
    None,
    /// It pays again with the same reference.
    SameReference,
    /// It takes the timeout as "not done", and pays with a new reference.
    NewReference,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lease {
    None,
    /// One instance's lease, which the bank checks.
    Checked,
    /// It goes on under a lease it finds, without looking at its end.
    Unchecked,
}

pub const CORRECT: Rules = Rules {
    reference: true,
    look: false,
    settle_first: false,
    timeout: Timeout::None,
    lease: Lease::None,
    login: false,
    give_up: false,
};

/// The programs with a planted bug.
pub const PLANTED: [(&str, Rules); 6] = [
    (
        "look, then pay",
        Rules {
            look: true,
            reference: false,
            ..CORRECT
        },
    ),
    (
        "pay without a reference",
        Rules {
            reference: false,
            ..CORRECT
        },
    ),
    (
        "settle before it is paid",
        Rules {
            settle_first: true,
            ..CORRECT
        },
    ),
    (
        "take a timeout as not done",
        Rules {
            timeout: Timeout::NewReference,
            ..CORRECT
        },
    ),
    (
        "pay after the lease has run out",
        Rules {
            lease: Lease::Unchecked,
            ..CORRECT
        },
    ),
    (
        "go on with an old login",
        Rules {
            login: true,
            ..CORRECT
        },
    ),
];

/// The programs without a bug.
pub const RIGHT: [(&str, Rules); 3] = [
    ("pay with a reference", CORRECT),
    (
        "repeat after a timeout",
        Rules {
            timeout: Timeout::SameReference,
            ..CORRECT
        },
    ),
    (
        "pay under a checked lease",
        Rules {
            lease: Lease::Checked,
            ..CORRECT
        },
    ),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Do {
    TakeLease(InstanceId),
    FindLease,
    ReturnLease(InstanceId),
    LogIn,
    /// Read the first bill that isn't done.
    Next,
    Look(u32),
    Pay {
        bill: u32,
        reference: Option<String>,
        lease: Option<InstanceId>,
    },
    Settle(u32),
    GiveUp(u32),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Done {
    Ready,
    /// Another instance has the lease until then.
    LeaseTaken(u64),
    Next {
        bill: Option<u32>,
        now: u64,
    },
    Looked {
        bill: u32,
        paid: bool,
    },
    Paid(u32),
    Refused,
    Settled(u32),
    Returned,
}
ganzir_macros::outcome!(Done);
ganzir_macros::messages! {
    pub enum Msg { Done(Done) }
}
/// The Messages of a program that also uses the time plugin.
pub mod timed {
    use super::{Done, TimeIs, TimeOutcome, TimerFired, TimerRequested};
    ganzir_macros::messages! {
        pub enum Msg {
            Done(Done),
            TimeIs(TimeIs),
            TimerRequested(TimerRequested),
            TimerFired(TimerFired),
            TimeOutcome(TimeOutcome),
        }
    }
}

/// The logic that pays, one bill after another.
struct Payer {
    rules: Rules,
    me: InstanceId,
    /// The bill that the bank was asked to pay.
    paying: Option<u32>,
    attempt: u32,
    timers: Vec<(RequestId<TimerRequested>, Timer)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Timer {
    Bank(u32),
    Lease,
}

impl Payer {
    fn begin(&mut self) -> Do {
        match self.rules.lease {
            Lease::Checked => Do::TakeLease(self.me),
            Lease::Unchecked => Do::FindLease,
            Lease::None if self.rules.login => Do::LogIn,
            Lease::None => Do::Next,
        }
    }
    fn pay(&mut self, bill: u32) -> Do {
        self.paying = Some(bill);
        self.attempt += 1;
        let reference = match self.rules.timeout {
            Timeout::NewReference => format!("bill {bill}, attempt {}", self.attempt),
            _ => format!("bill {bill}"),
        };
        Do::Pay {
            bill,
            reference: self.rules.reference.then_some(reference),
            lease: (self.rules.lease == Lease::Checked).then_some(self.me),
        }
    }
    /// What to do after `done`, or `None` when all the work is done.
    fn after(&mut self, done: &Done) -> Option<Do> {
        Some(match *done {
            Done::Ready => Do::Next,
            Done::Next { bill: None, .. } if self.rules.lease == Lease::Checked => {
                Do::ReturnLease(self.me)
            }
            Done::Next { bill: None, .. } | Done::Returned => return None,
            Done::Next {
                bill: Some(bill),
                now,
            } => {
                if self.rules.give_up && now > DAY {
                    Do::GiveUp(bill)
                } else if self.rules.look {
                    Do::Look(bill)
                } else if self.rules.settle_first {
                    Do::Settle(bill)
                } else {
                    self.pay(bill)
                }
            }
            Done::Looked { bill, paid: true } => Do::Settle(bill),
            Done::Looked { bill, paid: false } => self.pay(bill),
            Done::Paid(_) if self.rules.settle_first => Do::Next,
            Done::Paid(bill) => Do::Settle(bill),
            Done::Settled(bill) if self.rules.settle_first => self.pay(bill),
            Done::Settled(_) => Do::Next,
            // The lease ran out: take it again. Without one it was the login,
            // and this program gives up.
            Done::Refused if self.rules.lease == Lease::Checked => self.begin(),
            Done::Refused => return None,
            Done::LeaseTaken(_) => Do::TakeLease(self.me),
        })
    }
}

impl LogicDefinition for Payer {
    type Command = Do;
    type Outcome = Done;
    fn name() -> Cow<'static, str> {
        "payer".into()
    }
}

/// Without the time plugin: it has no timeout, and never waits for a lease.
impl Logic<Msg> for Payer {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(|this: &mut Self, _: &Started, out: &mut Out<Msg, Self>| {
            out.command(this.begin());
        })
        .on(
            |this: &mut Self, done: &Done, out: &mut Out<Msg, Self>| match this.after(done) {
                Some(next) => out.command(next),
                None => out.send(ShutdownRequested),
            },
        );
    }
}

impl Payer {
    fn on_done(&mut self, done: &Done, out: &mut Out<timed::Msg, Self>) {
        match done {
            Done::LeaseTaken(until) => {
                let at = When::At(ganzir_time::Instant(*until));
                let id = out.request(TimerRequested { when: at });
                self.timers.push((id, Timer::Lease));
                return;
            }
            // An answer to a payment that was repeated meanwhile.
            Done::Paid(bill) if self.paying != Some(*bill) => return,
            Done::Paid(_) | Done::Refused => self.paying = None,
            _ => {}
        }
        match self.after(done) {
            Some(next) => self.command(next, out),
            None => out.send(ShutdownRequested),
        }
    }
    fn command(&mut self, next: Do, out: &mut Out<timed::Msg, Self>) {
        if let Do::Pay { bill, .. } = &next
            && self.rules.timeout != Timeout::None
        {
            let when = When::After(TIMEOUT);
            let id = out.request(TimerRequested { when });
            self.timers.push((id, Timer::Bank(*bill)));
        }
        out.command(next);
    }
    fn on_timer(
        &mut self,
        answer: Answer<'_, TimerRequested>,
        id: RequestId<TimerRequested>,
        out: &mut Out<timed::Msg, Self>,
    ) {
        let Some(at) = self.timers.iter().position(|(timer, _)| *timer == id) else {
            return;
        };
        let (_, timer) = self.timers.remove(at);
        let Answer::Response(_) = answer else {
            return;
        };
        match timer {
            Timer::Lease => out.command(Do::TakeLease(self.me)),
            Timer::Bank(bill) if self.paying == Some(bill) => {
                let next = self.pay(bill);
                self.command(next, out);
            }
            Timer::Bank(_) => {}
        }
    }
}

impl Logic<timed::Msg> for Payer {
    fn wire(w: &mut Wiring<Self, timed::Msg>) {
        w.on(
            |this: &mut Self, _: &Started, out: &mut Out<timed::Msg, Self>| {
                let first = this.begin();
                this.command(first, out);
            },
        )
        .on(Self::on_done)
        .on(Self::on_timer);
    }
}

/// The books and the bank, simulated.
struct SimBank {
    world: Shared<World>,
    /// Whether the bank takes time to answer.
    slow: bool,
}

impl Adapter for SimBank {
    type Ecosystem = Sim;
    type Command = Do;
    type Outcome = Done;

    fn execute(&mut self, command: Do, cx: &mut SimCx<Done>) {
        let now = cx.now().0;
        let mut at = now;
        if self.slow && matches!(command, Do::Pay { .. }) {
            at += BANK;
        }
        let done = self.world.change(cx, |w| w.carry_out(command, now));
        cx.schedule_at(VirtualTime(at), done);
    }
}

impl World {
    fn carry_out(&mut self, command: Do, now: u64) -> Done {
        match command {
            Do::TakeLease(me) => match self.lease {
                Some((owner, until)) if owner != me && now < until => Done::LeaseTaken(until),
                _ => {
                    self.lease = Some((me, now + LEASE));
                    Done::Ready
                }
            },
            Do::FindLease => {
                let me = InstanceId::from_seed(0);
                self.lease.get_or_insert((me, now + LEASE));
                Done::Ready
            }
            Do::ReturnLease(me) => {
                self.lease = self.lease.filter(|(owner, _)| *owner != me);
                Done::Returned
            }
            Do::LogIn => {
                self.login.get_or_insert(now + WEEK);
                Done::Ready
            }
            Do::Next => Done::Next {
                bill: self
                    .bills
                    .iter()
                    .find(|b| !b.settled && !b.given_up)
                    .map(|b| b.id),
                now,
            },
            Do::Look(bill) => Done::Looked {
                bill,
                paid: self.payments.iter().any(|p| p.bill == bill),
            },
            Do::Pay {
                bill,
                reference,
                lease,
            } => {
                let valid = |me| self.lease.is_some_and(|(o, until)| o == me && now < until);
                if lease.is_some_and(|me| !valid(me))
                    || self.login.is_some_and(|until| now >= until)
                {
                    return Done::Refused;
                }
                let repeated = self
                    .payments
                    .iter()
                    .any(|p| reference.is_some() && p.reference == reference);
                if !repeated {
                    self.payments.push(Payment {
                        bill,
                        reference,
                        too_late: self.lease.is_some_and(|(_, until)| now >= until),
                    });
                }
                Done::Paid(bill)
            }
            Do::Settle(bill) => {
                self.bill(bill).settled = true;
                Done::Settled(bill)
            }
            Do::GiveUp(bill) => {
                self.bill(bill).given_up = true;
                Done::Settled(bill)
            }
        }
    }
    fn bill(&mut self, id: u32) -> &mut Bill {
        self.bills
            .iter_mut()
            .find(|b| b.id == id)
            .unwrap_or_else(|| panic!("no bill {id}"))
    }
}

fn payer(rules: Rules, world: &Shared<World>) -> Payer {
    Payer {
        rules,
        me: world.instance(),
        paying: None,
        attempt: 0,
        timers: vec![],
    }
}

/// The program with one adapter, for rules without a timeout or a checked
/// lease.
pub fn plain(rules: Rules, world: Shared<World>) -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>> {
    let payer = payer(rules, &world);
    App::builder().add_plugin((payer, SimBank { world, slow: false }))
}

/// The program with the time plugin beside it, and a bank that takes time.
pub fn with_time(
    rules: Rules,
    world: Shared<World>,
) -> AppBuilder<Sim, timed::Msg, impl Plugins<Sim, timed::Msg>> {
    let payer = payer(rules, &world);
    App::builder()
        .add_plugin(ganzir_time::plugin(SimTime))
        .add_plugin((payer, SimBank { world, slow: true }))
}
