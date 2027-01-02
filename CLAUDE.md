# Project Instructions for Pertylizer Studio

## Scope and language

These instructions apply to the entire repository. More specific instructions
in a nested `CLAUDE.md` take precedence for files below that directory.
`AGENTS.md` and `GEMINI.md` symlink to `CLAUDE.md`.

All code, comments, UI strings, documentation, and commit messages are in
**English**.

## Project phase

Pertylizer Studio is in active development (`0.0.0`). Code APIs and the `.ptz.zip` project file
format may be broken when that makes things simpler or better; update every use in the same change.
No compatibility shims.

When a breaking change to the project format or what a saved value means lands, bump the archive
version so older files are refused cleanly (ADR-0121), and update the bundled example songs and
test fixtures together with the change. If compatibility with an older version is ever needed
later, build a separate converter rather than keeping compatibility readers in the application.
Ask before you change the project format at plan level, the MCP protocol, or a shipped dependency,
and before you add `unsafe`. Refuse a file that is too old or unclear; never read it in another way
without saying so.

Prefer the simple solution. Do not add code, checks or documents for cases that a user will not
meet, and remove what nothing uses.

## Workspace layout

| Directory | Package | Role |
|---|---|---|
| `crates/core` | `perty-core` | Values that several crates share, by area: units, MIDI, module choices |
| `crates/script` | `perty-script` | YAMS script compiler, formatter and bytecode VM |
| `crates/engine` | `perty-engine` | Compiled real-time audio engine |
| `crates/project` | `perty-project` | Project document, operations, history and archive format |
| `crates/render` | `perty-render` | Project to plan, live playback, observation and export |
| `crates/files` | `perty-files` | Saving, opening and crash recovery |
| `crates/studio` | `pertylizer-studio` | Desktop application (`pert-ui`), CLI and local MCP |

## Read before working in an area

| Area | Document |
|---|---|
| Studio and `pert-ui` | [crates/studio/CLAUDE.md](crates/studio/CLAUDE.md) |
| How the parts fit together | [docs/architecture/README.md](docs/architecture/README.md) |
| Rules: what the program does | [docs/specs/README.md](docs/specs/README.md) |
| Decisions: why | [docs/decisions/README.md](docs/decisions/README.md) |
| Roadmap | [plans/ROADMAP.md](plans/ROADMAP.md) |
| Active Studio plans | [plans/studio/NEXT.md](plans/studio/NEXT.md) |
| Checks before a push | [docs/workflow/gates.md](docs/workflow/gates.md) |
| Independent review | [docs/workflow/review.md](docs/workflow/review.md) |

## Checks

While you develop, also before a commit and a local merge, run only the tests that cover the change.
Before a push, run `scripts/gate.sh full`. Do not run it earlier unless the user asks.

Before a commit, look at `git status` and the diff. Stage only what belongs to the change, and leave other changes in the
worktree alone. When a change makes a rule or another document untrue, correct it in the same
commit.

---

## Code rules

### One owner for each rule

Reuse existing definitions instead of making a second list, range check or conversion.

- Parameter fields start at
  [parameter_domains.rs](crates/project/src/authoring/parameter_domains.rs) and
  [parameter_fields.rs](crates/project/src/authoring/parameter_fields.rs). For generated fields, edit
  [v2-parameter-domains.csv](crates/project/src/authoring/parameter_domains/v2-parameter-domains.csv)
  and run `python3 -B scripts/generate_v2_parameter_domains.py`. A `moved_range` there lets every
  source move the setting while it plays, if its kernel reads it from the prepared record.
- What can be changed while playing:
  [live_parameters.rs](crates/render/src/owned_patch/jobs/live_parameters.rs). Matrix targets:
  [targets.rs](crates/render/src/owned_patch/modulation/targets.rs). Automation values:
  [values.rs](crates/render/src/owned_patch/automation/values.rs).
- Cables: [ports.rs](crates/project/src/authoring/presentation/ports.rs) describes them,
  [voice_signals.rs](crates/project/src/voice_signals.rs) resolves them, and
  [lower.rs](crates/render/src/owned_patch/lower.rs) admits them. Cables and modulation routes are
  different things.

### Newtypes

Do not use a raw primitive for a domain concept. Look in `perty-core` and `perty-project` first; the
type probably exists. Fields are private, and construction checks the value. Do not silently replace
invalid input, and clamp only where that is the documented behaviour. An ID is not an index, a count
or a position. Give newtypes and builder methods `#[must_use]`.

### Errors

Do not discard a `Result` or a success flag from I/O, commands or saving. Pass the failure on, show
it, or write why it is harmless. Use `thiserror`. No `.unwrap()` or `.expect()` in production code.

### Saved data

Types that are saved or sent use `#[serde(deny_unknown_fields)]`, and required fields have no
`#[serde(default)]`. Test that a value survives a round trip and that unknown, missing and invalid
fields are refused. Write in a fixed order. Refuse numbers that are not finite.

### Real-time safety

In `process()`, `render_quantum()` and everything else on the audio thread: no allocation, no locks,
no panics (`unwrap`, `expect`, unchecked indexing), no I/O, no system calls and no logging. Use memory that was prepared, atomics and
lock-free queues.

### Style

- Use `Self` in `impl` blocks, `pub(crate)` for internal types, and `From`/`TryFrom` rather than `as`
  between domain types.
- Unit tests live in separate files (`foo/tests.rs` or `foo/tests/*.rs`), which `scripts/gate.sh`
  checks.
- A comment says what the code cannot say itself, in few words.
- Clippy exceptions are allowed at the place that needs them: `too_many_lines` for a large
  `process()`, `cast_precision_loss` for `usize` to `f32` in audio code, and
  `cast_possible_truncation` when the value is known to fit.

## Tools

- Findings about `pert-ui` go where [crates/studio/CLAUDE.md](crates/studio/CLAUDE.md) says.
- Search text with `rg` and code shapes with `ast-grep` (full name, not `sg`).
