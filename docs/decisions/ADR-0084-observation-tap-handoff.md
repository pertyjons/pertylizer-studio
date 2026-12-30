# ADR-0084: Observation tap handoff

| Field | Value |
|---|---|
| ID | ADR-0084 |
| Status | Accepted |
| Phase | 9 |
| Created | 2026-10-18 |
| Last reviewed | 2026-10-18 |
| Related | ADR-0027, ADR-0082 |
| Supersedes | — |
| Superseded by | — |

## Decision

A plan change during playback moves the taps with the sound, at the same quantum boundary.
There are two kinds of reader.

**Readers on the callback's own store** (the mixer meters) end. The host makes new
subscriptions for the new plan before the change and installs them after it.
`ObservationSubscriptions::follow_plan` counts the unread frames as dropped.

**Readers on another thread** (Analyze) keep their handles. The host prepares a map from the
old taps to the new ones off the audio thread and stages it. The host matches taps by authored
identity, since tap indices and node numbers belong to one plan. Two taps must not map to one.
A tap that is gone, or that has another channel layout, ends. A new processing rate is only
labelled. The map names its transport, both plans and the generation, and is refused if any of
them differs. An ended handle never comes back.

Every read names its plan, and a remote read its generation too, so frames of two plans are
never mixed. Unread old
frames count as dropped.

Observation never decides about sound. If no map could be prepared, the remote readers end,
their last frames stay readable under the old plan, and the edit goes on. A refused sound edit
leaves every reader alone. A failed or interrupted fade ends them.

During the fade the taps report the new plan before the fade gain. The old plan is no longer
observed. The change allocates and frees nothing on the callback: the used map waits until the
host takes it back.
