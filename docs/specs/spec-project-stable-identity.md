# SPEC: Project Stable Identity

| Field | Value |
|---|---|
| Status | Current |
| Created | 2026-10-21 |
| Last reviewed | 2026-12-30 |
| Based on | ADR-0014, ADR-0118 |
| Invariant prefix | PID |
| Supersedes | — |
| Superseded by | — |

## Scope

Persistent entity identity, allocation history and the logical Sound Core identity bridge.

## Non-goals

No identity-preserving merge, external live references between documents, runtime voice/session identity or
copying between projects.

## Terminology and accepted decisions

A project namespace qualifies document-local entity identities. A local ordinal is independent of owner, kind
and storage order. Save As is a path operation.

The accepted ADRs in Based on own rationale; this specification owns the current
contract.

## Invariants

1. **PID-INV-001** — Every persistent entity uses a distinct domain newtype over a
   positive 64-bit local ordinal, unique across entity kinds in one document.
   The document has one immutable 128-bit namespace. The full logical identity
   is (namespace, ordinal, declared kind); kinds cannot be cast into each other.
   Names, owner indices, runtime slots and type prefixes are never identity.
2. **PID-INV-002** — Persist namespace and one checked allocation high-water mark.
   The empty high-water mark is zero; new ordinals start at one and increase.
   Within one open lifetime, no committed ordinal is reused: deletion, undo and
   history trimming cannot lower the maximum committed mark. Undo restores the
   original entity ID while retaining that mark. A save persists its captured
   mark; reload uses exactly the mark recorded in that file. Allocation history
   not included in a persisted capture is unsaved metadata: it may disappear
   at crash, explicit discard, or clean close/load after undo to the saved state.
   There is no checkpoint or additional durable allocation ledger. Separately edited file copies and
   diverging saved versions follow PID-INV-004, with fresh open-instance fencing
   and no identity-preserving merge.
   Stage allocation privately; a failed operation publishes no candidates.
   Exhaustion refuses, without rotation, wrapping or deriving a cursor from survivors.
3. **PID-INV-003** — An identity means something only in its own document. Equal
   names or IDs in two documents never bind to each other. Nothing copies parts of
   one project into another ([ADR-0118](../decisions/ADR-0118-no-copy-between-projects.md)).
4. **PID-INV-004** — Save As retains namespace, entity IDs, allocation mark and
   project seed; it changes the path, not musical identity. Reload/file copies
   may share namespace and IDs but always get fresh application instance tokens.
   Independently edited file copies cannot be merged preserving identity.
5. **PID-INV-005** — Carry the full namespace and local node ordinal as logical
   Sound Core identity, separate from compact execution slots, before canonical
   consumers run. Control/Audio seeding still includes project seed, stable node,
   voice and script-state identity.
   Reordering/recompile/Save As preserves seed inputs. Hashing complete inputs for a PRNG seed
   is allowed; compacting/truncating logical identity is not.
6. **PID-INV-006** — Validate uniqueness, positive entity ordinals, allocation
   bounds, declared reference kind and permitted ownership before publication.
   Namespace encoding is exactly 32 lowercase hex digits. Ordinals and high-water
   are canonical decimal strings with no leading zero; only high-water allows
   `0`. JSON numeric IDs are refused. New namespaces use injected OS randomness
   with at most eight collision attempts against namespaces in currently admitted documents;
   entropy failure or exhaustion refuses. No global collision-free guarantee is
   assumed; document-instance-qualified resolution remains required.

## Types and ownership

Project Core owns typed IDs, Namespace and AllocationHighWater. Application Core alone mints/restores
entities. Runtime IDs, parameter/port keys, asset digests and operation tokens use their own types. Persist
references as typed schema fields containing local ordinal strings; one root namespace qualifies them. No
cross-document live reference is accepted.

## Lifecycle and timing

Create/validate off audio; publish content and allocation atomically. History
content restoration within an open lifetime never restores a lower high-water
mark. Save captures both at its named revision; reload uses the persisted mark
rather than reconstructing it from surviving entities.

## Failure and diagnostics

Duplicate or invalid identities, an identity beyond the high-water mark, allocation exhaustion, namespace
generation failure, and missing or wrong-kind references refuse publication and preserve
the old snapshot. The types are `IdentityTableError`, `AllocationError` and `NamespaceGenerationError`.

## Real-time and resource constraints

No allocation/lookup/remapping on audio. Canonical-to-runtime preparation admits mapping/storage against host
limits. Retained history snapshots obey the application history budgets.

## Conformance tests

| Invariant | Tests |
|---|---|
| PID-INV-001 | `ordinal_uniqueness_is_global_across_kinds_and_owners`, `a_reference_cannot_reinterpret_another_kinds_ordinal`, `reference_resolution_is_independent_of_traversal_order` |
| PID-INV-002 | `undo_keeps_allocation_floors_and_branch_creation_mints_fresh_ids`, `explicit_trim_preserves_current_identity_floors_revision_capacity_and_redo`, `clean_close_after_undo_keeps_unsaved_floor_metadata_out_of_the_persisted_file`, `rollback_preserves_floors_and_fresh_creation_cannot_reuse_an_abandoned_id` |
| PID-INV-003 | `same_namespace_opens_have_distinct_instances_and_parsed_tokens_are_only_preconditions`, `each_joined_reference_refuses_missing_and_wrong_kind_identities_before_owner_publication` |
| PID-INV-004 | `same_namespace_opens_have_distinct_instances_and_parsed_tokens_are_only_preconditions`, `native_copies_may_share_a_namespace`, `save_as_then_save_resolves_the_new_path_and_failed_saves_keep_path_marker_and_file` |
| PID-INV-005 | `every_full_width_identity_component_and_project_seed_reaches_the_vm`, `full_identity_preserves_audio_under_ir_rebinding_recompile_and_partitioning`, `full_namespace_and_high_authored_ordinal_reach_the_lowered_graph_without_audio_changes` |
| PID-INV-006 | `ordinal_encoding_rejects_numeric_zero_noncanonical_and_overflow`, `namespace_has_exact_lowercase_encoding_without_normalization`, `closed_allocation_schema_rejects_unknown_missing_duplicate_and_invalid_fields`, `exhaustion_aborts_the_entire_batch_without_publishing_earlier_candidates`, `entropy_failures_and_eight_collisions_never_fall_back_to_a_fixture` |

## Unresolved questions

None block this contract. True branch merging or copying between projects requires a new decision.

## Persisted allocation scope

The maintainer approved persisted-file scope on 2026-11-05: reload preserves the
file's recorded allocation floor; unpersisted allocation history may disappear
when its open lifetime ends, including clean close after undo. Divergent copies
retain PID-INV-004's restrictions. The consultation is
`pertylizer@3363410e:plans/v2/reviews/phase-10c-save-durability-consultation.txt`.
