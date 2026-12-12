---
kind: product
parents: [write-and-test-a-plugin, compose-an-application]
related: [pure-logic, one-queue, fact-confirmation]
evidence:
  - claim: messages-only
    tier: compiler
    at: crates/ganzir/src/plugin.rs::Out
    asserts: "A handler affects another plugin only through what it puts in its Out: Messages, and answers to the Requests it was sent. Its Holds go to the kernel and its Commands to its own adapter."
  - claim: tested-alone
    tier: test
    at: crates/ganzir-test/tests/seed.rs
    asserts: "A plugin's handlers are driven alone through the test kit, with no application around them."
---

# A plugin affects another only through Messages

## Scope

Covers how one plugin's logic can affect another's, inside one instance. Outside it: what runs the instance; services outside the application; and the kernel's own effects on every plugin, direct or indirect, such as a phase that a Hold keeps open ([holds-gate-phases](holds-gate-phases.md)).

## Decision

A plugin affects another plugin's logic only through Messages: what it sends, and how and when it answers the Requests it's sent. No plugin controls whether or when another runs. The world outside the application, including any state plugins share through it, reaches a logic only as an Outcome of its own adapter.

This is what makes local reasoning hold: a plugin's outcome depends only on the Messages it handles, so testing it alone, by driving its handlers with those Messages, proves something about it inside any application.

## Not promised

- The consistency of state shared outside the application. That is between the plugins and the service holding it.

## Stability

A release may not give a plugin a way to change what another plugin's logic receives other than through Messages, or to control whether or when another plugin runs. Any release may change what Not promised lists.

## Rejected

- **In-instance supervision.** Erlang/OTP supervisors restart and pause their children. A Ganzir instance is one deterministic run, so supervision belongs to whatever runs it.
- **An origin, so one plugin can monitor another.** Observing plugins is a Witness's job.

## Test

Can a plugin change what another plugin's logic receives, other than through Messages, or control whether or when it runs? Yes fails.

## Cases

- Pass — A thread-pool provider queues or refuses a session's work when it's busy.
- Pass — Two plugins keep shared state in a GitHub repository, each through its own adapter.
- Pass — A plugin handles its own inbox in any order it likes.
- Pass — A plugin holds `Stopping` until its last Command runs, so the instance exits later for every plugin. The kernel applies the Hold alike to every plugin.
- Fail — A plugin restarts or pauses another, or asks the kernel to slow it.

## Evidence

- **Messages only** (compiler). A handler affects another plugin only through what it puts in its Out: Messages, and answers to the Requests it was sent. Its Holds go to the kernel and its Commands to its own adapter. [Source](../../../crates/ganzir/src/plugin.rs)
- **Tested alone** (test). A plugin's handlers are driven alone through the test kit, with no application around them. [Source](../../../crates/ganzir-test/tests/seed.rs)
