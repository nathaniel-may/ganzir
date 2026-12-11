# Goals

These goals govern Ganzir, its kernel, first-party crates, and examples. Rank follows the order below.

## downstream-control

**Downstream control**

Application authors and library authors control application policy in code they own. The kernel fixes the shared guarantees that independent plugins and runtimes rely on. Requiring a fork to choose a policy fails this goal, while a feature that is possible to express but awkward to implement does not.

**Scope** covers where a feature belongs and which of its choices downstream code can control. Apply it when adding or changing a feature, including one that already lives in the kernel. Use [kernel admission](principles.md#admission) to judge specific kernel responsibilities.

**Test** — Given a feature, does it belong in Ganzir? Features are implemented as plugins unless a plugin would break if two runtimes did it differently, or supplying it downstream would need a convention every plugin, protocol or application carries: coordination across all plugins. The change fails if it puts a feature that meets neither condition in the kernel, or keeps downstream code from supplying one that does.

**Cases**

- Pass, in Ganzir — Request correlation and cancellation. Plugin-chosen keys were a convention every protocol had to carry, and two requesters could collide.
- Pass, in Ganzir — Strict serializable order for message delivery. Weakening this order is still possible as an opt-in measure.
- Pass, in Ganzir — The Witness trait. Supplying it downstream would need a convention that every plugin carries.
- Fail — A kernel Message type with several responders. An application can send a Fact and collect replies in a plugin, so Requests keep one handler.
- Fail — Adding `open`, `respond_all` and `cancel_all` in Ganzir. These left the kernel for `ganzir-requests`. Each operation is bookkeeping local to the provider or requester.
- Fail — A kernel-owned instance id was withdrawn because `main` can make one and no plugin breaks when two runtimes make it differently. Instance ids now come from `ganzir-run`.
- Fail — A kernel character-set restriction would prevent an application from passing names with underscores to its metrics backend.

## actionable-failures

**Actionable failures for agents**

Applications, plugins and runtimes are mostly written by agents. A good failure points to the declaration or edit that brings the code into the supported shape. Clarity beats timing, and clarity beats elegant-looking code. Being autonomously buildable matters more than being simple or obvious to a human.

Best first:

1. A clear compile error, including a `compile_fail` doctest.
2. A clear Preflight error when the application is built, before the first delivery.
3. A clear failure in a standard first test (`determinism_test!`, or any test that runs the application in simulation).
4. An opaque compile error.
5. A failure in simulation under some seeds only, reproducible from the seed.
6. A `Miswired` exit at runtime.
7. A hang or wrong behavior against a documented convention.
8. A hang or silent wrong behavior against an undocumented one.

**Scope** covers contracts downstream code relies on. A contract is checkable early when the compiler or a standard first test has enough information to distinguish a valid use from a violation. The compiler can compare Ecosystem types at composition, and Preflight checks the assembled plugin wiring and runs each plugin's composition check. Document a contract as a convention when those checks cannot enforce it.

**Test** — Where does a violation first surface in this ranking? The change fails if there is a higher ranked failure mode available that was not implemented. Nothing may be committed as the lowest tier.

**Cases**

- Pass — A mismatched Ecosystem is a compile error at composition.
- Fail — A Witness hook with an empty default body let a wrapper drop records silently. Every hook is now required, so a wrapper that doesn't forward one fails to compile.

## reliable-composition

**Reliable composition**

Plugins written independently of each other work together because the kernel's guarantees hold on every conforming runtime.

**Scope** covers the kernel's promises to plugins and runtimes: what they are, where they're stated, and whether every conforming runtime keeps them. What a first-party plugin promises other plugins belongs to that plugin's own contract.

**Test** — Can a plugin that knows only its own code and the kernel's stated promises be correct next to any other plugins, on any conforming runtime? The change fails if a plugin's correctness depends on what another plugin or the runtime happens to do, or on a promise that isn't stated where a plugin author would find it.

**Cases**

- Pass — Shutdown settles only when no Hold, queued Message or pending Command is left, so a plugin's last Command runs before the instance exits, however soon the other plugins finish.
- Pass — A plugin can't forge kernel or provider Messages. Without this, plugins must conform to a convention.
- Fail — A plugin whose correctness depends on its position in the plugin list.

## expressible-and-replayable

**Expressible and replayable workflows**

Application authors can express every behavior they want to, and reproduce the application's logic from recorded inputs, settings and choices.

**Scope** covers composition, Lifecycle and replay of application decisions. The application supplies its own workflow and deployment policy. Replay uses recorded adapter inputs to the logic.

**Test** — Can an application compose the proposed workflow through its plugins and Lifecycle, and reproduce its decisions in simulation from the same recorded inputs, settings and choices? A change fails if a step needs hand routing that the application cannot express in code, or if a decision depends on information the run cannot record.

**Cases**

- Pass — The sim records choices and replays the trace, so an application can reproduce a failing run before deciding whether to deploy a change.
- Pass — An application can be written with Ganzir plugins that modifies, checks and redeploys its own source
- Fail — Recording a bootstrap config while omitting the run's resolved settings would leave a revision replaying under different settings.

## deployment-agnostic

**Deployment agnostic**

Applications can be written for any deployment configuration across one or many machines.

**Scope** covers intrinsic machine, instance and environment dependencies of the shared interfaces. An application owns its distributed state and coordination.

**Test** — Inspect the state and identity interfaces. The change fails if it requires a single process or machine even when an application supplies its own coordination.

**Cases**

- Pass — Each instance records its own id and plugins coordinate through adapters.
- Fail — A kernel-wide in-memory claim table used as the sole coordinator would confine claims to one process.

## Non-goals

Data-plane throughput, real-time frame loops, runtime plugin loading, running on bare metal (which `no_std` logic happens to allow) and [confidentiality between plugins](risk-budget.md#plugins-are-trusted) are outside these goals.
