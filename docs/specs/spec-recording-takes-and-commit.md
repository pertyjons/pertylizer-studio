# Recording

How Studio records keys over a playing pattern loop, keeps the take, and puts its notes in the
project. A take lives in memory only. Studio records no audio. A pass is one turn of the loop. The
code is `crates/render/src/owned_patch/jobs/loop_record.rs` and
`crates/studio/src/app/playback/capture.rs`.

- **TAKE-INV-001 — Capture.** Arming fixes the target, the interval, overdub or replace, the grid
  and the tempo. Nothing in the project changes while recording. A key is recorded before it is
  played, so a key that cannot sound is still in the take. A take keeps every accepted note,
  however it ends. If keys were lost, Studio says so, and the take can still be applied.
- **TAKE-INV-002 — Note length.** A note lasts from key down to key up. A key held when recording
  starts is not recorded. Open notes are closed where recording stops. A pedal or controller that
  the pattern cannot hold keeps the take from being applied.
- **TAKE-INV-003 — Passes.** Each pass is kept. A key at the wrap belongs to the new pass. A note
  held over a wrap becomes one long note when both passes are chosen. A choice that starts inside
  a held note is refused. A note that goes on after the choice is refused unless the user trims
  it.
- **TAKE-INV-004 — Time.** Notes are placed with the tempo at arming, at the nearest tick, or the
  earlier one on a tie. A position outside the interval is refused. The grid moves only the starts,
  and only when the take is applied. A note is at least one tick long. Latency is not compensated.
- **TAKE-INV-005 — Applying.** Overdub adds the notes. Replace first removes the notes that start
  in the interval. The change is one undo step in the present project, also when the project has
  changed. If it is refused, the take is kept. The project cannot be closed or replaced while a
  take is neither applied nor discarded.
- **TAKE-INV-006 — Room.** Room for notes and releases is reserved before recording starts. A full
  take stops, keeps every note and says that it is full. A take does not survive a crash.

One take holds 32 passes and at most 2048 note segments, one per pass that a note reaches. With a
count-in, recording starts at a loop start at least three beats ahead. A key more than one second
late, or an overflow of the queue of 128 keys, ends the recording, and the
take counts as incomplete. The loop goes on
after recording stops.

On Linux the connected MIDI input follows the loop instrument. Its channel
filter is fixed when Record is armed. The input worker samples consumed
frames when it queues keys, just as the UI does. Simultaneous physical
presses use separate recording sources, even at the same pitch. Losing
the port stops capture before its open keys are released. The loop continues.
