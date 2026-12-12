# Changelog

All notable changes to the Ganzir crates are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Breaking changes

- **`ganzir-log` map keys render as one name, and two keys with the same name are an error.** `Key` is now a string newtype instead of an enum of `Str`, `Bool`, `Int` and `UInt`. `Payload::from_serialize` converts each map key to the name it renders as, so the integer `1` and the string `"1"` are the same key, and it fails with `Error::MapKey(name)` when two keys of one map, or two fields of one struct, render the same. No JSON object of a payload built this way repeats a member name. Payloads built by hand with `Payload::new` or `Payload::adapter_line` are not checked, and their maps must keep their keys distinct. The error for a map key of an unsupported type is renamed `Error::KeyType`. In text, a string key that reads as a number or a bool is no longer quoted: `m."1"=1` is now `m.1=1`. The log format stays `log-format=1`, so format 1 text logs can hold either spelling, and a log written by 0.3.0 can hold both `m.1` and `m."1"` in one map.

### Upgrade from v0.3.0

1. Replace `Key::Str(name)` with `Key::from(name)`, which takes a `&'static str` or a `String`; for a `Cow<'static, str>`, use `Key::from(name.into_owned())`. Replace `Key::Int(n)`, `Key::UInt(n)` and `Key::Bool(b)` with `Key::from(n.to_string())` or `Key::from(b.to_string())`. Read a key's name with `Key::as_str`.
2. Match `Error::KeyType` where you matched `Error::MapKey`, and handle `Error::MapKey(name)` for a payload whose map repeats a rendered name, such as a map serialized with both `1` and `"1"` as keys.
3. Update any text-log parser or snapshot that expects a string key spelled like a number or a bool to be quoted. Read each segment as a string by its exact spelling: unquote a quoted segment and keep a bare one verbatim, never converting it to a number, so `m.01` and `m.1` stay two keys. To keep every field of a line written by 0.3.0, where `m.1` and `m."1"` were an integer and a string key, key them by their spelling as written, quotes included.

## [0.3.0]

Released as the Git tag `v0.3.0` of <https://github.com/nathaniel-may/ganzir>. Install it as a Git dependency.

### Breaking changes

- **Building an application runs Preflight.** Compose plugins on an `AppBuilder` and call `build()` to get the checked `App` or a `PreflightReport`. Move Preflight error handling from runtime calls to `build()`.
- **`LogicDefinition` requires `'static`.** Move or clone borrowed application data into the logic, or give the logic a shared owner such as an `Arc` on targets that support it. This lets the Plugin roster identify logic by its exact Rust type.

### Upgrade from v0.2.0

1. Update all Ganzir Git dependency pins to `v0.3.0`.
2. Replace logic fields that borrow application data with owned or shared values. For example, change a borrowed `&[u8]` field to `Vec<u8>`, copy it with `to_vec()`, and remove the lifetime parameter from the struct and its impls.
3. Replace `App::new()` or `App::default()` with `App::builder()`. Call `add_plugin`, `add_plugin_as`, and `with_ordering` on the builder. If a function shares setup between tests, import `ganzir::{AppBuilder, Plugins}` and return `AppBuilder<E, Msg, impl Plugins<E, Msg>>` so each test can still add a plugin. Drop any return lifetime bound that tied the old `App` to borrowed logic data.
4. Call `build()?` after the last plugin, or use `build().expect("valid wiring")` in a test. Replace explicit `app.preflight()` calls with `build()` and use the returned `App` to run the application. Building consumes the builder, so make a fresh one for each build. The checked `App` is now `#[must_use]`. Pass it to a runtime or explicitly discard it with `let _ = ...` in a Preflight test. If you use `ganzir_log::LogWitness::for_app`, construct the Witness with a reference to the built `App`.
5. Remove the Preflight `?` or `expect` from the following calls. `App::into_driver` and `ganzir_run::start_run` return a `Driver`. In `ganzir_sim`, `run`, `run_with`, `run_scheduled`, and `run_replay` return a `SimRun`. `ganzir_tokio::run` returns a `TokioRun`.
6. Pass a function returning an `AppBuilder` to `ganzir_test::check_determinism`, or an expression yielding an `AppBuilder` to `determinism_test!`. They build the application for each run. Replace the removed `preflight_test!` with an ordinary test that calls `build()`, or rely on a simulation test that builds the application.

   ```rust
   #[test]
   fn the_application_fits_together() -> Result<(), ganzir::PreflightReport> {
       let _ = application().build()?;
       Ok(())
   }
   ```

### Added

- Plugins can report composition problems through `LogicDefinition::check` during Preflight. The full Plugin roster identifies logic by exact Rust type, shows whether a plugin handles a given Message type, and lists declared Message inputs by name and kind. Preflight reports each plugin's findings alongside wiring errors.
- `App` implements `Debug`, listing its plugins and ordering level.

### Changed

- `PreflightReport` prints one problem per line in both its `Debug` and `Display` formats. When Preflight fails, `determinism_test!` prints that report.
- The Quickstart prints when the trial is canceled, when each regular item completes, and when pending work drains during Stopping.

## [0.2.0]

Released as the Git tag `v0.2.0` of <https://github.com/nathaniel-may/ganzir>. Install it as a Git dependency.

### Added

- The config family. `ganzir-configurable` defines typed startup and live config schemas, and `ganzir-config` loads bootstrap TOML and resolves startup command references. `ganzir-config-live` turns file revisions into Facts. `ganzir-config-live-sim` supplies scripted revisions in simulation, and `ganzir-config-live-tokio` watches and reloads files on Tokio.
- The log family. `ganzir-log` renders Witness output and supports live log levels. `ganzir-log-sim` captures logs in memory, and `ganzir-log-tokio` provides a tracing layer and stdout and file output.

### Changed

- The Quickstart runs three timed work items and demonstrates canceling a Request, answering through `OpenRequests`, publishing progress as a Fact, and using a Hold to drain work during Stopping.
- Rustdoc examples show how to answer or stop tracked Requests with `OpenRequests`, declare the Message types a plugin uses with `uses!`, and declare a plugin name with `LogicDefinition::name`.
- The README plugin tutorial shows how to drive one Handler directly with `ganzir-test`.

## [0.1.0]

The initial release, published as the Git tag `v0.1.0` of <https://github.com/nathaniel-may/ganzir>.
It is not on crates.io; publication there is a later decision.
