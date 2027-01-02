# Pertylizer Studio

These instructions add to the repository's root `CLAUDE.md` for work under this
directory. `AGENTS.md` and `GEMINI.md` here are symlinks to `CLAUDE.md`.

## Source layout

Follow [plans/studio-code-structure.md](../../plans/studio-code-structure.md).

- Unit tests live in their own files: `foo.rs` declares `#[cfg(test)] mod tests;`
  and the tests live in `foo/tests.rs` (or `foo/tests/*.rs`).
  The gate rejects `#[test]` inside production source.
- Use `foo.rs` with `foo/` for new modules, never `mod.rs`.
- Aim for 100–300 lines in a file and question one above 400. A coherent file
  may be longer.

## Window size

Design for windows from 1280 × 720 logical pixels at 100% zoom. A user can make a
window smaller, but nothing has to fit or look good there. Do not add code, tests or
review fixes for smaller windows, and remove such code when it is in the way.

## Check pert-ui first

Before building a general UI component, inspect the `pert-ui` facade in `../pert-ui`,
extras, examples, and gallery. Prefer an existing control or composition.
If custom work remains necessary, document the gap, local responsibility, and
an observable check in
[plans/studio/pert-ui-integration.md](../../plans/studio/pert-ui-integration.md).
Update that inventory on dependency changes. Record framework gaps below.

## pert-ui wishlist

For the [UI tooling plan](../../plans/ui-tooling/README.md#repository-ownership),
`pert-ui` handles framework development independently. The only permitted change
in its checkout is an update to `plans/ui-tooling/README.md`. Record findings
for that plan there, using the known development checkout when working from a
temporary clone. If the plan is unavailable or read-only, report the finding to
the user. Skip the wishlist instructions below.

For other Studio work, record concrete `pert-ui` bugs, missing capabilities, and
improvements in `WISHLIST.md` at the root of the `pert-ui` checkout used by
Studio (normally `../pert-ui` beside the Pertylizer Studio checkout). This file
is local to that checkout and ignored by Git. If working in a temporary clone,
use the known development checkout. If it cannot be located, or the session is
read-only, report the finding to the user. Create the wishlist file when first
needed inside an existing `pert-ui` checkout.

- Write new requests in English. Include the requester, request date
  (YYYY-MM-DD), and status `Open`. Describe the task, what happened, its impact,
  the desired behavior, and an observable check. Include reproduction steps for
  bugs.
- When revisiting the workflow, check unresolved requests for implementations or
  further fixes. Record the implementation reference and mark such entries
  `Implemented, awaiting verification`.
- Run the request's check in the original workflow. Append the date, tester,
  observed result, reliability, and fit. Mark the entry `Verified` when the check
  passes and the result meets the workflow need. Otherwise use
  `Needs follow-up` and describe what remains.
- Append follow-ups to the original entry. Preserve its history and leave
  unknown requester or date details in older entries unspecified.
