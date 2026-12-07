# Mutation baseline

Every mutant of `crates/ganzir/src/driver.rs` that Verus accepts is either rejected by a promise, or listed here against the tranche that will reject it. Update this file after each tranche's mutation pass (`python3 -I verification/mutants.py`). `verification/AGENTS.md` says how.

## Scores

| Head | Tranche | Mutants | Caught | Missed | Unviable | Caught of viable |
|---|---|---|---|---|---|---|
| `52d01b4` | 1, Lifecycle and Holds (safety only) | 188 | 63 | 96 | 29 | 40% (may be skewed: see below) |
| `d87d220` | 1, plus per-step progress | 188 | 72 | 87 | 29 | 45% |
| `285b851` | 1, after the second review | 192 | 70 | 89 | 33 | 44% |

At `285b851` two `take_in` mutants are missed that `d87d220` caught: its per-call promise moved to tranche 2, with the whole intake loop ([kernel-verification](../docs/design-basis/architecture/kernel-verification.md)). Every other group is as below, give or take a mutant as the code moved.

The `52d01b4` run reused stale worker copies when run with `--jobs` above 1, so some mutants were checked against an older `driver.rs`. `mutants.py` now refreshes its workers on every run.

## Missed at `285b851`, and where each group belongs

| Group | Missed | Mutants | Covered by |
|---|---|---|---|
| **Scheduling** | 30 | `next`'s quantum `<` → `<=` (an overrun); `flow_options`; `eligible` (8); `may_end_round` (5); `begin_round` (2); `next_explored` (6); `pick` (8); `take_at` | Tranche 2, the wait bound and FIFO ([fair-delivery](../docs/design-basis/product/fair-delivery.md), [choice-points](../docs/design-basis/architecture/choice-points.md)) |
| **Intake** | 2 | `take_in` skipped, or its declaration check reversed | Tranche 2, which proves the whole intake loop |
| **Miswired detection and routing** | 42 | `deliver` (6), `fan_out` (2), `deliver_to`, `label`, `view`, `may_end` (3), `absorb`'s Request and Reply checks (29) | Delivery reaching every target: the Witness tranche. The Request and Reply checks: the "one terminal answer" tranche ([request-lifecycle](../docs/design-basis/product/request-lifecycle.md)) |
| **Code Verus can't check** | 13 | `execute`, `execute_commands` (4), `explores` (2), `paired` (3), `message_name` (2), `answer_route`'s Detached arm | None while Verus can't name `E::Hub<M>` or read trait constants. These stay trusted and listed in `spec/obligations.toml`. |
| **Debug output** | 1 | `DriverSettings`'s `Debug` | Not a promise |
| **Progress, excused** | 1 | `next_explored` returning `Ok(None)` | Tranche 2: the progress obligations excuse an exploring scheduler until the explored path is proved |

## What generated mutants miss

cargo-mutants changes one operator or replaces one function's result. It does not try semantic edits, so each tranche also gets an adversarial review (`verification/AGENTS.md`, "Judging whether the spec has teeth"). The second and third reviews of tranche 1 found these, none of which the generated pass produces:

| Edit | Before | Now |
|---|---|---|
| `absorb` passes `apply_holds` an empty slice | verified | rejected: `hold_effect` |
| `absorb` skips `apply_holds` | verified | rejected: `hold_effect` |
| `absorb` always returns `HoldKeyNotIssued` | verified | rejected: `holds_checked` |
| `step` reads the clock without saving it | verified | rejected: `phase_clock` |
| A settled Starting returns `Delivered { seq: 0 }`, in `advance` | verified | rejected: `settles` |
| Running ignores a delivered `ShutdownRequested` | verified | rejected: `stops_on_request` |
| Starting doesn't record a delivered `ShutdownRequested` | verified | rejected: `records_first_request` |
| `start` drops the supplied Starting deadline | verified | rejected: `start_state` |
| `advance` clears the Starting deadline | verified | rejected: `same_settings` |
| A rejected `start` resets the phase's start time | verified | rejected: `start_state` |
| C3's axiom ensures `false` | 3 canaries failed | `canary_assumptions` verifies, and the check fails |
| `step` skips `take_in` for every Outcome | verified | verified: tranche 2 proves the whole intake loop |
| `step` returns a made-up `Delivered` before calling `advance` | verified | verified: tranche 2 (the intake loop) or the Witness tranche (which Envelope `Delivered` names) |

The full mutation job was skipped. Two manual halt mutations were checked:

- Mapping `Pick::Halt` to `Pick::Index(0)` in `pick` fails
  `halting_at_a_flow_choice_keeps_the_current_round`.
- Dropping the public `step` postcondition requiring exploration for a new halt
  fails the corresponding postcondition in the pinned `step_from_runtime` caller.
