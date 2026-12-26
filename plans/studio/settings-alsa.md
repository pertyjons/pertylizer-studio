# Settings S2.0 — Linux output admission

Local evidence · 2026-12-26 · Studio's buffered PCM output only

## Negotiation and callback limit

The three device facts in [HOST-INV-003 and HOST-INV-005](../../docs/specs/spec-host-profile-and-render-limits.md)
are rate, layout and maximum block size. Studio renders ahead on a worker.
The device callback consumes interleaved stereo frames from that worker's
bounded ring. The callback never executes a render plan. Keep the worker's
block, the engine quantum and the device callback size separate.

The version-specific basis for admitting an opened stream is
[ADR-0063](../../docs/decisions/ADR-0063-linux-cpal-callback-custody.md).
The pinned CPAL 0.18.2 ALSA backend in src/host/alsa/mod.rs does the following.

- Query stereo float32 output ranges and choose an advertised rate. ALSA
  sets the format, exact rate and channel count (1511–1518). The Near period
  request at 1636 may be rounded. Read back the committed period via
  StreamTrait::buffer_size (1451–1453).
- The same period read from ALSA (395–430) sizes the transfer allocation
  (870) and the slice handed to process_output (1219–1239). The callback
  gets exactly one period of interleaved samples. This backend-specific
  property establishes the bound once the stream opens, even if the
  pre-open range was unknown. The generic CPAL estimate cannot do that.
  Reject a zero or out-of-policy period. Enforce the bound before consuming
  any PCM. On violation silence the whole buffer, latch a distinct terminal
  scalar fault, stop consuming PCM and retire the stream. Never resume the
  failed epoch. Put the stream under retirement ownership immediately after
  build, before any fallible query including the period readback.
- Stream drop wakes and joins its worker (1390–1399). Studio retains the
  lease and callback tokens until retirement. Its fault queue and frame
  storage outlive the stream. The workspace uses ringbuf 0.6.1. Compared
  with the ADR's 0.6.0, src/rb/shared.rs adds index checks and reference
  traits and src/wrap/caching.rs bounds observation by Clone. The split
  owners still share the allocation and the last owner clears the buffer.
  Recheck on changes to either version or host. Preserve quarantine.

## Silent probe

Two fresh processes enumerated CPAL outputs on Linux. For each of the
following logical endpoints, try stereo float32 at 48, 44.1 and 96 kHz,
request 256 frames and backend default separately, write silence for
120 ms and compare the largest callback to the reported period. Values
in each cell are in rate order. The observations check the source reading,
without establishing the bound independently.

| ALSA endpoint | Fixed 256 | Default period | Decision |
|---|---|---|---|
| default (PipeWire) | 256, 256, 256 | 512, 512, 512 | Keep System default and automatic negotiation |
| pipewire | 256, 256, 256 | 512, 512, 512 | Selectable logical server endpoint when present and unique |
| null | 256, 256, 256 | 240, 220, 480 | Test sink only, discards audio |
| front:CARD=PCH,DEV=0 | Busy | Busy | Capability query refused, no stream tested |

All opened combinations matched. No default combination loses support under
the proposed bound. Preserve the existing automatic candidate order, including
fallback after a rejected trial. An explicit period requires an exact match.
Only compare and persist logical endpoint IDs that survive re-enumeration.
The system default may change its underlying hardware. PipeWire routes to
its own configured device. Never claim these IDs identify physical hardware.
Numeric card aliases, ambiguous matches and unverified hardware identities
are unsuitable for persistent selection. No physical unplug or listening
evidence was obtained. Do not disconnect another application's device.

## Integration checks

Before each admission re-resolve the endpoint and re-query the combination.
No automatic alternate endpoint on loss. Report the first terminal cause,
mute, retire, and require a new explicit start. Keep capture interruption
and project recovery independent of future callbacks. Exercise the silent
device smoke test, malformed buffers, callback loss and retirement cases.
These checks do not qualify physical latency or native input timing.

Repeat with `cargo test -p pertylizer-studio --bin pertylizer-studio settings_endpoint_periods -- --ignored --nocapture`.
The repeatable test follows the negotiator's candidates for the three logical
routes. The separate busy front device check was manual.
