# Changelog

All notable changes to the Ganzir crates are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Breaking changes

- **`ganzir-log` writes log format 2.** The run line reads `log-format=2`. A payload object's field names are strings, and each name identifies one value. Payload fields render in their names' lexical order in both text and JSON, where 0.3.0 kept the order they were supplied in. The fixed head keeps its defined order. In text, every field name follows the string path-segment quoting rule, so a name that reads as an integer or a bool is quoted: the integer key `1` renders as `"1"`, where 0.3.0 wrote a bare `1`.
- **`Value::Map` holds a `BTreeMap<String, Value>`.** The `Key` type is removed. A supported Serde map key becomes its string form when the payload is built, as `serde_json` writes it: integers, bools and chars become their text, so the integer `1` and the string `"1"` are the same name. `Payload::from_serialize` fails with `Error::MapKey(name)` when two keys of one map, or two fields of one struct after `rename` or `flatten`, share a name. `Payload::adapter_line` takes a `BTreeMap<String, Value>` instead of a `Vec`. The error for a map key of an unsupported type is renamed `Error::KeyType`.
- **`ganzir-log-tokio` writes a repeated tracing field once.** An event such as `info!(a = 1, a = 3)`, which 0.3.0 wrote as `a=1 a=3`, renders one `a` with the last value recorded. A repeated `message` follows the same rule.

### Upgrade from v0.3.0

1. Update any log reader that checks `log-format` to accept `2`. A reader that matched payload fields by position must match them by name, since fields now come in lexical order. In text, read a quoted field name such as `"1"` as the name `1`.
2. Build a payload's fields as a `BTreeMap<String, Value>`: replace `vec![(Key::from("port"), value)]` with `BTreeMap::from([("port".into(), value)])`, and a `Key::Int`, `Key::UInt` or `Key::Bool` key with its string form, such as `"1".into()`. Pass the map to `Payload::adapter_line` or wrap it in `Value::Map`.
3. Match `Error::KeyType` where you matched `Error::MapKey`, and handle `Error::MapKey(name)` for a payload whose map or struct repeats a name, such as a map serialized with both `1` and `"1"` as keys.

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
