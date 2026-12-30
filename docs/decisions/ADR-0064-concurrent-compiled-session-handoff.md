# ADR-0064: Concurrent compiled-session handoff

| Field | Value |
|---|---|
| ID | ADR-0064 |
| Status | Accepted |
| Phase | 9 |
| Created | 2026-09-12 |
| Last reviewed | 2026-10-17 |
| Related | ADR-0061, ADR-0063, ADR-0047, ADR-0048, ADR-0050, ADR-0082, IO-INV-002 |
| Amends | ADR-0047 clause 8 solely for explicit isolated compiled-note retirement at stopped readmission; identities never migrate |
| Supersedes | — |
| Superseded by | [ADR-0082](ADR-0082-running-compiled-plan-reset.md) extends the owning envelope to an isolated running reset |

## Boundary and decision

An ordered compiled session may separate its mutable control and audio owners.
`SessionControl` alone owns the minter, admitted compiled list, preparation state
and command-credit ledger. `SessionAudio` alone owns the renderer, live registry,
scheduler, carry, clock and command slots. Their shared `CompiledPlan` is immutable.
An activation's mutable working copy crosses the boundary by owning transfer and
returns as the same retained value. No shared mutable minter or registry is added.

This is a new concurrency boundary. The serial `offer_play` and `collect` combine
operations that cannot run together on audio: activation preparation and retirement
collection remain off-thread, while new scanned enqueue and completion-transfer
methods move the owning command box without allocating or destroying it. The
serial host and the split audio half share the quantum-boundary/render algorithm.
The compiled list moves to the control half; it is not cloned for the split.

Every prepared command consumes one credit until off-thread collection or explicit
cancellation of its unpublished packet. With `C` credits, Play leaves one credit
for Stop, and only one Play may be outstanding. Credits cover unpublished packets,
commands in transit, runtime slots and completions in transit together. The runtime
byte charge includes its pointer slots and all `C` owning command boxes, allocated
off-thread before submission. The controller's fixed metadata ledger has a separate
byte budget. A concrete host additionally charges its queue and retained-failure
storage. A slow completion reader cannot stop effects already admitted to slots.

## Delivery and collection

The [split-session contract](../specs/spec-host-io-lifecycle.md#split-compiled-session)
requires a host-defined bounded ingress cut before callback rendering. Enqueued
commands act only at new quantum boundaries, after existing carry is delivered.
All available same-time commands preserve FIFO order and ADR-0061's cancellation
of Play followed by Stop before offer. A packet arriving after that boundary gets
a retained delivery refusal; even Stop never silently moves to a later time. The
caller must request a new future boundary after a refusal.

An opaque packet carries session, epoch, plan and identity-table origin. Wrong origin, nonmonotonic
identity/time or unavailable storage returns the owning packet without insertion.
A late packet instead enters a slot marked for refusal at the next boundary; it
never becomes a renderer fault. Before a surviving Play is offered, the audio owner
checks its prepared stopped position against actual playback state. An outdated
position or a no-longer-stopped session also yields a retained refusal. Refusals
stay pending until examined at the head, preserving the completed-prefix invariant.

Taking a completion transfers its box and a scalar playback snapshot; it does not
call `StreamControl::adopted` or `withdraw`. Control collection resolves that same
activation before returning the credit. A collection error returns the owning
packet. Command serials order acknowledged snapshots, so collecting an older
completion cannot rewind the control view. Only one outstanding Play protects the
minter's working-copy rule even while preparation, rendering and collection run
on different OS threads. Stop preparation never mutates the minter.

After the host fences callback access, closing the audio half marks unconsumed
commands cancelled and retains their activations. Packets still in queues or
unpublished remain the host's responsibility. No final callback is required.
The core's pair of handles is not a physical-backend custody proof: a concrete
owner must retain both owners and queue backing through its backend's join.

## Falsifier and current evidence

A lost identified outcome, final command/activation destruction on audio, an
accepted Stop waiting for completion consumption, or a trace delivered before its
deadlines differing from the serial host falsifies this contract. Tests in
`src/host/session/transfer/tests.rs` compare note cuts and resume bit for bit across
1, 37, 64, 256 and 512-frame partitions. Scoped OS-thread tests overlap control
preparation/collection with later audio callbacks. The allocation guard arms before
first enqueue, render and completion transfer. Further cases cover stale positions,
late delivery, out-of-order collection, origin refusal, credit pressure, terminal
buffer faults, byte budgets, identity exhaustion and closure without a callback.

The thread tests use blocking rendezvous outside the guarded callback operations;
they establish disjoint core ownership, not a physical SPSC transport implementation.
This split provides no live-ingress constructor, hardware timestamp mapping
or loop. The record also described a Linux test host and the replacement of a stopped
plan. ADR-0115 removed the replacement, and the test host is not in this repository. The design consultation required both the explicit
method decomposition and a new concurrency proof; neither follows merely from
ADR-0063's earlier combined-state custody result.
