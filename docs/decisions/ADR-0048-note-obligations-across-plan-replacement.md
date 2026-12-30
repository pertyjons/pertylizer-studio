# ADR-0048: Note obligations across plan replacement

| Field | Value |
|---|---|
| ID | ADR-0048 |
| Status | Accepted |
| Phase | 9 |
| Created | 2026-10-20 |
| Last reviewed | 2026-10-21 |
| Related | ADR-0009, ADR-0047, ADR-0050, ADR-0051, ADR-0064, ADR-0082, ADR-0114, ADR-0115 |
| Amends | Resolves ADR-0047 clause 8's open plan-replacement obligation for an edit while a song plays |
| Supersedes | — |
| Superseded by | — |

## Question

ADR-0047 refuses to rebuild a note identity table while a note of it still sounds. A song can
be edited while it plays. What happens to its notes?

## Decision

1. An active owner never rebuilds or replaces its identity table while a note depends on it.
2. An edit makes a new owner with a table of its own. The old owner keeps its table and its notes
   through the fade of ADR-0082 and then ends with them. No old identity names anything in
   the new table.
3. An edit that cannot get a new owner is refused, and the old one plays on.
4. A fault or a missing return is not a successful edit and is reported as what it is.

Keeping notes alive across an edit was a second path here. ADR-0115 removed it.

## Falsifiers

A table replaced while a note depends on it; an old identity that releases a new note; an old
owner freed in the callback; a refused edit that changes the sound.
