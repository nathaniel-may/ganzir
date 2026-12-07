---
kind: mitigation
parents: [application-owned-risks]
related: [no-domain-concepts]
evidence:
  - claim: external-durability
    tier: none
    asserts: "No repository-wide evidence shows an application’s domain state survives restart."
---

# Durable plugin state

A plugin may keep the only copy of work state in memory. A restart then loses that state.

## Scope

Applies to an application’s domain state across restarts. Kernel instance state is deliberately ephemeral.

## Coverage

**Missing.** There is no shared durability service or check that an application uses one. A plugin may reconstruct state from external observations or persist it through its adapter.

## Evidence

- **External durability** (none). No repository-wide evidence shows an application’s domain state survives restart.
