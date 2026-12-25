# ADR-0107: Instrument velocity sensitivity for filter cutoff

| Field | Value |
|---|---|
| ID | ADR-0107 |
| Status | Accepted |
| Phase | 10D/11/12 |
| Created | 2026-12-10 |
| Last reviewed | 2026-12-10 |
| Related | ADR-0059, ADR-0104 |
| Supersedes | — |
| Superseded by | — |

The maintainer selected a four-octave cutoff range for the existing native
instrument filter sensitivity. A soft note darkens a voice without changing
the authored full-velocity timbre. ADR-0059's amplitude composition and its
account of V1 playback continue to apply. V1 stores filter sensitivity but
does not use it in DSP. Native rendering of a converted nonzero setting can
therefore sound different.

At note-on, the native multimode filter applies the instrument sensitivity to
its own voice's note velocity. Multiply cutoff by 2^(−4 × sensitivity ×
(1 − velocity)) before the effective-cutoff clamp. At sensitivity zero or
velocity one, the factor is exactly one. A half-velocity note at full
sensitivity must match a render at one quarter of the base cutoff with
sensitivity zero. A second voice must retain its own cutoff.
