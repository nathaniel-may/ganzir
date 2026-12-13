//! The pinned contracts, checked from a caller. Each function here calls
//! one kernel function with only the precondition the core team approved,
//! and promises exactly the results it approved. If the kernel function
//! asks for more or promises less, the call or its postcondition fails
//! here: a narrowed contract cannot pass by editing `driver.rs` and
//! `proof/` alone.

use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use vstd::prelude::*;

use super::*;
use crate::app::{Emitted, Plugins};
use crate::driver::{DriverSettings, Witness};
use crate::envelope::PluginId;
use crate::lifecycle::HoldKey;
use crate::message::Messages;
use crate::ordering::OrderingLevel;
use crate::plugin::{Decl, HoldOp};
use crate::preflight::Routes;
use crate::roster::PluginLabel;
use crate::schedule::Scheduler;

verus! {

/// `Driver::new`: a new instance keeps the invariant and begins in Building.
fn new_from_app<E, M, P>(plugins: P, decls: Vec<Decl>, routes: Routes, ordering: OrderingLevel) -> (d:
    Driver<E, M, P>)
    where E: Ecosystem, M: Messages, P: Plugins<E, M>,
    requires decls@.len() < usize::MAX,
    ensures
        inv(&d),
        built(&d),
        routed_by(&d, routes),
        confirmation::cleared(cf(&d)),
        queue_empty(&d),
{
    Driver::new(plugins, decls, routes, ordering)
}

/// `Driver::start`: from any well-formed driver.
fn start_from_runtime<E, M, P, W>(
    driver: &mut Driver<E, M, P>,
    witness: &mut W,
    settings: DriverSettings<E>,
) -> (r: bool)
    where E: Ecosystem, M: Messages, P: Plugins<E, M>, W: Witness<M>,
    requires inv(old(driver)),
    ensures
        inv(final(driver)),
        start_step(old(driver), final(driver), r),
        start_state(old(driver), final(driver), settings, r),
        same_record(old(driver), final(driver)),
        same_tracking(old(driver), final(driver)),
        no_confirmations(old(driver), final(driver)),
        keys_fresh(old(driver), final(driver)),
        same_routes(old(driver), final(driver)),
{
    driver.start(witness, settings)
}

/// `Driver::request_shutdown`: from any well-formed driver.
fn request_shutdown_from_runtime<E, M, P>(driver: &mut Driver<E, M, P>)
    where E: Ecosystem, M: Messages, P: Plugins<E, M>,
    requires inv(old(driver)),
    ensures
        inv(final(driver)),
        same_lifecycle(old(driver), final(driver)),
        shutdown_enqueued(old(driver), final(driver)),
        same_tracking(old(driver), final(driver)),
{
    driver.request_shutdown()
}

/// `Driver::absorb`: what any plugin returned, delivered with its counter.
fn absorb_from_delivery<E, M, P>(
    driver: &mut Driver<E, M, P>,
    plugin: PluginId,
    label: PluginLabel,
    issued_from: u64,
    cause: u64,
    e: Emitted<M>,
) -> (r: Result<(), crate::lifecycle::Miswired>)
    where E: Ecosystem, M: Messages, P: Plugins<E, M>,
    requires
        holds_inv(old(driver)),
        counter_at(old(driver), plugin, issued_from),
        cf_ok(old(driver)),
    ensures
        holds_inv(final(driver)),
        keys_fresh(old(driver), final(driver)),
        counter_kept(final(driver), plugin, e.next_hold, &r),
        holds_checked(issued_from, &e, &r),
        r is Ok ==> hold_effect(old(driver), final(driver), plugin, e.holds@),
        cf_ok(final(driver)),
        r is Ok ==> tracked(old(driver), final(driver), cause, plugin, e.sent@),
        r is Ok ==> requests_declared(&old(driver).routes, plugin, e.sent@),
{
    driver.absorb(plugin, label, issued_from, cause, e)
}

/// `Driver::settle`: after any delivery, from coherent tracking.
fn settle_from_advance<E, M, P>(driver: &mut Driver<E, M, P>, seq: u64)
    where E: Ecosystem, M: Messages, P: Plugins<E, M>,
    requires cf_ok(old(driver)),
    ensures
        settled(old(driver), final(driver), seq),
        same_lifecycle(old(driver), final(driver)),
{
    driver.settle(seq)
}

/// Every kernel Fact enqueue advances the allocation counter once.
fn enqueue_kernel_fact<E,M,P,F>(d:&mut Driver<E,M,P>,cause:Option<u64>,f:F)
    where E:Ecosystem, M:Messages + crate::message::Contains<F>, P:Plugins<E,M>, F:crate::message::Message,
    ensures allocated_once(old(d),final(d)),
{ d.enqueue_fact(cause,f); }

/// Admission selects the provider on the sender's validated route, for the
/// Request type's index known when it was sent.
fn route_from_admission<E, M, P>(d: &Driver<E,M,P>, sender: PluginId, index: usize) -> (r: Option<PluginId>)
    where E: Ecosystem, M: Messages, P: Plugins<E,M>,
    ensures r == route(&d.routes, sender, index),
{ d.route(sender, index) }

/// Delivery hands a Request to the provider stored with it, and to no
/// other plugin.
fn request_target_from_delivery<E, M, P>(env: &Envelope<M>) -> (r: Vec<PluginId>)
    where E: Ecosystem, M: Messages, P: Plugins<E,M>,
    ensures request_target(env, r@),
{ Driver::<E, M, P>::request_target(env) }

/// A new wait for an existing root needs an enqueue in this successful call.
fn deliver_from_advance<E,M,P,W,S>(d: &mut Driver<E,M,P>, env: &Envelope<M>, w: &mut W, scheduler: &mut S)
    -> (r: Result<(), crate::lifecycle::ExitReason>)
    where E:Ecosystem, M:Messages, P:Plugins<E,M>, W:Witness<M>, S:Scheduler,
    requires holds_inv(old(d)), cf_ok(old(d)), routed(*env),
    ensures
        r is Ok ==> new_waits_enqueued(old(d), final(d), env.seq),
        keeps_routed(old(d), final(d)),
{ d.deliver(env,w,scheduler) }

/// `Driver::exit_with`: from any driver, the tracking is cleared.
fn exit_with_from_step<E, M, P>(driver: &mut Driver<E, M, P>, reason: crate::lifecycle::ExitReason) -> (r: Progress<E::Instant>)
    where E: Ecosystem, M: Messages, P: Plugins<E, M>,
    ensures
        cf_ok(final(driver)),
        confirmation::cleared(cf(final(driver))),
{
    driver.exit_with(reason)
}

/// `apply_holds`: on any well-formed map.
fn apply_holds_from_absorb(
    holds: &mut BTreeMap<(PluginId, HoldKey), (PluginLabel, &'static str)>,
    p: PluginId,
    label: &PluginLabel,
    ops: &[HoldOp],
)
    requires vstd::std_specs::btree::btree_map_inv(old(holds)),
    ensures
        vstd::std_specs::btree::btree_map_inv(final(holds)),
        applied(old(holds), final(holds), p, ops@),
{
    crate::driver::apply_holds(holds, p, label, ops)
}

/// `Driver::advance`, the rest of `step` once what arrived is queued: from
/// any well-formed driver.
fn advance_from_step<E, M, P, W, S>(
    driver: &mut Driver<E, M, P>,
    now: E::Instant,
    deadline: Option<E::Instant>,
    quantum: u32,
    witness: &mut W,
    scheduler: &mut S,
) -> (r: Progress<E::Instant>)
    where E: Ecosystem, M: Messages, P: Plugins<E, M>, W: Witness<M>, S: Scheduler,
    requires
        inv(old(driver)),
        live(old(driver)),
        quantum > 0,
    ensures
        inv(final(driver)),
        settles(old(driver), final(driver), &r),
        stops_on_request(old(driver), final(driver), &r),
        records_first_request(old(driver), final(driver), now, &r),
        tracking_step(old(driver), final(driver), &r),
        same_routes(old(driver), final(driver)),
{
    driver.advance(now, deadline, quantum, witness, scheduler)
}

/// Checks the promises a caller of `step` can rely on for every well-formed driver.
fn step_from_runtime<E, M, P, W, S, A>(
    driver: &mut Driver<E, M, P>,
    now: E::Instant,
    arrived: A,
    witness: &mut W,
    scheduler: &mut S,
) -> (r: Progress<E::Instant>)
    where E: Ecosystem, M: Messages, P: Plugins<E, M>, W: Witness<M>, S: Scheduler,
        A: IntoIterator<Item = (PluginId, M)>,
    requires inv(old(driver)),
    ensures
        inv(final(driver)),
        phase_step(old(driver), final(driver), &r),
        #[verifier::proof_note("design-basis:choice-points: only an exploring scheduler can cause a new halt")]
        halts_only_exploring(old(driver), &r, scheduler_explores::<S>()),
        starting_gate(old(driver), final(driver), &r),
        stopping_gate(old(driver), final(driver), &r),
        deadline_reached(old(driver), now, &r),
        phase_clock(old(driver), final(driver), now),
        same_settings(old(driver), final(driver)),
        shutdown_recorded(old(driver), final(driver), now, &r),
        keys_fresh(old(driver), final(driver)),
        reports_exit(final(driver), &r),
        keeps_shutdown(old(driver), final(driver)),
        requested_start_never_runs(old(driver), final(driver)),
        acts_on_deadline(old(driver), now, &r),
        leaves_or_delivers(old(driver), final(driver), now, &r, scheduler_explores::<S>()),
        delivers(old(driver), now, &r, scheduler_explores::<S>()),
        tracking_step(old(driver), final(driver), &r),
        same_routes(old(driver), final(driver)),
{
    driver.step(now, arrived, witness, scheduler)
}

} // verus!
