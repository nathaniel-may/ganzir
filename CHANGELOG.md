# Changelog

All notable changes to the Ganzir crates are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Plugins can check the finished application during Preflight using the Plugin roster. The roster exposes declared Message handlers by type, and logic can opt in to type matching. Preflight reports every plugin finding alongside wiring errors before a runtime can build a driver.

### Changed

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
