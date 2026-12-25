# MCP-01 oscillator workflow

Local conformance checks, 2026-12-16. Phase 10E (`pertylizer@3363410e:plans/v2/master-plan.md#phase-10e-v2-mcp-design-and-service-integration`)
and [ADR-0109](../../docs/decisions/ADR-0109-local-mcp-delivery.md) govern implementation. This adds no protocol,
transport, public tool names or permission to write externally.

## The same edit in three sessions

Use local conformance fixtures until headless write custody is qualified.
Use fresh Connection Lab documents. Resolve node 42 and `/frequency` in
each open document and check its descriptor before editing. The example uses
512.5 Hz. Record the original revision, native value and history position.

| Session | Workflow | Negative control |
|---|---|---|
| UI only | With inspection granted, locate the card and tree separately. With input and the frequency effect also granted, enter the display value through the card and read the tree. | Inspection alone must leave focus, scroll and selection unchanged. These grants do not permit a direct project operation. |
| Music only | Discover the parameter, read the native value and submit the typed edit against the expected revision. Read it back without starting Studio or any renderer. | No widget discovery, capture or input, including by guessed address. A stale revision must fail without mutation. |
| Combined | With both sets of grants, edit in the tree, verify native readback, then submit a direct edit at the new revision and inspect both controls after layout. | Replacing the document invalidates both references. Remounting a control invalidates its UI target but keeps the project field address valid in the same document. |

Studio translates events to ordinary actions. Direct adapters decode the
same field using project descriptors. Both routes converge on the typed
Application Core edit, which owns validation, history and rollback. A headless
commit cannot depend on refreshing controls. The current Studio mailbox and
control restoration are local implementation details. Use V1 as a reference
for test ideas only.

Compare the first committed edit on fresh fixtures by project content,
diagnostics, affected IDs, undo and redo results and compile impact. Compare
revision transitions within each instance, never tokens across instances.
Check focus separately. A commit says nothing about audible output. Audition,
rendering and analysis require their own grants and revision observations.

## Authorization checks for MCP-02

Start without UI grants. Filter discovery and check each request again at
dispatch against the current session, document and target. Treat capture as
a separate permission because images can expose unrelated content. UI input
can invoke real commands. Require authorization for their consequences too,
including document edits, save, export and playback. If a consequence cannot
be authorized before it runs, refuse that input. UI-only editing in the
example includes consent for the frequency edit through the UI.

For a batch, require batch submission, direct edit access and each member effect before starting any
effect. Recheck grants at commit. Reject a mixed authorized and forbidden
batch without a prefix edit. A batch of project edits goes through one
atomic Application Core operation. Reject attempts to combine input or jobs
with an atomic edit. Neither pointer actions nor external side effects can be
rolled back by project undo. Test missing batch permission, revocation while queued, unknown actions,
a stale second member and a forbidden member hidden inside a batch.

Reject a design if a music edit needs a window, if a denied action is
discoverable or runs through another route, if two adapters implement domain
validation, or if failed atomic work changes content or history. [MCP-02](delivery.md) tracks
host qualification under the local service specification.

## Local checks for MCP-03b and MCP-04

Run `cargo test --locked -p pertylizer-studio --bin pertylizer-studio ui_pilot::`.
The private rmcp handler queues one fixed frequency gesture. Its test owner
rechecks the grant, cancellation, document, revision and original target
before input. Music-only and inspection-only probes reject guessed input.
The harness dispatches between SDK polls. It does not qualify revocation
mid-gesture, stdio delivery or an external client.

The card, tree, Studio direct adapter and windowless Song owner start from
fresh copies. Compare the entire encoded project with a fixed publication
marker for this asset-free fixture, plus affected references, diagnostics,
compile impact and history. Check both controls after undo and redo. The
windowless batch check rejects a stale request and an invalid second member
while preserving the redo branch. The combined check uses the Studio direct
adapter after tree input. These are local operations, with no public batch
or headless write route.
