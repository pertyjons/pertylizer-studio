# Rules

What Pertylizer Studio does and must keep doing, in short. Each rule has a number that code and
tests can name, for example `SOUND-INV-016`. A number is not used again for another rule.

| Area | Prefix |
|---|---|
| [Sound engine](spec-sound-core-render-contract.md) | `SOUND` |
| [Host profile and limits](spec-host-profile-and-render-limits.md) | `HOST` |
| [Host I/O](spec-host-io-lifecycle.md) | `IO` |
| [Recording](spec-recording-takes-and-commit.md) | `TAKE` |
| [Identity](spec-project-stable-identity.md) | `PID` |
| [What is saved where](spec-project-state-boundaries.md) | `STATE` |
| [Edits, undo and saving](spec-application-operations.md) | `APP` |
| [Project file](spec-project-format-envelope.md) | `FORMAT` |
| [Local MCP](spec-mcp-delivery.md) | `MCP` |

When a change makes a rule untrue, change the rule in the same commit. Write what the program does,
in a few sentences. Why it does so belongs in the [decisions](../decisions/README.md), if it needs
saying at all.
