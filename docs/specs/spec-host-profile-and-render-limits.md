# Host profile and limits

A `HostProfile` is what a plan is admitted against: the capabilities of the stream (rate, largest
block, layout) and the `RenderLimits`. `perty-engine` defines both. The project never stores
them. The default of each limit is in `crates/engine/src/profile.rs`.

## The profile

- **HOST-INV-001** — A profile does not change during a stream. Another rate, layout or limit
  needs a new preparation and a new `StreamEpoch`.
- **HOST-INV-002** — One profile admits a plan. The renderer reads capacities from the prepared
  plan, not from the profile.
- **HOST-INV-003** — `HostCapabilities` says where its values come from: `from_device`, `offline`
  or `harness`. Everything Studio plays uses `offline`, because a worker renders the blocks and
  the device callback only copies them. Only the rate comes from the device.
- **HOST-INV-004** — The quantum is a constant, not a setting. Sizes are written with `Q`, never
  with its number.
- **HOST-INV-005** — A limit exists because something reads it. A limit that nothing enforces is
  removed.
- **HOST-INV-008** — What one node can hold is declared by the node, not by the profile.
- **HOST-INV-010** — A profile is never saved in a project. A project made with one profile opens
  with another.
- **HOST-INV-011** — A budget that means a time is computed in seconds at the prepared rate.
- **HOST-INV-012** — Both carries hold `maximum_block_size + Q` frames. A callback may be smaller
  than `Q`.
- **HOST-INV-016** — A profile with values that contradict each other cannot be constructed. The
  error names the fields. The rate must lie within `accepted_sample_rates`.
- **HOST-INV-017** — A relation between two limits is checked in one place, the constructor.
- **HOST-INV-018** — Each quantity has its own newtype.

## Admission

- **HOST-INV-006** — Compilation returns a `ResourceReport`, also when it fails. For each limit it
  has the amount asked for, the amount available, and what used the most.
- **HOST-INV-007** — A plan over a limit is refused with a `CompileError` that names the field,
  both amounts and the object. Nothing is left out or clamped to make it fit.
- **HOST-INV-014** — Memory limits are compared with what the compiler counts, not with the memory
  of the process.
- **HOST-INV-015** — An advisory budget, such as `predicted_quantum_cost_ratio`, only warns.
- **HOST-INV-019** — A field that is marked lossy may drop old meter or display data, and counts
  what it drops. It never limits the project or the sound.

Studio's render jobs start from the defaults and raise some values:

| Value | Studio |
|---|---|
| `maximum_block_size` | 256 |
| `channel_layout` | `Stereo` |
| `compiled_event_share`, `session_event_share` | 1 024 each |
| `max_events_per_quantum` | 2 120 |
| `max_observation_taps` | 2 048 |
| `prepared_immutable_bytes` | 1 088 MiB: 1 GiB of samples and 64 MiB for the rest |
| `buffer_scratch_bytes` | 128 MiB |

Previews and the pattern loop also raise the room for releases to fit the voices of the
instrument, with `with_stealing_release_headroom`.

## Events

- **HOST-INV-009** — Only live input may be dropped while playing, and only when it is offered. A
  live note needs a place in the queue, a release hold and an identity. If one is missing, the
  note is dropped and counted by what was missing. When only a voice is missing and the instrument allows
  stealing, it takes one. A release always has the place that its note reserved. Events for a note that has
  ended are counted separately and do nothing.
- **HOST-INV-013** — A live event may lie at most `forward_event_horizon` ahead, which is at least
  one block and one quantum. Its provenance says how its time was made: `Arrival` when nobody
  measured it, `Hardware` when a device did, `Simulated` in tests.
- **HOST-INV-021** — The events of a quantum are divided in four shares: compiled timeline, live
  input, session, and releases. No share borrows from another. They are checked before playback,
  so the renderer never moves or drops an event for lack of room. If a share is exceeded all the
  same, the stream falls silent and must be prepared again.
- **HOST-INV-022** — A seek is handed over in a single slot. An offer to an occupied slot is
  refused. The slot returns everything that was replaced, so the audio thread frees nothing. The
  restored values are one per writable parameter, and this number is checked at admission.

The queue for live input holds `performance_ingress_capacity` entries. It is the only store that
may drop input.

## Meters and scopes

- **HOST-INV-023** — A subscription reads a tap that the plan already has. It belongs to the host,
  has a limited size and never blocks or changes the sound. A slow reader loses the oldest frames
  and is told how many. When the plan changes, frames of two plans are never mixed. A failed
  subscription never refuses an edit. `ObservationSubscriptions` serves one thread;
  `TelemetryTransport` carries frames to another.
