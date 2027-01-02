---
kind: product
parents: [find-a-timing-bug, write-and-test-a-plugin, connect-a-plugin-to-the-outside-world]
related: [simulation-replay, pure-logic]
evidence:
  - claim: planted-bugs
    tier: test
    at: crates/ganzir-explore/tests/programs.rs::every_planted_bug_is_found_with_the_default_settings
    asserts: "Each of six programs with a planted bug fails under the default settings, by one fault."
  - claim: every-combination
    tier: test
    at: crates/ganzir-explore/src/explore/tests.rs::no_run_is_missed_with_every_fault
    asserts: "An exploration does every different run that a plain enumeration of every plan does."
  - claim: correct-programs
    tier: test
    at: crates/ganzir-explore/tests/programs.rs::correct_programs_pass_with_one_and_with_two_faults
    asserts: "Correct programs, one with a timer and one whose bank refuses a lease that has run out, pass with one and with two faults."
  - claim: far-end
    tier: test
    at: crates/ganzir-explore/tests/lease.rs::a_read_that_takes_longer_than_the_lease_is_found
    asserts: "A program that never looks at its lease again fails by one late Outcome, with the other Faults ruled out."
  - claim: end-of-time
    tier: test
    at: crates/ganzir-explore/tests/faults.rs::a_test_fails_when_virtual_time_ends
    asserts: "A start and a timer near the end of virtual time each fail the test, with a fault and without, and the report says that virtual time ended."
  - claim: longest-wait
    tier: test
    at: crates/ganzir-explore/tests/lease.rs::a_store_that_checks_the_lease_makes_the_same_programs_pass
    asserts: "A program with a heartbeat gets a late Outcome after 20 clock moves, and the coverage says that a later one wasn't tried."
  - claim: freeze
    tier: test
    at: crates/ganzir-explore/tests/freeze.rs::a_freeze_alone_finds_the_bug_in_the_five_programs
    asserts: "Five programs with the same lease bug, three of them with a heartbeat or a poll every second, each fail by one freeze of ten years, and pass when the store refuses the write."
  - claim: freeze-in-a-batch
    tier: test
    at: crates/ganzir-explore/tests/freeze.rs::a_freeze_between_two_commands_of_a_batch_is_found
    asserts: "A freeze between the two Commands of one batch carries out the second one ten years after the first."
  - claim: no-time-passes
    tier: test
    at: crates/ganzir-explore/tests/reports.rs::a_step_limit_after_a_late_answer_names_what_to_do
    asserts: "A program that polls for a late Outcome without virtual time passing fails at the step limit, and the report names the statement that rules the late Outcome out."
  - claim: missed-deadline
    tier: test
    at: crates/ganzir-explore/tests/faults.rs::a_late_outcome_may_make_a_program_miss_its_starting_deadline
    asserts: "A program under a Starting Hold passes, although a late Outcome makes it miss its deadline."
  - claim: power-loss-in-a-batch
    tier: test
    at: crates/ganzir-explore/tests/faults.rs::a_power_loss_in_a_batch_leaves_the_rest_of_it_undone
    asserts: "The final worlds include the one where the power went after the first of two Commands and the second was never carried out by that instance."
  - claim: skipping
    tier: test
    at: crates/ganzir-explore/tests/programs.rs::skipping_loses_no_final_world
    asserts: "Every program ends in the same set of worlds with and without skipping, in fewer runs with it."
  - claim: not-repeatable
    tier: test
    at: crates/ganzir-explore/tests/faults.rs::a_program_that_does_not_repeat_fails
    asserts: "Commands in the order of a HashSet, and a real clock read into the world, each fail as not repeatable, naming the usual causes."
  - claim: limit
    tier: test
    at: crates/ganzir-explore/tests/programs.rs::an_estimate_is_within_a_factor_of_three
    asserts: "A test over its limit fails before a third of the runs it would need."
  - claim: bounded
    tier: test
    at: crates/ganzir-explore/tests/programs.rs::three_and_four_faults_end
    asserts: "Explorations with three and with four faults end."
  - claim: same-report
    tier: test
    at: crates/ganzir-explore/tests/faults.rs::a_failure_is_the_same_every_time
    asserts: "A failing test that is started twice gives the same report, byte for byte."
  - claim: report-text
    tier: test
    at: examples/release-check/tests/every_fault.rs::so_does_a_power_loss
    asserts: "The report names the test and when it fails, the assert's message, the steps to reproduce it, what rules the fault out, the world at the end and the run."
  - claim: report-steps
    tier: test
    at: crates/ganzir-explore/tests/reports.rs::no_two_runs_have_the_same_steps
    asserts: "No two different runs of an exploration are told by the same steps."
  - claim: world-access
    tier: compiler
    at: crates/ganzir-explore/src/world.rs
    asserts: "Opening the world from a handler, or inside another change, doesn't compile."
  - claim: comparable-world
    tier: compiler
    at: crates/ganzir-explore/src/run.rs
    asserts: "A world that holds a HashSet, and a second call of run, don't compile."
  - claim: one-refcell
    tier: ci
    at: clippy.toml
    asserts: "The Clippy job refuses core::cell::RefCell and core::cell::Cell without an #[expect]."
---

# An example test runs again under every fault

## Scope

Covers `ganzir-explore`, its attribute, and the [Faults](../glossary.md#testing) that it can cause in a simulated application. The simulation itself is under [simulation reproduces a run](simulation-replay.md). A run in that page's sense is one instance. A run of an explored test can hold several, one after another or one inside another, that share one [World](../glossary.md#testing). Why explore is built as it is stands in the records under `crates/ganzir-explore/docs/design-basis/architecture/`.

## Decision

An author writes one ordinary example test: a World to start from, the application, and asserts about the World at the end. The test runs once without a Fault, then again with every combination of up to a chosen number of Faults, each in every place where it can happen. The author declares no Fault. They rule out one that can't happen, in words, and the report of a failure names the words. It also gives numbered steps that reproduce the failure, which a reader can follow without knowing this tool. Each step is true of the run and names one place in it.

There are five Faults.

- The power goes after a Command was carried out and before its Outcome arrives. The rest of the batch is never carried out. The power is back at once, and in another run ten years later. That outlasts every lease, login and deadline that ends within ten years.
- The application freezes right after a Command was carried out. It stands still for ten years, and then the same instance goes on with everything it had in memory. The rest of the batch is carried out then. What came due meanwhile is all due at once. One adapter's Outcomes arrive in the order in which they were due. Between adapters [fair delivery](fair-delivery.md) decides, so a later one can go first. A phase deadline that has passed by then is handled as after a late Outcome. No check in the application can prevent a write under a lease that ran out meanwhile, so the store has to refuse it. An application that makes up for every beat it missed has ten years of them to make up for, and its test can fail at the step limit, also if the application is right. Shorter freezes aren't tried, and the coverage says so. So a store that refuses a write for a login of a week can hide that it doesn't check a lease of a minute.
- An Outcome arrives late. Every Outcome is tried, because only the run itself shows what the application does while it waits, and so what overtakes it. Every later Outcome of the same adapter waits behind it, because adapters promise their own order. If its instance ends first, it never arrives. The report and the coverage say how late it was, or that it never arrived.
  - **By a count.** It is late by one clock move, and by one more as long as the application still has something to do, up to a largest number: 20, or two more than the clock moves without a Fault if that is more. Without one, an application that polls until the Outcome arrives would never be done. Once its number is reached, it goes in after the work of that moment.
  - **As late as it can be.** In one more run it waits until nothing else is left to do, and then the clock moves on by ten years before it goes in, unless the application works on. That outlasts every lease, login and deadline that ends within those ten years.
  - **While the application works on.** An application that works on by itself, such as one that polls or sends heartbeats, gets a late Outcome after the largest number of clock moves. A later arrival isn't tried on it, and the coverage says so. A freeze finds a lease that runs out there, but a bug that also needs this Outcome to come last can stay unseen. An application that works on until the Outcome arrives, without any virtual time passing, never gets it. Its test fails at the step limit, also if the application is right, and the report names `assume(OutcomesOnTime)`.
- The operator stops the instance.
- A second instance works on the same World, to its end or until its power goes. The first one stands still meanwhile, so a program that polls for a lock with no end fails at the step limit. It goes on at the virtual time at which the second one ended. A second instance that misses a phase deadline has ended, and no fresh one follows it.

An author can bound two of these lengths, in words: how long the power is off, and how long a freeze lasts. A bounded freeze lasts exactly the longest time that the author names, or ten years if that is shorter. With 0 none is tried. A bounded power loss is tried with the power back at once, and with it off for the longest time that the author names for it, or ten years if that is shorter. With 0 the power is always back at once. Neither bound changes the other.

An author can also say that time doesn't matter. Then no freeze is tried, the power is always back at once, and an Outcome that is as late as it can be goes in without the ten years.

The clock never goes back. After a power loss, a stop, or a phase deadline that follows a Fault, a fresh instance with its own instance id starts on the same World, until an instance ends by itself. Only a second instance has no successor.

Virtual time has an end. When the clock of any run would reach or pass it, by a time off, a freeze, a timer, a late Outcome or the start, the test fails and says so, also if the application is right. A `start` or a timer is too far ahead then.

A test fails when its body or an instance panics, when an instance needs more [driver steps](../glossary.md#testing) than the limit or ends with an error that the application reports, when an adapter catches a panic of the World's `Hash` or `Debug`, when it stalls after a Fault although it exits without one, when it was stopped and stalls before it exits, and when a run doesn't repeat what an earlier run did before its new Fault. The last one means that the application or a simulated adapter isn't repeatable, and the report shows the first difference. The plugins and the Messages they handle, deliveries, the Commands that logic gave, the Outcomes that each one reported, virtual times and Worlds are compared, Messages and Commands by their `Debug` text. Each is compared before a Fault can happen at that place, so a Fault isn't blamed for what had already differed. A failure without a Fault is reported as an ordinary failing test. The limit is at least 1. If an instance misses a phase deadline and no new Fault happened while it ran, the next one has only the driver steps that are left of the limit.

An [Exploration](../glossary.md#testing) always ends. It leaves out a restart only when a fresh instance would see the same World, virtual time and instance id as one already explored, with as many driver steps left. If the author says that time doesn't matter, the virtual time may differ. The World's `Hash` and `Debug` together must show whatever matters in it. A test states its limit of runs, and fails before the bulk of them when an estimate goes over it. A passing test prints what it covered, and says so when it left something out or drew a sample. Under one release a repeatable test gives the same result and the same report on every machine.

Misuse surfaces as follows. A World that can't be compared, logic that opens the World, a World opened twice at once, and a second application in one test are compile errors. An application that doesn't fit together, one that keeps the World alive, and a body that never runs its application fail the test with what to change.

## The one shared cell

[Pure logic](../principles.md#pure-logic) keeps `std` and interior mutability out of the simulation crates. This is a permanent exception to it.

- **Decision.** `ganzir-explore` uses `std`, to catch panics, and one private `RefCell`, to share a World between simulated adapters.
- **Authority.** Nathaniel May, 2026-12-30.
- **Scope.** That crate and that one `RefCell`. Nothing in production depends on the crate. It is no precedent: any further use needs a new decision.

## Not promised

- That a passing test means the program is right. It says what was tried, and against which model of the outside world.
- Work half done inside one Command. A simulated adapter carries out a Command whole.
- That a difference between Messages or Commands is noticed if their `Debug` text doesn't show it.
- That a difference inside the logic or an adapter is noticed before it shows in a Command, an Outcome, a delivery or the World. A Message that a handler sends shows when it is delivered. A Fault that happens before then can take the blame.
- That another release explores in the same order or with the same number of runs.
- The wording of reports and of the coverage text.
- A limit on memory. A program that fills the memory can end the test process without a report.
- That a freeze of every length was tried. One length is, the longest.
- That two instances whose work interleaves were tried. The first one stands still while the second one works.
- That one order of Ganzir's own choices is enough. It doesn't replace the determinism check, which covers several.

## Stability

A release may add a Fault only if a test asks for it or the release is breaking, since a new Fault can fail a test that passed. A release may not try a Fault that a test ruled out, turn the clock back, hold back an Outcome while a later one of the same adapter arrives, or let a passing test claim more than it tried.

## Rejected

- A World carried by the Ecosystem, `Sim<World>`. An ordinary adapter can't be written for every World (E0207), so each would need a type parameter or a wrapper, and the simulation's public functions would change.
- Faults that the author lists for each test. A bug hides where the author didn't look.
- Comparing Worlds by a digest. Two different Worlds could pass for one.
- Asserts about what happened on the way. A correct retry changes it.

## Test

Can a correct program fail through something that can't happen in the world described above, or can a passing test claim to have covered something that it didn't? Either fails.

## Cases

- Pass — A due timer's Outcomes stay in their adapter's order when the first of them is late.
- Pass — A service that waits for a signal is still waiting at the end of its run.
- Pass — A heartbeat renews a lease every second, and the store refuses a write that comes after a freeze.
- Fail — A second instance ends an hour later, and the first one goes on an hour earlier.
- Fail — A sample of the runs with two Faults prints that every pair was tried.

## Evidence

- **Planted bugs** (test). Each of six programs with a planted bug fails under the default settings, by one fault. [Source](../../../crates/ganzir-explore/tests/programs.rs)
- **Every combination** (test). An exploration does every different run that a plain enumeration of every plan does. [Source](../../../crates/ganzir-explore/src/explore/tests.rs)
- **Correct programs** (test). Correct programs, one with a timer and one whose bank refuses a lease that has run out, pass with one and with two faults. [Source](../../../crates/ganzir-explore/tests/programs.rs)
- **Far end** (test). A program that never looks at its lease again fails by one late Outcome, with the other Faults ruled out. [Source](../../../crates/ganzir-explore/tests/lease.rs)
- **End of time** (test). A start and a timer near the end of virtual time each fail the test, with a fault and without, and the report says that virtual time ended. [Source](../../../crates/ganzir-explore/tests/faults.rs)
- **Longest wait** (test). A program with a heartbeat gets a late Outcome after 20 clock moves, and the coverage says that a later one wasn't tried. [Source](../../../crates/ganzir-explore/tests/lease.rs)
- **Freeze** (test). Five programs with the same lease bug, three of them with a heartbeat or a poll every second, each fail by one freeze of ten years, and pass when the store refuses the write. [Source](../../../crates/ganzir-explore/tests/freeze.rs)
- **Freeze in a batch** (test). A freeze between the two Commands of one batch carries out the second one ten years after the first. [Source](../../../crates/ganzir-explore/tests/freeze.rs)
- **No time passes** (test). A program that polls for a late Outcome without virtual time passing fails at the step limit, and the report names the statement that rules the late Outcome out. [Source](../../../crates/ganzir-explore/tests/reports.rs)
- **Missed deadline** (test). A program under a Starting Hold passes, although a late Outcome makes it miss its deadline. [Source](../../../crates/ganzir-explore/tests/faults.rs)
- **Power loss in a batch** (test). The final worlds include the one where the second of two Commands was never carried out by that instance. [Source](../../../crates/ganzir-explore/tests/faults.rs)
- **Skipping** (test). Every program ends in the same set of worlds with and without skipping, in fewer runs with it. [Source](../../../crates/ganzir-explore/tests/programs.rs)
- **Not repeatable** (test). Commands in the order of a `HashSet`, and a real clock read into the world, each fail as not repeatable, naming the usual causes. [Source](../../../crates/ganzir-explore/tests/faults.rs)
- **Limit** (test). A test over its limit fails before a third of the runs it would need. [Source](../../../crates/ganzir-explore/tests/programs.rs)
- **Bounded** (test). Explorations with three and with four faults end. [Source](../../../crates/ganzir-explore/tests/programs.rs)
- **Same report** (test). A failing test that is started twice gives the same report, byte for byte. [Source](../../../crates/ganzir-explore/tests/faults.rs)
- **Report text** (test). The report names the test and when it fails, the assert's message, the steps to reproduce it, what rules the fault out, the world at the end and the run. [Source](../../../examples/release-check/tests/every_fault.rs)
- **Report steps** (test). No two different runs of an exploration are told by the same steps. [Source](../../../crates/ganzir-explore/tests/reports.rs)
- **World access** (compiler). Opening the world from a handler, or inside another change, doesn't compile. [Source](../../../crates/ganzir-explore/src/world.rs)
- **Comparable world** (compiler). A world that holds a `HashSet`, and a second call of `run`, don't compile. [Source](../../../crates/ganzir-explore/src/run.rs)
- **One RefCell** (ci). The Clippy job refuses `core::cell::RefCell` and `core::cell::Cell` without an `#[expect]`. [Source](../../../clippy.toml)
