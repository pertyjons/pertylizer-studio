# One MCP interface

Status: **postponed** by the maintainer on 2026-12-30. Nothing here is approved for
building. Until it is, `--mcp`, `--mcp-ui` and `--mcp-read` stay as they are.

## What the maintainer has said

- One MCP interface is enough.
- A client should be able to do everything in it, including opening projects.

## Today

| Mode | What it can do |
|---|---|
| `--mcp` | Finds the nodes of the open project. Reads and changes their parameters. |
| `--mcp-ui` | Linux. Operates the window, takes pictures, measures the audio that Analyze shows. Opens and saves projects through the menus. `--project` opens a copy. |
| `--mcp-read` | Linux. Reads one project without a window: an overview, and an analysis of a pattern's notes. Needs flags that grant each. |

The split comes from earlier decisions
([ADR-0109](../../docs/decisions/ADR-0109-local-mcp-delivery.md),
[ADR-0110](../../docs/decisions/ADR-0110-lab-ui-automation.md)), not from a known
technical limit.

## Proposal

`--mcp` is the only mode. The client starts Studio with its window.

| Area | Tools |
|---|---|
| Projects | New, open, save, save as and the recent projects. |
| Reading | Overview, tracks, patterns, instruments, parameters and note analysis. |
| Editing | Parameters, song name and tempo first. Then notes, clips, tracks and modules. Every edit can be undone in Studio. |
| Sound | Play, stop, measure and export WAV. |
| Window | What `--mcp-ui` offers. |

- `--mcp-read`, `--mcp-ui` and the grant flags go. Whoever starts `--mcp` trusts the client.
- `--mcp` works on the user's own file, not on a copy.
- New and Open refuse while there are unsaved changes, unless the client asks to discard them.

Build it in two steps: first merge the modes and add projects, song name and tempo, then
add the other edits and the sound tools.

## To decide or find out first

1. Approve the change of the tool protocol, and replace or amend ADR-0109 and ADR-0110.
2. Whether reading a project without a window is still needed.
3. Whether the window tools can work on Windows and macOS. Today they need Linux.
4. Whether trials should still open a copy, as `--mcp-ui --project` does.
