//! Verus specifications and proofs for `crates/ganzir/src/driver.rs`.
//!
//! `driver.rs` includes this file with `#[path]`, under `cfg(verus_only)`
//! only, as a child module of `driver`, so specs can read the driver's
//! private fields. No normal build compiles it.
//!
//! - `spec/` states what is claimed and what is assumed. A reviewer approves
//!   every line of it; `obligations.toml` pins which kernel functions must
//!   name which of its spec functions.
//! - `proof/` is how the claims are proved: frame conditions, helper
//!   contracts and declarations that assume nothing. Change it freely; Verus
//!   checks it.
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
