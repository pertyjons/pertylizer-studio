# ADR-0014: Persistent ID Generation and Encoding

| Field | Value |
|---|---|
| ID | ADR-0014 |
| Status | Accepted |
| Phase | 0B/10A |
| Created | 2026-08-13 |
| Last reviewed | 2026-11-05 |
| Related | 0B-02/03; ADR-0008, ADR-0016, ADR-0034; EVD-0023 |
| Supersedes | — |
| Superseded by | — |

## Boundary and readiness

Phase 0B must record an implementable stable-ID contract before canonical model,
copy and format work starts. The maintainer selected the simpler project-local
model in 0B-02 and the separately versioned V2 format in 0B-03. This replaces the
unaccepted multi-origin proposal; no accepted runtime seed law is weakened and
no production identity/format is changed by this documentation.

## Evidence and options

The identity inventory (`pertylizer@3363410e:plans/v2/inventories/identities.md`) and
EVD-0023 (`pertylizer@3363410e:plans/v2/evidence/phase-00b/EVD-0023-identity-reference-coverage.md`) own V1
facts: owner-local IDs, deletion history gaps, copy remapping and seed dependence.
The alternatives were random per-entity identities, origin/ordinal pairs with
retained origin history and preserving imports, or document-local monotone IDs.
The selected model supports ordinary copying/import; identity-preserving branch
merging is not a requested product feature. Retaining multi-origin histories
would impose complexity without that consumer.

## Decision

The [stable identity specification](../specs/spec-project-stable-identity.md)
owns the normative rule. These numbered summaries retain earlier inventory
clause anchors without retaining competing proposal semantics:

1. Typed positive local 64-bit ordinals, qualified by one 128-bit project namespace.
2. Names, types, owners and collection order are independent of identity.
3. Entity kinds use distinct newtypes; parameter/port keys and runtime slots are separate.
4. One persisted document-wide allocation high-water mark, with no origin-history map.
5. Within one open lifetime, never reuse committed IDs; undo restores identity without
   lowering allocation history. Reload uses the file's persisted mark under PID-INV-002;
   unpersisted allocation metadata requires no checkpoint or additional ledger.
6. Validate identity uniqueness, allocator bounds and every typed/owned reference.
7. V1 mapping qualifies old kind, owner and local identity before allocating/remapping.
8. Copy/import remaps the complete owned closure; external bindings are explicit.
9. Save As preserves identity; independent project duplication creates a new namespace
   and remaps its closure. Every open gets a fresh application instance token.
10. Identity-preserving import/branch merge is unsupported. No content equality,
    shared namespace or equal local number is evidence of safe reconciliation.
11. Full logical namespace/node identity reaches Sound Core and seed inputs,
    separately from compact slots. ADR-0008/0060 remain binding. Reorder preserves
    inputs; independent copies may sound different; V1 random parity is not inferred.
12. Canonical namespace is 32 lowercase hex digits; ordinals/high-water are canonical
    decimal strings, with zero permitted only for the empty high-water mark.
13. Checked counter/namespace-source failure refuses before publication; no wrap,
    history forgetting, counter rotation or fallback fixture namespace.

## Open acceptance questions

No unresolved policy blocks this selected identity contract. The previous
copy/fork/seed counterexamples are covered by PID-INV-002–006. They are design
falsifiers and required future conformance cases, not executed V2 evidence.
10A must provide the complete owned/reference schema, actual traversal and full
logical IR identity bridge before accepting canonical documents. The existing
experimental NodeId representation is not proof of that bridge. 10C must verify
undo/history high-water retention; 10D must verify encoding/asset/reference round
trips. No unsupported consumer may use these deferred implementation tasks as
permission to guess a weaker contract.

## Consequences and verification

The accepted simpler model stores one namespace and counter, requires reference
remapping for all imported copies and deliberately offers no preserving merge.
Imported/forked content can have different script seed inputs. Save As preserves
musical identity; a new application instance prevents stale revision aliasing.
The specification's named conformance cases are due before each accepting
consumer. A deleted V1 allocation history cannot be recovered from survivors;
conversion starts a fresh V2 namespace rather than pretending to restore it.

## Review and revisit

Fresh read-only Claude reviews this contract with the other 0B exit artifacts;
REV-P00B owns the result. A false claim, contradiction, unfillable contract hole
or safety/correctness defect blocks acceptance. Revisit if true project merging,
seed-preserving independent copies or a new external identity consumer is needed.


## Phase 10C allocation-scope clarification

The maintainer approved persisted-file scope on 2026-11-05. The normative
PID-INV-002 text and its named conformance obligation now distinguish within-open
monotonicity from reloading a captured file. This includes a clean close after
undo to saved semantic content: unpersisted allocation metadata can disappear.
No serialized field or native input meaning changes. The
Phase 10C focused semantic review (`pertylizer@3363410e:plans/v2/reviews/phase-10c-save-coordinator-design-focused-review.txt`)
passes on this clarification; earlier 0B evidence is not retroactively claimed
to have tested it.
