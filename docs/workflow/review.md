# Independent review

## Who may perform an independent review

This governs every [gate row](gates.md#gate-selection) that requires an independent review. A
targeted ordinary Rust change receives author diff review instead.
A reader qualifies by two properties rather than by being a named tool:

1. **It did not author the change.** A reader holding the session context in
   which the change was written has memory of what you meant and cannot
   independently review it.
2. **It is a different model family from the author.** Fresh context removes
   the memory; a different family removes the shared blind spot. Both are
   required, because an author has judged its own findings correct where only
   the other family caught the error.

Pick the reader you are not:

| Author | Reader | Command |
|---|---|---|
| Claude Code | Codex | `codex review --uncommitted` |
| Codex | Claude Code | the invocation [below](#invoking-claude-code-as-an-independent-reader) |
| Gemini CLI | Codex, or Claude Code | either of the above |

Claude Code's `/code-review` skill may fan the review out to subagents rather
than running it inline, which the no-delegation clause below forbids, so it must
not be used as the reader here. Invoke Claude Code directly instead: the tool
allowlist omits the subagent tool and `--disable-slash-commands` keeps the skill
from being reached, so neither is left to the reader's discretion.

The exact invocation and the five details it depends on are in
[the invocation section](#invoking-claude-code-as-an-independent-reader). Use it as written and
check its exit status.

The root instructions require authors and invoked readers to follow this
protocol. Two rules apply to every review.

- **The reader performs the review itself and does not delegate it.** An
  invoked reader must not start a third agent to review on its behalf. Doing so
  returns the review to the author's family and can recurse between the two.
- **If no qualifying reader is available**, property 1 still binds: run the
  review with a reader of the author's own family. That is an approved gate
  exception, not an independent review, and it satisfies the [gate table](gates.md#gate-selection)
  requirement only as a waiver. Name the waiver and why no qualifying reader
  was available in the commit message. The waiver is unavailable for a merge to
  `main` and for a release; those stop until a qualifying reader is available.

Read and report the findings before acting on them. One independent review
covers one declared high-risk scope; a separate design and uncommitted review
are not both required when the same read can inspect the final artifact. Follow
the [review and design protocol](#review-and-design-protocol). Re-run every gate
command affected by a repair. Reapply the [gate table](gates.md#gate-selection) to the repair and rerun
the complete gate for changes to build or release behavior, cross-configuration
contracts or dependencies covered by the complete gate row. Reuse a passing
local JSON matrix after repairs that leave the code, tests, fixtures and
dependency resolution covered by the [local matrix rules](gates.md#json-feature-union-matrix-gate)
unchanged. CI selects its checks separately.

## Review and design protocol

Reviews are load-bearing: they catch false behavioral claims, contradictions,
uncontrolled measurements, and contract holes that compilation cannot find.
They must remain independent and bounded.

1. **Frame the design before building.** For a measurement, durable decision,
   or phase acceptance criterion, write the falsifier and ask *what would make
   this wrong?* An independent design consultation is required only when the
   method has an unresolved asymmetry or the choice crosses a safety boundary.
2. **Do not ask the reviewer to author the frames.** A reader who wrote the
   constraints cannot independently review them.
   `plans/v2/PROCESS.md` requires a reader who did not author the durable
   change; that is property 1 and it is the floor. Property 2 above is this
   file's additional requirement and applies to every review it gates.
3. **A criterion must be falsifiable.** State the observable symmetry,
   threshold, artifact, or failure that can violate it.
4. **Verify factual claims while drafting.** Check them against the code or the
   command's actual output; do not infer facts that are cheap to inspect.
5. **Self-audit every repair.** Search for renamed or renumbered references,
   recount changed totals, and reread for contradictions introduced by the
   repair.
6. **Reread only boundary-sensitive repairs.** A focused independent reread is
   required when a repair changes the reviewed conclusion, contract, evidence
   method, safety boundary, or code in admission, scheduling, identity,
   concurrency, persistence, protocol, or the real-time path. Other repairs use
   author self-audit and affected tests. A reviewer may explicitly mark a
   finding as requiring a focused reread. Never restart a broad review merely
   because a repair is semantic.
7. **State the stopping rule.** A false claim, internal contradiction, or
   contract hole that an implementer cannot fill blocks acceptance. A request
   for optional implementation detail does not.

Do not diagnose a reader process (`codex`, `claude -p`) as hung from zero CPU
usage alone: a healthy client may sleep while waiting for network work. Over a
bounded observation period, inspect process state, elapsed time, wait channel,
output progress, and the `rchar` delta in `/proc/<pid>/io`. Interrupt or retry
only when the process has exceeded a reasonable deadline and the combined
evidence shows no progress.

## Invoking Claude Code as an independent reader

When the author is Codex or
Gemini CLI and the reader is Claude Code, invoke it exactly like this:

```bash
set -o pipefail
{ set -e
  git status --short --untracked-files=all
  printf '\n=== staged ===\n';   git diff --cached
  printf '\n=== unstaged ===\n'; git diff
} | claude -p \
  "Review this uncommitted change against CLAUDE.md's invariants. The status
   block lists untracked files; open them yourself. Report defects only. Do
   not fix anything." \
  --tools "Read,Grep,Glob" --disable-slash-commands \
  --strict-mcp-config --mcp-config '{"mcpServers":{}}'
```

Check the exit status. Five details are load-bearing:

- **Staged and unstaged go separately.** `git diff` alone omits the index, and
  `git diff HEAD` alone can render as empty when a staged edit is changed back
  in the worktree — the commit would then be reviewed without its own content.
  Emitting both is the same rule `CLAUDE.md` already applies before a commit. The
  status block with `--untracked-files=all` covers the third case, new files,
  which no diff carries.
- **MCP is switched off.** `--tools` restricts only the built-in set; the
  servers in `.mcp.json` still load, and `.claude/settings.local.json`
  preapproves mutating `synth` calls such as `save_project`. `--strict-mcp-config`
  with an empty `--mcp-config` is what removes them. Verified: the reader then
  reports no `mcp__` tool at all.
- **The allowlist omits the shell.** `Bash` is not read-only here:
  `.claude/settings.local.json` preauthorizes `git add` and `git commit`, so a
  reader holding `Bash` can write. `Read`, `Grep` and `Glob` are enough to open
  the untracked files the status block names.
- **No `--permission-mode plan`.** The reader then needs a tool the allowlist
  withholds and cannot finish. The allowlist is already the write barrier, and
  omitting the subagent tool is what enforces the no-delegation rule.
- **`set -o pipefail` and `set -e`.** Without both, a failure while collecting
  the change set is masked by the reader's own success, and an empty or partial
  review passes the gate. Measured: the guarded pipeline exits non-zero when
  collection fails and zero when it succeeds.
