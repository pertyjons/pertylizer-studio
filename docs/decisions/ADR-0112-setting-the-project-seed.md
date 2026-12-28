# ADR-0112: The project seed is set by an ordinary edit

| Field | Value |
|---|---|
| ID | ADR-0112 |
| Status | Accepted |
| Phase | 10D |
| Created | 2026-12-28 |
| Last reviewed | 2026-12-28 |
| Related | ADR-0111 |
| Supersedes | — |
| Superseded by | — |

## Durable boundary

Note probability, Note Grids and Scripts need the project seed and are refused
without one. New projects have none, and no operation could set it. A project made
in Studio could therefore not use them. The saved format already holds the seed as an
optional field and does not change.

## Decision

1. `SetProjectSeed` sets the seed as one undoable operation. No operation takes a seed
   away. Undo of the edit that set the first one does.
2. Studio sets the seed 1 in the same edit that binds a Note Grid, adds a Script or gives a
   note a probability, if the project has none. It never replaces a seed that exists. Identities of notes and nodes already make draws
   differ, so projects do not need different seeds.
3. A running pattern loop takes a new seed as a change of notes. When its instrument or
   the master effects hold a Script, the loop needs a new program instead, because
   the seed is compiled into it.
4. An MCP client needs the grants for notes, grids and instruments to set the seed, since
   all three can sound different afterwards.

## Alternatives

- **Give every new project a seed.** Existing projects without one would still need the
  operation.
- **Fall back to a fixed seed when none is set.** The result would depend on a value that
  the document does not show.
- **Draw a random seed.** Two runs of the same edits would give different documents.

## Consequences

- Undo of the first probability or Note Grid binding also takes the seed back.
- Changing the seed of a project changes every draw in it. Studio has no control for that yet.
