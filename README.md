# Pertylizer Studio

Pertylizer Studio is a modular synthesizer workstation built around a canonical
project model, a deterministic real-time compiled audio engine (Sound Core), the
YAMS scripting language, and a native `pert-ui` desktop frontend.

> **Provenance:** Split from the frozen Pertylizer V1 repository
> (`https://github.com/pertyjons/pertylizer`) at commit
> `3363410e5a4d2c0711e72c2583e325606ede256b`. Full historical records and V1
> reference code remain in that repository.

## Workspace structure

| Directory | Crate | Responsibility |
|---|---|---|
| `crates/core` | `perty-core` | Pure domain units, counts, and identities (`thiserror` only) |
| `crates/script` | `perty-script` | YAMS script compiler, formatter (`yamsfmt`), and real-time bytecode VM |
| `crates/engine` | `perty-engine` | Compiled real-time audio engine (Sound Core) |
| `crates/project` | `perty-project` | Canonical project document, Application operations, history, and `.ptz.zip` archive codec |
| `crates/render` | `perty-render` | Owned-patch compiler, live playback, observation/analysis, and offline render jobs |
| `crates/files` | `perty-files` | Atomic project file I/O, session file authority, and crash recovery |
| `crates/studio` | `pertylizer-studio` | Desktop workstation (`pert-ui`), CLI, and local MCP server |

## Quick start

```bash
# Run Pertylizer Studio (default workspace member)
cargo run

# Run a specific interactive lab
cargo run -- --connection-lab
cargo run -- --phrase-lab
cargo run -- --tracker-lab
cargo run -- --arrangement-lab
cargo run -- --note-grid-lab
cargo run -- --note-fx-lab
cargo run -- --mod-grid-lab

# Open an existing project
cargo run -- --project "assets/examples/native-projects/Escape from Stockholm.ptz.zip"

# Render a project offline to WAV
cargo run -- --render-wav "assets/examples/native-projects/Escape from Stockholm.ptz.zip" out.wav 48000 15360
```

## Verification

```bash
# Fast Studio gate
scripts/gate.sh studio

# Complete workspace gate (formatting, test placement, Clippy, tests, docs, MSRV, probe)
scripts/gate.sh full

# 8-way serde_json feature-union matrix
scripts/gate.sh json
```

## Documentation

- [Architecture overview](docs/architecture/README.md)
- [Normative specifications](docs/specs/README.md)
- [Architecture decision records](docs/decisions/INDEX.md)
- [YAMS scripting guide](docs/yams.md)
- [Studio user & developer guide](crates/studio/README.md)
- [Active Studio work](plans/studio/NEXT.md)

## License

MIT — see [LICENSE](LICENSE).
