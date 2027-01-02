# Sound engine

What `perty-engine` promises: the compiler, the plan and the renderer. How a project becomes a
plan belongs to `perty-render`. Devices belong to [Host I/O](spec-host-io-lifecycle.md). Words
are explained in the [glossary](../architecture/glossary.md). `Q` is the quantum, 64 frames.

## The plan and the render loop

- **SOUND-INV-001 — Prepare first.** Validation, scheduling, admission, buffer assignment and
  prepared data are done before rendering, off the audio thread.
- **SOUND-INV-002 — Real-time loop.** Rendering does not allocate, lock, log, do I/O or look
  anything up by name.
- **SOUND-INV-003 — Immutable plan.** A compiled plan does not change. Each renderer has its own
  node and stream state.
- **SOUND-INV-004 — Admission.** A plan that exceeds its `HostProfile` or `RenderLimits` is
  refused before rendering, with a report that names the limit. Rendering never leaves out a
  part to make the plan fit.
- **SOUND-INV-005 — Quanta.** A host block is rendered in quanta of `Q` frames. The output does
  not depend on how the host divides its blocks.
- **SOUND-INV-006 — Event time.** An event carries its stream epoch and absolute `SampleTime`.
  The position inside a quantum is derived, never stored. An event of another epoch is
  discarded.
- **SOUND-INV-007 — Graph validation.** Compilation refuses unknown nodes and ports, wrong
  directions and domains, circles without a delayed cable (SOUND-INV-036), unresolved layouts, and
  more than one cable into a port that does not declare fan-in. The error names the place. A
  project may have several cables into any input: lowering puts a sum before it, which is stereo
  when one of the cables is.
- **SOUND-INV-008 — Deterministic.** The schedule and the order of sums follow stable
  identities, not the order of declaration.
- **SOUND-INV-009 — Channel storage.** A signal is one arena region of interleaved frames:
  sample `(f, ch)` is at `f * c + ch`. Only `Mono` and `Stereo` exist, and channel 0 of stereo
  is left. An instrument with oversampling factor `F` has `F * Q` frames per region.
- **SOUND-INV-010 — Buffer reuse.** Two values that are alive at the same time never share
  storage. A tap extends the life of what it reads. A node works in place only if it declares
  that this is safe, nothing later reads the input, and both layouts are the same. Rendering
  without reuse gives the same bits.
- **SOUND-INV-011 — Silence.** An unpatched input reads silence, not old data.
- **SOUND-INV-012 — Closed render entry.** Admission resolves the kernel, state, ports and
  controls of each node. A new node kind adds no control flow to the renderer.
- **SOUND-INV-013 — Own DSP.** Every kernel lives in this crate. The crate reaches only
  `perty-core`, `perty-script`, `libm`, `thiserror` and `serde`, which `perty-core` needs. The test
  `crate_boundary` checks what is reached.
- **SOUND-INV-014 — Layout conversion.** Mono to stereo is inserted by the compiler as a
  scheduled step. Stereo to mono is an error unless the graph has a `StereoToMono` node.
- **SOUND-INV-015 — Test every layout.** A node kind is tested at each channel count that its
  ports admit.

## Events and notes

- **SOUND-INV-016 — When an event takes effect.** A note, gate or trigger takes effect at its own
  sample. A quantum-rate control takes effect at the next quantum boundary. The declaration of
  the control decides which, not the kind of event. A late event moves forward to the first
  frame that is not yet rendered. Its stamp is not rewritten, and nothing else moves an event.
- **SOUND-INV-017 — Note identity.** A note-on names a node and an occurrence. A release and an
  expression name the occurrence only. A generation is never used again; an index that has used
  all of them is retired and counted. An identity that names no live note, or comes from another
  table, is dropped and counted, and never reaches another note. An identity is not persisted. A
  running reset gives the new plan its own table, and the notes of the old plan end with the
  fade.
- **SOUND-INV-018 — Seek.** A seek is one activation value, built off the audio thread and
  adopted whole.
  - It takes effect at the first quantum boundary at or after the requested time. All its events
    move by the same amount.
  - An offer can be refused, for example when it is out of date or when another waits. A refusal
    changes nothing. An accepted activation cannot fail. What it replaces is returned and freed
    off the audio thread.
  - Sounding notes of the old schedule end at the boundary. A note that spans the destination is
    not started again, but its release still lowers its gate.
  - Every addressable parameter is restored: to the last value written before the destination,
    or to its prepared value. A gate held by an open note is restored as zero. The restored
    values apply before the new events of the same sample.
  - A stream with live input cannot seek this way. The transport has no loop; Studio's pattern
    loop is `PatternLoopPlayback` in `perty-render`, and it does start spanning notes again.
- **SOUND-INV-019 — Tempo.** The tempo map converts ticks to a `PlanPosition` with the four
  arithmetic operations and rounds once. A step lasts `beats * 60 / bpm`. A ramp interpolates the
  length of the beat, not the tempo number:
  `seconds(beta) = beta * 60 / b0 + (p1 - p0) * beta * beta / (2 * B)` with `p = 60 / b`. It
  reaches the next tempo exactly at the next change.
- **SOUND-INV-020 — Order at one sample.** Session and transport events come first, then the
  compiled timeline, then live input. A live parameter write in a compiled session comes after
  the timeline, so a performer's value wins over automation. The events of one producer keep
  their order.
- **SOUND-INV-021 — Pitch and velocity.**
  - A note-on carries a key in `0..=127`, a velocity in `[0, 1]` and the lane of its track.
    Invalid values are refused. They apply before the gate of the same note.
  - The prepared tuning of the scope turns the key into a frequency. It has a usable frequency
    for every key. A scope with a pitch destination must state its tuning.
  - A note reaches every pitch, velocity and trigger destination in the island of nodes that its
    node is connected to. An island with two playable nodes, or with no velocity destination, is
    refused.
  - A bend is an offset in cents on one occurrence, on top of the modulation.
  - Glide is a one-pole curve in log frequency. The first pitch after a reset is taken at once.
  - Velocity `v` with sensitivity `s` scales the envelope, and also the voice output, by
    `1 - s * (1 - v)`. Both apply, so the level can be `v * v`. A multimode filter multiplies its
    cutoff by `2^(-4 * s * (1 - v))`.
  - An envelope segment has an exact number of frames. A curve `c` in `[-1, 1]` turns the
    progress `t` into `t^(1 + 4c)` for `c > 0` and `1 - (1 - t)^(1 + 4|c|)` for `c < 0`.

## Parameters and modulation

- **SOUND-INV-022 — Taps.** A tap is declared by a node kind and is in the plan whether anyone
  reads it or not. It never changes the sound. If a plan is refused with monitors on the Mod
  Grids, it is lowered once more without them.
- **SOUND-INV-023 — One slot per parameter.** The slot composes the value in this order: the
  stored base; automation, which replaces it; a controller, which replaces that; the sum of the
  modulation in the units of the parameter's law; the clamp. The kernel reads one resolved value. When several automation lanes write one target at one sample, the last in
  document order wins: project, then tracks, then placements. Note sources (velocity, key,
  pressure, release velocity, gate) belong to the voice of the occurrence and change at quantum
  boundaries. For the settings with a `moved_range` in the parameter table, which their kernel
  reads from the prepared record, a moved parameter gives one voice a record of its own for the quantum, made
  from one value of each slot. At rest it reads the shared record. A lane from bottom to top is the
  range and the scale of the setting in that table. A source of full depth moves a frequency by 48
  semitones, a level by 24 dB, so that silence stays silent, and other settings by the whole
  range, or from the centre to a side where the range has both. Such a setting has a slot
  only in a plan where an edge, a script or the schedule names it. While its knob is dragged, the
  value of the knob replaces automation too, until the project has it or the drag is cancelled.
  A setting in a list has a slot for each entry. A new time or curve of an MSEG segment applies
  when the next segment starts.
- **SOUND-INV-024 — Ramps.** A parameter does not ramp; a module that would click moves the value
  itself. Levels such as those of Amplifier, Mixer and Stereo Output, and the lengths of delays, go in
  a straight line over 64 frames, and the last frame is exactly the new value. A taken voice starts
  at the values of its new note.
- **SOUND-INV-027 — Modulation edges.** An edge has a source, a target and a depth in the units
  of the target's law. Sources run before the targets of the same quantum, and the target reads
  the first frame of the source. A source marked `PreviousQuantum` is read one quantum late,
  which is how a circle of routes can work. Each row of a Mod Matrix is a node of its own, which
  multiplies its source by its amount, so a source can move the amount too. A voice source cannot modulate something outside its
  voice. An LFO with `restart_on_assignment` starts its cycle with each note; a global LFO keeps
  its clock. Random shapes need a seed.

## Voices

- **SOUND-INV-025 — Voices.** All voices share one prepared shape and have their own state,
  parameter rows and buffers. A note reaches the voice of its identity; a parameter write reaches
  all voices. Voices are summed where they leave the voice scope. An instrument has as many
  instances as it has been granted. A release without an occurrence means the newest open note on
  that node and key.
  - When all voices are held, `None` refuses the note, `Oldest` takes the oldest note, and
    `SameNote` retriggers the same key if it sounds and otherwise takes the oldest.
  - Striking the same key again under `SameNote` lowers and raises the gate at once. Any other taken
    voice fades out, is reset, and then the new note starts and keeps its length. A voice
    whose start still waits cannot be taken. The choice is made off the audio thread or at the
    offer of a live note.
- **SOUND-INV-026 — Samplers.** A zone has a key range, a velocity range, a root key, fine
  tuning, a region, an optional loop and a gain. The first zone in the list that holds the note
  plays. A note outside all zones is silent and counted.
  - A sample is prepared at the stream's rate and held once per plan, whatever the number of
    voices.
  - With pitch tracking, the rate is the frequency of the note divided by that of the root, times
    the fine tuning. Without it, the rate is the fine tuning alone. Interpolation is linear between two frames. Velocity scales as for the envelope.
  - `OneShot` ignores the release, `Sustain` fades over 512 frames after it, and `Loop` repeats
    during the fade too. A loop plays forward, in reverse or back and forth. No read leaves the
    region.
  - A loop can have a crossfade of at most half its length. A loop that plays back and forth
    never jumps, so its crossfade has no effect.
  - `NoteSampler` is a sampler that is itself the note's address.

### Instrument notes

Mono gives the newest key priority and retriggers. When it is released, the newest key that is
still held returns with its own velocity. Legato does the same with one unbroken gate. Unison
plays all granted voices together: the detune field is the whole span in cents, and the spread is
equal-power. Compiled and live notes each have their own voices. The sustain pedal and bend of
the key's channel apply.

A single note can be marked legato, and then continues a note that ends at or after its start.
It can glide from another pitch and have vibrato. These replace the glide of the instrument for
that note. Vibrato does not move the key tracking of a filter.

### Oversampling

An instrument can run at 1, 2 or 4 times the rate, at most 192 kHz. The voices and their sum run
at the higher rate, and halfband filters bring the sum back before the inserts. The filters keep
the band up to 0.42 of the rate within 0.01 dB and attenuate what would fold into it by 96 dB.
Factor 1 changes no bits. Audio leaves through that sum; other cables and modulation cannot cross
between rates.

## Scripts

- **SOUND-INV-028 — Control scripts.** A control script runs once per quantum. It is compiled off
  the audio thread and reads only what is bound to it, its note and the song (or, when hosted in a
  Mod Grid, its cabled `in1`–`in4` control inputs, declared parameters, and song globals). A module
  has four control outputs, and an output that is not written is zero. In a Mod Matrix row it has
  one, which the amount of the row scales. A binding reads a signal or a layer of a parameter:
  `Base`, `Automated` or `PreviousResolved`. The seed comes from the project, the node and the
  script state (plus the assigned track ordinal for Track-scoped Mod Grid runs, independent of
  internal IR numbering). State starts afresh with a new renderer and is not carried to a new plan — this
  applies to hosted Mod Grid control scripts as an explicit exception to ADR-0111 carry-over.
- **SOUND-INV-029 — Audio scripts.** An audio script runs once per sample, also in idle voices.
  Its output is mono or stereo; a plain `out` goes to both channels. Audio inputs are read per
  sample and control inputs once per quantum. A reset restarts one voice at its exact sample.
  Heavy scripts give a warning, not a refusal.

## The mix

- **SOUND-INV-031 — Channel and sum.** A channel has a fader, a pan and a mute. The pan is
  constant-power: the angle is `(pan + 1) * pi / 4`, and left and right are its cosine and sine.
  A sum adds its cables without a limit. The mute acts at its sample.
- **SOUND-INV-032 — Balance and trim.** A balance stage per voice scales left by
  `sqrt(1 - pan) * level` and right by `sqrt(1 + pan) * level`. A trim is a level. Mixing stays in
  floating-point headroom without automatic channel or master clippers.
- **SOUND-INV-033 — Inserts.** A node kind declares its latency, its tail and the history it
  keeps. The history is allocated before rendering. The feedback of a delay stays below one. A
  taken voice resets its own delay lines and nobody else's.
- **SOUND-INV-034 — Sends and buses.** A bus has one entry sum and one strip. A send belongs to a
  channel or a bus and goes to the entry of a bus. A pre-fader send ignores the fader and the
  mute of its channel; a post-fader send follows both. A bus can send to another bus, but not in
  a circle.
- **SOUND-INV-035 — Latency.** Where paths meet, the compiler delays the earlier ones, so that
  they line up (`Compensate`), or reports the difference (`Decline`). The reported latency is `Q`
  plus the longest path. An offline render removes `Q` only. Parameter events are not moved for
  latency.
- **SOUND-INV-036 — Sidechains and circles.** In a voice graph, the detector of a compressor reads
  its cable in the same quantum, and the main input when nothing is connected. In an effect chain
  (channel, return or master), each detector-capable effect (compressor, noise gate, vocoder)
  carries its own `DetectorSource` (`Internal`, or an external channel or return tap — never the
  master bus or the chain's own post-effect output). For the vocoder, `DetectorSource` supplies the
  linked mono modulator analysis while the main stereo input remains the carrier (tracking external
  modulator loudness with bounded boost up to +18 dB and gating smoothly to zero on modulator
  silence). When the cables in a voice form a circle, one of them gives what its source gave in the
  quantum before. Cables are taken in the order of their IDs, and the one that closes
  the circle is late, so a new cable never moves an older one. What a script reads by name is never
  late. A late cable turns values that are not finite into zero, holds the rest within ±1,000,000,
  and gives a voice that is taken over silence, not the note before. Circles between buses and
  sends are refused. When a project is lowered, parts that cannot play (including external detector
  cycles and self-output taps) are left out and named, and the rest plays.
- **SOUND-INV-037 — Terminals and meters.** `VoiceAmplifier` has level, pan and a control input.
  `VoiceOutput` ends a voice with gain, pan, mute, limiter and optional dither. With the
  limiter off, the voice is still clamped at full scale. An instrument plays all its Stereo
  Outputs, and their sum is the voice. After the voice sum come the active (non-bypassed) inserts
  in chain order, the strip and the master: its active inserts and its volume. Each strip and the
  master carry a meter tap after their processing.
- **SOUND-INV-038 — Mono fold.** `StereoToMono` gives one side, or half the sum of left and right,
  computed in `f64`, without a clamp.
