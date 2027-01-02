# Design basis

This tree records the rules and contracts that ship in Ganzir. Start with the change you are considering. Find the rules it touches, walk their parents to the ranked [goals](goals.md), and follow related links to the rules that interact with them. A related node linked by an incident, a Message type or a Lifecycle phase binds the change just as a parent does.

Apply each node's **Test** to the proposed change and compare it with the passing and failing **Cases**. Judge the change against the node, then judge the node against its parents. Escalate a failing answer or a conflict between principles in the same bucket to the human. Only the human may grant a departure. For a conflict within a bucket, the resolution is a new bucket boundary or a move between buckets. The order of goal entries and of principle bucket headings gives precedence. Members of a principle bucket rank equally.

## What each kind of document is for

When a task leaves a decision open, consult the documents that answer these three questions.

- **What to build.** Stories describe what someone needs. Product decisions state what Ganzir promises to the people in those stories.
- **How to build it.** Principles are rules that could guide a wide range of codebases. Architecture decisions record how Ganzir is built by them.
- **How far to take it.** The [risk budget](risk-budget.md) ranks risks and says where missing coverage blocks a change. Mitigations record what coverage exists and where gaps remain.

Use all three together. Judge the proposed change by the needs and promises it serves, the rules and decisions that govern its construction, and the risks it must cover. The ranked goals guide all three.

## Shape

```
goals.md (ranked; written only by humans; + non-goals)
├── Principles: rules that other codebases could use (ranked; + non-principles)
│   └── Architecture: how this codebase is built (+ rejected alternatives)
├── Stories: who needs what (+ unsupported shapes)
│   └── Product: shape decisions authors design against (+ rejected alternatives)
└── Risk budget: how far to take it (ranked tiers)
    └── Mitigations (present | partial | missing)

Beside the tree: glossary.md, exceptions.md. Outside it are the repository README with the release policy, AGENTS.md with working instructions and where a change belongs, CONTRIBUTING.md with how to reach the maintainer, and the code's API docs and tests.
```

| Kind | Parents | What it holds |
| --- | --- | --- |
| [Goals](goals.md) | none | Ranked outcomes set by the maintainers, each with a statement, Scope, Test and Cases. Evidence supports shipped claims on the leaves. The file also lists Non-goals. |
| [Principles](principles.md) | goals | Ranked buckets of rules, each with a statement, Scope, Test and Cases. The file also lists Non-principles. |
| Stories | goals | A need, its Scope, Unsupported shapes, and links to the Product leaves it needs. Top-level stories serve library authors and application authors. A crate story may describe anyone the crate serves, such as someone running an application or configuring a plugin. A product leaf that no story needs is a candidate for deletion. |
| Architecture | principles or goals | A statement, Scope, Test, Cases, Rejected alternatives worth remembering, and Evidence paired with claims. Record any trade, scoped inversion or pending issue on the affected leaf. |
| Product | stories, at least one; goals | A shape decision for the people in its parent stories, in these sections: Scope; Decision, the shape stated as a promise to the people in its parent stories, saying where a misuse surfaces (a compile error, Preflight, a `Miswired` exit at run time, or a hang); Not promised, what those people can observe but must not rely on; Stability, what a release may not change without a [breaking change](glossary.md) and what any release may change. Every promise a product leaf's Decision makes, including the claims under it, holds across releases, so changing one is a breaking change. Any release may change what Not promised lists. Moving where a misuse surfaces to an earlier failure in the [actionable failures](goals.md#actionable-failures) ranking, such as from a `Miswired` exit to Preflight, is not a breaking change: code that relied on a misuse succeeding relied on something no release promised. A leaf's Stability lists only its particulars; Cost, only when the shape asks something of those people that a rejected alternative wouldn't, accepted for the reasons given; Rejected; Test; Cases; and Evidence paired with claims. Record any trade, scoped inversion or pending issue on the affected leaf. |
| [Risk budget](risk-budget.md) | goals | Ranked tiers, their Scope and assumptions, and whether a missing mitigation blocks. |
| Mitigations | risk tiers, at least one; goals | The risk, Scope and Coverage (present, partial or missing), paired with evidence. Link a planned mitigation with `Pending: #N`. |

A shape is an interface, what is and isn't expressible, or a runtime characteristic such as a performance bound or minimum hardware. Test every sentence of a product leaf with one question: would someone designing against Ganzir decide differently if it were otherwise? If not, the sentence belongs in rustdoc, a test or a code comment, not in the leaf. Not promised is a decision, not a gap to fill later. A target met with nothing given up has no Cost.

A Scope names where the rule applies and where it stops. A Test asks one question answerable from the proposed change and named evidence, and states which answer fails. A Test works at its own node’s level. Keep the parent’s Test on the parent and use unit test assertions as Evidence. Cases include at least one pass and one fail. Prefer shipped cases and incidents when they illustrate the boundary. Rejections that explain an implementation detail belong at that code.

## Where a node belongs

Place a node by two dimensions.

**The arm** is the kind of decision. Product is what we build, architecture is how we build it, and risk is how far we take it.

**The rank** is what the decision serves. Each arm is one path from the root, and a decision serves what stands above it.

- **Goals, stories, product.** A product decision serves the people in its user stories.
- **Goals, principles, architecture.** A principle could be applied to a wide range of codebases. An architecture decision is about this one, and serves principles.
- **Goals, risk budget, mitigations.** A mitigation, or a gap, serves the risk budget.

A node may name any of its ancestors as a parent, and none from another arm. A product leaf needs at least one story, and a mitigation at least one risk tier. An architecture leaf needs a principle or a goal. It doesn't have to name a goal, but may where that helps to justify it. Use `related` for a link across arms. The design-basis checker enforces these parent kinds.

Goals say what the project achieves for the world at large. Only humans write them. An agent can't derive one from the codebase, because the information isn't there.

To tell the arms apart, ask who relies on the sentence. Does it guide someone building Ganzir, or does it state what someone using Ganzir can rely on across releases? An instruction can express either.

- **Principle.** “Read time from Messages” tells someone writing logic how to keep it pure and deterministic. [Pure, deterministic logic](principles.md#pure-logic)
- **Product decision.** “Deliver each sender's Messages in the order it sent them” sounds like an instruction to whoever builds the scheduler. It guarantees delivery order to application and library authors. [Fair delivery](product/fair-delivery.md#decision)
- **Product decision.** “Explore reads no environment variables” looks like architecture. Authors design against it: what a test does is all in its code. [Fault exploration](product/fault-exploration.md#decision)
- **Product decision.** “Explore sets no limit on memory” looks like architecture too. Authors design against it: a test that needs a lot of memory may use it, and one that fills the memory is killed. [Fault exploration](product/fault-exploration.md#decision)

## Stories

A story names a person in a concrete situation, gives real examples, and describes what the person wants and why in their own words. Leave mechanisms to the Architecture and Product leaves. The story should still be true if the product were redesigned from scratch.

- [Add a runtime](stories/add-a-runtime.md)
- [Compose an application](stories/compose-an-application.md)
- [Connect a plugin to the outside world](stories/connect-a-plugin-to-the-outside-world.md)
- [Find a timing bug with an ordinary test](stories/find-a-timing-bug.md)
- [Implement a distributed protocol](stories/implement-a-distributed-protocol.md)
- [Record and replay](stories/record-and-replay.md)
- [Replace a component](stories/replace-a-component.md)
- [Replace the Tokio runtime](stories/replace-the-tokio-runtime.md)
- [Restart itself](stories/restart-itself.md)
- [Run many instances](stories/run-many-instances.md)
- [Start and drain an instance](stories/start-and-drain-an-instance.md)
- [Write and test a plugin](stories/write-and-test-a-plugin.md)

## File format

The four directories `architecture/`, `stories/`, `product/` and `mitigations/` are flat. Every file in them starts with YAML frontmatter. A Product leaf can have several Story parents. Use `related: []` when there is no concrete interaction and `evidence: []` for a story that points to its Product leaves.

```yaml
kind: product
parents: [compose-an-application]
related: [flows-served-in-turn]
evidence:
  - claim: bounded-front-message-wait
    tier: test
    at: crates/ganzir-sim/tests/liveness.rs::adversarial_schedulers_keep_the_wait_bound_and_each_senders_order
    asserts: "A front Message waits fewer than twice the flow count times the quantum deliveries."
```

A node in its own file takes its kebab-case slug from the filename without its extension. In the grouped goal, principle and risk files, the node’s heading is its slug, such as `## downstream-control`. Put the human-readable name on the first line beneath the heading, followed by `parents` and `related` where applicable. Top-level node slugs are unique across kinds. Use a level-two heading with the claim slug for a separately citable claim within a leaf. Claim names are unique within their node and can be reused in other nodes. Rank can change without changing a slug. Rename a slug only when necessary and update every citation in the same change.

Cite Markdown with a relative link to the file or heading fragment. In Rust, rustdoc, shell and Python, use `design-basis:<slug>` or `design-basis:<slug>#<claim>`. Run `python3 -I scripts/check-design-basis.py` from the repository root after editing a node or citation.

## Crate-scoped subtrees

Use `crates/<crate>/docs/design-basis/` for choices that apply to a crate or its family. The checker discovers these subtrees from tracked files. A crate can record the needs of the people it serves in a flat `stories/` directory alongside its flat `product/` and `architecture/` directories. Each node uses the same required sections as its top-level counterpart. Goals, principles, risks and mitigations live in the top-level tree.

A node's slug is unique within its crate. Cite it as `design-basis:<crate>/<slug>` or `design-basis:<crate>/<slug>#<claim>`. A bare slug in a citation always names a top-level node. In `parents` and `related`, use bare slugs for top-level nodes and qualified identifiers of the form `<crate>/<slug>` for crate nodes. A crate node takes the same kinds of parent as its [top-level counterpart](#where-a-node-belongs). Goals and principles are top-level, so a crate story takes top-level goals, and a crate architecture leaf top-level principles or goals. A crate product leaf needs at least one story, which can be top-level, in its own subtree, or in a family subtree it lists in `uses`.

A crate can cite or link to its own nodes and to top-level nodes. A family of crates can use one subtree. Each sibling opts in through its own `Cargo.toml`.

```toml
[package.metadata.design-basis]
uses = ["ganzir-time"]
```

`uses` lists other workspace crates by package name. Each listed crate must have a subtree and can cite its own nodes without a declaration. Citations, links and qualified `parents` or `related` references to those nodes are allowed within the declaring crate's directory. Use repository-relative links to crate nodes. A crate node's `related` link to a top-level node or another crate's node can be one-way. Related links within a crate require a reverse link.

Use the top-level [glossary](glossary.md) and define terms specific to one crate in that crate's leaves. The words that `ganzir-explore` uses in a sense of its own are the exception: they are in the glossary, because authors meet them when they write a test and read what it says. An evidence `at:` path can point anywhere in the repository. A principle that binds every plugin belongs at the top level and requires a maintainer's decision.

## Evidence

Pair each shipped claim with the assertion that supports it. For a Request guarantee, cite what reached the requester, including its count or value. A test that repeats the same failure establishes repeatability alone.

Rank evidence strongest first:

1. `compiler` for a type or a compile-fail example.
2. `ci` for a lint, target build or Verus proof.
3. `test` for a specific assertion in a test, doctest or fixture comparison.
4. `measurement` for a benchmark or other measurement, recording the machine, configuration and date it was taken on.
5. `config` for an inspectable configuration.
6. `none` for a gap. Supply `asserts` describing what remains unestablished and omit `at`.

A bound that holds on any machine, such as a maximum wait counted in deliveries, is a promise, and a test backs it. A measured characteristic, such as throughput, latency, memory use or minimum hardware, is backed by a measurement, and its numbers live in the report the leaf cites, not in the leaf.

## Changes and departures

Edit a shipped node in place in the pull request that ships the behavior. Git records its history. Accepted designs that have yet to ship stay in their issues. Add `Pending: #N` to a shipped leaf when an accepted design changes it and remove the line when that behavior ships.

Only a human may grant a departure. Record a permanent trade that follows the ranking as `Trades X for Y` on the leaf. Record a permanent inversion on the leaf with its decision, authority and scope. An expanded scope requires a new decision. Enter a temporary departure in [exceptions](exceptions.md), link it from the waived node, and remove or renew it with a new reason when its exit condition is met. A permanent, unscoped departure requires changing the rule or naming a non-goal.

The repository [README](../../README.md) introduces the shipped project and holds the [release policy](../../README.md#release-and-maintenance). [AGENTS.md](../../AGENTS.md) holds working instructions and explains [where a change belongs](../../AGENTS.md#where-a-change-belongs). [CONTRIBUTING.md](../../CONTRIBUTING.md) explains how to reach the maintainer. Rustdoc and tests describe the code and its observable behavior. The [glossary](glossary.md) defines the language those sources share.
