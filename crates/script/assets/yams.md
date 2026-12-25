# YAMS — Yet Another Modulation Script

YAMS is Pertylizer's bounded real-time scripting language. The same parser and
bytecode VM serve four host-specific dialects:

- a **Mod Matrix slot** computes one normalized modulation offset with `out`;
- a **Script** module runs one control-rate program with four CV inputs
  (`in1..in4`) and four CV outputs (`out1..out4`);
- an **AudioScript** module processes stereo audio once per sample;
- a Note Grid **Script** node transforms one note event at a time.

A Mod Matrix program reads modulation sources (other modules' outputs, MIDI
macros, per-voice context), computes a single value, and assigns it to `out`.
That value is the **normalized-space additive offset** applied to the slot's
destination parameter — the exact same write channel a scalar amount uses
(summed across slots, run through the param curve, clamped).

In short: a scalar slot says *"this source, scaled by this knob."* A YAMS slot
says *"compute the offset however you like — from any combination of sources,
math, curves, and per-voice state."*

See [Control-port scripts](#control-port-scripts-the-script-module),
[Audio-rate scripts](#audio-rate-scripts-the-audioscript-module), and
[Note-event scripts](#note-event-scripts-the-notescripttransform-module) for
the host-specific inputs, outputs, and restrictions.

- **Host-defined evaluation rate.** Mod Matrix and Script programs run per voice
  at control rate (`cr`, typically a few hundred Hz); AudioScript runs per sample;
  note-event scripts run once for each transformed note.
- **Compiled offline, evaluated in real time.** The UI/MCP thread compiles the
  source text to a flat bytecode program; the audio thread only ever runs the
  bytecode over a pre-allocated register file (no allocation, no recursion).
- **Source text is the source of truth.** Scripts are persisted as canonical
  YAMS text and recompiled on load — human-readable and diff-friendly.

---

## Anatomy of a program

```yams
# Pitch vibrato whose depth opens up with the mod wheel.
src vib = lfo-1.out          # header: bind a module output to a clean name

out = vib * lerp(0.05, 0.4, mod_wheel)   # body: compute the offset
```

The basic Mod Matrix form has two parts:

1. **Header** — zero or more `src` bindings (each aliasing a module address to
   an identifier), `arr` const tables, `state` declarations, and (in
   AudioScript) `delay` line declarations, in any order.
2. **Body** — zero or more `let` locals, `state` assignments, and `delay_write`
   statements, then **exactly one** `out = …` (or dialect-specific outputs).

Script and AudioScript programs may also declare `param` knobs in the header.
Their output contracts differ from the single-output form and are documented in
their sections below. The header and body are separated by a blank line in
canonical form.

### Why the `src` header exists

Module addresses contain hyphens (`lfo-1`, `flt-2`), and a hyphen is the minus
operator. `lfo-1.out` in an expression would parse as `lfo − 1.out`. So module
addresses may **only** appear in `src` bindings, where a dedicated address
grammar allows the hyphen. The body then refers to the clean alias:

```yams
src lfo = lfo-1.out
src eg  = env-1.out

out = lfo * eg * 0.4
```

Macros and context variables are **predefined** — always in scope, never bound
with `src`. Only module/param addresses need a binding.

### Module addresses

```
module_ref = module_id "." member
module_id  = name [ "-" instance ]      # instance defaults to 1 if omitted
```

`lfo-1.out`, `env-2.out`. The member is usually an **output port** (`out`,
`out1`, …), but it may also be a **parameter** (`flt-1.cutoff`, `osc-1.detune`).

> **Parameter sources read the live, normalized value.** An address whose member
> is a *parameter* rather than an output port (`flt-1.cutoff`) reads the
> parameter's current value, normalized to `0..1` through its descriptor
> range+curve — so a 1000 Hz cutoff in a 20..20000 Hz log range arrives as a
> value you can mix with the ±1 of an LFO, not a raw frequency. This lets a
> script react to what the user/automation does to a knob. A member that is
> neither a port nor a parameter still reads `0` (disable-and-keep).

> **Dangling sources are kept, not errored.** If a bound module is deleted or
> renamed, its register simply reads `0` — the routing stays installed and inert
> rather than being thrown away.

### Arrays — const lookup tables

An `arr` declaration in the header defines a **read-only, compile-time-constant**
lookup table. The headline use is a per-parameter step sequencer on top of the
`beat` transport var:

```yams
arr seq = [0, 0.5, 1, 0.25, 0, 0.75, 0.5, 0]

out = seq[floor(beat) % 8]      # one step per beat, wrapping every 8
```

or a custom LFO / transfer shape indexed by a phasor:

```yams
arr shape = [0, 0.3, 0.8, 1, 0.8, 0.3, 0, -0.3]

out = shape[floor(phasor(2) * len(shape))]
```

Rules that keep arrays cheap and RT-safe:

- **An array is not a value.** It can only be *indexed* (`name[expr]`) or
  *measured* (`len(name)`); it cannot be assigned to a `let`, passed around, or
  used in arithmetic. "Everything is `f32`" still holds — `name[expr]` is an
  `f32`. (`out = seq + 1` is a compile error: "arrays cannot be used directly".)
- **Elements are constants.** Each element must fold at compile time — literals,
  negatives, `pi`, and constant arithmetic (`[-0.3, 1 + 1, pi]`) are all fine; a
  source or macro is not.
- **The index is floored, then clamped.** `name[i]` reads element
  `clamp(floor(i), 0, len-1)`. Flooring gives equal-width steps (the correct rule
  for a sequencer); the clamp makes an out-of-range index safe — a negative or
  `NaN` index reads element `0`, a too-large one reads the last element. Indexing
  never wraps and never interpolates; for sequencer *wrap*, write it explicitly
  (`seq[floor(beat) % len(seq)]`), and for interpolation use `table_lin` (below).
  A *constant* index the compiler can prove is out of range (e.g. `seq[8]` on a
  length-8 table) is a **compile warning** — the runtime still clamps safely, but
  it flags the likely off-by-one. Dynamic indices are left to the runtime clamp.
- **`len(name)`** folds to the element count at compile time, so
  `i % len(seq)` costs nothing extra.
- **`table_lin(arr, pos)`** is the interpolated cousin of `arr[i]`: it lerps
  between neighbours (`pos` in `0..len-1`, clamped), so a smooth-LFO shape table
  reads without the zipper noise of stepped indexing.
- **`table_wrap(arr, pos)`** is the periodic-wrapping cousin of `table_lin`: it
  wraps `pos` modulo `len(arr)` (including negative positions) and linearly
  interpolates across the seam between `arr[len - 1]` and `arr[0]` — ideal for
  wavetable oscillators (`table_wrap(wave, phasor(note_hz) * len(wave))`).
- **`scale_snap(x, arr)`** snaps a value in semitones to the nearest member of a
  scale table, octave-aware (a pitch class near the octave boundary snaps across
  it). With `arr maj = [0, 2, 4, 5, 7, 9, 11]`, `out = semis(scale_snap(x * 24,
  maj))` turns a continuous source into musical scale-degree steps instead of a
  glissando. Both take an array name (not a value) as one argument.

Caps: at most 16 arrays, and at most 256 elements total across all of them.
Exceeding either is a compile error (never a silent truncation). An empty array
(`[]`) is also an error.

---

## Types and truthiness

Everything is `f32`. There is no separate boolean type:

- `bool = (x != 0)` — any non-zero value is "true".
- Comparisons yield exactly `1.0` or `0.0`.
- `!x` is `x == 0 ? 1 : 0`.
- `&&` / `||` operate on the same convention.

## Evaluation model — eager, no short-circuiting

**This is the most important thing to understand about YAMS, and it differs
from C/Rust on purpose.**

> Every node evaluates every block. `?:`, `&&`, and `||` are **value
> selectors**, not control flow.

```yams
out = velocity > 0.8 ? lag(x, 50ms) : 0
```

Here `lag(x, 50ms)` is evaluated **every block**, even when velocity ≤ 0.8 — its
per-voice smoothing state keeps advancing. The ternary only chooses *which
already-computed value* becomes the result.

Consequences:

- **Stateful functions never stall.** `lag`, `slew`, `sah`, `phasor`, `accum`,
  PRNG — all of their registers tick continuously regardless of which branch is
  "live". No frozen state, no jumps when a branch reactivates, no dependence on
  evaluation order.
- **Cost is worst-case by construction**, which is what makes the instruction
  cap exact. The extra cost of "untaken" branches is negligible at control rate.
  **At audio rate it is not** — both arms of a `?:` run on *every sample*, so a
  heavy DSP block (e.g. a biquad or other multi-op expression) placed inside a
  ternary branch is paid in full per sample whether or not that branch is "live".
  In audio-rate scripts, lift such blocks out into a `state`-backed value and let
  the ternary select between cheap already-computed results instead.
- A dead branch that would divide by zero or produce NaN is harmless — YAMS
  arithmetic is NaN-free (safe division, safe `log`/`sqrt`), the result clamps
  to a safe default, and it's discarded anyway.

---

## Operators

Listed low → high precedence. Comparison operators are **non-associative** —
`a < b < c` is a *syntax error* (parenthesize instead), not silent
`(a < b) < c`.

| Level | Operators           | Assoc | Notes                   |
|------:|---------------------|-------|-------------------------|
|     1 | `?:`                | right | ternary select          |
|     2 | `\|\|`              | left  | eager OR                |
|     3 | `&&`                | left  | eager AND               |
|     4 | `==` `!=`           | none  | cannot chain            |
|     5 | `<` `>` `<=` `>=`   | none  | cannot chain            |
|     6 | `+` `-`             | left  |                         |
|     7 | `*` `/` `%`         | left  | `/` by 0 → 0 (NaN-free) |
|     8 | unary `-` `!`       | right |                         |
|     9 | `^`                 | right | power                   |
|    10 | call / atom / `( )` | —     |                         |

---

## Predefined identifiers

These share one namespace with your `src`/`let` names. They are **reserved** —
binding a name that collides with any of them (or with the keywords `src`,
`let`, `out`) is a compile error. So `sin` always means sine; there is no silent
shadowing.

### Macros (per-voice MIDI, already normalized)

| Name         | Meaning                       |
|--------------|-------------------------------|
| `velocity`   | note-on velocity, `0..1`      |
| `mod_wheel`  | mod wheel (CC1), `0..1`       |
| `aftertouch` | channel aftertouch, `0..1`    |
| `pitch_bend` | pitch bend, `-1..1`           |
| `note`       | MIDI note number / 127        |
| `poly_at`    | polyphonic aftertouch, `0..1` |

### Context (per-voice, filled each block)

| Name        | Meaning                                                                                                                                                                                                                                                           |
|-------------|-------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------|
| `gate`      | `1` while the note is held, else `0`                                                                                                                                                                                                                              |
| `gate_on`   | `1` for the single block of note-on, else `0`                                                                                                                                                                                                                     |
| `age`       | seconds since note-on                                                                                                                                                                                                                                             |
| `cr`        | **control** rate in Hz — `sample_rate / block_size`, ~hundreds of Hz (device-dependent). **Not** the audio sample rate; a 48 kHz device yields `cr ≈ 750`, not 48000                                                                                              |
| `sr`        | **audio sample** rate in Hz — the device / render rate (e.g. 48000, or 44100 in the offline render). `sr / cr` is the block size. Use it to keep an audio-rate script portable instead of hardcoding a rate                                                       |
| `note_hz`   | the voice's current playing frequency in Hz — glide, pitch bend, and per-note vibrato included (not per-oscillator detune). AudioScript linearly reconstructs the block's start→end pitch per sample; a scripted oscillator tracks it with `phasor(note_hz)`, more faithfully than `mtof(note)` (which sees only the raw note number) |
| `beat`      | absolute transport position in beats (grows unbounded; `sin(beat * tau)` is a tempo-locked sine)                                                                                                                                                                  |
| `bar_phase` | phase within the current bar, `0..1` (4/4); wraps every bar                                                                                                                                                                                                       |
| `tempo`     | transport tempo in BPM (`tempo / 60` is beats per second)                                                                                                                                                                                                         |
| `playing`   | `1` while the transport is running, else `0`                                                                                                                                                                                                                      |

The transport vars (`beat`, `bar_phase`, `tempo`, `playing`) are global —
every voice sees the same value each block — so they drive tempo-synced
modulation: `out = (sin(bar_phase * tau) * 0.5 + 0.5) * playing` is a bar-locked
ramp that mutes when the transport stops.

### Constants

`pi`, `tau` (= 2π), `e`.

> **Source polarity matters.** Bound sources arrive normalized per the scaling
> contract: output ports are ±1 and macros are already normalized. You must know
> each source's polarity — e.g. an `lfo-1.out` is `-1..1` but an `env-1.out` is
> `0..1`. Parameter sources (`flt-1.cutoff`) arrive in `0..1`, mapped through the
> param's descriptor range+curve — see *Module addresses* above.

---

## Function catalog

All functions are written `name(args)`. Two tiers, distinguished only by whether
they carry per-voice state.

### Stateless — pure functions of this block's inputs

| Domain    | Functions                                                                                                                                                                                                               |
|-----------|-------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------|
| Range     | `abs(x)` · `sign(x)` · `min(a,b)` · `max(a,b)` · `clamp(x,lo,hi)` · `mod(a,b)` *(Euclidean remainder in `[0, \|b\|)`)* · `wrap(x,lo,hi)` *(periodic wrap into `[lo, hi)`)* · `fold(x,lo,hi)` *(triangle wavefolder)* |
| Rounding  | `floor(x)` · `ceil(x)` · `round(x)` · `trunc(x)` · `quantize(x,step)`                                                                                                                                                   |
| Power/exp | `pow(x,e)` · `sqrt(x)` · `exp(x)` · `log(x)`                                                                                                                                                                            |
| Trig      | `sin(x)` · `cos(x)` · `tan(x)` · `atan(x)` · `atan2(y,x)`                                                                                                                                                               |
| Shaping   | `tanh(x)` → hyperbolic tangent, the canonical soft-clip / saturation curve (e.g. `tanh(in * drive)` in an audio-rate script)                                                                                            |
| Interp    | `lerp(a,b,t)` · `mix(a,b,t)` *(alias of `lerp`)* · `smoothstep(a,b,x)`                                                                                                                                                  |
| Curves    | `sigmoid(x)` · `gauss(x)`                                                                                                                                                                                               |
| Musical   | `semis(x)` → `2^(x/12)` ratio · `mtof(m)` → Hz from a **raw MIDI note** (`mtof(69)` = 440 Hz; for the normalized `note` macro use `mtof(note * 127)`) · `ftom(hz)` → MIDI note from Hz (`ftom(440)` = 69) · `dbtoa(db)` → `10^(db/20)` linear gain · `atodb(g)` → `20*log10(g)` dB (floored at `-120` dB for `g <= 1e-6`) · `scale_snap(x, arr)` → snap semitones to a scale (octave-aware) |
| Polarity  | `unipolar(x)` → `x*0.5+0.5` (±1 → 0..1) · `bipolar(x)` → `x*2-1` (0..1 → ±1)                                                                                                                                            |
| Arrays    | `name[i]` index a const table (floor + clamp) · `len(name)` → element count (folds at compile time) · `table_lin(arr, pos)` → clamped linear lookup · `table_wrap(arr, pos)` → periodic wrapping linear lookup         |

> **Contextual call-position resolution (V2 extensions):** Newly added V2
> functions (`mod`, `wrap`, `fold`, `table_wrap`, `ftom`, `dbtoa`, `atodb`,
> `z1`, `prev`, `dc_block`) resolve in **call position** (`name(...)`) without
> globally reserving those spellings as variable names. Existing idioms like
> `state z1 = 0` or `let prev = s` remain valid alongside `z1(x)` / `prev(x)`.

`sqrt`/`log` of non-positive inputs and `x/0` are clamped (NaN-free), so dead
branches can't poison state. Array indexing and `len` operate on `arr` tables
declared in the header — see [Arrays](#arrays--const-lookup-tables).

### Stateful — carry a per-voice register

| Function             | Meaning                                                                                                                                                                                                                                                                                                      |
|----------------------|--------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------|
| `smooth(x, t)`       | one-pole (exponential) smoothing toward `x`, time constant `t` (`t <= 0` follows immediately for both constant and dynamic `t`, unified across Host and Portable Note in V2); a readable alias of `lag(x, t)`, especially for AudioScript `param` knobs |
| `lag(x, t)`          | one-pole (exponential) smoothing toward `x`, time constant `t` — decelerates near the target (`t <= 0` follows immediately) |
| `slew(x, up, down)`  | **linear** slew limiter / portamento — constant rate, `up`/`down` in **units per second** (separate rise/fall; negative or NaN rates clamp independently to `0`, freezing that direction) |
| `sah(x, trig)`       | sample-and-hold: latch `x` on a rising edge of `trig`                                                                                                                                                                                                                                                        |
| `accum(x)`           | integrator (running sum)                                                                                                                                                                                                                                                                                     |
| `accum(x, reset)`    | integrator that zeroes on a rising edge of `reset`                                                                                                                                                                                                                                                           |
| `delta(x)`           | change since previous step                                                                                                                                                                                                                                                                                   |
| `z1(x)` / `prev(x)`  | single-step unit delay: returns the previous step's `x` (initially `0`) and stores sanitized `x`. Uses 1 state cell. Control and Audio dialects only (rejected in `note_event`) |
| `dc_block(x)`        | first-order 10 Hz high-pass DC blocker (`y[n] = x[n] - x[n-1] + R * y[n-1]`, `R = exp(-2π·10/sr)`). Uses 2 state cells (precomputed `R` in rate-bound Core V2 audio). **AudioScript only** |
| `phasor(rate)`       | own ramp `0 → 1` at `rate` Hz (free-running)                                                                                                                                                                                                                                                                 |
| `phasor(rate, sync)` | ramp that resets to 0 on a rising edge of `sync` (phase-align to note-on / a clock)                                                                                                                                                                                                                          |
| `edge(x)`            | rising-edge detector                                                                                                                                                                                                                                                                                         |
| `counter(trig)`      | event count                                                                                                                                                                                                                                                                                                  |
| `pulse(div)`         | beat-bucket trigger for any `div > 0` (including `1`, `0.5`, `0.25`, and dynamic `div`). In Control/Audio (1 state cell), fires `1` on the first valid step (beat 0) and whenever `floor(beat / div)` changes (including backward seeks); `div <= 0` outputs `0` and invalidates the bucket. In `note_event` (stateless, 0 cells), evaluates `div > 0 && mod(beat, div) < min(1, div / 2)` |
| `rand([lo, hi])`     | seeded PRNG (latch per note via `gate_on`)                                                                                                                                                                                                                                                                   |
| `rand_smooth(rate)`  | smooth random LFO: band-limited wander in `[0, 1)`, new target every `1/rate` s. Unipolar — wrap in `bipolar(…)` for ±1 (e.g. pitch drift)                                                                                                                                                                   |
| `white()`            | per-block/per-sample seeded noise                                                                                                                                                                                                                                                                            |
| `delay_read(d, tap)` | causal linear-interpolated read from declared delay line `d` at `tap` samples in `[1, N]` (pre-write history; unwritten taps return `0`). **AudioScript only** |
| `delay_write(d, x)`  | statement staging sanitized `x` into declared delay line `d` at end-of-sample commit (exactly one `delay_write` per declared line). **AudioScript only** |

**Per-voice state.** Each voice gets its own register file. State resets on
note-on so a reused/stolen voice never leaks the previous note. **Exception:**
`rand`/`white`/`rand_smooth` *re-seed* (not zero) from
`hash(global_seed, voice_index)`, so simultaneous voices stay decorrelated
(stereo width) yet retriggers are deterministic.

**State footprint.** Most stateful ops use one register cell; the cap is 16. The
synced overloads `phasor(rate, sync)` and `accum(x, reset)` use **two** (the
value plus the previous block's trigger, for edge detection), and
`rand_smooth(rate)` uses **three** (phase + two segment endpoints). The synced
form is what lets a custom LFO phase-align to note-on (`phasor(r, gate_on)`) or to
the bar.

**Coefficient caching.** For `smooth`/`lag` in a **control-rate** script, when the
time argument is a *literal* (`50ms`) the smoothing coefficient is precomputed at
compile time and the audio thread runs a single multiply-accumulate. A time
*expression* costs a per-block coefficient computation. In an **AudioScript** the
coefficient depends on the device sample rate (the one-pole steps once per
sample), which is unknown at compile time, so it is always derived at runtime from
`sr` — a handful of ops plus one `exp` per sample. That is what keeps the
requested time constant exact at 44.1 kHz, 48 kHz, and in the offline render.

### Declared state cells (`state`)

For custom difference equations (IIR filters, feedback) the built-in stateful
ops aren't enough — you need to *name* your own memory. Declare a cell in the
header and assign it as a statement:

```
state y = 0          # one persistent cell, starts at 0
y = y + 0.1 * (in - y)   # write it (a one-pole lowpass)
out = y              # read it
```

- **Read** a bare `s` (returns the cell's current value); **write** `s = expr`
  (a statement, like `out =`). Reading `s` before its assignment in a block sees
  the *prior* value — exactly the `y[n-1]` an IIR needs.
- **Body order is significant.** `let`/`state`-assignment statements run top to
  bottom, so straight-line order gives correct recurrence semantics.
- Cells draw from the same **16-cell budget** as `lag`/`phasor`/… and reset to
  their declared finite compile-time constant initializer on note-on/reset (e.g.
  `state y = 0`, `state gain = 1`, `state phase = pi / 2`). Non-constant or
  non-finite initializers are compile errors.

### Bounded delay lines (`delay`, AudioScript only)

AudioScript supports fixed-length per-instance sample delay lines for comb
filters, Karplus-Strong, chorus, and feedback networks:

```yams
delay d[256]

let tap = delay_read(d, 128.5)
let y = in + tap * 0.5
delay_write(d, y)
out = y
```

- **Header declaration:** `delay name[N]` with a positive integer constant `N`.
  Caps: at most **4** delay lines and **16,384** total samples per script
  (per-instance history memory is explicitly accounted in Core V2's `GraphIr`
  memory budget).
- **Causal pre-write reads:** `delay_read(d, tap)` clamps `tap` to `[1, N]` and
  linearly interpolates pre-write history (`tap = 1` is the previous sample).
  Samples prior to the last note-on/reset read `0` via an O(1) valid-sample
  counter (no callback-thread buffer clear burst).
- **End-of-sample commit:** Every declared delay line must have **exactly one**
  `delay_write(d, expr)` statement in the body. Writes are staged and committed
  after all reads complete, so read/write statement ordering cannot create a
  zero-sample feedback loop.

### Declared parameter knobs (`param`)

Script and AudioScript modules can expose user-facing parameters directly from
their program. A declaration has this form:

```yams
param drive = 0.5 [0, 2] "Drive" "Input gain before saturation"
```

The default declaration is `param name = default`; the `[min, max]` range,
display label, and tooltip are optional and positional. Defaults and range
bounds must be compile-time constants. With no explicit range, the knob uses
`0..1`; with no label, the identifier is humanized for display.

A trailing `unit <token>` clause tags the knob's display unit, e.g.
`param cutoff = 1000 [20, 20000] "Cutoff" unit hz`. Recognized tokens are `hz`,
`db`, `percent`/`pct`, `ms`, `s`/`sec`, `st`/`semitones`, `cents`,
`oct`/`octaves`, `beats`, `bpm`, `samples`, and `ratio`; an unrecognized token
is simply unitless, so scripts stay forward-compatible.

Declared knobs are real module parameters: they appear on the faceplate and in
MCP discovery, persist with the patch, and can be automated or targeted by the
Mod Matrix and Mod Grid. The program reads the parameter by its declared name:

```yams
param rate = 2 [0.05, 20] "Rate" "Modulation rate in Hz"
param depth = 0.25

out1 = sin(phasor(rate) * tau) * depth
```

`param` is rejected in Mod Matrix and note-event scripts because those hosts do
not own module knobs. A Script or AudioScript program may declare at most 32
parameters.

AudioScript evaluates stateful functions once per sample. Wrap a rapidly
automated or modulated knob in `smooth` to remove block-edge steps, or use
`slew` when separate linear rise/fall rates are preferable:

```yams
param drive = 0.5 [0, 2]
let soft_drive = smooth(drive, 5ms)
out = tanh(in * soft_drive)
```

---

## Numbers, units, comments

- **Numbers:** `440`, `0.5`, `1.5e3`. Leading zero required (`0.5`, not `.5`).
- **Duration literals:** `50ms`, `1.5s`. These fold to **seconds** at compile
  time (`ms` × 0.001). Time is the only unit dimension. Use them anywhere a time
  argument is expected: `lag(mod_wheel, 50ms)`.
- **Comments:** `#` to end of line.

```yams
# own-line comment
out = lag(velocity, 50ms)   # trailing comment
```

---

## Canonical formatting (`yamsfmt`)

YAMS has exactly **one** canonical form — like `rustfmt`/`gofmt`, no config, no
opt-out. The persisted form is always canonical: the GUI editor formats on
commit, and the MCP author path stores formatted text. A parse error suppresses
formatting (the editor keeps your raw text + an error marker until it parses).
The formatter is idempotent: `fmt(fmt(x)) == fmt(x)`.

The rules you'll notice:

- 4-space indent, LF endings, one trailing newline, no trailing whitespace.
- One statement per line; `;` terminators removed.
- Header declarations (`src`, `arr`, `state`, `param`, and `delay`) remain in
  author order, followed by exactly one blank line and then the body (`let`,
  state assignments, and `delay_write`). Output assignments are kept in author
  order at the end of the body.
- One space around binary operators (`a + b`); unary tight (`-x`, `!c`);
  ternary `c ? a : b`; calls `f(a, b)` with no space before `(`.
- Numbers canonicalize via decimal `f64` display: `1.50` → `1.5`, `1.0` → `1`,
  `1E3` → `1000`, `50.0ms` → `50ms` (duration suffixes are lowercase `ms` / `s`).
- The formatter **never changes meaning** — it won't fold `2 * 3`; constant
  folding is the compiler's job.

---

## Examples

All of these parse and compile. The first batch is taken from the bundled
**"YAMS Script Demo"** example project.

```yams
# Velocity → filter, smoothed (lag) so it glides instead of stepping.
out = lag(velocity, 50ms)
```

```yams
# Pitch vibrato (LFO → detune); the mod wheel opens the depth.
src vib = lfo-1.out

out = vib * lerp(0.05, 0.4, mod_wheel)
```

```yams
# LFO gated by an envelope so the modulation tapers on release.
src lfo = lfo-1.out
src eg  = env-1.out

out = lfo * eg * 0.4
```

```yams
# A built-in 3 Hz resonance wobble (phasor + sin), strong only on hard hits.
let lfo2 = sin(phasor(3) * tau) * 0.5

out = velocity > 0.7 ? lfo2 : lfo2 * 0.2
```

```yams
# Slow auto-pan that widens as the note ages (smoothstep ramps it in over 1.5 s).
out = sin(phasor(0.3) * tau) * smoothstep(0, 1.5, age)
```

```yams
# Asymmetric slew (slow rise, fast fall) animating a filter drive.
src lfo = lfo-1.out

out = slew(lfo, 2, 8) * 0.4
```

```yams
# White noise on oscillator level — subtle amplitude shimmer / analog instability.
out = white() * 0.08
```

More patterns:

```yams
# Cross-source multiply — LFO depth scales with velocity (impossible with a
# scalar amount, which can only reference one source).
src lfo = lfo-1.out

out = lfo * velocity
```

```yams
# Intermediate locals + clamping a composite offset.
src lfo = lfo-1.out
src env = env-2.out

let depth = lerp(0.2, 1.0, velocity)
out = clamp(env * depth + lfo * 0.1, 0, 1)
```

```yams
# Stateful: smoothed mod wheel plus a per-note random offset latched at note-on.
out = lag(mod_wheel, 50ms) + sah(white(), gate_on) * 0.3
```

---

## Control-port scripts (the Script module)

The **Script** module is one control-rate YAMS program, not a rack of independent
script slots. It has four fixed CV inputs and four fixed CV outputs:

- `in1`, `in2`, `in3`, `in4` read the corresponding input-port values;
- `out1`, `out2`, `out3`, `out4` write the corresponding output ports;
- a bare `out = expr` is shorthand for `out1 = expr`.

One program can share `src` bindings, declared knobs, state, and local
calculations across several outputs:

```yams
param rate = 2 [0.05, 20] "Rate"
param depth = 0.5

let phase = phasor(rate)
let wave = sin(phase * tau)
out1 = wave * depth
out2 = unipolar(wave)
out3 = in1 * depth
out4 = in2 > 0.5 ? 1 : 0
```

At least one output assignment is required. Each output may be assigned at most
once, and only `out1..out4` exist. The four inputs and numbered outputs are
compile errors in a Mod Matrix or AudioScript program. Add another Script module
when independent program state or more ports are needed.

---

## Authoring scripts

### In the GUI

Open a Mod Matrix slot's **ƒx** editor, or open the editor on a Script,
AudioScript, or Note Grid Script node. The host selects the dialect. Live compile
status shows errors with line/column spans, and Apply stores canonical YAMS.

### Over MCP

Use `set_mod_matrix_script` to install or clear a program on a Mod Matrix,
Script, or AudioScript module. Despite the tool's historical name, the module id
selects the dialect:

| Field           | Meaning                                                                |
|-----------------|------------------------------------------------------------------------|
| `instrument_id` | instrument (0 = default)                                               |
| `module_id`     | Mod Matrix (`mmx-N`), Script (`scr-N`), or AudioScript (`asc-N`)       |
| `slot`          | 1-based: Mod Matrix `1..=16`; Script and AudioScript **must use `1`**  |
| `source`        | YAMS source text; an **empty string clears** the selected slot/program |

A compile error comes back with diagnostics (all errors, not just the first).
Read back installed scripts with `get_mod_matrix_routings` (Mod Matrix — a slot
with a script reports its `script` text and its offset is the script's `out`, not
`amount × source`) or with `get_module_info` (Script and AudioScript expose a
`scripts` array). For a Note Grid Script node, use `set_note_graph_script` after
creating the `NoteScriptTransform`; `get_note_graph` reads it back.
`get_yams_reference` returns this document over MCP.

---

## Limits and diagnostics

Scripts compile to a flat 3-address Register-VM bytecode with hard caps (a
script exceeding any cap is a *compile error* — never silently truncated; the
routing is kept inert until it compiles):

- 256 logical instructions, 256-register file (≤32 sources, ≤16 state cells, ≤16 locals, ≤64 eval stack depth)
- 32 source bindings, 32 nesting depth, 4 KiB source text, checked `u32` module instance numbers
- 16 arrays, 256 array elements total (across all `arr` declarations)
- 32 declared `param` knobs (Script and AudioScript modules only)
- 4 delay lines, 16,384 total delay samples (AudioScript only)

Diagnostics carry text spans and **all** errors are reported in one pass (better
for the editor and for tooling). Distinctions:

- An unknown **function** is an error.
- An unknown **module** (dangling `src`) is *not* — it's a zero-reading register
  (disable-and-keep).
- Binding a reserved name (`let sin = …`) is a compile error.

---

## Audio-rate scripts (the AudioScript module)

Everything above runs at **control rate** (one eval per block) and writes a
*modulation offset*. The **AudioScript** module runs the *same language* at the
**audio sample rate** — one eval per sample — and writes *audio*. That makes
per-sample DSP scriptable: waveshapers/folders, bitcrusher, ring-mod, custom
IIR/feedback filters. It's a per-voice graph node with stereo audio in/out ports
(`in_l`/`in_r` → `out_l`/`out_r`), wired by hand like any other module.

Audio-rate scripts unlock four extra pieces of grammar (compile errors in a
control-rate script):

- **Audio inputs** — `in` / `in_l` read the left input sample, `in_r` the right.
  (Mono `in` aliases the left channel; underscores because `-` is the subtract
  operator.) These tick **every sample**; all other sources (macros, context
  vars, module addresses) are resolved **once per block** and held constant.
- **`first_sample`** — `1.0` only at sample 0 of the note, `0.0` after. The
  audio-rate one-shot: use it to seed feedback state once instead of the
  per-block `gate_on` (which would re-fire for a whole block of samples).
- **`out.left` / `out.right`** — write the two output channels independently. A
  bare `out = expr` is mono (duplicated to both). Mix one form or the other, not
  both.
- **`state` cells** carry across *samples* (not blocks), so `s = s + a*(in - s)`
  is a true per-sample one-pole.

```
# Soft-clip drive (a tube-ish saturator)
out = tanh(in * 4)

# Per-sample one-pole lowpass with a seeded coefficient
state y = 0
y = y + 0.08 * (in - y)
out = y

# Stereo width (mid/side), seeding nothing — pure feed-forward
let m = (in_l + in_r) * 0.5
let s = (in_l - in_r) * 0.5
out.left  = m + s * 1.5
out.right = m - s * 1.5

# Scripted saw oscillator — `note_hz` tracks glide/bend, `phasor` is SR-portable
out = phasor(note_hz) * 2 - 1
```

**Cost.** Audio rate runs one eval **per sample** — tens to hundreds of times
the control-rate eval count (control rate is `sample_rate / block_size`, so the
ratio is the block size: ~64× at the 64-sample default, more for larger host
blocks). So an AudioScript's cost scales with polyphony and script length —
budget it. The scalar evaluator is
branchless straight-line bytecode, so a small waveshaper is a few % of a core
across full polyphony, while a heavy multi-state filter is a larger slice (see
`cargo bench -p synth_script --bench yams_audio`). Stability is the author's
responsibility: NaN/Inf is clamped to 0 at every state write, but an unstable
feedback loop can still run away in amplitude.

---

## Note-event scripts (the NoteScriptTransform module)

The **`note_event`** dialect runs the same language **once per note event**, as a
1-in/1-out note transform (a node in the Note Grid). Instead of a modulation
offset or audio, it reads the incoming note's fields and writes the outgoing
note's fields. It is stateless per event (the register file resets each event),
so a transpose or velocity curve is pure by construction.

It unlocks a distinct set of grammar (compile errors in any other dialect):

- **Note-field reads** — `note_pitch` (raw MIDI note 0–127, matching `mtof`'s
  convention), `note_vel` (velocity `0..1`), `note_dur` (duration in ticks; the
  engine passes `-1` when the note has no fixed duration — "plays until cut"),
  and `tick` (the current transport position in ticks).
- **`Value` inputs** — `in1`, `in2`, `in3`, `in4` read the module's four `Value`
  modulation input ports (e.g. an LFO shaping velocity).
- **Field writes** — `out.pitch`, `out.vel`, `out.dur`, `out.gate` (statements,
  like the audio dialect's `out.left`/`out.right`). At least one field write is
  required; a bare `out = …` and the stereo `out.left`/`out.right` are errors here.

**Pass-through.** A field the script does **not** write passes the source note's
value through unchanged (the runtime reports it as unwritten). So a script that
only writes `out.pitch` transposes while leaving velocity, duration, and gate
exactly as they came in.

**Sentinels and clamping are the consumer's job.** The script layer only
sanitizes NaN/Inf to 0 on each write; it does **not** clamp or interpret
sentinels. The note-graph module that runs the script applies those rules to the
written fields, **sentinel checks first, then clamping**: a negative `out.vel`
**drops** the note; a negative `out.dur` restores `None` ("plays until cut");
surviving positive values are then clamped to legal ranges (`out.pitch` rounds to
nearest and clamps to `0..=127`, `out.vel` to `0.0..=1.0`, `out.dur` to `≥ 0`,
`out.gate` to the gate-fraction range). There is **no `out_prob`** — probability
is not a writable field; roll a seeded drop into `out.vel = -1` instead.

**Limits.** A note-event script sees only the note event, so explicit
engine-graph modulation sources — macros, `module.member` references, and
context vars like `tempo`/`beat` — are **compile errors** (feed such signals
through `in1..in4` instead). `rand()` is seeded per note (it varies across notes
and ticks); other time-based ops (`lag`, `slew`, `accum`, …) do not integrate
across events (each event starts with fresh state and `dt = 0`), so prefer
stateless expressions. Note consumers differ on implicit context bindings
introduced by `pulse(div)` (implicit `beat`) and dynamic `lag` (implicit `cr`):
native V2 project Note preparation supplies `cr = 750` and `beat = tick / 960`
(so `pulse(div)` acts as a per-event beat-bucket predicate), V2 authored-runtime
Note binds `cr` internally and requires an explicit external `beat` binding, and
V1's `NoteScriptTransform` zeroes unsupported inputs. `out.gate` scales the
note's duration, so it has no effect on an until-cut note (one with
`note_dur == -1`); write `out.dur` for those.

```
# Transpose up an octave; leave everything else untouched.
out.pitch = note_pitch + 12

# Velocity shaped by an LFO on the first Value input.
out.vel = note_vel * (0.5 + 0.5 * in1)

# Halve the duration and force a staccato gate.
out.dur  = note_dur * 0.5
out.gate = 0.5
```

---

## Reference

- Compiler, 3-address Register VM, and `yamsfmt`: `crates/script` (`perty-script`)
- Sound Core integration: `crates/engine/src/script/` (`perty-engine`)
- Legacy V1 toolchain / evaluator: `crates/synth_script`, `crates/synth_core/src/script`
- Runnable demo: `cargo run -p synth_script --example demo`
- Bundled example project: `assets/examples/projects/YAMS Script Demo.ptz`
