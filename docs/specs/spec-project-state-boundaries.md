# SPEC: Project State Boundaries

| Field | Value |
|---|---|
| Status | Current |
| Phase | 0B/10A/10C/10D/10E/11 |
| Created | 2026-10-21 |
| Last reviewed | 2026-10-26 |
| Based on | ADR-0013, ADR-0018, ADR-0034, ADR-0035, ADR-0101, ADR-0102 |
| Invariant prefix | STATE |
| Supersedes | — |
| Superseded by | — |

## Scope

Canonical ownership of authored music/editor intent and its separation from runtime, preferences and service state.

## Non-goals

No complete 10A field schema, DSP implementation, history-storage algorithm or new OSC/category wire contract.

## Terminology and accepted decisions

ProjectDocument is the immutable authored snapshot. EditorMetadata is its persisted presentation-intent
section. PatchDefinition, InstrumentInstance, InstrumentTrack, ChannelStrip and Bus have distinct typed
identities.

The accepted ADRs in Based on own rationale; this specification owns the current
contract. Acceptance of a specification is not implementation qualification.

## Invariants

1. **STATE-INV-001** — One ProjectDocument owns all retained authored music,
   assets references and EditorMetadata. GUI, MCP, CLI, save and recovery read
   the same captured revision; none adds an engine/GUI overlay at save time.
   Application Core serializes mutations and history. Schema coverage must give
   each retained field exactly one owner before 10A accepts that field.
2. **STATE-INV-002** — Document editor intent includes node positions, groups,
   membership/exposed ports, collapsed intent, analyzer configuration and focused
   instrument. References resolve to declared entities; arrays preserve authored
   order. Derived canvas_size is omitted and its V1 disposition reported.
   Preserve separately authored viewport intent; dialogs, hover, temporary drags,
   scroll/render caches are frontend-local. Editor changes have explicit dirty
   and history effects; observers never supply persisted state.
3. **STATE-INV-003** — Runtime session owns transport position/running state,
   held notes, live connections, active capture, monitoring, compile/activation
   state and solo. User settings own keyboard octave and default preferences.
   Authored transport loop and glide/portamento stay in the document. Focused
   instrument is the document exception to ordinary transient selection.
   Missing focus is explicit; a non-null missing instrument is invalid.
4. **STATE-INV-004** — An InstrumentInstance owns one PatchDefinition graph,
   performance settings and one ChannelStrip. Independent duplication remaps its
   owned graph; no shared editable patch definitions are introduced by this
   contract. InstrumentTrack optionally binds an instance; multiple event tracks
   may share it. Automation-only tracks need no instrument. TrackPerformanceMix
   owns track volume/pan/mute; instance ChannelStrip owns the separate instrument
   volume/pan/mute and ordered effects. TrackSendBinding retains every track send
   to a typed Bus; track and instance automation targets remain distinct.
   Track controls apply to their voices before the common instance/channel stage.
   Master/return chains have explicit owners/order. V1 maps each instrument to
   one patch/instance/channel and preserves both gain stages and all send data.
   Initial shared-instance rendering retains the existing LOWER requirement for
   equal track controls/send lists; differing values are stored and diagnosed
   as unrenderable until their native consumer is qualified, never silently
   collapsed or accepted as faithful conversion. Expanded routing laws require
   the 10A/10D consumer decision before admission; no retained field is dropped.
   These values can exist in a valid native V2 editing-only document. Ordinary
   V1 project import uses the separate best-effort policy in FORMAT-INV-006.
   Preserve supported authored values in this ownership model; unavailable
   execution may open editing-only with diagnostics. Report every source
   omission, replacement and unqualified behavior. Do not require V1 DSP
   compatibility or claim parity from data transfer. Standalone patch/template
   import retains its existing strict policy.
5. **STATE-INV-005** — Host/service configuration owns endpoints, filesystem/device
   access and resource profiles; projects cannot authorize themselves. Default
   service bindings are local-only. Remote binding remains disabled until 10E
   accepts and implements authentication/authorization for reads, writes and jobs,
   including batches. Malformed configuration fails clearly, never silently
   substitutes defaults; a missing file may use documented local defaults.
6. **STATE-INV-006** — Save/history/recovery retain canonical content and immutable
   assets. Observation/telemetry is lossy runtime data and cannot dirty the
   document or change its semantic digest. Keep category vocabulary in Project
   Core with explicit analysis/OSC adapters; preserve existing external meanings
   until a separately approved change. Retained V1 fields and capabilities follow
   their named ledger dispositions, not renderer convenience.

## Types and ownership

The state ledger defines mutually exclusive classes and names all 65 existing entries. Project Core owns
content/newtypes; Application Core owns commits; Session owns performance state; host owns device/service
policy. Jobs hold immutable snapshot/asset leases. Final schema and its exhaustive field/reference traversal
are 10A acceptance obligations.

## Lifecycle and timing

Construct/validate candidates off audio. Decode and validate the complete authored
content and assets before replacement; malformed, invalid or missing content
preserves the old project. Compilation or runtime-admission failure permits a
valid document to open editing-only with explicit diagnostics and playback
disabled, allowing repair/save. End/retire the old runtime before publishing the
new document instance; it never plays old-project audio. Failed host transition
preserves the old authored document and reports interruption explicitly. A
separate native salvage flow may produce a validated untitled dirty candidate
with a loss report; ordinary native editing-only open is not salvage. V1 project
conversion is explicitly best effort and produces a new unsaved V2 document
with its session conversion report under FORMAT-INV-006. APP-INV-005 owns the
runtime lifetime distinction.

## Failure and diagnostics

Native unknown, missing or invalid fields/references refuse before publication.
V1 project source conversion follows FORMAT-INV-006's explicit report/default/
omission policy, then validates the complete native result. Audio compilation
or admission diagnostics do not invalidate valid authored content. The import
report includes octave, solo, canvas size and every other non-transferred field.
Project authority never depends on whether a GUI is running.

## Real-time and resource constraints

Document editing is off audio. Immutable prepared plans and existing Sound/host contracts govern runtime
access; no audio-thread document locks, allocation or I/O. Service/resource limits are trusted host policy,
not project grants.

## Conformance tests

| Invariant | Named test obligation and first consumer |
|---|---|
| STATE-INV-001 | same_revision_gui_headless_remote_save_equivalence; required before 10A/10D/11; specified conformance, not an executed V2 claim |
| STATE-INV-002 | editor_reference_copy_and_canvas_disposition; required before 10A/10D; specified conformance, not an executed V2 claim |
| STATE-INV-003 | session_preferences_do_not_leak_into_project; required before 10A/11; specified conformance, not an executed V2 claim |
| STATE-INV-004 | shared_instrument_track_reorder_and_owned_effect_targets; required before 10A; specified conformance, not an executed V2 claim |
| STATE-INV-005 | malformed_config_and_unauthorized_remote_refused; required before 10E; specified conformance, not an executed V2 claim |
| STATE-INV-006 | observer_does_not_dirty_or_change_semantic_digest; required before 10D/10E; specified conformance, not an executed V2 claim |

## Unresolved questions

10A supplies the complete canonical schema before implementation consumers. 10C chooses history
representation. 10E decides exact remote policy and OSC versions; existing protocols stay intact until
approved replacements. 12 ratifies packaging/platform qualification; Linux priority does not waive other
platform gates.
