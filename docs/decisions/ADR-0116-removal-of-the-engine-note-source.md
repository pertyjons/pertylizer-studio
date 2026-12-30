# ADR-0116: Removal of the engine's Note source; four event shares

| Field | Value |
|---|---|
| ID | ADR-0116 |
| Status | Accepted |
| Phase | 9 |
| Created | 2026-12-30 |
| Last reviewed | 2026-12-30 |
| Related | ADR-0008, ADR-0032, ADR-0046, ADR-0050, ADR-0115 |
| Supersedes | Records 0054 and 0060 |
| Superseded by | — |

## Durable boundary

The engine could run a YAMS Note script itself, through an exclusive stream over a finite list
of notes. Studio never used it: `perty-project` expands Note Grids, with their scripts, into
ordinary notes before playback. Two of the six event shares existed for producers that were
never connected. The maintainer decided on 2026-12-30 to remove them.

## Decision

1. The engine has no Note script node, no authored note stream and no `Authored` time source.
   Note scripts in Note Grids are unchanged.
2. `max_events_per_quantum` is divided into four shares: compiled, live, session and release.
   The authored-runtime and renderer-internal shares are gone. The other rules of ADR-0046
   stay.
3. The default numbers in the host-profile specification are the chosen values, also for live
   keys. They are not provisional and no measurement has to come first. They are changed when a
   real project or real playing needs more.
4. Records 0054 and 0060 are deleted. They are in the git history before this change, and
   their numbers are not used again.

## Alternatives

- **Keep the source for live Note scripts.** It accepted only a finite list of notes known
  before playback, so it could not have played live keys.
- **Keep the empty shares.** They reserved 64 of 360 events for nothing.

## Consequences

- A script that has to answer live keys in the engine starts with a new record.
- A live event that does not fit is still refused and reported. Nothing is dropped silently.

## Review

The maintainer made the decision. No separate semantic review of the record was asked for.
