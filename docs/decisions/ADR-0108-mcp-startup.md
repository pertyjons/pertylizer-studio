# ADR-0108: MCP startup negotiation and output schemas

| Field | Value |
|---|---|
| ID | ADR-0108 |
| Status | Accepted |
| Phase | 10E |
| Created | 2026-12-16 |
| Last reviewed | 2026-12-16 |
| Related | ADR-0039 |
| Supersedes | — |
| Superseded by | — |

The maintainer approved the change to existing MCP startup during MCP-00.
The [SDK comparison](../../plans/mcp/sdk-compatibility.md) reproduced the conflict
between the 3.1.4 handshake and the 3.15.0 implementation. Keeping the pin
would preserve a handshake for a protocol revision that uses per-request
metadata. Both tested clients already use discovery over stdio.

Use the [Studio startup contract](../../crates/studio/README.md)
for existing Studio and V1 endpoints. When `initialize` requests 2026-07-28,
return 2025-11-25 and omit catalog cache hints. With `server/discover` and
2026-07-28 request metadata, retain the modern catalog hints. The
V1 wire tests (`pertylizer@3363410e:crates/pertylizer/tests/mcp_wire_contract.rs`)
must reject either a wrong negotiated version or lost modern cache hints.
A client requiring the newer version must use the modern startup path.

The maintainer also approved the V1 output schema correction found during
catalog comparison. Describe serialized responses, including required keys
that can carry null. Omitting such a key must fail validation. A field
skipped by the serializer must still permit omission. This changes discovery
metadata without changing tool inputs or the application payload types.

Service delivery, authorization, project semantics and the required
successor to ADR-0039 remain open.
