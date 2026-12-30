# ADR-0115: Removal of unused engine hosts, recorders and voice continuation

| Field | Value |
|---|---|
| ID | ADR-0115 |
| Status | Accepted |
| Phase | 9 |
| Created | 2026-12-30 |
| Last reviewed | 2026-12-30 |
| Related | ADR-0009, ADR-0024, ADR-0032, ADR-0046, ADR-0047, ADR-0048, ADR-0050, ADR-0061, ADR-0063, ADR-0064, ADR-0082, ADR-0114 |
| Supersedes | Records 0055, 0062, 0065–0074, 0083, 0085, 0087 and 0091 |
| Superseded by | — |

## Durable boundary

The engine contained several owners that Studio never used: a simulated output and input host,
a recorder for notes and audio, a sample-exact loop owner, a live host that swapped plans, a
count-in pulse, and a way to keep notes sounding through an edit. Only engine tests and
fixtures ran them. The maintainer decided on 2026-12-30 to remove them with their records,
tests and documentation.

## Decision

1. The owners above are removed. So are the feature `simulated-ingress`, the global state
   migration, the replacement of a stopped plan and the profile's recording limits, which
   only they used.
2. A structural edit while a song plays always uses the running reset of ADR-0082: a new owner, a fade
   of one quantum, and an end to every note of the old plan. Global LFOs run on (ADR-0111).
3. An edit while playback is stopped builds a new session.
4. The transport has no loop. Studio loops a pattern with `PatternLoopPlayback` in
   `perty-render`, and that owner records the played keys too.
5. The records under Supersedes are deleted. They are in the git history before this change,
   and their numbers are not used again. The index keeps no rows for them.

## Alternatives

- **Connect voice continuation to Studio.** It would remove the short break in held notes when
  the song is edited. It needed about 15,000 lines of proofs and tests, and it applied only to
  edits that left every voice program unchanged.
- **Keep the owners for later.** Every engine change had to keep them working, and the full
  gate built and ran them.

## Consequences

- A held note ends when a playing song gets a structural edit. That was already so in Studio.
- A MIDI keyboard, audio recording or a sample-exact loop in the transport starts with a new
  record and with a user who needs it.
- The old code can be read in the git history. It is not kept working.

## Review

The maintainer made the decision. No separate semantic review of the record was asked for.
