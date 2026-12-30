# Core V2 Architecture

These documents describe the target shape and dependency direction. They are
explanatory, not normative: current implementation contracts live under
[`../specs/`](../specs/README.md), and durable rationale lives in
[`../decisions/`](../decisions/README.md).

Start with:

- [Project Core](project-core.md) — canonical authored state and assets;
- [Application Core](application-core.md) — operations, revisions, history and saving;
- [Sound Core](sound-core.md) — compiled plans and bounded rendering.

Current priorities are in [`plans/ROADMAP.md`](../../plans/ROADMAP.md).

```text
GUI / MCP / CLI / importers -------.
             |                     |
             v                     v
      Application Core          compiler
      /       |                    |
     v        v                    v
Project Core                Sound Core plan
     |                             |
     v                             v
Project I/O           host audio / offline output
```

Host configuration, runtime session state, exports, and telemetry are adjacent to
the canonical project document; none becomes persisted truth merely because a
frontend can observe it.
