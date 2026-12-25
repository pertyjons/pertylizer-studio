# V2 engine

Start at [Core V2](../../plans/v2/README.md) and follow the current slice
in [NOW.md](../../plans/v2/NOW.md) to the applicable specification.

Check admission, scheduling and real-time boundaries before editing.
Keep callback work bounded and follow the root real-time rules.
Verify V1 consumers as specified by the [core gate](../../docs/workflow/gates.md#core-rust-gate).
When changing the EVD-0016 dependency closure, run the
[evidence gate](../../docs/workflow/gates.md#core-v2-evidence-gate).
