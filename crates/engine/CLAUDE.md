# V2 engine

Start at [Core V2](../../docs/architecture/README.md) and follow the current slice
in [the roadmap](../../plans/ROADMAP.md) to the applicable specification.

Check admission, scheduling and real-time boundaries before editing.
Keep callback work bounded and follow the root real-time rules.
Verify V1 consumers as specified by the [core gate](../../docs/workflow/gates.md#gate-selection).
When changing the EVD-0016 dependency closure, run the
[evidence gate](../../docs/workflow/gates.md#gate-selection).
