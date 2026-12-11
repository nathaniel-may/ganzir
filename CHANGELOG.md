# Changelog

All notable changes to the Ganzir crates are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Plugins can check the finished application during Preflight using the Plugin roster. The roster matches logic and handlers by Rust type and lists declared Message inputs by name and kind. Preflight reports every plugin finding alongside wiring errors when the application is built.
- `App` implements `Debug`, listing its plugins and ordering level.

### Changed

- **Breaking.** Building an application checks it. `App::builder()` gives an `AppBuilder`, whose `build()` runs Preflight and returns `Result<App, PreflightReport>`. An `App` is always a checked one, and nothing can be added to it. To move:
  - Replace `App::new()` and `App::default()` with `App::builder()`. `add_plugin`, `add_plugin_as` and `with_ordering` are now methods of `AppBuilder`.
  - Call `build()` after the last plugin, and handle its `PreflightReport` there: `App::builder().add_plugin(MyPlugin).build()?`.
  - Replace `app.preflight()` with `build()`. It takes the builder, so build a second one to keep using the application.
  - Return `AppBuilder<E, Msg, impl Plugins<E, Msg>>` from a function that shares setup between tests, so a test can still add a plugin.
- **Breaking.** Runtimes take a built `App`, so they no longer return a `PreflightReport`. Drop the `?` or `expect` after each call:
  - `App::into_driver` and `ganzir_run::start_run` return the `Driver`.
  - `ganzir_sim::run`, `run_with`, `run_scheduled` and `run_replay` return the `SimRun`.
  - `ganzir_tokio::run` returns the `TokioRun`.
- **Breaking.** `ganzir_test::check_determinism` and `determinism_test!` take an application as an `AppBuilder` and build it for each run. `determinism_test!` prints only the Preflight problems when the application fails Preflight.
- `ganzir_log::LogWitness::for_app` takes the built `App`.
- `PreflightReport`'s `Debug` prints the same list as its `Display`, so `?` in `main`, `unwrap` and `expect` print one problem per line.
- **Breaking.** `LogicDefinition` now requires `'static` so Preflight can identify every logic by type. Move or clone borrowed application data into the logic, or give it a shared owner such as an `Arc` on targets that support it.
- The Quickstart prints when the trial is canceled, when each regular item completes, and when pending work drains during Stopping.

### Removed

- **Breaking.** `ganzir_test::preflight_test!`. Build the application in an ordinary test instead, or rely on any simulation test, which needs a built `App`:

  ```rust
  #[test]
  fn the_application_fits_together() -> Result<(), PreflightReport> {
      let _ = application().build()?;
      Ok(())
  }
  ```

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
