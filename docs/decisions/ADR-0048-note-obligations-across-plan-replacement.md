# ADR-0048: Note obligations across plan replacement

| Field | Value |
|---|---|
| ID | ADR-0048 |
| Status | Accepted |
| Phase | 9 |
| Created | 2026-10-20 |
| Last reviewed | 2026-10-21 |
| Related | ADR-0009, ADR-0047, ADR-0050, ADR-0051, ADR-0064, ADR-0081, ADR-0082, ADR-0090, ADR-0091, ADR-0099 |
| Amends | Resolves ADR-0047 clause 8's open plan-replacement obligation for the implemented isolated and bound mixed owners |
| Supersedes | — |
| Superseded by | — |

## Question and readiness

ADR-0047 refuses rebuilding a note identity table while its obligations remain
outstanding. Phase 9 nevertheless needs plan changes with sounding notes. The
implemented continuation and reset consumers now supply an answer without a
table rebuild inside an active owner. This record makes that answer explicit;
it introduces no new runtime operation, identity representation, persisted field
or protocol and adds no unsafe code. Independent semantic review and a focused
reread checked it against the actual consumers; the final stopped/running wording
repair received the reader's explicitly permitted author self-audit.

## Decision

An active owner never rebuilds or replaces its identity table while either
producer range has an outstanding obligation. A plan is not the identity table.
Every supported replacement takes one of these paths:

1. A compatible continuation retains the actual table, minters, generations,
   ledger, registry, release holds and source authorities. Its complete proof
   rebinds every prospective plan-local note/parameter target before mutation.
   Neither logical reindexing nor physical storage relocation mints a new note
   identity. Original handles continue to discharge their original obligations.
2. A reset creates a separate successor owner with its own table. The outgoing
   owner keeps its table and obligations through its declared ending/fade.
   Live and mixed resets use the protected Stop/Reset release group and a
   discarded quantum, leaving their minters, registry and holds empty before
   successful collection. ADR-0064's stopped isolated readmission returns the
   whole stopped owner, whose compiled notes retire with its own minter and
   registry. ADR-0082's running isolated reset instead terminally fences the
   outgoing owner at the fade end, then retires its minter and registry together
   cold. Neither isolated path needs a fake Stop or discarded release quantum:
   no external key or release entitlement survives either owner. No old table
   is promoted into the successor. Mixed source key-ups retain the explicit
   reset-tombstone outcome and cannot release a successor occurrence. Raw
   recording and source custody keep their separate original lifetimes.
3. If neither proof nor admitted reset is available, the operation refuses.
   Byte, record, binding, allocation or custody failure does not authorize an
   implicit reset. Rejected edits keep the preceding owner and metadata.

A terminal fault, missing return or unproved quiescence is not a successful
reset. Its diagnostic and retained custody must not be relabelled as redeemed
obligations or a confirmed successor. The existing fault/retirement contracts
continue to govern those cases.

The isolated compiled consumers follow ADR-0064/0082/0083/0087/0091. The bound
mixed consumer follows ADR-0081/0090/0099. Compiled transport inside that mixed
owner affects only compiled-owned notes and restoration rows; it never copies
a working identity table over the live range. Shared playable targets remain
refused under the accepted partition law. This explicitly settles ADR-0048's
plan-replacement question for those consumers and the associated P06-R002
route-or-refuse obligation. ADR-0047's refusal of an in-place table rebuild with
outstanding obligations is retained, rather than implemented as an alternative
migration mechanism. Rebuilding an empty table remains the existing checked
operation and issues a distinct table identity.

There is no supported in-place migration of outstanding obligations to another
identity table to complete later in Phase 9. A future consumer requiring it must define and independently
verify a new obligation-preserving transition before exposing that operation.
This does not relax ADR-0075's deferred complete production qualification,
ADR-0054's representative partition selection or P03-R004's lifetime validation.

## Falsifiers and current evidence

Acceptance fails if a plan transition replaces an active table with outstanding
holds; a continuation reconstructs its issuer, generations or source authority; rejects a promised
release merely because its plan changed; allows an old handle to release a new
occurrence; loses an owning return; mutates before complete validation; or frees
the outgoing owner on the callback. Optional detail does not block acceptance.

The structural transfer controls in
[structural_tests.rs](../../crates/engine/src/stream/mixed/transfer/continuation/tests/structural_tests.rs)
assert the actual renderer table and epoch remain identical across relocation,
compare held/future-note audio and counters with a reference, and release using
the original handles. Bridge controls add two-source sustain and loops.
The structural delivery (`pertylizer@3363410e:plans/v2/reviews/phase-9-structural-mixed-continuation.md`)
records dropped-packet recovery, inverse-map refusal and callback allocator
controls. The mixed application delivery (`pertylizer@3363410e:plans/v2/reviews/phase-9-six-point-software-completion.md#delivered-software-mixed-application`)
and actual application tests exercise resets, source tombstones, transport
intent and cold retirement. The accepted ADR-0082 consumer covers the terminally
fenced outgoing compiled fade and cold joint retirement. These are software ownership controls, not hardware or
production qualification.

The mixed reset control
`running_mixed_reset_matches_ordinary_twins_across_fade_and_onset_edges` in
[running_tests.rs](../../crates/engine/src/stream/mixed/reset/transfer_tests/running_tests.rs)
compares both ordinary owners through the fade and checks retirement. Its
boundary-refusal twin requires unchanged old sound and transport. These tests
passed in the final mixed engine library run at the structural delivery.

## Consequence

Plan replacement has a stated, implemented note-obligation outcome. Preserving
the same table or ending a separate outgoing owner resolves the question;
in-place rebuilding with outstanding obligations is refused. Independent Claude
semantic review found no remaining real note obligation unhandled. Its findings
corrected the distinct live/mixed, stopped-isolated and running-isolated endings;
the focused reread confirmed the mechanism and permitted author self-audit of
the final stopped/running split. Current specifications carry that coherent
rule. Full Phase 9 exit remains open.
