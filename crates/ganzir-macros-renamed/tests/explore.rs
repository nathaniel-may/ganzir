//! `#[ganzir_explore::test]` works when `Cargo.toml` renames its crate.
#![deny(dead_code)]

use fk::{App, AppBuilder, Plugins};
use fs::Sim;
use fx::{Explorer, Shared};

fm::messages! {
    pub enum Msg {}
}

fn application(_: Shared<u8>) -> AppBuilder<Sim, Msg, impl Plugins<Sim, Msg>> {
    App::builder()
}

#[fx::test(faults = 2)]
fn the_attribute_works_under_another_name(sim: Explorer) {
    assert_eq!(sim.run(7, application), 7);
}
