# ADR-0109: Local MCP delivery and client lifetime

| Field | Value |
|---|---|
| ID | ADR-0109 |
| Status | Accepted |
| Phase | 10E |
| Created | 2026-12-16 |
| Last reviewed | 2026-12-16 |
| Related | EVD-0030, ADR-0027, ADR-0028, ADR-0038, ADR-0039, ADR-0101, ADR-0108 |
| Supersedes | ADR-0039 deferral of the Phase 10E service choice only |
| Superseded by | [ADR-0110](ADR-0110-lab-ui-automation.md) amends it for the `--mcp-ui` host only |

## Durable boundary

The next slice, MCP-03a, needs a definition of who can discover Studio
data, which owner handles requests and when authority expires. Choosing
a listener or inheriting a public hub implicitly would commit the public
facade and every later client to a trust and delivery model. Resolve
these together before exposing even read-only inspection. The maintainer approved the local client model and separate grants
on 2026-12-16. Wire decisions remain separate.

## Decision boundary

Retain the omission of the V1 public hub for V2. Resolve the
[ADR-0039 entry question](ADR-0039-multi-client-hub-delivery-contract.md)
with one opt-in local MCP client per host process over inherited stdio.
The [delivery specification](../specs/spec-mcp-delivery.md) defines the
limits, lifetime, authority and failure behavior. A Studio user and the
client can edit through the same document owner. A music-only process has
no UI. This decision covers neither the public wire vocabulary nor a
change to existing endpoints, V1 exports or retained OSC consumers.

## Evidence

The Phase 0B ledger (`pertylizer@3363410e:plans/v2/inventories/capabilities.md`) classifies CAP-0017
as a named removal. No workspace caller of broadcast was identified.
External Rust use is unknown. Preserve independently retained musical,
observation and authorization capabilities under ADR-0101. Do not expose
EngineHub, per-client rings, the LIMIT-0017 drop policy or the public
ClientId registration API in the V2 facade. IDN-0032 has no transferable
primary identity. Session handles belong to the host and expire with it
or the connection, whichever ends first.

## Options

Keeping the initial omission without a local delivery policy preserves
the existing endpoints but leaves no basis for new service adapters.
Multiple clients would require principal isolation, independent quotas,
arbitration and a tested delivery policy for each stream. No first-slice
workflow requires those costs. A synchronous owner write would let a
stalled reader block Studio. Dropping replies at capacity would conceal
committed changes.

## Concurrent client scenarios

If the operator edits a patch while the client queues a change at the
old revision, the client receives a stale outcome. If another client
tries to attach while the first is reading normally or stalled, refuse
the newcomer without replacing the first. The operator must still be
able to edit while the stalled writer expires. This is the local-only
disposition of ADR-0039's multi-client scenario. The prototype exercises
second-client refusal and stalled output separately. The combined host
test remains mandatory before exposure.

## Decision

Use bounded local replies, paused admission under pressure, timed
disconnect and explicit operator reconciliation after uncertain delivery.
Studio retains the live document. A fresh client inherits no live state.
An operator-selected recovery copy can contain an uncertain edit or omit
it. Require explicit reconciliation without automatic retry. Restrict headless service work to reads until an
independent custody and reconciliation path is qualified. EVD-0030 (`pertylizer@3363410e:plans/v2/evidence/phase-10e/EVD-0030-local-delivery.md`)
tests admission, bounded reply custody and disconnect in isolation.
It does not qualify rmcp, operator recovery or a real host.

This supersedes ADR-0039's deferral at Phase 10E entry.
The initial omission, removal of LIMIT-0017 and general constraints of
ADR-0038 survive.

## Consequences and risks

Reject a host that admits a second client, silently drops authoritative
outcomes, lets stalled output block local edits, or lets denied, stale
or disconnected work commit. Revisit before a shared or remote client,
a new payload class or another public delivery mechanism. Require the
Phase 10E gates (`pertylizer@3363410e:plans/v2/master-plan.md#phase-10e-v2-mcp-design-and-service-integration`)
including P10C-R001 before supported external writes and P10C-R003
before recovery. No production service or phase exit follows from this
prototype.

## Specification update

The [local delivery specification](../specs/spec-mcp-delivery.md)
defines attachment (MCP-INV-001), authority (MCP-INV-002), ordering
and capacity (MCP-INV-003) and disconnect handling (MCP-INV-004).
[Application operations](../specs/spec-application-operations.md)
remain authoritative for project effects.

## Review

Independent reader — Claude Code. The method review covered the prototype
committed in `63171072`. The first proposal review identified disconnect,
cancellation and paging gaps. A subsequent read identified the recovery
case. These findings motivated the revised proposal.
A false premise, contradictory or incomplete delivery rule, safety defect
or unsupported claim blocks acceptance.
