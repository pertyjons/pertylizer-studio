# Engine and documentation audit

Working record of the audit started on 2026-12-28. It compares the engine, the
specifications, the decision records and the other documents with each other.
Delete this file when every finding is closed or has moved to the
[roadmap](ROADMAP.md).

## Rules

- A finding names both sides and one class: `DOC` (the document is wrong), `CODE`
  (the code breaks a contract), `UNTESTED`, `DEAD` or `DECISION` (needs the owner).
- The code is not right by default. A breach of a current specification may be a bug.
- The reasoning in accepted decision records is not rewritten.
- Persisted formats, wire protocols and shipping dependencies are not changed here.

## Step 1: Inventory

`python3 -B scripts/check_docs.py --inventory` lists every invariant with the Rust
sources that cite it. On 2026-12-28 the ten specifications in this repository defined
124 invariants. The 21 of the `JOB` specification, all cited, were withdrawn on
2026-12-30:

- `APP`: 0 of 7 cited
- `FORMAT`: 0 of 7 cited
- `HOST`: 22 of 23 cited; not cited: 008
- `IO`: 6 of 6 cited
- `MCP`: 4 of 4 cited
- `PID`: 1 of 6 cited; not cited: 001, 002, 003, 004, 006
- `SOUND`: 26 of 38 cited; not cited: 002, 004, 005, 006, 009, 010, 011, 028, 029, 030, 036, 038
- `STATE`: 0 of 6 cited
- `TAKE`: 5 of 6 cited; not cited: 006

A missing citation does not mean that a test is missing. The later steps look for
the test itself.

The checker reported 177 references on the same day that do not resolve here, and one
missing conformance row. Most name crates, tests and functions of the former
repository, or fields that were removed. It joins the gates when the documents are
corrected.

## Steps 2 to 6: Findings

Eight readers compared every specification, decision record and general document with
the code on 2026-12-29. They read code and ran no tests. Clauses they could not trace
are listed under [Not checked](#not-checked). Most differences are documents that
still describe the former repository.

### Code

| Id | Finding | Outcome |
|---|---|---|
| C1 | Keys and knobs in the instrument preview and the pattern loop are stamped `Simulated`, which ADR-0053 forbids for a live source, so the renderer does not count them as unmeasured. Arrangement playback stamps its knobs correctly. No audible effect. | fixed |
| C2 | Every shipped render is prepared through `HostProfile::harness`, so its report calls it a test fixture. | fixed |
| C3 | Deleting an instrument with saved module positions is refused as `InvalidOperation` at the candidate, not `ReferenceInUse` at the instrument. | fixed |
| C4 | When more than 128 key events wait for the worker, the take is marked as lossy but recording goes on. The user learns at review that nothing can be applied. | fixed |
| C5 | A key that still waits for the worker at Stop is not recorded, and nothing says so. | fixed |
| C6 | After an export, a close that something later stops leaves WAV export refused until restart. | fixed |
| C7 | A plan with too many sends on a channel is refused without naming a node on that channel. | fixed |
| C8 | Exhausted arbiter identities are reported as an event total. | fixed |
| C9 | The Script editor says that a source compiles, and suggests names, when playback refuses it: `beat`, `age`, `gate`, `gate_on`, `note_hz`, `bar_phase`, `tempo`, `playing` and `out2` to `out4`. | fixed |

### Missing tests

| Id | Finding | Outcome |
|---|---|---|
| T1 | A live value beats compiled automation at the same sample. | test added |
| T2 | Two automation lanes on one parameter: the later lane wins a tie. | test added |
| T3 | The three limiting laws of the voice output, written twice in the kernel. | test added |
| T4 | Gain reduction in the compressor: ratio, attack, release, makeup and detector high pass. | test added |
| T5 | The scan for a second modulation law reads one kernel file only. | test added |
| T6 | MCP `initialize` with a newer protocol version is answered with 2025-11-25. | test added |
| T7 | The examples and function names in the YAMS guide. | test added |
| T8 | `HeldNoteCount` and `VoiceCount` do not convert. The test compares two defaults. | test added |

### Unused code

| Id | Finding | Outcome |
|---|---|---|
| D1 | `SessionScheduler` in the engine. | removed |
| D2 | The legacy input of the job registry. Only its own tests use it. | removed |
| D3 | Four save errors and a close warning that are never produced. | removed |
| D4 | `host::pulse` in the engine. A record described it. | removed, ADR-0115 |
| D5 | `perty_script::REFERENCE`. | removed |

### Decisions for the owner

| Id | Question |
|---|---|
| Q1 | The specification says that the headroom policy, which all playback and export use, keeps levels above full scale. In fact each voice is clipped at full scale when the Limiter of its Stereo Output is off, and limited when it is on. Following the specification changes how saved projects sound. |
| Q2 | Keep or remove the mixed-producer route? **Answered 2026-12-29: removed**, see [ADR-0114](../docs/decisions/ADR-0114-removal-of-the-mixed-producer-route.md). |
| Q3 | Connect, keep or remove voice continuation over a plan change? **Answered 2026-12-30: removed**, see [ADR-0115](../docs/decisions/ADR-0115-removal-of-unused-engine-hosts.md). |
| Q4 | Keep or remove the engine's own Note scripts? **Answered 2026-12-30: removed**, see [ADR-0116](../docs/decisions/ADR-0116-removal-of-the-engine-note-source.md). |
| Q5 | Solo is an edit of the other tracks' mutes and is saved. The specification calls it runtime state. |
| Q6 | A take that lost keys can only be discarded. record 0024 asks for a choice to keep the rest. |
| Q7 | Playing keys over a loop shipped with provisional event capacities. **Answered 2026-12-30:** the values are the chosen ones, see [ADR-0116](../docs/decisions/ADR-0116-removal-of-the-engine-note-source.md). |
| Q8 | Accept the built rules as records: ADR-0003 (event segmentation), ADR-0012 (the latest automation value wins) and ADR-0020 (seven crates)? Close ADR-0010 and ADR-0030? Record the one-quantum modulation cut, which ADR-0033 rules out? |
| Q9 | The sampler plays a loop crossfade that ADR-0026 calls unread, and the exclusive loop accepts voice stealing that record 0065 refuses. Both need a recorded decision. |
| Q10 | Should Scripts be able to read `beat`, `age`, `gate` and the other names in C9 during playback, and write `out2` to `out4`? The bundled projects "YAMS Script Demo" and "YAMS Script Lab" use them, so neither plays today. |
| Q11 | `--mcp` edits projects without the grants and frame limits that the MCP specification requires of the bounded hosts. |
| Q12 | `ui_activity` was added to the lab without the decision that ADR-0109 asks for. **Answered 2026-12-29: approved** as `studio_activity`, see [ADR-0110](../docs/decisions/ADR-0110-lab-ui-automation.md). |
| Q13 | `host::pulse` implements the count-in of record 0072, but Studio has its own metronome and nothing uses the engine's. Keep or remove? |
| Q14 | A take that becomes full is labelled `Complete`. record 0024 asks for `Partial`. |
| Q15 | ADR-0013 makes the keyboard octave a saved preference. Studio forgets it when it closes. |
| Q16 | The finished take keeps the notes of each pass, not the raw events or the times of late keys, which record 0024 asks for. |
| Q17 | A pattern loop starts a held note again after a seek or a structural edit. An arrangement seek leaves it silent until its next onset. Should both do the same? |
| Q18 | **Apply** in the Record panel removes the whole take, also the passes that were not chosen. TAKE-INV-003 says that they are kept. |
| Q19 | A take that ends because the audio device failed is labelled `Complete`, and the panel tells the reason. record 0024 separates an interrupted take. |
| Q20 | Analyze and `--audition` render outside the job registry. Must they become jobs? |

### Documents

- The host I/O specification spent about a third of its text on the application in the
  former repository and did not describe Studio's own output or loop recorder.
- The conformance tables of `SOUND` named more than 30 tests that are not here, and
  those of `PID`, `STATE` and `APP` said that nothing was tested.
- Rules from ADR-0105, ADR-0112 and ADR-0113 were in no specification.
- Three documents described the former application only and were removed: its MCP
  server, its release and its parameter kinds. So were two finished plans, for the
  engine and for YAMS.
- Ten records did not name the later records that amend them. An empty line in the
  index ended its table before record 0065.

### Known limit

A take that is stopped ends where the worker last read the clock, and a key that is still
held ends there too. The worker reads it once per audio block, but the device moves it by
a whole device period, and a slow render delays the next reading. The key can therefore
lose what was heard since that reading. Stop carries no time of its own either: while a
render is slow, the worker can read a later count before it sees the Stop, and the key
then ends later than it was asked to. The take is `Complete` in both cases.

If the render worker panics while it records, the take is lost.

### Unused in the program

The loop clock can hold a calibrated offset, and Studio leaves it at zero. A change of
tempo while a negative offset still hides the first frame is not supported: rendering
then fails with "Timestamp precedes retained loop clock segment history" until the
listener has passed the frames consumed before the change. Decide how to place that time
before the offset is put to use.

The live stream takes pitch bend and a sustain pedal, and Studio sends neither. A full
queue refuses a note and playback goes on. A pitch bend event that does not fit still ends
playback with an error, on purpose, so that a chord is never bent in part. Decide whether to
keep that before MIDI input is connected.

A pattern loop queues its events one quantum of 64 frames ahead, in a queue with 128
places. When the onsets and releases of two neighbouring quanta fill it, as when 127 notes
end together just before two others start, an onset is dropped with a diagnostic. A seek at
such a moment can also let a Mono or Legato voice return to an older note while it ends.
A removed note that lies wholly in the queued quantum still sounds. In Unison it then takes
the voice from a key that was pressed in the same block. A note whose length is edited while
its onset waits in the queue is silent for that pass. These cases last about a millisecond
and are left as they are: the code that would settle them is larger than the fault.

### Not checked

- Windows and macOS. Studio did not compile for either. It now compiles for Windows, and CI
  checks that. `cargo check` for `aarch64-apple-darwin` also passes, from Linux and
  outside CI. Nothing has run on either.
- Measured evidence (`EVD`) that was collected in the former repository. The oversampling,
  delay tail, velocity and tempo ramp figures have tests here with the same thresholds. The
  collection programs for EVD-0026 and EVD-0027 are kept, but check files of the former
  repository and cannot run here.
- How the instruments and effects sound on real hardware.
