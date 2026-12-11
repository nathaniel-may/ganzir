//! Declarations that let Verus see kernel and std items, and assume nothing:
//! type proxies, and trait and std functions declared without contracts
//! (callable, nothing more). Anything with `ensures`, `requires` or an axiom
//! belongs in `spec/assumptions.rs` instead.

use vstd::prelude::*;

use super::super::super::{DriverSettings, Open, Witness};
use crate::adapter::Ecosystem;
use crate::app::{Delivery, Emitted};
use crate::envelope::{Envelope, PluginId};
use crate::lifecycle::{ExitReason, HoldKey, Miswired, OutstandingHold, Phase};
use crate::message::Message;
use crate::ordering::OrderingLevel;
use crate::plugin::Decl;
use crate::plugin::{HoldOp, Sent, View as KernelView};
use crate::preflight::Routes;
use crate::roster::{PluginLabel, Roster, Start};
use core::any::{Any, TypeId};
use core::fmt::Debug;

verus! {

// ---- Kernel types the proofs see through (no assumption) --------------

// ---- Kernel types the proofs treat as opaque ------------------------------
// Declared here, not on the types, so their derives stay unverified.

// The proof carries the roster's logic and Message type identities as opaque metadata.
#[verifier::external_type_specification]
#[verifier::external_body]
pub struct ExTypeId(TypeId);

// The message traits, declared with no members: proofs reason about the
// Lifecycle, not about Message contents.
#[verifier::external_trait_specification]
pub trait ExMessage: Sized + 'static + core::fmt::Debug + Clone + Eq {
    type ExternalTraitSpecificationFor: Message;
}

// `Witness::commanded` bounds its Command type by `Any`, which vstd does not declare.
#[verifier::external_trait_specification]
pub trait ExAny: 'static {
    type ExternalTraitSpecificationFor: Any;
}

// A Witness only observes: its methods take `&mut self` but never the driver.
#[verifier::external_trait_specification]
pub trait ExWitness<M> {
    type ExternalTraitSpecificationFor: Witness<M>;
    fn started(&mut self, start: &Start<'_>);
    fn delivered(&mut self, env: &Envelope<M>);
    fn commanded<C: Debug + Any>(&mut self, plugin: PluginId, cmd: &C);
    fn chose(&mut self, point: &crate::schedule::ChoicePoint<'_>, picked: usize);
}

// Std functions vstd does not cover, used only on state the property does
// not read. None claims anything, so none is an assumption beyond "callable".
pub assume_specification<T, A: core::alloc::Allocator>[alloc::collections::VecDeque::<T, A>::is_empty](d: &alloc::collections::VecDeque<T, A>) -> bool;

pub assume_specification<T: Default>[core::mem::take::<T>](dest: &mut T) -> T;

pub assume_specification<T>[core::mem::replace::<T>](dest: &mut T, src: T) -> T;

pub assume_specification<T, P: FnOnce(&T) -> bool>[core::option::Option::<T>::filter::<P>](o: Option<T>, p: P) -> Option<T>;

pub assume_specification<T, P: FnOnce(T) -> bool>[core::option::Option::<T>::is_some_and](o: Option<T>, f: P) -> bool;

pub assume_specification<T, U, F: FnOnce(T) -> U>[core::option::Option::<T>::map_or](o: Option<T>, default: U, f: F) -> U;

#[verifier::external_trait_specification]
pub trait ExScheduler {
    type ExternalTraitSpecificationFor: crate::schedule::Scheduler;
    fn choose(&mut self, point: &crate::schedule::ChoicePoint<'_>) -> crate::schedule::Pick;
}

} // verus!
