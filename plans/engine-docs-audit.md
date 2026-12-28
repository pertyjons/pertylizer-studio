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
124 invariants:

- `APP`: 0 of 7 cited
- `FORMAT`: 0 of 7 cited
- `HOST`: 22 of 23 cited; not cited: 008
- `IO`: 6 of 6 cited
- `JOB`: 21 of 21 cited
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
