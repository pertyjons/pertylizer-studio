# ADR-0117: One take in memory, applied as an ordinary edit

| Field | Value |
|---|---|
| ID | ADR-0117 |
| Status | Accepted |
| Phase | 9 |
| Created | 2026-12-30 |
| Last reviewed | 2026-12-30 |
| Related | ADR-0022, ADR-0032, ADR-0036, ADR-0115 |
| Supersedes | Records 0024 and 0103 |
| Superseded by | — |

## Durable boundary

The code could record audio, notes over the song, and both together. Studio only ever recorded
keys over a pattern loop. All of it went through a ledger of attempts, receipts and
acknowledgements, made for callers that can lose an answer. Studio has one caller in the same
process. The maintainer decided on 2026-12-30 to remove audio recording and mixed takes, and to
make recording as simple as Studio needs.

## Decision

1. Studio records keys over a pattern loop. There is no audio recording, no mixed take, no
   take over the song and no operation that inserts a recorded sampler.
2. The recorder in Studio keeps one take in memory. While it does, the document refuses to
   close or to open another project.
3. A take is first recorded, then reviewed, then applied or discarded. Nothing in the project
   changes before it is applied.
4. Applying joins the chosen passes into notes and adds them with one ordinary edit on the
   present revision. It is one undo step. If the edit is refused, the take is kept.
5. The present project may be newer than the one the take was recorded on. The panel says so,
   and also says when the tempo has changed. No acknowledgement is asked for.
6. One number bounds a take: how many note segments it may hold. Capture reserves room for them.
7. A sample whose stored origin is `Recorded` still opens. The project format is unchanged.
8. Records 0024 and 0103 are deleted. They are in the git history before this change, and their
   numbers are not used again. The rules for capture and note length that still hold are in the
   [recording specification](../specs/spec-recording-takes-and-commit.md).

## Alternatives

- **Keep the ledger for a future external caller.** Such a caller needs its own protocol in any
  case, and none is planned.
- **Keep audio recording unused.** It was the larger part of the code and could not be reached.

## Consequences

- Audio recording starts with a new record.
- A take is lost if the program crashes, as before.

## Review

The maintainer made the decision. No separate semantic review of the record was asked for.
