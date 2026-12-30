# ADR-0009: Plan-swap crossfade and latency

| Field | Value |
|---|---|
| ID | ADR-0009 |
| Status | Accepted |
| Phase | 9 |
| Created | 2026-09-21 |
| Last reviewed | 2026-09-21 |
| Related | ADR-0050, ADR-0064, ADR-0082, ADR-0115 |
| Supersedes | — |
| Superseded by | [ADR-0082](ADR-0082-running-compiled-plan-reset.md) states the consumer that uses it; [ADR-0111](ADR-0111-global-lfos-through-running-resets.md) amends it for global LFO state only |

## Decision

The user chose a reset with a short crossfade for an edit while a song plays.

1. The new plan gets a renderer, an epoch and an identity table of its own. No note, voice or
   effect state moves to it.
2. For exactly `Q` output frames both plans sound, mixed as `old * (1 - t) + new * t` with
   `t = (frame + 1) / Q`. The fade adds no latency.
3. There is one active owner and at most one more, which waits, fades or is retired. A second
   edit waits until that place is free.
4. The old owner is freed off the audio thread after the fade. A failure silences the whole
   callback and keeps both owners for that cleanup.

The first consumer was a simulated live host, which ADR-0115 removed. ADR-0082 applies the
same rules to a running compiled session.
