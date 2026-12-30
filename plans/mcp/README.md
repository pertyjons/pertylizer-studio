# MCP for Studio and headless V2

Planning baseline 2026-12-16 at `e27e8741`. Scope and dependencies are mapped.
The [Linux read-only service](../../crates/studio/README.md#read-a-v2-archive-over-mcp-on-linux)
is opt-in. The existing Studio and V1 endpoints are unchanged.
The [lab UI host](../../crates/studio/README.md#let-an-mcp-client-operate-a-lab-window-on-linux)
inspects and operates a visible lab window under
[ADR-0110](../../docs/decisions/ADR-0110-lab-ui-automation.md). It has no access to user projects.
The [Studio pilot](../ui-tooling/README.md) runs locally with the existing driver.

A proposal to merge the three modes into [one MCP interface](single-interface.md) is
postponed.

## Start with the musical task

Design for creating a patch, composing a phrase, playing or rendering it and
checking what changed. Use the V1 audit (`pertylizer@3363410e:plans/v2/reviews/phase-00b-mcp-audit.md`)
and earlier proposal (`pertylizer@3363410e:plans/mcp-agent-api-redesign.md`) to find useful algorithms,
fixtures and failure cases. For each candidate, describe the V2 use case and
prove the reused behavior against a V2 fixture before taking a dependency.
A matching V1 command, transport or tool count is never the acceptance test.

The capability ledger (`pertylizer@3363410e:plans/v2/inventories/capabilities.md`) owns existing
dispositions. ADR-0101 (`pertylizer@3363410e:plans/v2/decisions/ADR-0101-phase-00b-migration-scope.md`)
protects retained behavior. Reconcile conflicts there before changing scope.
Keep V1, its import and verification paths, release support and the standalone
visualizer intact. No removals are authorized. Further wire changes require separate approval.

## Shared responsibilities

[Studio today](../../crates/studio/src/mcp.rs) serves four parameter
tools over stdio through a UI mailbox. Reuse its document token, revision checks
and cancellation experience. A write currently coordinates control refresh
and restoration. A headless host must be able to commit without any controls.

| Request | Owner and observable result |
|---|---|
| Inspect a widget or send input | Studio alone resolves a mounted target in the intended window. Input follows normal event dispatch. The resulting edit goes through the same application operation as a direct edit. |
| Discover or edit project data | Project descriptors provide native and display units. Application Core validates typed operations, history, save and rollback. Stale document or revision fails without mutation. |
| Play or audition | Runtime session commands report the active plan separately from the edited project. A successful edit alone cannot establish what is audible. |
| Analyze notes or harmony | Symbolic analysis reads a canonical snapshot and identifies its revision and the source material analyzed. |
| Render, export or analyze audio | Shared workers pin the revision and render settings. Progress, cancellation and receipts belong to the job service. Live analysis uses the host observation path and reports dropped data. |

Share tool discovery, capability checks, structured errors, request cancellation
and correlation across adapters. Keep UI handles local to their runtime. Use
document identity, node ID and field path for parameter references. Never infer
project identity from a widget key, geometry or label. Keep UI event history,
project undo and job status separate. Neither DSP nor analysis runs in the UI
mailbox, on the MCP executor or in the audio callback as a service request.

## MCP-00 — SDK upgrade and compatibility

Local UI work and MCP-01 design can proceed independently. Complete MCP-00
before implementing new MCP tools. At kickoff, recheck the latest
stable, non-yanked [rmcp](https://crates.io/crates/rmcp/versions) release and
its matching [rmcp-macros](https://crates.io/crates/rmcp-macros/versions).
Both were [3.15.0](https://github.com/modelcontextprotocol/rust-sdk/releases/tag/rmcp-v3.15.0)
on 2026-12-16. Record the selected pair and check date at kickoff.

1. Capture the locked baseline. The [workspace](../../Cargo.toml) owns the
   rmcp version and stdio transport. [Studio](../../crates/studio/Cargo.toml)
   inherits them. Only synth_mcp (`pertylizer@3363410e:crates/synth_mcp/Cargo.toml`) requests
   HTTP. Compare a candidate by updating the root requirement and shared
   lockfile together. Check the resolved SDK and macros, review transitive
   changes and compare features for each package built separately.
2. Test Claude and Codex against Studio stdio and the supported V1 transports.
   Record client versions, startup path, requested and negotiated versions,
   tool discovery and a representative call. Specifically replay an existing
   `2026-07-28` client using `initialize` because
   [negotiation changed in 3.2](https://github.com/modelcontextprotocol/rust-sdk/pull/1228).
   Test discovery separately. Record a negotiated downgrade as a wire
   difference. Check the V1 catalog test (`pertylizer@3363410e:crates/pertylizer/tests/mcp_wire_contract.rs`)
   `the_catalog_advertises_a_cache_lifetime` for `ttlMs` and `cacheScope`.
   Preserve existing behavior or obtain explicit approval for the specific
   protocol change and any affected guarantees. Only then update the affected
   expectations and rerun both client and contract checks. Judge regressions
   against the approved contract. Unapproved differences require deferral.
3. Exercise all four Studio parameter tools, including stale revisions and
   document replacement. Run V1 regression tests and revisit the
   SDK-sensitive checks (`pertylizer@3363410e:plans/TODO.md#67-structured-tool-output-outputschema--structuredcontent`)
   for error flags, duplicate payloads and batch validation without mutation.
   Compare `#[tool]` output schema inference for explicit `Json<T>` and
   `Result<Json<T>, E>` returns with equivalent type aliases. Record the exact
   SDK and macro versions and source locations for all four checks.
4. Probe the candidate’s Linux `stdio_pipes` against stdio, typed output schemas, PNG and audio
   content, large messages, cancellation, timeout and disconnect. Record
   unsupported client features separately. Check that the next request still
   decodes after cancellation. A queued edit cancelled before dispatch must
   leave the document unchanged. After a committed edit, disconnect before the
   reply and inspect the same open document. The committed value and revision
   must remain unchanged, with no second edit or rollback.
   Evaluate resources and progress for future jobs without exposing new tools.

Close MCP-00 by recording one outcome here. Both outcomes allow MCP-03a to
proceed under its other gates. SDK adoption does not enable new service features.

- **Upgrade** when all required compatibility checks pass. Obtain explicit
  approval for any wire change before adoption. Run the
  [complete repository gate](../../docs/workflow/gates.md#gate-selection)
  and independent review for the dependency change.
- **Defer** for any unapproved wire difference, regression or unverified required workflow.
  Keep the current pin, record the blocker and name the release, fix or missing
  evidence that triggers a retry. Proceed only with tools verified on the
  locked SDK. Leave candidate-only features pending.

### 2026-12-16 decision

Upgrade both crates from 3.1.4 to 3.15.0 under the
[approved negotiation and output schema changes](../../docs/decisions/ADR-0108-mcp-startup.md).
The [compatibility record](sdk-compatibility.md) covers the client matrix,
dependency diff, SDK audit and the limits of the probes. Keep stdio as
the Studio transport. Recheck the matrix on future SDK changes.

## Delivery order and checks

| ID | Status | Deliverable and rejection test |
|---|---|---|
| MCP-00 | Upgrade selected, 2026-12-16 | Evaluate the latest stable SDK pair and record the upgrade or deferral decision above. |
| MCP-01 | [Workflow designed](oscillator.md), 2026-12-16 | Describe the oscillator workflow in UI-only, music-only and combined sessions. Reject any design requiring a window for music, exposing UI control by default or duplicating validation. Include direct and batch authorization. |
| MCP-02 | [Local delivery prototype and mailbox tests](delivery.md), accepted [ADR-0109](../../docs/decisions/ADR-0109-local-mcp-delivery.md) | Decide host exposure, capabilities, client lifetime, bounded queues, overload, cancellation and ordering. Exercise disconnect, document replacement and a full queue. Distinguish cancellation before dispatch from an already committed edit. |
| MCP-03a | [In-process rmcp inspection checks](../../crates/studio/src/app/tests/ui_pilot/inspection.rs) pass on synthetic Studio data. Public exposure still requires host qualification and wire approval. | Expose read-only inspection. A music-only session cannot discover or invoke inspection. Querying the visible card leaves focus, scroll and document revision unchanged. |
| MCP-03b | [Local input checks](../../crates/studio/src/app/tests/ui_pilot/inspection/editing.rs) using MCP-03a and UI-004. External input remains gated. | Enable input separately. Music-only and inspection-only sessions cannot discover or invoke input. Replace or hide the target before dispatch and verify rejection without delivery to another control. |
| MCP-04 | [Local oscillator comparison](../../crates/studio/src/app/tests/ui_pilot/conformance.rs) passes. There is no headless service. | Run matching fresh fixtures through direct, Studio and headless musical edits. Compare canonical content, affected IDs, diagnostics, history and compile impact. Reject stale writes and exercise failed batch rollback. |
| MCP-05 | [Local V2 phrase and audio tests](#local-mcp-05-checks). External jobs and live streams remain gated. | Compose a phrase, analyze its notes and render revision A while editing B. Results must identify A. Cancel a second job while inspection stays responsive. Verify loss reporting for live observation. |
| MCP-06 | [Linux read-only stdio host](delivery.md#linux-read-only-host) | Expose project discovery and authored pattern analysis on a fresh immutable snapshot. Reject unauthorized calls, stale pages, replacement sessions and unbounded output. |

Phase 10E (`pertylizer@3363410e:plans/v2/master-plan.md#phase-10e-v2-mcp-design-and-service-integration`)
owns implementation readiness. ADR-0109 resolves the local client model. Preserve P10C-R001 for supported external writes and
P10C-R003 for recovery consumers. Follow [ADR-0027](../../docs/decisions/ADR-0027-observation-and-analyzer-ownership.md)
for observation. Use local stdio only. Public names and protocol changes still require
explicit approval. A local
test harness needs no new MCP contract.

## Local MCP-05 checks

Run the [Studio tests](../../crates/studio/src/app/tests/audition_ui/music.rs)
with `cargo test --locked -p pertylizer-studio --bin pertylizer-studio audition_ui::music:: -- --nocapture`.

The windowless test connects the sine patch and adds A4, C5 and E4 in one
operation. Symbolic analysis of the authored pattern must include A minor.
Studio submits a native 48 kHz WAV job for revision A and changes the
oscillator through its in-process MCP operation adapter before collecting A.
The job must identify A even if the worker has already finished. Render B
separately. Check the three held pitches within 0.1 Hz using rising zero
crossings, including the first tone at 440 Hz and then 512.5 Hz. Check
peak, RMS, rests and the first three harmonic magnitudes. Undo must reproduce
every stereo sample at a fresh revision.

A separate test pauses arrangement preview at a cancellation checkpoint
while Studio inspects the frequency control, edits the project and inspects
again. Cancellation must return no preview and preserve the edit. The
[native job tests](../../crates/render/src/owned_patch/jobs.rs)
cover cancellation of a queued and a running export. Run them separately with
`cargo test --locked -p perty-render --lib owned_patch::jobs::tests::`.
The [observation tests](../../crates/project/tests/observation_digest.rs)
in `cargo test-v2` check dropped frames under saturation without changing
audio or project content. These checks do not qualify a public MCP
transport, background service permissions or live client delivery.
