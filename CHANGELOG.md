# Changelog

All notable changes to the Ganzir crates are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.5.0]

### Breaking changes

- Move `execute` out of every `Ecosystem` implementation into a separate `impl<M: 'static> Executes<M> for YourEcosystem`. Remove the method's `M` parameter and keep its `Contains<A::Outcome>` bound. If your Hub receives Messages across threads, put `Send` on `M` in the impl header, as Tokio does. Generic application builders now require `E: Executes<M>`. Simulation applications can now use adapted plugins with Message enums that lack `Send`.
- `ganzir_tokio::run` now takes a `ganzir_tokio::MultiThread` runtime. In a `main` that returns `Result`, wrap your multi-thread runtime with `ganzir_tokio::MultiThread::try_from(runtime)?` before passing it to `run`. Replace a current-thread runtime with `tokio::runtime::Builder::new_multi_thread().enable_all().build()?` before wrapping it. Conversion rejects current-thread runtimes before delivery and returns the original runtime through `NotMultiThread::into_runtime`.
- Ganzir no longer ships `ganzir-config`, `ganzir-config-live`, `ganzir-config-live-sim`, `ganzir-config-live-tokio`, `ganzir-configurable`, `ganzir-log`, `ganzir-log-sim`, or `ganzir-log-tokio`. They are available under the same names from [ganzir-plugins](https://github.com/nathaniel-may/ganzir-plugins). Use one version of Ganzir throughout your application and choose a ganzir-plugins release built for that version. ganzir-plugins v0.5.0 is built for Ganzir v0.4.0. If you use these crates, stay on Ganzir v0.4.0 until ganzir-plugins releases support for Ganzir v0.5.0.

### Changed

- The dependency snippets on `main` name a new release as soon as its pull request merges, shortly before its tag exists. If a tag does not resolve, copy the snippets from the newest tag. Each version in the changelog no longer repeats that it is installed as a Git dependency.

### Fixed

- Include the MIT notice for the PCG32 code in `ganzir-run`.
- `ganzir-sim` now requests a shutdown whose `SimConfig::shutdown_at` has come even while Messages are still being delivered. Before, a plugin that stayed busy kept it from ever arriving, and the run ended at `SimExit::StepLimit`. Runs where Messages are still being delivered when the shutdown comes due now get it earlier, so their traces differ: such a run may stop during Starting without reaching Running, and replaying choices recorded by an earlier release may report a divergence.

## [0.4.0]

### Breaking changes

- **`Route` has a `Confirmation { to, of }` variant.** `Route` is not `#[non_exhaustive]`, so a Witness that matches on it exhaustively no longer compiles until it handles the new variant.
- **`SimRun`, `TokioRun` and `Driver` are `#[must_use]`.** Code that drops one without reading it now gets an `unused_must_use` warning, which fails a build that denies warnings.
- **`ganzir-log` writes log format 2.** The run line reads `log-format=2`. Two changes make up the format:
  - A payload object's field names are strings, and each name identifies one value. Payload fields render in their names' lexical order in both text and JSON, where 0.3.0 kept the order they were supplied in. The fixed head keeps its defined order. In text, every field name follows the string path-segment quoting rule, so a name that reads as an integer or a bool is quoted: the integer key `1` renders as `"1"`, where 0.3.0 wrote a bare `1`.
  - A confirmation has its own kind, `confirmation`, and glyph, `✓`, and links the Fact it confirms: `Kind` has a `Confirmation` variant, `Head` has an `of` field, JSON has an `of` key, and the text tail starts with `of=<seq>`.
- **`Value::Map` holds a `BTreeMap<String, Value>`.** The `Key` type is removed. A supported Serde map key becomes its string form when the payload is built, as `serde_json` writes it: integers, bools and chars become their text, so the integer `1` and the string `"1"` are the same name. `Payload::from_serialize` fails with the new `Error::DuplicateField(name)` when two keys of one map, or two fields of one struct after `rename` or `flatten`, share a name. `Error::MapKey` still means a map key of an unsupported type. `Payload::adapter_line` takes a `BTreeMap<String, Value>` instead of a `Vec`.
- **`Request` and `Response` require a matching `Message::Paired`.** `Request` requires `Message<Paired = Self::Response>` and `Response` requires `Message<Paired = Self::Request>`, so a hand-written `Message` impl that pairs a Request or Response with any other type no longer compiles. `request!` and the kernel's own Messages already pair them this way. `messages!` copies each listed type's `Paired` into `PAIRED`, so a hand-written `Message` impl that declares `Kind::Request` or `Kind::Response` without implementing `Request` or `Response` must still name its pair.
- **`ganzir-log-tokio` writes a repeated tracing field once.** An event such as `info!(a = 1, a = 3)`, which 0.3.0 wrote as `a=1 a=3`, renders one `a` with the last value recorded. A repeated `message` follows the same rule.

### Upgrade from v0.3.0

1. Update all Ganzir Git dependency pins to `v0.4.0`.
2. In a Witness that matches `Route` exhaustively, add an arm for `Route::Confirmation { to, of }`. `to` is the plugin that sent the confirmed Fact, and `of` is that Fact's `seq`.
3. Read or explicitly discard each `SimRun`, `TokioRun` and `Driver`. A test that checks only its recorder writes `let _ = run(app, config, &mut rec);`.
4. Update any log reader that checks `log-format` to accept `2`. A reader that matched payload fields by position must match them by name, since fields now come in lexical order. In text, read a quoted field name such as `"1"` as the name `1`. Expect the `confirmation` kind, the `✓` glyph and the `of` link.
5. If you build a `ganzir_log::Head` with a struct literal, end it with `..Head::new(time_ms, level, kind)`, or set `of: None`. Add a `Kind::Confirmation` arm to an exhaustive match on `Kind`.
6. Build a payload's fields as a `BTreeMap<String, Value>`: replace `vec![(Key::from("port"), value)]` with `BTreeMap::from([("port".into(), value)])`, and a `Key::Int`, `Key::UInt` or `Key::Bool` key with its string form, such as `"1".into()`. Pass the map to `Payload::adapter_line` or wrap it in `Value::Map`.
7. If you write a `Message` impl for a Request or Response by hand, name its pair in `Message::Paired`: a Request's `Paired` is its `Response`, and a Response's is its `Request`.
8. If you write the `Messages` or `Contains` impls by hand instead of using `messages!`, keep the contract the `Messages` docs state: each Message type in its own variant with its own index, projecting only as itself; consistent `NAMES`, `KINDS` and `PAIRED`; Requests and Responses paired both ways; an `index()` that is a function of the value and agrees with `Contains::INDEX`; and an `inject(t)` that depends only on `t` and agrees with `project`. Breaking it is a logic error: Ganzir may misroute a Message or stop the instance, and it doesn't diagnose the cause.

### Added

- `Out::send_then(fact, confirmation)` sends a Fact as `Out::send` does and names a Fact value of the sender's own. The driver delivers that value to the sender alone, on its own flow, as `Route::Confirmation`, once the Fact is delivered and every Message its handlers sent while handling it is delivered. A Request counts as delivered when its provider has handled it, and its Response is not waited for.
- `Wiring::confirmation::<C>()` declares a confirmation. Preflight reports a declared confirmation with no `&C` handler (`PreflightError::UnhandledConfirmation`) and the kernel's `ShutdownRequested` used as one (`PreflightError::KernelConfirmation`). Sending a confirmation the logic did not declare stops the instance with `Miswired::UndeclaredConfirmation`.
- Every Request carries its provider from the moment it is sent. Preflight resolves, for each plugin, the Requests it declares by wiring their `Answer<'_, R>` handlers and the one provider of each. `Out::request::<R>` records `R`'s index, and when the handler returns the driver admits the Request on the sender's route for that index and stores the route's provider with it. Delivery hands the Request to that stored provider and never looks one up by the Message's run-time `index()`, so a wrong value from a hand-written `Messages::index()` can't change which plugin a Request is delivered to ([messages-contract](docs/design-basis/product/messages-contract.md)). Sending a Request the plugin did not declare stops the instance with `Miswired::UnhandledResponse` before anything that handler emitted is enqueued.
- The `Messages` docs state the contract a hand-written `Messages` or `Contains` implementation keeps. Breaking it is a logic error, which Ganzir does not check or diagnose.
- `Out::confirmations` lets a unit test read the Facts a handler sent with `send_then`, each with its confirmation. `ganzir-test`'s `deliver` docs show it.
- Verus checks how the kernel queues emissions and settles confirmed Facts. On a successful `absorb` with a valid sender flow, the Facts in the supplied outbox match the appended Facts in order. The Requests and Cancels match their appended entries in order, including route, ID and Message, and each Request carries the provider of its sender's route. Every Request on the queue carries a provider, and `deliver` records handing it to that stored provider and to no other plugin. That the record follows the actual call into the provider is trusted, not proved, and the simulations of every Request path cover it. From coherent tracking, `settle(s)` removes sequence `s` from the waits. For each Fact whose final wait it removes and whose sender has a flow, it appends exactly one confirmation there with the recorded value and Fact sequence. Simulations exercise the path from `send_then` through actual handler delivery.
- `ganzir-log` logs a confirmation with kind `confirmation`, glyph `✓`, and `of`, the `seq` of the Fact it confirms.
- The `ganzir-requests` crate docs show sessions: the pattern for keeping the latest value from each sender under an open Request.

### Missing from the v0.3.0 upgrade notes

An upgrade from v0.2.0 also needs these:

- A helper that takes an `App` changes too. One that adds plugins takes and returns an `AppBuilder<E, Msg, impl Plugins<E, Msg>>`. One that runs or inspects an application takes the built `App`.
- `PreflightReport` implements `core::error::Error`, so `build()?` works in a `main` that returns `Result<(), Box<dyn core::error::Error>>`.

## [0.3.0]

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
