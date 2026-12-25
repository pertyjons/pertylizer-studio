# MCP-02 local service checks

[ADR-0109](../../docs/decisions/ADR-0109-local-mcp-delivery.md) resolves the
client model. Follow the [local delivery specification](../../docs/specs/spec-mcp-delivery.md)
for new service work. Existing Studio and V1 endpoints are unchanged.

## Evidence and remaining gates

EVD-0030 (`pertylizer@3363410e:plans/v2/evidence/phase-10e/EVD-0030-local-delivery.md`) tests
selected parts of the admission and output policy using synthetic work and real
Linux pipes. The probe treats edit authority as one bit for both routes.
It cannot verify separate direct and UI-only authorization or establish a
production memory bound. Its input padding models retained bytes, excluding
framing, member objects, headers and interpreter overhead. A refused offer
models an unavailable internal slot. The prototype does not stage a 33rd
wire frame, send a denial at capacity or test trickling output. Its fresh
connection to the same synthetic owner tests isolation only. Real stdio
attachment requires a new process.

For each new service surface, test the actual SDK and host with
a stalled reader, trickling writes, cancellation, input flood, connection
loss and stale session. Test simultaneous GUI edits for shared owners. Reject unbounded parsing,
buffering or task creation, owner blocking, cross-session effects and
privilege escalation through discovery, batch or UI input. Verify the
[oscillator cases](oscillator.md) for each enabled route. Explicit approval
of protocol and shipping changes remains separate. MCP-03a starts with
read-only inspection. Capture needs its own asset limits and cleanup
tests. MCP-03b requires proof that each input consequence is authorized.
Jobs require a separate bounded worker, cancellation, receipt and result
retention design before MCP-05 can expose them.

Run the [mailbox checks](../../crates/studio/src/mcp/tests/delivery_checks.rs)
with `cargo test --locked -p pertylizer-studio --bin pertylizer-studio delivery_checks::`.
They exercise today's Studio mailbox directly. The first of two edits with
the same expected revision wins, the second fails stale, and queued reads see
the commit. A full queue refuses the next request, drains and accepts work
again. Dropping the endpoint closes the channel. Dropping a reply receiver
before dispatch suppresses an edit. Dropping it after delivery leaves the
edit intact. Replacing the open document before dispatch leaves both unchanged.

These are in-process checks. They do not prove transport backpressure,
revocation, worker shutdown, grants or headless operation. Reject the design
if a blocked writer stalls the owner, a rejected request mutates state, a
fresh process inherits prior session grants or ordered reads overtake
commits. Require transport tests for those cases before exposing the service.
The Phase 10E gates (`pertylizer@3363410e:plans/v2/master-plan.md#phase-10e-v2-mcp-design-and-service-integration`)
including P10C-R001 and P10C-R003 remain in force.

## Linux read-only host

On 2026-12-16 the operator separately approved the Linux read-only
`--mcp-read --project FILE` protocol with explicit grants for `v2_project`
and `v2_analyze_pattern`, and the Linux Studio dependency on workspace
rustix 1.1.6 for descriptor access and polling. MCP-06 uses the existing
rmcp version. See the [launch example](../../crates/studio/README.md#read-a-v2-archive-over-mcp-on-linux).
The launcher owns one exclusive anonymous pipe pair. The process claims
it once. Revocation ends the connection. There is no client registration
counter, reattachment or transferable primary. The open instance and
revision bind reads to one immutable snapshot. No GUI, shared mutable
owner, external mutation, live observation or worker job is admitted.
The remaining checks above still apply before adding those capabilities.

The [tool inputs](../../crates/studio/src/mcp/local.rs)
are closed objects. Unknown or ungranted tools return -32602. A second
initialize returns -32600. Invalid tool arguments return an error result.
Structured tool errors use `invalid_selection`, `invalid_cursor`,
`analysis_unavailable` or `unavailable` (authority lost). An oversized
reply becomes -32603 with the original ID. On failure stderr distinguishes
an abandoned staging frame from an admitted but undelivered request.
Unread pipe and read-ahead bytes are outside staging. Leave both pipes open
until the last reply has arrived.

The host uses one of the 32 permitted reservations. It reads no further
frames until the previous reply reaches the OS. One-way notifications
between requests have no pending work to cancel. A pipe hangup abandons
unread data. The framing limit is 64 KiB including newline. The input
reader has 4 KiB of read-ahead. Each pipe is limited to 1 MiB at startup.
Before decoding, the reader limits the combined count of opening brackets,
opening braces, colons and commas to 1,024 bytes, including those inside
strings. String request IDs are limited to 128 bytes. Malformed or
over-budget input closes the session. One bounded channel each way
connects the reader to rmcp. A missing SDK reply times out after five
seconds. Encoded replies use at most 16 KiB including newline. A short
or blocked write starts a separate five-second deadline. Progress never
resets it. These limits describe the transport and message shape, not
total project or process memory. The single decoded request is limited
by those pre-parse counts (at most 1,025 JSON values and 64 KiB of source
string data), with serde_json's default recursion check. No decompression
or binary payload decoding occurs on the wire. Tool result construction
uses at most 32 pattern IDs or 12 pitch classes and the fixed chord
vocabulary. No note array is copied into the response.

Run `cargo test --locked -p pertylizer-studio --test local_mcp` for the
real [subprocess checks](../../crates/studio/tests/local_mcp.rs).
Run `cargo test --locked -p pertylizer-studio --bin pertylizer-studio mcp::local::`
for cursor isolation, file preservation and bounded writes.
