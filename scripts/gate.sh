#!/usr/bin/env bash
# The checks before a push. See docs/workflow/gates.md.
set -euo pipefail
cd "$(dirname "$0")/.."

case "$*" in
  studio) scope=(-p pertylizer-studio) ;;
  full) scope=(--workspace) ;;
  *) echo 'Usage: scripts/gate.sh studio|full' >&2; exit 2 ;;
esac

# Unit tests live in tests.rs, *_tests.rs or a directory with such a name.
misplaced=$(grep -rlE '^\s*#\[(\w+::)*test\b' crates/*/src --include='*.rs' |
    grep -vE '/(\w+_)?tests(/|\.rs$)' || true)
if [[ -n $misplaced ]]; then
    printf 'Move these unit tests to their own files:\n%s\n' "$misplaced" >&2
    exit 1
fi
python3 -B -m unittest -q scripts.test_check_docs
python3 -B scripts/check_docs.py
python3 -B scripts/generate_v2_parameter_domains.py --check
# --all would also check pert-ui, which is a path dependency.
cargo fmt --check
cargo clippy "${scope[@]}" --all-targets -- -D warnings
cargo test "${scope[@]}"
if [[ $1 == full ]]; then
    cargo doc --workspace --no-deps
fi
