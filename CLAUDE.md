# Project Instructions for Pertylizer Studio

## Scope and language

These instructions apply to the entire repository. More specific instructions
in a nested `CLAUDE.md` take precedence for files below that directory.
`AGENTS.md` and `GEMINI.md` symlink to `CLAUDE.md`.

All code, comments, UI strings, documentation, and commit messages are in
**English**.

## Project phase and compatibility

Pertylizer Studio is in active development (`0.0.0`). Internal and public code
APIs may be broken cleanly when they improve structure, simplicity, or
functionality — update all repository-local consumers in the same change.
Compatibility shims are not required unless requested.

Changing an existing persisted project/archive format or serialized meaning,
wire protocol, shipping dependency boundary, or introducing `unsafe` code
requires explicit discussion and approval. For persisted and wire contracts,
prefer a format or protocol version change and reject old or ambiguous input
explicitly rather than reinterpreting it silently.

## Workspace layout

| Directory | Package | Role |
|---|---|---|
| `crates/core` | `perty-core` | Pure domain units, counts, and identities (`thiserror` only) |
| `crates/script` | `perty-script` | YAMS script compiler, formatter, and real-time bytecode VM |
| `crates/engine` | `perty-engine` | Compiled real-time audio engine (Sound Core) |
| `crates/project` | `perty-project` | Canonical project document, operations, history, and archive format |
| `crates/render` | `perty-render` | Project lowering/compiler, live playback, observation, and offline jobs |
| `crates/files` | `perty-files` | Atomic project file I/O, session file authority, and crash recovery |
| `crates/studio` | `pertylizer-studio` | Desktop workstation frontend (`pert-ui`), CLI, and local MCP |

## Read before working in an area

| Area | Instructions |
|---|---|
| Studio and `pert-ui` | [crates/studio/CLAUDE.md](crates/studio/CLAUDE.md) |
| Architecture overview | [docs/architecture/README.md](docs/architecture/README.md) |
| Normative specifications | [docs/specs/README.md](docs/specs/README.md) |
| Architecture decisions | [docs/decisions/INDEX.md](docs/decisions/INDEX.md) |
| Roadmap and view priorities | [plans/ROADMAP.md](plans/ROADMAP.md) |
| Active Studio plans | [plans/studio/NEXT.md](plans/studio/NEXT.md) |
| Gates and verification | [docs/workflow/gates.md](docs/workflow/gates.md) |
| Review protocol | [docs/workflow/review.md](docs/workflow/review.md) |
| Before using the synth MCP server | [docs/workflow/mcp.md](docs/workflow/mcp.md) |

## Verification workflow

While iterating before a commit, run only the narrowest targeted test targets
or filters exercising the edited code (`cargo test -p <pkg> --test <target>
<filter>` or `--lib <module>::`).

Before committing, inspect `git status --short`, `git diff`, and
`git diff --cached`, and run the appropriate gate from
[docs/workflow/gates.md](docs/workflow/gates.md):

- Studio-only changes: `scripts/gate.sh studio`
- Core / workspace changes: `scripts/gate.sh full`
- Serialization / `serde_json` / lockfile changes: also `scripts/gate.sh json`

Stage only intended paths (`git add -- <path>...`), run
`git diff --cached --check`, and preserve unrelated worktree changes.

---

## Engineering invariants

### Shared contract ownership

Give each semantic rule one owner. Reuse existing definitions rather than
creating parallel allowlists, range checks, or type inference across Studio,
MCP, and rendering.

- Native patch fields start at
  [parameter_domains.rs](crates/project/src/authoring/parameter_domains.rs) and
  [parameter_fields.rs](crates/project/src/authoring/parameter_fields.rs). Edit
  [v2-parameter-domains.csv](crates/project/src/authoring/parameter_domains/v2-parameter-domains.csv)
  and run `python3 -B scripts/generate_v2_parameter_domains.py` for generated
  fields.
- Check live parameter availability against
  [live_parameters.rs](crates/render/src/owned_patch/jobs/live_parameters.rs),
  matrix targets in
  [targets.rs](crates/render/src/owned_patch/modulation/targets.rs), and
  automation conversion in
  [values.rs](crates/render/src/owned_patch/automation/values.rs).
- For cables, distinguish
  [catalog metadata](crates/project/src/authoring/presentation/ports.rs) from
  [voice signal resolution](crates/project/src/voice_signals.rs) and
  [native admission](crates/render/src/owned_patch/lower.rs). Keep direct cables
  and modulation routes distinct.
- When changing a shared rule, update affected consumers and test agreement in
  both directions, including rejected cases.

### Newtypes for domain concepts (critical)

Never use a raw primitive for a domain concept. Search `perty-core` and
`perty-project` first; a suitable newtype likely exists.

- Fields are private unless an external representation requires otherwise.
- Construction validates the domain invariant (`Result` / `TryFrom` for fallible
  input). Never silently replace invalid persisted, protocol, or user input.
- Clamp only when clamping is explicitly documented domain behavior.
- Expose named accessors (`as_f32()`, `as_u64()`, etc.) and implement only
  unit-meaningful arithmetic.

### State changes and errors

- Never discard a `Result` or boolean success value from I/O, serialization,
  command sends, state reconstruction, or persistence.
- Propagate failure, surface a diagnostic, or explicitly document why failure is
  harmless. Best-effort behavior must not silently leave engine or project state
  at a default or partial value.

### Serialized contracts

- Closed persisted schemas, manifests, receipts, and protocols use
  `#[serde(deny_unknown_fields)]`.
- Required fields do not use `#[serde(default)]`. Optionality is deliberate;
  preserve missing versus explicit `null` when meaningful.
- Add round-trip tests and rejection tests for unknown, missing, and invalid
  fields.
- Persisted output is deterministic: use canonical ordering before serialization
  and digesting.

### Numeric invariants and stable identity

- Reject non-finite floats and out-of-domain values at boundaries unless a
  documented saturating type owns that policy.
- Prefer `From` / `TryFrom` over `as` casts at domain boundaries. Use
  `total_cmp` when ordering floats.
- Keep stable IDs distinct from indices, counts, ordering positions, and sample
  or tick offsets via dedicated newtypes. Reordering a collection must not
  change what persisted references identify.

### Code style

- Use `Self` in `impl` blocks, not the type name.
- Use `thiserror` for error types; do not manually implement both `Display` and
  `Error`.
- Do not use `.unwrap()` or `.expect()` in production code.
- Use `pub(crate)` for internal types and minimize public API surface.
- Add `#[must_use]` to newtypes and builder methods.
- Do not add `unsafe` code without discussing it with the user first.
- Unit tests live in separate files (`foo/tests.rs` or `foo/tests/*.rs`),
  enforced by `scripts/check_test_placement.py`.

### Real-time safety

In `process()`, `render_quantum()`, and all audio-thread hot paths:

- No heap allocation (`Vec::push`, `Box::new`, `String::clone`, etc.).
- No blocking locks (`Mutex`, `RwLock`).
- No panics (`unwrap`, `expect`, unchecked indexing).
- No system calls, file I/O, or logging.
- Use preallocated buffers, atomics, lock-free queues, and `for` loops for DSP
  sample processing.

### Clippy exceptions

Pre-approved exceptions (narrowly scoped at the call site only):
`too_many_lines` for large `process()` functions, `cast_precision_loss` for
`usize` to `f32` in audio code, and `cast_possible_truncation` when proven to
fit.

## Repository tools

- **pert-ui wishlist:** Follow [crates/studio/CLAUDE.md](crates/studio/CLAUDE.md)
  for `pert-ui` findings and `plans/ui-tooling/README.md` ownership.
- **Search:** Use `rg` for text/file search and `ast-grep` (full name, not `sg`)
  for syntax-shape queries.
