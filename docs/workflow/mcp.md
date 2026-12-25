# Pertylizer MCP server

The repository's `synth` MCP server is available at
`http://127.0.0.1:9850/mcp`. Gemini CLI configuration is in
`.gemini/settings.json`; Claude Code configuration is in `.mcp.json`.

## MCP feedback is mandatory

This feedback rule applies only to Pertylizer's own `synth` MCP server at the
endpoint above, not to egui inspection or unrelated MCP servers.

Whenever a `synth` call errors, returns an unexpected result, is awkward to use,
lacks a needed tool, or has a confusing or incomplete schema or description,
stop and report:

- the exact tool, arguments, and error or response;
- why it obstructed the task and any workaround required;
- a concrete improvement such as validation, clearer documentation, a missing
  field, an array variant, or a new tool.

Do not silently work around a `synth` MCP shortcoming; identifying these gaps is
part of the task.
