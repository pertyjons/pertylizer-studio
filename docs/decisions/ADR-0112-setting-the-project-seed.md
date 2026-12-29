# ADR-0112: The project seed is set by an ordinary edit

| Field | Value |
|---|---|
| ID | ADR-0112 |
| Status | Accepted |
| Phase | 10D |
| Created | 2026-12-28 |
| Last reviewed | 2026-12-29 |
| Related | ADR-0111 |
| Supersedes | — |
| Superseded by | — |

## Durable boundary

Note probability, Note Grids and Scripts draw from the project seed. The saved format
holds it as an optional field and does not change. New projects have none, and neither
have many older ones.

## Decision

1. A project without a seed plays as if its seed were 1, the same in every run. Nothing is
   refused for a missing seed. Identities of notes and nodes already make draws
   differ, so projects do not need different seeds.
2. `SetProjectSeed` sets the seed as one undoable operation. No operation takes a seed
   away. Undo of the edit that set the first one does. Studio does not set it by itself.
3. A running pattern loop takes a new seed as a change of notes. When its instrument or
   the master effects hold a Script, the loop needs a new program instead, because
   the seed is compiled into it.
4. An MCP client needs the grants for notes, grids and instruments to set the seed, since
   all three can sound different afterwards.

## Alternatives

- **Require a seed and let Studio set it with the first use.** This was the rule until
  2026-12-29. It refused three bundled projects, and every edit that could be a first use
  had to remember the seed.
- **Write a seed into every project.** Opening an older project would change it.
- **Draw a random seed.** Two runs of the same edits would give different documents.

## Consequences

- The default is part of how a project without a seed sounds, so its value must not change.
- Changing the seed of a project changes every draw in it. Studio has no control for that yet.
