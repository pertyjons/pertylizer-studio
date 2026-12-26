# Settings design review · 2026-12-26

Reviewed [S1 and S2](settings-spec.md) against `4c67ee2`.
The reviewed Git blob is `96565acede6a84cf4d47a3aeca64d53a93a142d8`.
Line references below refer to that draft. These are review findings, pending
resolution. Both readers read the root and Studio AGENTS.md before inspecting
the diff directly.

## Claude Code

Claude identified five blockers.

| Draft lines | Finding | Decision needed |
|---|---|---|
| 26–27, 64–67 | The transport headphones button already switches output on and off in [shell.rs](../../crates/studio/src/app/shell.rs#L121). | Preserve that action, choose a separate Settings entry and define output enablement across documents and probes. |
| 93–95, 107–109, 176–179 | Requiring a proven callback bound could exclude currently usable devices. | Establish evidence before S2 approval, cover partial and total loss of support, and test oversized callbacks. |
| 10–11, 114–118, 127–131 | Document replacement recreates workers. Ownership across replacement and quit is incomplete. | Specify the application owner, generation lifetime and transitions for dirty drafts, probing, saving and shutdown. |
| 150–154 | Preserving invalid audio preferences leaves the next restart unresolved. | Define session recovery and explicit file replacement, then test the original bytes and restart. |
| 119–126 | The queue already has a 500 ms stall check. The proposed two seconds exclude blocking backend calls. | Define which fault wins and what users see during slow open or shutdown. |

Other findings cover appearance save retries and dirty state (41–42, 58–59),
Panic and application shortcut routing (45–46), lab isolation (154–155),
missing regression cases (159–162), the test level before or after output
gain (120) and the wording of zoom controls (52). Claude could not verify
external CPAL or pert-ui sources. Review changes to lifecycle, persistence
and admission again before acceptance.

## agy

agy identified seven blockers. Several overlap with Claude's findings.

| Draft lines | Finding |
|---|---|
| 16–18, 93–95, 133–138 | Reconcile the buffered PCM sink and [Linux callback custody](../../docs/decisions/ADR-0063-linux-cpal-callback-custody.md) with the host capability and lifetime requirements. |
| 26–27 | Keep the existing transport switch operable. |
| 10–11, 25–32 | Specify native versus in-workspace window ownership, layout changes, replacement and close handling. |
| 45–46 | Resolve application command precedence while keeping Panic available. |
| 104–118 | Serialize device access across per-document playback and recording owners, including replacement during a probe. |
| 119–126 | Define the test signal measurement point and coordinate the stall checks. |
| 147–155 | Provide an explicit recovery action even when the displayed defaults are unchanged. Define lab isolation. |

Additional findings concern font dialog conflicts, zoom wording, modified
comma, capture and map-key playback coverage, UI validation and negative
tests for recording interruption, identity ambiguity and failed persistence.

## Author assessment

Retain the existing audio toggle and use the menu as the primary route.
Resolve window lifetime and command routing before S1. Before S2, establish
how the current output path can meet the host requirements and specify
recovery without losing user data. The peak ceiling alone is compatible
with attenuation. Specify the measurement point so the test is reproducible.
The two stall checks can coexist if their triggers and precedence are explicit.
The original draft body remains unchanged.
