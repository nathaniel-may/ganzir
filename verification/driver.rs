//! Verus specifications and proofs for `crates/ganzir/src/driver.rs`.
//!
//! `driver.rs` includes this file with `#[path]`, under `cfg(verus_only)`
//! only, as a child module of `driver`, so specs can read the driver's
//! private fields. No normal build compiles it.
//!
//! - `spec/` states what is claimed and what is assumed. A reviewer approves
//!   every line of it; `obligations.toml` pins which kernel functions must
//!   name which of its spec functions.
//! - `proof/mod.rs` holds checked frame conditions and helper contracts.
//!   Trusted declarations live in the owner-reviewed sibling module.
#![allow(dead_code)]

#[path = "spec/mod.rs"]
pub(crate) mod spec;

#[verus::trusted]
#[path = "trusted_decls.rs"]
mod trusted_decls;

#[path = "proof/mod.rs"]
pub(crate) mod proof;

pub(crate) use proof::*;
pub(crate) use spec::*;
