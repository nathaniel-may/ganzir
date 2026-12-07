# Plugin template

Start here after [Write and test a plugin](../../README.md#write-and-test-a-plugin).
The test App sends a Request on `Started`, checks the Response, and requests
a clean shutdown. The plugin's Logic tracks the open Request while its
simulated Adapter echoes the input.

## Copy and customize

From the Ganzir checkout, copy the example to a new directory outside the
checkout. Set `destination` to a path that does not exist yet.

```sh
destination=/absolute/path/to/my-plugin
cp -R examples/plugin-template "$destination"
cd "$destination"
```

In `Cargo.toml`, point each `path` at the matching crate in your Ganzir
checkout. For example, replace `../../crates/ganzir` with
`/absolute/path/to/ganzir/crates/ganzir`. Run `cargo test` to check Preflight,
determinism, and the Response and clean exit.

Rename the package and update its import in `tests/plugin.rs`. Rename the
plugin in `LogicDefinition::name`, replace the Request, Response, Command and
Outcome with your own types, and update the application's `messages!` enum
and test assertions. Keep application rules in Logic and put external work
behind the Adapter.
