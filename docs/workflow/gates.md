# Verification gates

While you develop, run only the tests that cover the change, so that each round is quick. That is
enough for a commit and for a merge to the local `main`: `cargo test -p <pkg> --test <target>
<filter>`, or `--lib <module>::`. Before a push, run the full gate.

## Gate selection

| When | Command |
|---|---|
| Development, a commit or a local merge | The tests that cover the change |
| Documents | `python3 -B scripts/check_docs.py` |
| A push | `scripts/gate.sh full` |

`scripts/gate.sh studio` checks only the Studio package, for when a wider check is wanted before then.

The gate checks where unit tests lie, references in documents, formatting, Clippy and tests.
`full` does so for the whole workspace and also builds the API documentation.

`check_docs.py` checks that what a document refers to exists. It cannot check that a text is
true: when you change a rule, read the texts that describe it.

CI runs `full` and compiles the workspace for Windows. After a change to a `cfg(target_os)`
condition, or to an item that only Linux code uses, run
`cargo check --workspace --all-targets --target x86_64-pc-windows-msvc`. It needs the Rust
target only, and runs nothing on Windows.

## Sound and pictures

- `python3 -B scripts/compare_renders.py BASE NEW` renders the bundled projects with two
  release builds of Studio and reports each one that sounds different. Run it when a change to
  the engine or the renderer must not change the sound.
- `python3 -B scripts/ui/check_visual.py` compares fresh pictures of Studio with
  `crates/studio/visual/*.png`.
- `python3 -B scripts/ui/check_ui.py` runs the chosen tests of the user interface and builds a
  local HTML report.
