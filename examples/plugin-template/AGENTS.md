# Writing a plugin other applications can add

Design the plugin so an application author can combine it with unfamiliar
plugins and replace its peers with other implementations of the same protocol.
Use the [design basis](../../docs/design-basis/README.md) and its
[glossary](../../docs/design-basis/glossary.md) when changing the protocol.

## Depending on other plugins

- Depend on the Message types and their protocol. An application can use any
  plugin that implements that protocol. [Kernel admission](../../docs/design-basis/principles.md#admission)
- Route communication between plugins through the queue so the Witness sees
  everything needed for replay and simulation. Keep each adapter behind its
  own logic's Commands and return plain values as Outcomes.
  [Outcomes re-enter the queue](../../docs/design-basis/architecture/outcomes-re-enter.md)
- Preserve the protocol under every allowed schedule, regardless of where
  the application adds the plugin. [Order independence](../../docs/design-basis/principles.md#order-independence)
- Adding a type to `uses!` is a breaking change when existing applications must
  add it to `messages!`. For a published plugin, bump the minor version before
  1.0 and the major version from 1.0 onward.
  [Message enum](../../docs/design-basis/architecture/message-enum-written-out.md)

## Naming

- Declare a specific kebab-case plugin name in `LogicDefinition::name()`, such
  as `github-issues`. The name labels the plugin in config, logs and kernel
  reports. The kernel accepts any string and allows duplicates.
- If two plugins register the same config section, config loading fails.
  Use the same replacement name in `App::add_plugin_as` and the typed
  loader registration. For a startup-only load use `ganzir_config::typed::plugin_as`.
  For a watched file use `typed::section` with the live update constructor, or
  `typed::restart_only` for a section without live fields.
  [Plugin names](../../docs/design-basis/product/plugin-names.md)
  [Typed loader rustdoc](https://docs.rs/ganzir-config/latest/ganzir_config/typed/)

## Config

- Declare typed config with `ganzir_configurable::config_section!`. Use
  kebab-case TOML key literals and give each field a sensible default where
  possible. A required field such as a service address fails loading at
  startup when absent. Use `TimeLimit` for a time limit written as
  `"30 seconds"` or `"none"`.
- Let the application's `main` load config and pass the typed values to
  the plugin constructor. Depend on the `no_std` `ganzir-configurable` crate
  from logic. If the plugin needs an instance id, take `ganzir_run::InstanceId`
  in its constructor. The application's `main` creates it once and passes the
  same id to the runtime. [Instance id](../../docs/design-basis/product/instance-id.md)
- For a value that may change while running, declare a `live` field and pass
  its initial value to the constructor. Handle
  `ganzir_config_live::LiveConfig<YourPlugin>` and use `values_for` with the
  config section bound at construction. Keep the plugin usable with its
  initial values alone. An application can omit the live config plugin.
- Choose the field type by where its value comes from. Use `T` for a
  literal, `Derived<T>` for ordinary command output written as
  `{ command = "<command>" }`, and `SecretRef` for secret command output
  written as `{ secret = "<command>" }`. `Derived<T>` exposes ordinary
  values and its parse error may quote the output.
- Keep `SecretRef` and `Derived<T>` in restart-only config under top-level
  keys unused by live fields. Loading keeps the command reference without
  executing it. Each live key is applied as a whole.
- At startup, resolve a `SecretRef` with `ganzir_config::ResolveSecret::resolve`
  where `main` builds the adapter and pass the resulting `Secret<T>` straight
  to the adapter. Resolution errors identify the command and report its
  exit status when it fails to run successfully. The command's stdout and
  stderr stay out of the error. Keep resolved secrets out of Messages.
  [Trusted plugins](../../docs/design-basis/risk-budget.md#plugins-are-trusted)
- Resolve `Derived<T>` at the same startup boundary with
  `ganzir_config::ResolveDerived::resolve` for a `FromStr` type, or
  `resolve_with` for a custom parser. Pass the resolved value to the adapter.
  [Config rustdoc](https://docs.rs/ganzir-config)

## Logging

- Keep `serde` opt-in so applications can use the plugin without a
  serialization dependency. Derive `serde::Serialize` on Messages and
  Commands when the feature is enabled. Derive it on the application's
  Message enum when wiring the `ganzir-log` Witness to render deliveries
  and Commands. [Log Witness rustdoc](https://docs.rs/ganzir-log/latest/ganzir_log/struct.LogWitness.html)
- Use `tracing` for additional adapter diagnostics. Record primitives as
  typed fields and use `%` for display values. The `?` formatter writes
  quoted Debug text. Keep secret values out of serialized payloads and
  tracing fields. [Trusted plugins](../../docs/design-basis/risk-budget.md#plugins-are-trusted)

## Logic, Requests, and tests

- Keep logic deterministic and constructors free of I/O. Bring outside
  inputs in through Messages. Use `#![forbid(unsafe_code)]` and keep logic
  free of panics. This template uses `#![no_std]` with `alloc` so the
  compiler helps enforce purity. [Pure logic](../../docs/design-basis/principles.md#pure-logic)
- Keep Message types in `protocol` and re-export them from the crate root.
  Define them with the kernel and macros, with optional `serde` derives for
  logging. Keep them independent of logic and adapters. Extract a separate
  protocol crate when a second implementation needs it.
- A plugin can start as logic and one adapter in a crate. Separate `no_std`
  logic from an effectful adapter to keep the compiler's purity checks on
  the logic. Ship a simulation adapter and run the plugin in an application
  under simulation. Use `ganzir-test` as a dev-dependency and include both
  `preflight_test!` and `determinism_test!` in integration tests.
- Track open Requests in `ganzir_requests::OpenRequests`. Answer each
  tracked Request through the table with `respond`, `stopped` or the bulk
  methods such as `respond_all`. The table removes each Request as it answers
  it. Answering it directly can leave it in the table and lead to
  `Miswired::AnsweredTwice`. For an immediate Response to a Request that
  never enters the table, use `out.respond`.
  [Request lifecycle](../../docs/design-basis/product/request-lifecycle.md)
- Starting setup runs to completion before Stopping can begin. A Starting
  deadline exit skips Stopping. Document which Requests continue to run
  during Stopping and which the plugin stops.
  [Holds gate phases](../../docs/design-basis/product/holds-gate-phases.md)
