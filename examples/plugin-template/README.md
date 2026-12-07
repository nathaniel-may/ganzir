# Plugin template

This example shows how to write a plugin that other applications can add.
It defines a Request and Response, publishes progress as a Fact, and stops
open work under a Hold during Stopping. A simulation adapter and tests show
how the protocol behaves without I/O.

From the Ganzir repository root, run `cargo test -p ganzir-plugin-template`.
Keep `serde` opt-in so applications can use the plugin without pulling in
serialization. Add `--features serde` to test how Ganzir's log Witness
renders the template's Messages and Commands.

## Copy the plugin

1. Copy this directory outside the Ganzir checkout.
2. In the copied `Cargo.toml`, point each `path` at the corresponding crate
   under your Ganzir checkout's `crates/` directory. Absolute paths work.
3. Rename the package in `Cargo.toml` and update `ganzir_plugin_template`
   imports in the tests and rustdoc. Rename the `Work*` protocol and logic
   types, `SimWork`, and the plugin name returned by
   `LogicDefinition::name()` to fit your plugin.
4. Replace the stepwise work with your protocol and adapter behavior, then
   run `cargo test` in the copy.

See [AGENTS.md](AGENTS.md) for guidance on writing a published plugin and
[the simulation tests](tests/sim.rs) for how to add this plugin to an application.
