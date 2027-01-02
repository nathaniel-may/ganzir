---
kind: architecture
parents: [find-a-timing-bug, actionable-failures]
related: [fault-exploration]
evidence:
  - claim: memory-runs-out
    tier: none
    asserts: "No test fills the memory, so nothing shows how a test process ends then."
---

# No limit on memory

Explore sets no limit on the memory that a test uses. A test process may be killed for using too much.

A limit would be a guess about the author's machine. Too low, it would stop a test that had room to go on. Too high, it would never be reached before the process is killed. It would also be a case of its own in every report, for something that the system already ends.

A killed process is a failed test, so this lets nothing pass. It costs the report: the author sees that the process ended, and has to find out why.

## Scope

Memory that an exploration uses, for the author's application and World as well as for its own records. Limits on runs and on driver steps are counts, so they mean the same on every machine.

## Test

Can explore itself end a test because of the memory that it uses? If it can, by a limit that is fixed, set or taken from the machine, the change fails.

## Cases

- Pass — The documentation says which applications can fill the memory, and that no report follows.
- Fail — Explore stops at two gigabytes and fails the test, on a machine with sixty-four.

## Rejected

A limit in bytes, fixed or as a setting, and one that is taken from the machine's free memory. The last would also make the same test end differently on two machines.

## Evidence

- **Memory runs out** (gap). No test fills the memory, so nothing shows how a test process ends then.
