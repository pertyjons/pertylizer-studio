# SPEC: Project State Boundaries

| Field | Value |
|---|---|
| Status | Current |
| Created | 2026-10-21 |
| Last reviewed | 2026-12-29 |
| Based on | ADR-0013, ADR-0018, ADR-0034, ADR-0035, ADR-0101 |
| Invariant prefix | STATE |
| Supersedes | — |
| Superseded by | — |

## Scope

Canonical ownership of authored music/editor intent and its separation from runtime, preferences and service state.

## Non-goals

No field-by-field schema, DSP implementation, history-storage algorithm or category wire contract.
The canonical schema is owned by `crates/project/src/document.rs`.

## Terminology and accepted decisions

ProjectDocument is the immutable authored snapshot. EditorMetadata is its persisted presentation-intent
section. PatchDefinition, InstrumentInstance, InstrumentTrack, ChannelStrip and Bus have distinct typed
identities.

The accepted ADRs in Based on own rationale; this specification owns the current
contract.

## Invariants

1. **STATE-INV-001** — One ProjectDocument owns all retained authored music,
   assets references and EditorMetadata. GUI, MCP, CLI, save and recovery read
   the same captured revision; none adds an engine/GUI overlay at save time.
   Application Core serializes mutations and history. Each retained field has
   exactly one owner.
2. **STATE-INV-002** — Document editor intent includes node positions, groups,
   membership/exposed ports, collapsed intent, analyzer configuration and focused
   instrument. References resolve to declared entities; arrays preserve authored
   order. Derived canvas size is omitted.
   Preserve separately authored viewport intent; dialogs, hover, temporary drags,
   scroll/render caches are frontend-local. Editor changes have explicit dirty
   and history effects; observers never supply persisted state.
3. **STATE-INV-003** — Runtime session owns transport position/running state,
   held notes, live connections, active capture, monitoring, compile/activation
   state and the solo restore state. User settings own appearance and audio
   device preferences. Keyboard octave is not project content.
   ADR-0013 makes it a user preference; today it is session state and is not saved. Which
   one applies is an open owner decision.
   Studio solo is built as authored track mutes in one undoable edit. Only the
   mutes to restore are session state, so saving or exporting while soloed
   includes the current mutes. Whether solo must instead be a runtime control
   outside the document is an open owner decision.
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
   Master/return chains have explicit owners/order.
   Tracks that share an instance share its voices and effects. Each has its own
   controls, automation and sends. A track's sends hear that track alone, through
   a copy of the trim and effects that follows every change of the originals.
5. **STATE-INV-005** — Host/service configuration owns endpoints, filesystem/device
   access and resource profiles; projects cannot authorize themselves.
   Service bindings are local-only. Remote binding does not exist; adding it
   requires accepted authentication and authorization for reads, writes and jobs,
   including batches. Malformed configuration fails clearly, never silently
   substitutes defaults; a missing file may use documented local defaults.
6. **STATE-INV-006** — Save/history/recovery retain canonical content and immutable
   assets. Observation/telemetry is lossy runtime data and cannot dirty the
   document or change its semantic digest. Category vocabulary belongs to
   Project Core.

## Types and ownership

Project Core owns content/newtypes; Application Core owns commits; Session owns performance state; host owns
device/service policy. Jobs hold immutable snapshot/asset leases. The former inventory of state classes is
`pertylizer@3363410e:plans/v2/inventories/state-ownership.md`.

## Lifecycle and timing

Construct/validate candidates off audio. Decode and validate the complete authored
content and assets before replacement; malformed, invalid or missing content
preserves the old project. Compilation or runtime-admission failure permits a
valid document to open editing-only with explicit diagnostics and playback
disabled, allowing repair/save. End/retire the old runtime before publishing the
new document instance; it never plays old-project audio. Failed host transition
preserves the old authored document and reports interruption explicitly.
APP-INV-005 owns the runtime lifetime distinction.

## Failure and diagnostics

Unknown, missing or invalid fields/references refuse before publication.
Audio compilation or admission diagnostics do not invalidate valid authored content.
Project authority never depends on whether a GUI is running.

## Real-time and resource constraints

Document editing is off audio. Immutable prepared plans and existing Sound/host contracts govern runtime
access; no audio-thread document locks, allocation or I/O. Service/resource limits are trusted host policy,
not project grants.

## Conformance tests

| Invariant | Tests |
|---|---|
| STATE-INV-001 | `native_save_round_trips_real_pcm_and_retains_the_exact_opened_path`. Gap: no test compares one revision across the GUI, MCP and a save. |
| STATE-INV-002 | `source_project_intent_requires_explicit_some_focus_binding_and_preserves_null`, `module_positions_share_one_instrument_layout_and_survive_undo`, `editor_history_reports_actual_effects_without_requesting_compilation` |
| STATE-INV-003 | `mixer_solo_restores_mutes_and_tracks_follow_history`, `analyzer_authoring_has_exactly_the_pinned_fields_and_refuses_runtime_state`, `labs_never_read_or_update_user_appearance`. Gap: no test covers the full list of session and preference state. |
| STATE-INV-004 | `shared_instance_tracks_compose_distinct_exact_occurrences_and_keep_stage_identity_on_reorder`, `separate_saved_gains_keep_the_declared_float_order_across_the_voice_sum`, `review_regression_automation_bounds_endpoints_origins_and_shared_tracks`, `a_track_has_its_own_volume_pan_and_mute`, `a_track_sends_only_itself_through_the_effects`, `automation_of_the_instrument_reaches_the_sends` |
| STATE-INV-005 | `mcp_inv_002_route_effect_separation_nested_classification_asset_refusal_revocation_and_batches`, `appearance_file_rejects_unknown_missing_and_invalid_values_without_overwriting`, `rejects_partial_unknown_and_invalid_output_files` |
| STATE-INV-006 | `opening_reading_saturating_closing_and_reopening_observation_changes_no_project_digest_or_audio` |

## Unresolved questions

- Solo ownership (STATE-INV-003). The solo test in the table pins today's behaviour, not ADR-0013.
- Keyboard octave as a saved preference (STATE-INV-003).
- Remote service policy.
- Platform qualification outside Linux.
