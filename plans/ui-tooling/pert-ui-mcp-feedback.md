# Feedback on pert-ui-mcp from Pertylizer Studio

2026-12-29. For the pert-ui team, who asked for it.

| | |
|---|---|
| pert-ui | `94853fb3` (0.3.228). The MCP crate is unchanged up to `d17377b6`. |
| Studio | Branch `pert-ui-mcp`, not merged |
| System | Fedora 45, Linux 7.3.11, Wayland (mutter and GNOME Shell 51.2, both headless) |
| Build | Debug profile, with optimization and debug information |
| Clients | Claude Code (`claude -p`, Sonnet) and a small client in Python |

Every finding says how it was learned: **tried** in a window, **tested** in a headless
test, or **read** in the source.

## Summary

**It works.** pert-ui-mcp has replaced Studio's own inspection, input, capture and
layout check. The change removed about 1,800 lines net. The whole host, with four tools of
Studio's own and Studio's own transport, compiled against the crate without one type error; the two
we got were between Studio's own types.
Claude Code solved all four tasks it was given.

Change before publishing, most important first:

1. Let an application replace its root. `reveal` stops working for good when Studio
   opens another project.
2. Let `name_contains` find rows that a component draws itself, such as tabs. This
   is among the first things a client tries, and it answers that there is nothing.
3. Leave out `path` unless it is asked for. It is half to two thirds of an answer.
4. Give a way to set a value where the actions say `SetValue`.
5. Let a tool of the application finish outside the UI thread.

## Problems

### 1. The tools do not survive a new root (blocks)

- **Did:** opened a project with File → Open. Studio then mounts a new root and removes
  the old one. Called `ui_input` with `{"steps":[{"do":"reveal","id":N}]}`, where `N` was
  a component in the new root.
- **Happened (tested):** the call failed with `RuntimeError::Unmounted`. The same error
  also came out of `flush_windows`. Clicks and `ui_inspect` went on working, so it is
  easy to miss.
- **Risk (read, not tried):** an application ends after repeated failures of the
  flush, so a client that calls `reveal` again could close it.
- **Expected:** `reveal` works in the new root, or a method to say which root is meant.
- **Workaround:** before each call Studio asks its UI thread whether the root is
  another one. If so, it attaches a new `ToolHost`, adds its tools again, opens a new
  session and drops the old ones. That is about 40 lines, and an extra round trip
  per call. Observations and cursors are lost.
- **Wanted to write:** `host.set_root(&root)?;`
- **Repeat:** attach to a root, mount another, unmount the first, then `reveal` in the second.

### 2. `name_contains` does not find tabs and other self-drawn rows (hinders)

- **Did (tried):** both clients that needed the Analyze view tried
  `ui_inspect {"name_contains":"Analy"}` within their first three calls.
- **Answer:** `{"components":[],"matched":0,…}`. The tab is there, as an item of a `TabList`.
- **Cost:** they then listed everything, took pictures and guessed roles. The same thing
  hid the **Render** button, which is an item of a `Toolbar`: the clients needed 10 and 20
  calls to open its panel.
- **Expected:** the component that has the item, with that item in the answer. A
  hint such as "2 items match; set `items`" would do.

### 3. `path` makes the answers too large (hinders)

- **Measured (tried):** `ui_inspect {"limit":200}` in Studio's ten views gave 15 to 60
  KB. `path` was 49 to 69 percent of that. Paths are 19 to 31 keys long, because every
  layout and context menu adds one. The first twelve are the same for everything in a view.
- **Consequence:** Claude Code does not show the model an answer of 56 KB. It wrote it to
  a file (*Output too large*) and showed 2 KB. A table with about 84 cells cost 32 KB.
- **Expected:** `key` in each component and `path` only on request, since `id` is what the
  other tools take. Alternatively, a path relative to `within`.
- **Also:** the largest page, 60 KB, is more than this client takes. 20 to 25 KB would fit.

### 4. A number cannot be set in the obvious way (hinders)

- **Did (tested):** clicked an inline number field, which gave it focus, and typed. A
  person can type `37` there and the field starts to edit.
- **`{"do":"key","key":"3"}`:** answers `handled: false`, and nothing happens.
- **`{"do":"text","id":N,"text":"37"}`:** `not_an_editor`, "takes no text now".
- **Works:** click, `key` `Enter`, `text` to the id of the number field, `key` `Enter`. One
  call is enough, but nothing says so. The advice in the tool's description (click,
  `Primary+A`, `text`) fails here.
- **Sliders and knobs (tried):** `actions` has `SetValue`, but no step sets a value. A drag of 20
  pixels took Level from 0.82 to 1.0. An exact value needs another field.
- **Expected:** a step such as `{"do":"set_value","id":N,"value":0.5}`. Second best: `text`
  starts the edit as typing does, or the description mentions `Enter`.

### 5. Long work has to leave the crate (hinders)

- **Did:** `studio_measure` analyzes audio. On the UI thread it took 51 ms for 4 seconds
  of audio, 327 ms for 30 and 1.3 s for 120 (tested).
- **Workaround:** the tool only takes the audio, puts it in a shared slot and
  answers `{}`. Studio's transport throws that answer away, takes the audio from the slot and
  computes. This is only right because the transport runs one call at a time. With
  `serve_stdio` it would not be possible.
- **Wanted to write:** a function that returns the rest of the work, to be run on the
  thread of the call: `Ok(Later::new(move || measure(audio)))`.

### 6. Input fails after ten seconds when the clock stands still (irritates)

- **Did (tested):** drove a `Runtime` with `flush_windows(ui.now())` and clicked the same place
  twice.
- **Happened:** "the interface did not take the step in time, and it was withdrawn", after 10
  seconds. The crate waits out the double-click time, which never passes.
- **Expected:** the reason in the message, as `TooSoon` gives for a paused clock. A line
  about it for those who test without `run_headless`.

### 7. Smaller things (irritate)

- **A minimized window has `visible: true`** in `ui_info` (tried).
- **Windows have no title** in `ui_info` (tried). A client can tell a detached window
  from another only by its size.
- **Numbers carry noise** (tried): 0.8 is written `0.800000011920929`, and counts are written
  `4.0`. The first costs bytes and invites wrong comparisons. The second fails a reader that
  asks for an integer.
- **`text` needs `id`, `key` does not** (tried). Two of four clients first sent `text` without it
  and got `step 2: `id` is missing`. The message was good, and the second try worked. The
  component with focus is a natural default.
- **`key` finds hidden components without `hidden`** (tested). The source does it on
  purpose, but it surprised us: `status` and `stripe-right` also exist in closed views.
- **No tooltip for a self-drawn row** (tried): after `hover` on a toolbar item, `ui_wait` for role
  `Tooltip` found nothing in 2 to 3 seconds, in both runs. We have not looked into
  why. It could be Studio.

## Answers

**1. Tools of its own.** Four, all read-only and all used:

| Name | Arguments | Answer |
|---|---|---|
| `studio_activity` | `offset` | A page of the console: time, source, level, message |
| `studio_playback` | none | Render times and missing audio frames |
| `studio_measure` | `steps`, `compare`, `save` | Levels, loudness, pitch and a curve; optionally a WAV file |
| `studio_layout_check` | none | Controls that are cut off for good, and shortened texts |

`studio_measure` could only be made with the workaround in problem 5.
We did not add a tool that changes something.

**2. Permission.** Input and reading was enough. The client is trusted and
Studio works on a copy. If we add tools that write, we want their permission apart from
`ui_input`, so that a client can edit the project through checked operations without
being able to press Save. This is an expectation, not experience. A separate permission for save,
export and delete: not needed, since `ui_input` reaches them anyway.

**3. Errors.** The code `application` is too coarse. Studio's old tools told
`target_unavailable` ("nothing has played yet": do something first) from `invalid_request`
("steps must be 1 to 200": ask differently). Now both are `application` and only the
text differs. A code chosen by the application, next to the message, is enough. The models managed
with the text alone.

**4. Long work.** Start and poll was enough where the interface already works that way. Rendering a
bar took about 15 to 35 seconds. The client pressed the button and used
`ui_wait {"name":"Rendering…","until":"absent"}`, which worked at once. For our own tool
polling is worse than problem 5's solution. Progress: not needed. A time limit
per tool: not needed yet.

**5. Answers.** JSON is enough. Studio saves images and sound as private files and answers
with the path, which Claude Code opened without trouble. Images from our own tools: not needed. Sound
in an answer: not needed.

**6. Changing the tools of an open session.** Not needed. Tools that cannot do anything now say why.

**7. The function's type.** `Fn` cost us one `RefCell`, for the pages of
`studio_activity`. `FnMut` would be nicer but is not important. Untyped JSON is right for the
crate: a helper of ten lines made it typed. `RuntimeError` works, but
turning a text into one takes `ApplicationError::from(message).into()`.

**8. Schema.** We repeat no types by hand. `schemars` makes the schema from the struct that `serde`
reads. Only the range of `steps` is written twice. An example of this
in the README would save others the hand-written checks of `mixer_set_tempo`.

**9. Limits.** Ten seconds: enough. Eight calls: we cannot tell, since Studio sends one at a time. We raised the hold time to 60
seconds, as before. Largest answers seen: 60 KB from `ui_inspect` and 19 KB for the list of
tools, of which `ui_input` is 4 KB. A transport needs to know that `ui_wait` can take
50 seconds: Studio ended the session after 15 and had to be changed. Export that number.

**10. The built-in tools.**

- *Misunderstood:* `name_contains` for tabs, `text` without `id`. One client clicked id 0.
- *Not used by the models:* `ui_diff`, `ui_check`. Not misunderstood, just not needed for these tasks.
  `ui_diff` worked under load. Studio's scripts use `ui_check`.
- *Missing:* set a value (problem 4). `ui_check` does not report a control that is partly cut
  off where nothing scrolls, nor shortened text, so Studio kept that check.
- *Better than ours:* `ui_wait`, `ui_hit_test`, `item_name`, and `ui_capture` with `marks`.

**11. Transport.** Stdio is enough, with Studio started by the client. We use our own
transport because Studio demands private pipes and stays open when the client leaves.
A tip for others: Claude Code connects a server through sockets. Studio
demands pipes and therefore refused it, and the client only saw *Connection closed*. That is Studio's
own fault. We used `sh -c 'cat | studio … | cat'` in the trials. Reaching a
running application: not needed now.

## The trials

1. **Change a control and confirm it (tried).** Claude Code set the output level to
   exactly 0.5, read it back and undid it: 13 calls, 32 seconds.
2. **A task in several steps, with and without our tool (tried).** Render one bar and tell its
   peak and loudness. One run each, so the difference in totals means nothing:

   | | Interface only | With `studio_measure` |
   |---|---|---|
   | Calls in all | 39 | 41 |
   | After the render was done | 5 calls and 2 pictures | 1 picture and 1 call of 1.4 KB |
   | Answer | −8.6 dBFS, −22.1 LUFS | −8.63 dBFS, −22.11 LUFS |

   Most calls went to finding the closed Render panel (problem 2). A tool of one's own
   helps only once the client is there.
3. **Something dense (tried).** What Studio describes as properties can be read without
   a picture: the tracker with every note, the arrangement with every clip (1.1 KB), and the
   waveform's points (3 KB). The piano roll reports nothing about its notes and needs a
   picture. That is for Studio to fix.
4. **A control Studio draws (tried).** The tracker has role `Table` and name `Tracker`, and no
   value. The cursor and the notes are in `properties`. A model found the notes in the note list
   instead, which is made of ordinary labels.
5. **Detached and minimized windows (tried).** A detached keyboard is a window of its own, and its
   button could be reached. With both windows minimized, inspecting, waiting, clicking,
   hovering and capturing worked as before. Only `visible` was wrong.
6. **During playback (tried).** Four periods of nine seconds, every other one with calls all the
   time: 510 calls, no errors, the slowest 193 ms. No audio block was late in any period. The longest
   took 81 percent of its time with calls and 65 percent without. The computer was also compiling, so
   the times are rough.
7. **Cancel and disconnect in the middle (tried and tested).** `cancel` with a chord held, and a client
   that leaves with one held, wrote nothing. A cancelled drag moved nothing and a
   released one did. No key stayed pressed. A call that was waiting when the client left had no effect.
8. **Leaving with unsaved changes (tried).** The window stays open with the change. That is Studio's
   choice, and pert-ui let us make it.

## Documentation

Looked up in the source because it was missing or unclear:

- **What to do when the root is replaced.** `attach` says that `reveal` stays below the root, but
  not that it stops working.
- **The text that tells a client to treat the interface as data.** It is a private constant in
  `stdio.rs`. The crate documentation says a client "should be told", so each transport writes
  its own. Make it public.
- **How long `ui_wait` can take**, for the limits of a transport. It is in the README's table, but not
  among the duties of a transport.
- **That `ToolSession` cannot be asked whether it is closed.** There is only the future `closed()`.
  We keep our own flag.
- **That `at` is a fraction of the component**, in the README. It is in the schema. We
  guessed pixels, and `at: [80, 60]` answered that the component is not in view.
- **That `to_mcp_json` writes each answer twice**, as text and as structured content. We send
  the text only, which halves it.

Nothing we followed in the README was wrong. The section on tools of one's own was enough
to write all four.

## What works well

- `ToolSession` and `ToolCall` as a future. A client that disappears needs no other care, exactly as
  documented.
- The rules for held input. We removed our own handling of holds, timers and aborts.
- Refusals that say what is in the way: "the pointer would reach component 1923 instead".
- Ids from a closed project answer `gone`.
- `ui_wait`. It replaced every polling loop in our window tests.
- `default-features = false`: one new package in our lock file.
- `with_label` on selects and text fields. It removed a helper in 13 files, and
  is what makes them possible to find by name.

## Not tried

- **A real audio device.** The trials ran without sound, so missing frames in the device are unknown.
- **Stutter in the window.** We measured calls and audio blocks, not frames.
- **A tool that changes something.** Studio has none yet.
- **MCP's cancel notification.** Studio's transport reads one request at a time and ignores it: `ui_wait`
  ran its full 4 seconds. Says nothing about `serve_stdio`.
- **`serve_stdio`, `run_headless`, `ui_clock` and `ui_resize`.** Studio uses none of them.
- **Several sessions, release builds, X11, Windows and macOS.**
- **Repeated runs with the models.** One run per task. Treat counts of calls as examples.

## Studio's earlier requests

Used in Studio at 0.3.228 and confirmed there: plots without gutters, text fitted while painting,
names for text fields and selects, hidden regions without height, a save
dialog that refuses taken names, and points of plots in inspection. One consequence to know of: a
select that now shortens its text shows "Oscillator and Fil…" at 900 pixels and 125 percent. It used to
paint outside its box, so this is better.

Outside this crate: `testing::Driver` returns `TestError`, which is not `Send`. It cannot
be turned into a `RuntimeError` with `?` or `ApplicationError::new`, only through its text.

## After 0.3.229

2026-12-29, at `ed577aaa`, in the same kind of window. Studio's half of the tools became simpler:
the code for a replaced root, for deferred measuring and for its own kinds of errors is gone.

| Problem | Now |
|---|---|
| 1. New root | Solved (tested). `reveal` works in the project that was opened, in the same session. |
| 2. Self-drawn rows | Solved (tried). `{"name_contains":"Analy"}` answers with the tab at once, and `Render` with the tool window's button. |
| 3. Size of answers | Solved (tried). The first page of the ten views is 9 to 27 KB, and at most 28 KB with everything asked for. |
| 4. Setting a number | Solved (tried). `set_value` set Frequency to exactly 10000 as one undo step, and refused 1e9. Typing into a focused number works too (tested). |
| 5. Long work | Solved (tested). `with_work` replaced our shared slot. |
| 6. A clock that stands still | Not tried again. Our tests let it run. |
| 7. Smaller things | Numbers are short, `text` goes to the focus, and hovering a tool window's button gives a `Tooltip` after 0.6 seconds (tried). Minimized windows and titles: not tried again. |

Two small wishes remain:

- **Make the conversion from `f32` to its short decimal public.** A component of one's own should
  report numbers as the built-in ones do, and Studio had to copy that line.
- **Let `ui_check` report what is cut off or shortened.** Studio keeps a tool for it.

## After 0.3.231

2026-12-29, at `1dab19b2`, in the same kind of window. Nothing in Studio's MCP host, client or tests had to change.

| Change | Seen |
|---|---|
| `set_value` on a control in a closed tab | Answers `hidden`, and says to reveal it first (tried). |
| `target_changed` when only items changed | True when a click on the stripe collapses **Render** (tried). |
| The name of a `Tooltip` | Hovering that button gives a `Tooltip` named "Render" (tried). |
| Decimals of gestures | An arrow key on Frequency gives 486, where it gave 485.80618 (tried in both versions). |

`ParameterSpec::offset` and `value_at` also serve a dial with a scale of its own: Studio's progressive dial
builds a specification for its travel and asks that. It reaches the same values as `Knob` (tested).

## After 0.3.232

2026-12-29, at `b067e18a`.

- `InspectValue::decimal` replaced Studio's copy, and `From<f32>` shortened the code that reports positions.
- `testing::TestError` goes through `?` into a boxed error that is `Send`. That removed about 180
  conversions to text from Studio's tests.
- One small wish from 0.3.229 remains: let `ui_check` report what is cut off or shortened.

### A dial loses the focus after one arrow key

2026-12-30, at `b067e18a`. Solved in 0.4.1, see the end.

- **Did (tried):** clicked the Frequency dial in Patch Editor with `ui_input`, then sent `ArrowUp`.
- **Happened:** the value changed, and the focus moved to the canvas around the card. The next
  `ArrowUp` did nothing. Real key presses in the same window keep the focus on the dial.
- **Why:** a control whose `remote_parameter` proposal is `Pending` is `Unavailable` (`mode_of` in
  `control_binding.rs`), so it is not focusable, and the runtime moves the focus to an ancestor.
  Studio answers proposals through a mailbox. Usually that answer comes before the controls update.
  `pert-ui-mcp` carries out its steps inside a mailbox handler, though, and a flush there delivers no
  other mailbox, so the controls update first.
- **Not only MCP (tested):** a `Knob` alone, with an authority that answers after the next flush,
  loses the focus in the same way. That would meet every user of an authority that needs time.
- **Wish:** let a control keep the focus while its own proposal is pending, and refuse edits until the
  answer comes. It should not be reported as disabled then.
- **Check:** focus a `Knob` on a `remote_parameter`, press an arrow key, flush, and answer the proposal.
  The focus is on the knob before and after the answer, and a second arrow key changes the value again.

Studio's own progressive dial had the same fault and now keeps the focus (tested).

2027-01-02, at `56c28d4d` (0.4.9): four `ArrowUp` in a row took Frequency from 440 to 655 with the focus
on the dial all the time (tried).
