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

## Commands

- `scripts/gate.sh studio`: test placement (`ast-grep`), `cargo fmt --all --check`, Studio Clippy (`-D warnings`), and Studio tests.
- `scripts/gate.sh full`: test placement, `scripts.test_json_matrix`, formatting, full workspace build/Clippy/tests, mixed-transfer and mixed-source rehearsal checks, `cargo doc --workspace --no-deps`, `--no-default-features`, `--all-features`, MSRV (`1.101.0`), and `serialization_probe` Clippy + MSRV.
- `scripts/gate.sh json`: runs the 8-way `serde_json` feature-union matrix against the independent `serialization_probe` consumer.

## UI visual & pilot checks

- `python3 -B scripts/ui/check_visual.py`: compares fresh Studio CPU captures against `crates/studio/visual/*.png`.
- `python3 -B scripts/ui/check_ui.py`: runs the full Studio UI pilot and builds a local HTML review report.
