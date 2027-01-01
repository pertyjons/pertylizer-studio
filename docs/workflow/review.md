# Independent review

Ask for an independent review when the user or a plan asks for one, and before a larger step is
merged. Other changes are read by their author.

1. The reader did not write the change, and is of another model family than the author. Codex
   and Antigravity read for Claude; Claude reads for them. If only the author's own family is
   available, say so in the commit message.
2. Commit first, and give the reader the commits, their purpose and what must stay unchanged.
   Tell it to read `AGENTS.md` first, to change nothing and to start no other reader.
3. Ask for faults that a user could meet and for broken rules, not for style or rare cases.
4. Read all findings before you act. Check each one against the code, fix what is real, and run
   the tests that cover it. Say which findings you did not follow, and why.
5. One round is enough. Read again only if a repair changed the real-time path, the file format
   or the conclusion.

Give a reader time: one that waits for the network uses no processor. Check that its answer is
not empty, since some readers exit with success after a refused command.

```bash
codex exec -s read-only -o codex.md - < task.txt
agy --settings '{"permissions":{"allow":["command(git)","read_file(*)"]}}' -p "$(cat task.txt)" > agy.md
```
