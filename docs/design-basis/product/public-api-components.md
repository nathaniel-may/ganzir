---
kind: product
parents: [replace-a-component, compose-an-application, write-and-test-a-plugin]
related: [message-enum-written-out, request-lifecycle]
evidence:
  - claim: handwritten-message
    tier: compiler
    at: crates/ganzir/src/lifecycle.rs::ShutdownRequested
    asserts: "The kernel declares its own Message by hand against the traits that the macros implement."
  - claim: renamed-dependencies
    tier: ci
    at: .github/workflows/ci.yml
    asserts: "Workspace testing includes the renamed-dependency member and its Preflight test."
  - claim: one-stopped
    tier: test
    at: crates/ganzir-requests/tests/open_requests.rs::cancellation_reports_and_removes_once
    asserts: "Stopping consumes the entry so a repeated stop produces no second operation."
---

# First-party helpers use only the public API

## Scope

Covers the first-party macros (`ganzir-macros`), request helpers (`ganzir-requests`) and test kit (`ganzir-test`), and replacements for them. Implementation details are local to each crate or its replacement.

## Decision

The macros, the request helpers and the test kit use only the kernel's public API, so a downstream crate can replace any of them, or an application can write the same code by hand. Each macro expands to kernel trait impls a library author could write by hand. The test kit's checks run through the kernel's and the simulation's public APIs.

They work under renamed dependencies. A macro reaches the kernel through its own crate's dependency, and the test kit's macro expands only to items of the test kit and what the caller passes in, so an application can give either crate, or the kernel, any name.

The request helpers answer each Request once: a provider that answers or stops a Request through its table removes it, so the helper cannot report one Reply twice. A requester can send and record a Request in one operation and cancel everything it still has pending.

Misuse surfaces at compile time. A replacement that names the kernel by a bare path fails to compile under a renamed dependency. A macro used with a kernel other than the one it was released with implements another kernel's traits, so nothing it declares is a Message to the application's kernel, which is an opaque compile error.

## Not promised

- The path a macro expansion uses to reach the kernel, or any other part of an expansion's shape beyond the trait impls it writes.
- How the request helpers store their tables.

## Stability

In particular, `ganzir-macros` and the kernel are used at the same version: a release of the macros pairs with the kernel it was released with. A release may not make a first-party helper depend on kernel API that is not public, or stop its macros working under a renamed dependency.

## Rejected

The kernel keeps the traits, and the convenience macros stay in a replaceable crate. The kernel need not track what a requester still considers pending; that state belongs to the requester.

## Test

Can each helper be replaced by code using only the kernel's public API, does it work under renamed dependencies, and can one stored Reply be reported twice through it? A private dependency, a bare dependency path or a double answer fails.

## Cases

- Pass — An expansion in the renamed-dependency package passes Preflight, and reporting stopped consumes the stored Reply.
- Fail — A test kit requiring the original driver’s private fields cannot be replaced externally.

## Evidence

- **Handwritten message** (compiler). The kernel declares its own Message by hand against the traits that the macros implement. [Source](../../../crates/ganzir/src/lifecycle.rs)
- **Renamed dependencies** (ci). Workspace testing includes the renamed-dependency member and its Preflight test. [Source](../../../.github/workflows/ci.yml)
- **One stopped** (test). Stopping consumes the entry so a repeated stop produces no second operation. [Source](../../../crates/ganzir-requests/tests/open_requests.rs)
