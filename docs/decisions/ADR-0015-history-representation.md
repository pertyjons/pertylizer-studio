# ADR-0015: History representation

| Field | Value |
|---|---|
| ID | ADR-0015 |
| Status | Accepted |
| Phase | 10C |
| Created | 2026-11-05 |
| Last reviewed | 2026-12-29 |
| Related | EVD-0029, APP |
| Supersedes | — |
| Superseded by | — |

## Durable boundary

History determines which immutable document and asset owners must survive undo, save/recovery,
compilation and runtime jobs. Retain whole-transaction undo/redo, fresh restoration revisions and
non-decreasing entity and Script-name floors. This decision selects an in-memory representation and
admission policy, not a serialized history format, product memory default, remote-author policy or
GC. No persisted or protocol contract changes.

## Options

1. Typed inverses per operation could reduce scalar-edit retention, but need
   qualified inverses for the complete creation/deletion/reference vocabulary.
2. Before/after domain fragments could retain only changed records and their
   reference closure, but need restoration rules across all roots and floors.
3. Persistent document structures could share unchanged editable substructure;
   the current model does not provide general persistent collection sharing.
4. Bounded complete-document snapshots share immutable assets and preserve the
   existing qualified restoration path, accepting duplication of unchanged
   authored records and their encoding.

Only option 4 is implemented and measured. No memory or speed superiority over unbuilt alternatives
is claimed.

## Decision

Select option 4. Each entry holds the complete document before and after its
transaction. Three limits apply:

- `history_units` is the number of retained transactions.
- `history_bytes` is the estimated memory of all retained entries, undo and redo.
- `restoration_bytes` is the estimated memory of the current project, also after
  undo or redo.

The estimate for one snapshot is eight times its encoded document plus the size of
its audio. Every entry counts both of its snapshots, also when they share audio.
The estimate is not a measurement, and it does not promise what the process uses.

A new edit counts the applied entries and itself. The redo entries disappear only
after the edit is published. A refusal changes neither the document, the identity
floors, the position nor redo. A full history still permits undo, redo and a new
edit after undo. At the tip, a full history refuses new edits; it removes nothing
by itself. A host may trim, as Studio does.

The limits on encoded documents, preparations and admitted assets are independent
of these. Captures for saving, recovery, compilation and jobs belong to their
hosts, which limit them by number. They share memory with the project, so their
bytes have no limit. A save is never refused because of a memory estimate.

No automatic asset collection is implied. An asset that the current project, the
history, a save or a job still holds must not be released.

## Amendment 2026-12-29

The first version computed the memory of every snapshot from the layout and
capacity of each value, in code for every document type, and gave save captures,
receipts and asset reports byte limits of their own. The computation needed
upkeep for each new field and did not protect the user from anything the simple
estimate misses. The estimate replaces it. The number of undo steps in a very
large project can differ slightly.

## Evidence

`crates/project/src/authoring/operations/history/tests/grants.rs` covers the exact
limit and one byte less for new edits, for an edit after undo, and for undo and
redo. EVD-0029 (`pertylizer@3363410e:plans/v2/evidence/phase-10c/EVD-0029-history-retention.md`)
measured the cost of full snapshots: with 2048 notes and 32 edits without audio,
each edit added 610,024 B to an open project of 618,728 B.

## Consequences and revisit condition

A small edit keeps a full document and its encoding. Audio that all entries share
exists once but is counted in every snapshot: 32 entries that reach 8 MiB of audio
count at least 512 MiB. A host must choose its limits with that in mind.

Revisit when representative projects cannot keep a useful number of undo steps, or
when the preparation of an edit becomes too slow.
