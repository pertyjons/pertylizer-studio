# SPEC: Project Stable Identity

| Field | Value |
|---|---|
| Status | Current |
| Phase | 0B/10A/10C/10D |
| Created | 2026-10-21 |
| Last reviewed | 2026-11-05 |
| Based on | ADR-0014, ADR-0102 |
| Invariant prefix | PID |
| Supersedes | — |
| Superseded by | — |

## Scope

Persistent entity identity, allocation history, copy/import and the logical Sound Core identity bridge.

## Non-goals

No identity-preserving merge, external live references between documents, runtime voice/session identity or
new seed-preserving copy mode.

## Terminology and accepted decisions

A project namespace qualifies document-local entity identities. A local ordinal is independent of owner, kind
and storage order. A fork here means an explicitly independent project duplicate; Save As is a path operation.

The accepted ADRs in Based on own rationale; this specification owns the current
contract. Acceptance of a specification is not implementation qualification.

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
   No checkpoint or additional durable allocation ledger is required. Separately edited file copies and
   diverging saved versions follow PID-INV-004, with fresh open-instance fencing
   and no identity-preserving merge.
   Stage allocation privately; a failed operation publishes no candidates.
   Exhaustion refuses, without rotation, wrapping or deriving a cursor from survivors.
3. **PID-INV-003** — Copy/import allocates fresh destination IDs for the complete
   owned closure, builds one injective mapping, rewrites all internal references
   and preserves explicit order. In-document external references retain validated
   targets. Cross-document external references need explicit typed bindings or
   permitted explicit absence; equal names/IDs never bind automatically.
   Unclassified native owned/reference fields refuse the entire operation.
   V1 project import may omit unsupported raw source content under FORMAT-INV-006
   before native remapping, with every loss and dependent omission reported.
   The surviving native closure still obeys these injective, owner-qualified
   rules; best effort never permits dangling or guessed references.
4. **PID-INV-004** — Save As retains namespace, entity IDs, allocation mark and
   project seed; it changes the path, not musical identity. Reload/file copies
   may share namespace and IDs but always get fresh application instance tokens.
   Independently edited file copies cannot be merged preserving identity.
   Explicit independent project duplication creates a new namespace and remaps
   every owned entity using the copy rules. No origin-history map is retained.
5. **PID-INV-005** — Carry the full namespace and local node ordinal as logical
   Sound Core identity, separate from compact execution slots, before canonical
   consumers run. Control/Audio seeding still includes project seed, stable node,
   voice and script-state identity; Note follows ADR-0060 authored occurrence law.
   Reordering/recompile/Save As preserves seed inputs. Independent copies create
   new inputs and may sound different. Hashing complete inputs for a PRNG seed
   is allowed; compacting/truncating logical identity is not. V1 random-stream
   equality is not required by native V2 or the best-effort project importer.
   Differences or unevidenced equality are reported as unqualified behavior
   under FORMAT-INV-006, never inferred from ID remapping.
6. **PID-INV-006** — Validate uniqueness, positive entity ordinals, allocation
   bounds, declared reference kind and permitted ownership before publication.
   Namespace encoding is exactly 32 lowercase hex digits. Ordinals and high-water
   are canonical decimal strings with no leading zero; only high-water allows
   `0`. JSON numeric IDs are refused. New namespaces use injected OS randomness
   with at most eight collision attempts against namespaces in currently admitted documents and the captured
   source snapshots of this copy operation;
   entropy failure or exhaustion refuses. No global collision-free guarantee is
   assumed; document-instance-qualified resolution and copy remapping remain required.

## Types and ownership

Project Core owns typed IDs, Namespace and AllocationHighWater. Application Core alone mints/restores
entities. Runtime IDs, parameter/port keys, asset digests and operation tokens use their own types. Persist
references as typed schema fields containing local ordinal strings; one root namespace qualifies them. No
cross-document live reference is accepted.

## Lifecycle and timing

Create/validate off audio; publish content and allocation atomically. History
content restoration within an open lifetime never restores a lower high-water
mark. Save captures both at its named revision; reload uses the persisted mark
rather than reconstructing it from surviving entities. Converter uses
(V1 kind, owner, old local ID) lookup and fresh V2 allocation, with no inference
of deleted V1 history.

## Failure and diagnostics

IdentityDuplicate, IdentityInvalid, AllocationExhausted, NamespaceUnavailable, ReferenceMissing,
ReferenceKindMismatch and CopyBindingMissing refuse publication and preserve the old snapshot. Codes are
semantic obligations; wire spelling belongs to 10E.

## Real-time and resource constraints

No allocation/lookup/remapping on audio. Canonical-to-runtime preparation admits mapping/storage against host
limits. One counter replaces retained multi-origin history; retained history snapshots still obey 10C budgets.

## Conformance tests

| Invariant | Named test obligation and first consumer |
|---|---|
| PID-INV-001 | identity_reorder_and_owner_qualification; required before 10A; specified conformance, not an executed V2 claim |
| PID-INV-002 | within_open_monotonicity_and_reload_retains_persisted_mark; required before 10A/10C; specified conformance, not an executed V2 claim |
| PID-INV-003 | copy_closure_and_missing_binding_atomicity; required before 10A; specified conformance, not an executed V2 claim |
| PID-INV-004 | save_as_reload_and_independent_duplicate_identity; required before 10A/10D; specified conformance, not an executed V2 claim |
| PID-INV-005 | full_logical_identity_seed_inputs_survive_reordering; required before 10A; specified conformance, not an executed V2 claim |
| PID-INV-006 | identity_encoding_duplicates_and_exhaustion_rejected; required before 10A/10D; specified conformance, not an executed V2 claim |

## Unresolved questions

No unresolved choice blocks this identity contract. Exact Rust field placement, traversal implementation and
seed-byte mixer tests belong to 10A before canonical input is accepted. True branch merging or seed-preserving
independent copies require a new decision.

## Phase 10C scope clarification

The maintainer approved persisted-file scope on 2026-11-05: reload preserves the
file's recorded allocation floor; unpersisted allocation history may disappear
when its open lifetime ends, including clean close after undo. Divergent copies
retain PID-INV-004's restrictions. This clarifies
PID-INV-002 without changing a serialized field or native input meaning. No extra
ID log, save-on-discard checkpoint or global cross-copy allocator is introduced.
The durability consultation (`pertylizer@3363410e:plans/v2/reviews/phase-10c-save-durability-consultation.txt`)
records the ambiguity and rejected broader authority. The
focused semantic review (`pertylizer@3363410e:plans/v2/reviews/phase-10c-save-coordinator-design-focused-review.txt`)
passes after reconciling the ADR, historical summary and named conformance obligation.
It accepts the scope clarification, not execution of the deferred native-format tests.
