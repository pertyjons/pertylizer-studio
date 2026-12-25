# MCP-00 compatibility record

Checked 2026-12-16 on Linux x86_64 with Rust 1.100.1, starting at `7de0b836`.
Compare the locked SDK and macro pair 3.1.4 with 3.15.0, the latest stable
pair listed in the crates.io index at kickoff. See the [decision](README.md#2026-12-16-decision).

## Dependency scope

The root owns the version and `transport-io`. The two packages share the SDK's
default server and macro features. Only `synth_mcp` requests
`transport-streamable-http-server`. Compare the set of activated rmcp features
before and after centralization with each package resolved separately.

```sh
cargo tree --locked -p pertylizer-studio -e features -i rmcp
cargo tree --locked -p synth_mcp -e features -i rmcp
```

Both sets matched their respective baselines on 3.1.4 with an unchanged lockfile.
A combined build can unify the two feature sets.

In an isolated copy, selecting 3.15.0 also added jiff, jiff-core, jiff-static,
tinyvec and unicode-normalization to the lockfile. The first V1 build rejected
deprecated `ServerInfo` under the repository warning policy. For the comparison
only, use `ServerConfig` in both server implementations. Both aliases refer to
`InitializeResult` in rmcp 3.15.0 (`src/model.rs`, lines 1403 and 1431).

## Catalog changes

Compared parsed tool descriptors by name over stdio with a 2025-11-25
handshake and separately with 2026-07-28 discovery. All four Studio
descriptors matched. Across the 220 V1 tools, 34 output schemas gained 57
required field occurrences, counting each location in each tool separately.
The properties still permit null. Input schemas and names matched.
For example, a successful `create_pattern` item contains a numeric `id`
and an explicit null `error`. The wire test checks that removing either key
fails validation and that null is allowed. Fields intentionally skipped by
the serializer retain their own coverage in
output schema tests (`pertylizer@3363410e:crates/synth_mcp/src/server/tests/output_schema.rs`).

## SDK audit

Paths below are relative to the published crates. A temporary Rust probe
inspected generated tool descriptors and serialized a structured result using
each version. These results confirm the existing audit concerns (`pertylizer@3363410e:plans/TODO.md#67-structured-tool-output-outputschema--structuredcontent`).

| Check | 3.1.4 | 3.15.0 | Consequence |
|---|---|---|---|
| Error flag | rmcp `src/model.rs:3963` | rmcp `src/model.rs:4429` | `structured` sets `isError` false even for a payload containing `success: false`. Use explicit application outcomes. |
| Duplicate content | rmcp `src/model.rs:3963` | rmcp `src/model.rs:4429` | The same value appeared as text and structured data. Bound inspection responses. |
| Dry run | rmcp `src/handler/server/router/tool.rs:159,560` | Same locations | Source inspection found handler and metadata, with no route-level parse-only hook. Keep independent batch validation. |
| Schema inference | rmcp-macros `src/tool.rs:9–54,250` | Same locations | `Json<u32>` and `Result<Json<u32>, String>` published schemas. Return-type aliases for both omitted them. Keep catalog tests. |

An isolated SDK server returned a 1 MiB text value. The client then timed out
a delayed call after 100 ms, sent cancellation and decoded the next PNG and WAV
content blocks byte for byte. EOF ended the process successfully. This passed
with stdio on both versions and Linux `stdio_pipes` on 3.15.0. It measures
neither throughput nor playback support in clients. Keep any transport switch
separate. For future jobs use resources to fetch outputs and progress to
report ongoing work. Neither replaces a revision-pinned job receipt.

## Client and protocol comparison

The candidate adds the default feature names `chrono` and `skill-digest`
to both package resolutions. Studio alone still excludes the HTTP server.
The following results come from local probes against the two SDK pairs.
Run Studio with `--mcp --connection-lab` and V1 with `--headless` for stdio.
The HTTP probe used the V1 bridge with a null audio host and `serve_http` on
an isolated loopback port.

| Startup and catalog | 3.1.4 | 3.15.0 |
|---|---|---|
| `initialize` requesting 2025-11-25 | 2025-11-25, no hints | Same |
| `initialize` requesting 2026-07-28 | 2026-07-28 with hints | 2025-11-25, no hints |
| `server/discover` with 2026-07-28 per-request metadata | 2026-07-28 supported with hints | Same |

These rows held for both stdio servers and V1 HTTP. V1 returned
`ttlMs: 600000` and `cacheScope: private` when hints applied. Studio returned
`0` and `public`. Discovery advertises supported versions. Each modern request
carries its version. The V1 handshake change reproduced the old catalog test
failure on 3.15.0 before splitting the two paths. The relevant SDK entry point
is `src/service/server.rs`, `negotiate_protocol_version` at line 469 in 3.1.4
and line 530 in 3.15.0.

- Claude Code 2.1.348 and Codex CLI 0.177.4 discovered four Studio tools
  and 220 V1 tools on each SDK, including V1 via HTTP. Both used
  `server/discover` and 2026-07-28 request metadata over stdio. The Studio subprocess needs the desktop
  display environment. The initial isolated Codex launch without it failed
  before the first reply. Passing the display environment fixed startup.
- On V1 HTTP, Claude Code used discovery with 2026-07-28 metadata and Codex
  requested and negotiated 2025-06-18 with `initialize`. A temporary loopback
  relay recorded the requests. Both clients called Studio `v2_project` and
  V1 `get_version` on the tested transports with each SDK. The Codex app server
  received direct tool requests. A local scripted model response selected
  those calls in Claude Code. The MCP client and servers ran normally.
- Direct JSON-RPC probes listed fields, read and wrote node 42's
  `/frequency` at 437 Hz, rejected a stale attempt at 439 Hz and confirmed
  the committed revision and value on both SDKs. Studio module tests covered
  replacement and cancellation. A temporary candidate mailbox test cancelled
  a queued write before dispatch and dropped an unread reply after commit.
  The first left the revision unchanged. The second retained the changed
  value and revision. This isolates delivery from socket timing.
- The 3.15.0 Linux pipe probe also returned a progress notification with
  the supplied token before cancellation. Client resource listing and SDK
  progress checks do not qualify a production job service.

Repeat the repository checks with `cargo test --locked -p pertylizer --test mcp_wire_contract`
and `cargo test --locked -p pertylizer-studio --bin pertylizer-studio mcp::`.
The SDK probes and client harnesses were temporary, outside the shipping builds.
