---
kind: architecture
parents: [admission, order-independence, expressible-and-replayable]
related: [admission, flows-served-in-turn, fair-delivery, order-independent-results, simulation-replay]
evidence:
  - claim: option-zero
    tier: test
    at: crates/ganzir/tests/flows.rs::option_zero_at_every_choice_is_plugin_order
    asserts: "An exploring scheduler that always picks zero produces the same deliveries as plugin order."
  - claim: bounded-choice
    tier: test
    at: crates/ganzir-sim/tests/liveness.rs::adversarial_schedulers_keep_the_wait_bound_and_each_senders_order
    asserts: "Front-of-flow wait stays below twice the flow count times the quantum."
  - claim: halt-at-flow-choice
    tier: test
    at: crates/ganzir/src/driver/tests.rs::halting_at_a_flow_choice_keeps_the_current_round
    asserts: "A flow halt exits without starting a new round, delivering a Message, or reporting a choice."
  - claim: halt-at-recipient-choice
    tier: test
    at: crates/ganzir/tests/flows.rs::halting_at_a_recipient_choice_skips_the_remaining_handlers
    asserts: "A recipient halt leaves only the first handler's Command in the Witness record."
  - claim: halt-at-command-choice
    tier: test
    at: crates/ganzir/tests/flows.rs::halting_at_a_command_choice_skips_the_remaining_adapters
    asserts: "A Command halt leaves only the first adapter's Outcome in the Hub."
---

# Schedulers choose among valid next steps

The driver offers choices among eligible flows, remaining Fact recipients, and plugins whose oldest Command is waiting. One option needs no scheduler call. Option zero follows plugin order and an out-of-range index selects zero. Each selected option is reported to the Witness. At any choice point the scheduler can return `Pick::Halt`, which exits the instance as `Halted` before that choice takes effect. A halt is not reported as a choice. Selecting an option preserves FIFO and the round's obligations. `PluginOrder` sets `EXPLORES` false and bypasses building option lists. Simulation uses `Seeded` or a replay scheduler and records option counts and picks.

## Scope

Applies to the driver and exploring runtimes. It gives no runtime permission to reorder Messages outside the offered set.

## Test

Does every offered option preserve the ordering level and the wait bound, and can replay detect an incompatible option count? A choice that bypasses either contract fails.

## Cases

- Pass — An adversarial scheduler chooses the last eligible flow and the bound still holds.
- Fail — Always making the first adapter Command run first would hide a contested write in the sim.

## Rejected

Keeping seeded permutation in the kernel would encode policy and prevent another scheduler from enumerating choices for model checking. Returning to the runtime mid-fan-out would add resumable delivery state. A seed alone cannot expose a divergent choice trace.

## Evidence

- **Option zero** (test). An exploring scheduler that always picks zero produces the same deliveries as plugin order. [Source](../../../crates/ganzir/tests/flows.rs)
- **Bounded choice** (test). Front-of-flow wait stays below twice the flow count times the quantum. [Source](../../../crates/ganzir-sim/tests/liveness.rs)
- **Flow halt** (test). A flow halt exits without starting a new round, delivering a Message, or reporting a choice. [Source](../../../crates/ganzir/src/driver/tests.rs)
- **Recipient and Command halts** (tests). A recipient halt skips the remaining handlers, and a Command halt skips the remaining adapters. [Source](../../../crates/ganzir/tests/flows.rs)
