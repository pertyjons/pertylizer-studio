# ADR-0118: No copying between projects and no package export

| Field | Value |
|---|---|
| ID | ADR-0118 |
| Status | Accepted |
| Phase | 9 |
| Created | 2026-12-30 |
| Last reviewed | 2026-12-30 |
| Related | ADR-0014, ADR-0015, ADR-0017 |
| Supersedes | — |
| Superseded by | — |

## Durable boundary

The project crate could copy any part of a project into another one, fork an instrument, make an
independent duplicate of a whole project and import presets and templates. Studio used none of
it. It could export a preset or template, but nothing could open the file. The maintainer decided
on 2026-12-30 to remove the copying and to hide the export, and later the same day to remove the
export too.

## Decision

1. There is no copy, fork or import of parts of a project. The operation that forked an
   instrument is gone.
2. There is no preset or template file. The package format and the code that wrote and read it
   are gone. A package that an earlier build exported can no longer be read.
3. Identities are unchanged: they are unique in one project, and equal numbers in two projects
   mean nothing.
4. Whoever adds copying later gives everything that is copied new identities, and starts with a
   new record.

## Alternatives

- **Finish the import.** It would need its own design in Studio, and nobody has asked for it yet.
- **Keep the copying code until then.** It took part in every change of the project format.

## Consequences

- An instrument moves between projects only by hand.
- Save As and Export Copy are unchanged. They copy the file, not its parts.

## Review

The maintainer made the decision. No separate semantic review of the record was asked for.
