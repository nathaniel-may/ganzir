//! Type proxies: let Verus see kernel types. They assume nothing.

use vstd::prelude::*;

use super::super::super::{DriverSettings, Open, Witness};
use crate::adapter::Ecosystem;
use crate::app::{Delivery, Emitted};
use crate::cancel::{Cancel, Cancellation};
use crate::envelope::{Envelope, PluginId};
use crate::lifecycle::{
    ExitReason, HoldKey, Miswired, OutstandingHold, Phase, ShutdownRequested, Started, Starting,
    Stopping,
};
use crate::message::{Contains, Message, Messages};
use crate::ordering::OrderingLevel;
use crate::plugin::Decl;
use crate::plugin::{HoldOp, Sent, View as KernelView};
use crate::preflight::Routes;
use crate::roster::{PluginLabel, Roster, Start};
use core::any::Any;
use core::fmt::Debug;

verus! {

#[verifier::external_type_specification]
pub struct ExCanceled(crate::cancel::Canceled);

#[verifier::external_type_specification]
#[verifier::reject_recursive_types(M)]
pub struct ExDelivery<'a, M>(Delivery<'a, M>);

#[verifier::external_type_specification]
#[verifier::reject_recursive_types(M)]
pub struct ExEmitted<M>(Emitted<M>);

#[verifier::external_type_specification]
#[verifier::reject_recursive_types(M)]
pub struct ExSent<M>(Sent<M>);

#[verifier::external_type_specification]
pub struct ExHoldOp(HoldOp);

#[verifier::external_type_specification]
pub struct ExView(KernelView);

#[verifier::external_type_specification]
pub struct ExDecl(Decl);

#[verifier::external_type_specification]
pub struct ExPluginLabel(PluginLabel);

#[verifier::external_type_specification]
pub struct ExRoutes(Routes);

#[verifier::external_type_specification]
#[verifier::reject_recursive_types(M)]
pub struct ExEnvelope<M>(Envelope<M>);

#[verifier::external_type_specification]
pub struct ExOrderingLevel(OrderingLevel);

#[verifier::external_type_specification]
#[verifier::reject_recursive_types(E)]
pub struct ExDriverSettings<E: Ecosystem>(DriverSettings<E>);

#[verifier::external_type_specification]
pub struct ExOpen(Open);

#[verifier::external_type_specification]
pub struct ExExitReason(ExitReason);

#[verifier::external_type_specification]
pub struct ExPick(crate::schedule::Pick);

#[verifier::external_type_specification]
pub struct ExOutstandingHold(OutstandingHold);

#[verifier::external_type_specification]
pub struct ExMiswired(Miswired);

#[verifier::external_type_specification]
pub struct ExStarted(Started);

#[verifier::external_type_specification]
pub struct ExStopping(Stopping);

#[verifier::external_type_specification]
pub struct ExStarting(Starting);

#[verifier::external_type_specification]
pub struct ExShutdownRequested(ShutdownRequested);

#[verifier::external_type_specification]
pub struct ExCancel(Cancel);

#[verifier::external_type_specification]
pub struct ExCancellation(Cancellation);

#[verifier::external_type_specification]
pub struct ExStart<'a>(Start<'a>);

#[verifier::external_type_specification]
pub struct ExRoute(crate::envelope::Route);

#[verifier::external_type_specification]
pub struct ExChoicePoint<'a>(crate::schedule::ChoicePoint<'a>);

} // verus!
