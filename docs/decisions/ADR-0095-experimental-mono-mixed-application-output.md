# ADR-0095: Experimental mono mixed application output

| Field | Value |
|---|---|
| ID | ADR-0095 |
| Status | Accepted |
| Phase | 9 |
| Created | 2026-10-19 |
| Last reviewed | 2026-10-19 |
| Related | ADR-0077, ADR-0080, ADR-0088, ADR-0090, ADR-0094, EVD-0027 |
| Supersedes | — |
| Superseded by | — |

## Durable boundary

The default-off mixed application route needs a declared output-layout and
retirement contract before admitting a mono device. The existing half-sum law
is already decided in ADR-0080. This record extends its consumer boundary to
the experimental application; it changes no saved project, protocol, dependency,
default feature, production admission or physical qualification.

## Verified premises and options

The saved-project lowerer already inserts `MASTER_MONO` after `MASTER_METER`
for a Mono profile. Instruments, inserts and the master tap remain stereo.
EVD-0027 and the continuous saved-host controls exercise mono mixed rendering,
but do not select capacities for the application's 4096-frame callback ceiling.
The isolated compiled application's capacity gate remains EVD-0025's separate
consumer. Treating that result as a new mono selection would be unsupported.

Keeping the mixed application stereo-only leaves an unnecessary functional
refusal. Folding device samples outside the graph would hide the conversion
from its resource accounting. Selecting the existing explicit-node lowerer
preserves one declared sound law and the same owning bridge.

## Decision

1. Only `v2-mixed-app`'s separately selected software route may additionally
   prepare a Mono output profile. Stereo remains admitted. Unknown layouts,
   channel counts outside one/two, unknown rates and unsupported rates refuse
   before installation. The isolated compiled route retains stereo admission.
2. Lowering inserts the existing explicit terminal half-sum node and retains
   `MonoOutputFold` as a visible fidelity diagnostic. The callback constructs a
   block with the actual one/two-channel shape; the owner validates it against
   its prepared layout. Neither the switch nor validation silently folds audio.
3. A malformed or mismatched mixed callback silences the entire output, clears
   its rendered acknowledgement and latches the existing terminal failure.
   Returning to the correct shape cannot clear it. Stream reconfiguration still
   uses the existing stop, prepare, activate and resume lifecycle.
4. Raw note recording and master monitoring keep ADR-0094's ownership and
   budgets. The tap is stereo before the terminal fold and fade, not emitted
   mono device samples. Captured arrival stamps and sound receipts do not gain
   physical timing qualification from the output layout.
5. Returning a partially fading mono owner finishes only quiescent ownership
   accounting on control, with a correctly shaped preallocated discard block.
   Those discarded samples cannot publish a rendered acknowledgement or become
   capture/monitor evidence. Retired owners are still reclaimed off callback.
6. This adds functional mono admission under the existing provisional mixed
   limits. It does not reuse stereo callback timing observations as mono
   measurements, select production capacities or enable external PCM input.

## Falsifiers and stopping rule

The actual mono application output must equal ADR-0080's terminal half-sum of
an independently rendered asymmetric stereo application without replacements at four rates
and irregular callback sizes including 4096. A guard must observe unequal left
and right samples whose mean differs from either channel; copying one channel
must not pass. The unchanged kernel's
[literal integration vectors](../../../crates/synth_engine_v2/tests/stereo_to_mono.rs)
retain the full-range/extreme-value arithmetic proof. Both software sources, a complete
raw take and fresh pre-fold stereo tap reads must remain functional. Compatible
edits must retain their sound epoch; a changed-voice reset must replace it and
reopen a nonempty current-plan tap. Closing an actually observed partial fade
must join successfully. Shape mismatch must latch silence in both directions;
unsupported layouts must not install. Callback probes must count neither
allocation nor deallocation, including edit and retirement boundaries.

A false sound or qualification claim, changed isolated compiled admission,
hidden narrowing, stale monitor acknowledgement or ownership defect blocks
acceptance. Optional implementation detail does not. The complete repository
gate and an independent final uncommitted review precede acceptance and commit.

## Specification update and review

The current contract is in `spec-host-io-lifecycle.md`'s experimental mixed
application section. Earlier rehearsal records and stereo observations remain
historical evidence with their original scopes. The
[application controls](../../../crates/pertylizer/src/lowering/tests/mixed_mono.rs)
pass at all four candidate rates. The complete 24-command repository gate and
41 documentation-checker controls passed; affected checks reran after repairs.
Independent fresh read-only Claude reviews covered the implementation and
contract, followed by focused rereads of the final documentation and asymmetric
reference repair. No blocking finding remains. Acceptance is limited to this
software output contract and does not accept Phase 9 or production qualification.
