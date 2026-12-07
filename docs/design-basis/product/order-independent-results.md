---
kind: product
parents: [compose-an-application, record-and-replay, write-and-test-a-plugin, implement-a-distributed-protocol]
related: [order-independence, choice-points, request-lifecycle]
evidence:
  - claim: one-answer-across-schedules
    tier: test
    at: crates/ganzir-sim/tests/plugin_order.rs::across_seeds_the_job_ends_stopped_or_detached_with_one_answer
    asserts: "Both Stopped and Detached are observed across seeds, exactly one in every run."
  - claim: sim-explores
    tier: compiler
    at: crates/ganzir-sim/src/lib.rs::run_scheduled
    asserts: "A const assertion rejects a scheduler that does not explore, and a compile_fail doctest passes PluginOrder."
---

# Valid schedules preserve observable contracts

## Scope

Covers differences caused by valid driver choices: which eligible flow delivers next, which of a Fact's handlers sees it next, and which plugin's Command runs next. Sim seeds explore schedules, with no claim to exhaustive coverage.

## Decision

A valid schedule may change which legitimate contender wins, such as a Request race or the first write to a shared store. It never changes whether a required terminal answer arrives, and every Fact still reaches each of its handlers once. A plugin is written to be correct under every valid schedule.

The standard simulation explores schedules by default: its `run` and `run_with` pick every choice from the seed, and `run_scheduled` takes only a scheduler that explores, so passing one that follows plugin order fails to compile. A plugin that depends on a schedule fails in simulation under some seeds, and the seed reproduces the failure.

## Not promised

- Plugin order in production. The production scheduler follows it today, but a plugin must not rely on it.
- That the seeds a test runs reach every schedule.

## Stability

In particular, a release may not let a valid schedule drop a required answer or deliver a Fact to a handler twice, or let the standard simulation run in plugin order. Any release may change which option production picks.

## Rejected

Tests pinned to one plugin order can pass even when the protocol breaks after replacing or rearranging plugins. Selecting plugin order for the standard sim would hide order-sensitive bugs.

## Test

Does a protocol rely on a particular first handler, flow or adapter when two choices are valid? Dependence that changes a required observation fails.

## Cases

- Pass — Seeded tests accept each valid race outcome and check that the requester saw one answer.
- Fail — The seed-based order checks exposed order dependence. Shuffling only recipients cannot expose a race in flow or Command order.

## Evidence

- **One answer across schedules** (test). Both Stopped and Detached are observed across seeds, exactly one in every run. [Source](../../../crates/ganzir-sim/tests/plugin_order.rs)
- **Sim explores** (compiler). A const assertion rejects a scheduler that does not explore, and a compile_fail doctest passes PluginOrder. [Source](../../../crates/ganzir-sim/src/lib.rs)
