# V2 project

Start at [Core V2](../../docs/architecture/README.md) and follow the current slice
in [the roadmap](../../plans/ROADMAP.md) to the applicable specification.

Check the root serialized contract and approval rules before editing readers
or writers. Update `perty-render`, `perty-files` and Studio in the same change.
Run `scripts/gate.sh full`, and `scripts/gate.sh json` for serialization or
dependency changes. The standalone probes under `tests/fixtures` use separate Cargo
workspaces. See the [complete gate](../../docs/workflow/gates.md#gate-selection).
