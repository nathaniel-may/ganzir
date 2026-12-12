//! The canaries: each calls assumptions with inputs a real run has and
//! ensures `false`. `verification/check-canary.sh` turns them on with
//! `--cfg verus_canary` and requires each one it names to FAIL; one that
//! verified would mean the assumptions contradict each other for those
//! inputs, so the proofs would hold vacuously there. An assumption is
//! called directly, never only through a function whose contract uses it,
//! or a contradiction inside that function's body goes unseen. Adding an
//! assumption adds its call here, and a new canary adds its name to the
//! script.

use vstd::prelude::*;

use super::super::super::Witness;
use crate::adapter::Ecosystem;
use crate::app::{Delivery, Plugins};
use crate::envelope::PluginId;
use crate::lifecycle::{ShutdownRequested, Started};
use crate::message::{Contains, Messages};

verus! {

/// Every assumption that claims something (C2-C9), on arbitrary inputs.
fn canary_assumptions<
    E: Ecosystem,
    M: Messages,
    P: Plugins<E, M>,
    W: Witness<M>,
    S: crate::schedule::Scheduler,
>(
    plugins: &mut P,
    d: Delivery<'_, M>,
    w: &mut W,
    now: E::Instant,
    at: E::Instant,
    duration: E::Duration,
    m: M,
)
    ensures
        false,
{
    proof {
        super::assumptions::axiom_hold_key_order();
        super::assumptions::axiom_instant_comparison::<E>();
    }
    let _ = plugins.deliver(PluginId(0), d, w);
    let _ = crate::driver::reached::<E>(now, at);
    let _ = E::after(now, duration);
    let _ = plugins.has_pending();
    let _ = <M as Contains<ShutdownRequested>>::project(&m);
    let _ = <M as Contains<Started>>::inject(Started);
    let _ = crate::driver::explores::<S>();
    let _ = m.index();
    proof {
        super::assumptions::axiom_started_is_not_shutdown::<M>();
    }
}

/// A delivery in a gated phase, Starting or Stopping, as every Hold needs.
fn canary_gated_delivery<E: Ecosystem, M: Messages, P: Plugins<E, M>, W: Witness<M>>(
    plugins: &mut P,
    d: Delivery<'_, M>,
    w: &mut W,
)
    requires
        d.gated,
    ensures
        false,
{
    let _ = plugins.deliver(PluginId(0), d, w);
    let _ = plugins.has_pending();
}

/// A delivery in an ungated phase.
fn canary_ungated_delivery<E: Ecosystem, M: Messages, P: Plugins<E, M>, W: Witness<M>>(
    plugins: &mut P,
    d: Delivery<'_, M>,
    w: &mut W,
)
    requires
        !d.gated,
    ensures
        false,
{
    let _ = plugins.deliver(PluginId(0), d, w);
    let _ = plugins.has_pending();
}

} // verus!
