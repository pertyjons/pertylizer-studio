# V2 Normative Specifications

Specifications describe the current contract that implementation and tests must follow. They are created when a
subsystem is sufficiently decided to need one coherent normative description.

Examples expected during the migration include:

- core invariants and dependency boundaries;
- Project Core document and identity model;
- Application Core operation and revision contract;
- Sound Core graph, compiler, and render-plan contract;
- Project Format V2 and asset contract;
- host I/O, clock, latency, and admission contract;
- observation and long-running job contracts.

Do not create speculative placeholder specifications. Until a specification is
created and backed by accepted ADRs, accepted individual decisions remain the
applicable guidance. `ROADMAP.md` defines outcomes and order, not implementation
semantics.

## ADR versus specification

- An ADR records **why** a choice was made and what alternatives were rejected.
- A specification records **what** the system must do now.

When an accepted decision changes behavior, update the current specification in the same change. Preserve the old
reasoning in its ADR rather than retaining several competing versions of a living specification.

## Status vocabulary

- `Draft` — the contract is incomplete or still depends on unresolved ADRs;
- `Current` — the normative contract backed by accepted decisions;
- `Superseded` — replaced in full by another named specification.

Only a `Current` specification constrains implementation. A superseded
specification remains at its stable path and links to its replacement.

## Required specification shape

Copy ../templates/spec.md (`pertylizer@3363410e:plans/v2/templates/spec.md`). Each specification includes:

- status and last-reviewed date;
- scope and explicit non-goals;
- terminology and related accepted ADRs;
- normative invariants using unambiguous language;
- public/domain types and ownership boundaries;
- lifecycle, timing, failure, and diagnostic behavior;
- real-time and resource constraints where applicable;
- conformance tests and unresolved questions.

Use `spec-<short-kebab-case-name>.md`. A specification has no numeric identifier,
but it has a permanent, globally unique uppercase invariant prefix registered
below. Invariants use `<PREFIX>-INV-NNN`, for example `SOUND-INV-001`, so a test,
diagnostic, ADR, or review never cites an ambiguous bare `INV-1`. Neither the
file name nor invariant prefix is reused; prefer preserving the stable file name
when its display title changes.

## Specification register

| Specification | Invariant prefix | Status | Scope |
| --- | --- | --- | --- |
| [Host profile and render limits](spec-host-profile-and-render-limits.md) | `HOST` | Current | The immutable preparation input a render plan is admitted against: field set, defaults, ownership, admission failure, and the `ResourceReport` |
| [Sound Core render contract](spec-sound-core-render-contract.md) | `SOUND` | Current | The experimental compiler, plan, runtime state, arena, and render invariants through Phase 2 |
| Project lowering and fidelity (`pertylizer@3363410e:plans/v2/specs/spec-project-lowering-and-fidelity.md`) | `LOWER` | Current | What the V1-to-V2 lowerer must produce, how an outcome's fidelity is derived, and what may be claimed about a lowered render |
| [Host I/O lifecycle](spec-host-io-lifecycle.md) | `IO` | Current | Device configuration, connection generations, callback retirement, interruption and recovery |
| [Recording takes and commit](spec-recording-takes-and-commit.md) | `TAKE` | Current | Performed-data custody, pairing, timing projection, pass storage, bounded finalization and atomic commit requirements |
| [Project stable identity](spec-project-stable-identity.md) | `PID` | Current | Project-local identities, allocation history, copy/import and full logical seed identity |
| [Project state boundaries](spec-project-state-boundaries.md) | `STATE` | Current | Canonical authored/editor ownership, track/source/channel bindings and separate runtime/service state |
| [Application operations](spec-application-operations.md) | `APP` | Current | Atomic mutation, instance-qualified revisions, operation results and save/open boundaries |
| [Project format envelope](spec-project-format-envelope.md) | `FORMAT` | Current | All-project ZIP compression, strict version dispatch, canonical assets and conversion/open policy |
| [Long-running jobs](spec-long-running-jobs.md) | `JOB` | Current | Immutable canonical/legacy job capture, shared lifecycle/progress, cancellation, publication, custody resolution and retained results under ADR-0028 |
| [Local MCP delivery](spec-mcp-delivery.md) | `MCP` | Current | Single-client service authority, bounded delivery and disconnect behavior |

Add a row when creating a specification and check that its prefix is unique
before allocating invariants.

Use domain newtypes in all proposed Rust interfaces. Raw primitives may appear only for arithmetic, serialization
internals, or external wire boundaries.
