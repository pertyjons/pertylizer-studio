# Verification Gates

Select the smallest gate that covers the changed risk. While iterating before a
commit, run only targeted tests (`cargo test -p <pkg> --test <target> <filter>`
or `--lib <module>::`).

## Gate selection

| Change | Command |
|---|---|
| Studio UI / frontend only (`crates/studio/`) | `scripts/gate.sh studio` |
| Core crates (`core`, `script`, `engine`, `project`, `render`, `files`), workspace config, or merge to `main` | `scripts/gate.sh full` |
| `crates/project` serialization/format, `serde_json`, `Cargo.toml` dependencies, or `Cargo.lock` (other than matching `pert-ui` rev updates) | Also `scripts/gate.sh json` |

A change to documents only runs `python3 -B scripts/check_docs.py`. It checks that links, file
paths, line numbers, `ADR-` and `*-INV-` numbers exist, and that
the sources contain each name that a specification cites. It cannot check that a
text is true: when you change a rule, read the invariant and the records that describe it.

CI also compiles the workspace and its tests for `x86_64-pc-windows-msvc`. After a change
to a `cfg(target_os)` condition, or to an item that only Linux code uses, run
`cargo check --workspace --all-targets --target x86_64-pc-windows-msvc`. It needs the Rust
target only, and runs nothing on Windows.

## Commands

- `scripts/gate.sh studio`: test placement (`ast-grep`), documentation references (`scripts/check_docs.py`), `cargo fmt --all --check`, Studio Clippy (`-D warnings`), and Studio tests.
- `scripts/gate.sh full`: test placement, documentation references, `scripts.test_json_matrix`, formatting, full workspace build/Clippy/tests, `cargo doc --workspace --no-deps`, `--no-default-features`, `--all-features`, MSRV (`1.101.0`), and `serialization_probe` Clippy + MSRV.
- `scripts/gate.sh json`: runs the 8-way `serde_json` feature-union matrix against the independent `serialization_probe` consumer.

## UI visual & pilot checks

- `python3 -B scripts/ui/check_visual.py`: compares fresh Studio CPU captures against `crates/studio/visual/*.png`.
- `python3 -B scripts/compare_renders.py BASE NEW`: renders the bundled projects with two Studio release binaries and reports each one that sounds different. Run it when a change to the engine or renderer must not change the sound.
- `python3 -B scripts/ui/check_ui.py`: runs the full Studio UI pilot and builds a local HTML review report.
