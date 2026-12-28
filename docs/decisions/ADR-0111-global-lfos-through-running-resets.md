# ADR-0111: Global LFOs run on through running resets

| Field | Value |
|---|---|
| ID | ADR-0111 |
| Status | Accepted |
| Phase | 10D |
| Created | 2026-12-27 |
| Last reviewed | 2026-12-27 |
| Related | ADR-0009, ADR-0082, ADR-0083 |
| Supersedes | — (amends ADR-0009 and ADR-0082 for global LFO state only) |
| Superseded by | — |

## Durable boundary

ADR-0009 and ADR-0082 let no state cross a running reset. Studio applies most
edits during playback with that reset. A free-running Mod Grid LFO therefore
started over at every edit, so muting one track could change the level of
another by several decibels. The render contract already says that a global Mod
Grid LFO keeps its clock.

## Decision

1. A running compiled reset may carry the state of global LFOs from the playing
   plan to its successor. No voice, envelope, oscillator, effect or script state
   is carried, and no other modulator.
2. The caller names each pair of LFOs, since node ids are local to one plan. For
   arrangement playback the identity is the Mod Grid node and the track it runs on.
   The engine checks that both nodes are global LFOs.
3. State is carried only when waveform, seed and tempo sync are unchanged. A new
   rate, depth, polarity or phase offset applies from the carried phase.
   Any other LFO starts fresh.
4. Pairs are checked, charged to the replacement's metadata allowance and stored off
   the audio thread. The audio thread copies the
   states when it installs the successor. During the fade each owner advances its own copy.

## Alternatives

- **Set the phase from the song position.** A changed or modulated rate gives a
  phase that depends on its history, and random shapes have no such formula.
- **Use the state migration of stopped sessions.** It refuses plans with modulation.
- **Avoid the reset for mixer edits.** Other edits would still restart the LFOs.

## Consequences

- An LFO with unchanged settings and inputs gives the same signal in both plans, so
  the fade does not disturb it. A changed setting is heard from the fade onwards.
- Other free-running modulators, such as random gates, still restart at an edit.
- Pattern previews and the mixed owner do not name any pairs and reset as before.
- An LFO listed for the same track twice has one identity. Its second copy starts fresh.

The [host specification](../specs/spec-host-io-lifecycle.md#experimental-running-compiled-reset)
holds the current rule.
