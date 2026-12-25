# SPEC: Local MCP delivery

| Field | Value |
|---|---|
| Status | Current |
| Phase | 10E |
| Created | 2026-12-16 |
| Last reviewed | 2026-12-16 |
| Based on | ADR-0109, ADR-0101, ADR-0038 |
| Invariant prefix | MCP |
| Supersedes | — |
| Superseded by | — |

## Scope and non-goals

[ADR-0109](../decisions/ADR-0109-local-mcp-delivery.md) fixes the new
V2 service's local client boundary. ADR-0101 preserves the capability
dispositions and ADR-0038 governs off-render delivery. This specification
does not change today's endpoints or authorize any new tool, protocol,
shipping dependency, remote access or external write. It describes what
each implementation must demonstrate. The separate [MCP-06 approval
and limits](../../plans/mcp/delivery.md#linux-read-only-host) cover only the
Linux read-only snapshot host.

## Invariants

### MCP-INV-001 — Host, authority lifetime and ownership

Accept only an explicitly enabled, inherited local stdio connection. No TCP,
HTTP, remote bridge, background listener,
public broadcast API or second client. A second attachment is refused
without disturbing the incumbent. A GUI user is a concurrent author,
not an MCP registration. A headless process constructs no window or UI
mailbox. A combined session uses one document owner and one history.

Bind authority to a fresh, opaque host-owned session lifetime. Never
serialize it as credentials, persist a V1 ClientId, auto-replace a
primary or recycle a live handle. Fail closed on identity exhaustion.
Disconnect permanently invalidates the session, its handles, grants and
queued work. One stdio lifetime per process. Never attach a replacement
stream to that process.

One client means one inherited stream pair from a trusted local launcher.
The launcher must give the peer exclusive custody. The host cannot detect
a peer proxying its own traffic. Such sharing is unsupported. The host owns the
connection, grants and delivery budget. No primary replacement or second
registration is permitted, including while the first writer is stalled.
The public facade must not expose a broadcast hub or transferable client
identity. Use distinct typed handles for session, request and document.
The [Application owner](spec-application-operations.md) alone commits
project changes. Only Studio resolves live UI handles on its UI thread.

### MCP-INV-002 — Authorization and atomicity

A headless host initially admits only read-only work on preexisting
sources. Before enabling headless changes, qualify independent custody
of unsaved edits and an operator reconciliation path. Exercise headless edits
only in local conformance tests until then.

The operator selects grants at startup and can revoke them. Default to
none. Distinguish project discovery, project reads, direct edit access,
batch submission, inspection, capture and input. Separately grant the
permitted effects (specific edits, save, export, audition, job submission
and result access). Filter listing and direct lookup alike. Check the
route and every consequence. A UI frequency edit requires input and the
frequency effect. A direct edit requires direct edit access and that
effect. A batch additionally requires batch submission, even for one
member. No effect grant implies a route. Refuse unclassified effects
and unknown actions. UI grants are unavailable on a music-only host.

Authorize at admission, dispatch and immediately before effects on the
owner. Recheck session, document lifetime, required revision, grants
and any UI incarnation. A GUI edit ahead of a queued write makes the
old revision stale. Authorize the batch envelope and all members before
any effect. Only 1 to 32 compatible project edits share an atomic batch and a
single Application transaction. One stale or forbidden member refuses
the whole request. No UI, jobs, playback or external side effects inside
that transaction. A grant cannot enable an unsupported operation.

### MCP-INV-003 — Ordered admission, timing and resource bounds

A slot is a request reservation held through complete handoff of the
reply to the OS or through teardown. This is the closed inventory.
Custodial payloads must be completed or explicitly accounted for on
failure. Observational payloads can be sampled only under a separately
qualified loss policy. No observational stream is enabled initially.
Reject unknown classes. Limits below count encoded bytes including framing.
They are initial service ceilings and do not limit editable project size.

| Payload | Classification | Custody and bounds |
|---|---|---|
| Framing, startup, discovery, cancellation and other control | Custodial | One reader with one staging frame of at most 64 KiB. Close on malformed framing, oversize or unrepresentable errors. Handle one-way control locally in bounded space. Reply-bearing control uses the same slots as commands. |
| Commands, reads and UI actions | Custodial | One owner FIFO, at most 32 slots including execution and unsent replies. One 64 KiB request per slot (2 MiB total). A batch occupies one slot. Finish or refuse each action before advancing ordered work. No coalescing. |
| Replies including denials | Custodial | Reserve 16 KiB per slot through complete write (512 KiB total). One outcome per admitted request. Bound output before effects. Refuse an operation whose receipt cannot fit. Never evict a committed outcome. |
| Jobs, terminal receipts, assets, captures and retained results | Custodial, disabled | Zero slots and bytes. No worker, retained handle or binary transfer until separately qualified under [JOB](spec-long-running-jobs.md) and asset limits. |
| Replaceable progress and sampled telemetry | Observational, disabled | Zero slots and bytes. Any later coalescing requires explicit attribution and gap reporting under ADR-0027 and ADR-0038. |

Reserve the request and its reply together before admitting a frame,
including one that will receive a denial. No waiting SDK queue, unbounded
prefetch or task per waiting request. At 32 occupied slots or while
output is stalled, pause reads and admission. Keep any already-read
frame in the single staging buffer, unadmitted and without effects.
Resume that frame before reading more when both constraints clear.
Saturation alone neither refuses the 33rd wire request nor disconnects.
A failed internal slot acquisition leaves custody with the reader.
On teardown abandon the unadmitted frame and account for it separately.
For an oversized read return a bounded refusal. Each page must name the
same document and revision. If stale, refuse and restart at page one.
Pagination must not retain a snapshot between pages. The immutable
read-only host keeps one source snapshot for its open lifetime, even
without a page request. Its cursors retain only a revision and pattern ID.
A mutable owner must never pin an old revision for a cursor.

While full or output-stalled the reader cannot consume an in-band
cancellation behind queued bytes. Queued work can commit before that
cancellation becomes observable. Do not promise preemption or report
cancellation until the owner confirms it. Independently monitor pipe
hangup even with reads paused. Check hangup again before dispatch and
commit, invalidate the session on observation and abandon unread frames.
Reject a host transport that cannot detect closure under saturation.
Test a full queue with a queued cancel and with a closed peer separately.

The nonblocking writer runs outside the owner and audio callback. Write
in owner order. On the first incomplete write, including a short write,
stop admission until that reply drains. Disconnect on pipe failure or
after five seconds from that first incomplete write, even if a trickle
continues. Use monotonic time and an independent wake for expiry. No
resets for partial progress. Bound decoded values, scratch space, OS and
transport buffering independently before implementation can ship.

No service operation runs on the audio thread. Do not block owner
dispatch on the writer. Host service quotas are independent of render
HostProfile limits. UI input, like a direct call, must finish or fail
through its normal owner before the next ordered action.

### MCP-INV-004 — Disconnect, diagnostics and reconciliation

Cancel pending work on disconnect. An explicit cancellation observed
before dispatch or before commit prevents effects. Already committed
edits remain even when a reply is undeliverable. Follow the operator
reconciliation procedure below. Attribute operations to the immutable
session origin. Keep separate bounded counters for refusal, denied
execution, stale work, cancellation, committed work and undelivered
outcomes. Never log private payloads. Classify admitted but unstarted work as
cancelled. Count abandoned staging frames separately. Count unsent queued
replies as undelivered on teardown. Serialize
disconnect, revocation and cancellation with the last authorization
check and commit so no session effect can slip between them. An effect
that already crossed this point cannot be revoked retroactively. Successful
write only means handoff to the OS.

Studio keeps its document, history and dirty state open for the local
operator on disconnect. Never save, discard or undo as disconnect cleanup.
After an uncertain reply, stop automation. The operator must
inspect the live document if available and resolve any uncertain external
effects. Use normal close and save policy. If the original process has
exited, the operator may explicitly select a saved document or use
[Studio recovery](../../crates/studio/src/app/files/recovery.rs)
on a qualified platform (`pertylizer@3363410e:plans/v2/NOW.md#phase-10c-residual-obligations`).
A checkpoint might include the edit or predate it. Compare content
and any external results, never infer success or failure from a missing
reply, checkpoint or old token. Leave ambiguous work unresolved for
the operator. Never automatically retry. A fresh client has no access to the
old live state. It must read the operator-selected document
under fresh authority and use its current identity and revision before
planning any new action.

## Conformance tests

EVD-0030 (`pertylizer@3363410e:plans/v2/evidence/phase-10e/EVD-0030-local-delivery.md`) is prototype
evidence. Apply each host check before exposing the corresponding capability.
The snapshot host has no shared GUI owner, edits or recovery effects.

| Invariant | Required check |
|---|---|
| MCP-INV-001 | Refuse a second attachment during normal operation and while the first writer is stalled. In both cases let the GUI edit. Reject handles from the original session in a new process. Verify refusal on identity exhaustion. |
| MCP-INV-002 | Exercise [direct and batch controls](../../plans/mcp/oscillator.md), guessed UI calls in a music-only host, revocation after admission and stale member rejection without history changes. |
| MCP-INV-003 | Pipeline 33 requests and verify ordered resumption. With all slots occupied, test queued cancellation and peer hangup separately. Test a partial frame, a denial after resumption, stale pagination, stalled and trickling output, fixed expiry, parser bounds and no owner stall. |
| MCP-INV-004 | Test simultaneous cancellation and commit, disconnect before and after commit, a lost reply and operator reconciliation with older and newer recovery copies. |

## Unresolved questions

| Question | Blocking? | Owner |
|---|---|---|
| Schema, error codes, transport buffer and decoded memory limits beyond MCP-06 | Before extending exposure | MCP-03a and host adapter |
| Mapping UI controls to authorized effects and headless document custody | Before those effects | MCP-03b and MCP-04 |
| Worker, capture and retained result limits and cleanup | Before submission or asset transfer | MCP-05 and capture adapter |
