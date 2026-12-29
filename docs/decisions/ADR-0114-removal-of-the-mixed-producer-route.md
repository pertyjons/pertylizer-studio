# ADR-0114: Removal of the mixed-producer route

| Field | Value |
|---|---|
| ID | ADR-0114 |
| Status | Accepted |
| Phase | 9 |
| Created | 2026-12-29 |
| Last reviewed | 2026-12-29 |
| Related | ADR-0022, ADR-0046, ADR-0048, ADR-0050, ADR-0051, ADR-0054, ADR-0072 |
| Supersedes | Records 0075, 0076, 0078, 0079, 0081, 0088, 0090 and 0092–0100 |
| Superseded by | — |

## Durable boundary

The engine had a second route that let one stream play compiled notes and live notes
together. It stood behind the features `mixed-transfer-rehearsal` and
`mixed-source-rehearsal`, which no default build enabled. The application that used it is
not in this repository. Studio plays live keys over a loop with two streams instead: one
compiled and one live.

The maintainer decided on 2026-12-29 to remove the route with its records, tests and
documentation.

## Decision

1. The mixed owner is removed, with its bridge, software input, resets, continuation and
   MIDI CC lane. So are both features and the parameter and Delay-clear programs, which
   only that owner could run.
2. The records under Supersedes are deleted. They are in the git history before this
   change, and their numbers are not used again. The index keeps no rows for them.
3. One stream has compiled notes or live notes, never both.
   `PerformanceIngress::prepare` refuses a live store beside a compiled producer with
   `IngressPrepareError::MixedProducerPlan`.
4. No production code takes timestamped live input before ADR-0022 is accepted. Record
   0076 also said this. It still follows from ADR-0022 constraint 2 and ADR-0032 clause 19.
5. The internal event share stays in the host profile, but no plan can request any of it.

## Alternatives

- **Keep the route behind its features.** It was about 100,000 lines with its tests, every
  full gate built and ran it, and engine changes had to keep it working.
- **Keep the records and remove only the code.** The records describe types and tests that no
  longer exist.

## Consequences

- A later need for one stream with both kinds of notes starts with a new record. It has to
  settle who owns a gate that both reach (ADR-0051 clause 6) and who redeems the live
  holds at an activation (ADR-0050 clause 8).
- The old code can be read in the git history. It is not kept working.

## Review

The maintainer made the decision. No separate semantic review was asked for.
