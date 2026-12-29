#!/usr/bin/env bash
# Run from any directory. Select scope before running checks.
set -euo pipefail
cd "$(dirname "$0")/.."

usage() {
    echo 'Usage: scripts/gate.sh studio|json|full' >&2
    exit 2
}

test_placement() {
    python3 -B scripts/check_test_placement.py
}

docs() {
    python3 -B -m unittest scripts.test_check_docs
    python3 -B scripts/check_docs.py
}

[[ $# == 1 ]] || usage
case "$1" in
  studio)
    test_placement
    docs
    cargo fmt --all --check
    cargo clippy -p pertylizer-studio --all-targets -- -D warnings
    cargo test -p pertylizer-studio
    ;;
  json)
    cargo test -p perty-engine --test crate_boundary -- --ignored
    ;;
  full)
    test_placement
    docs
    python3 -B -m unittest scripts.test_json_matrix
    cargo fmt --all --check
    cargo build --workspace
    cargo clippy --workspace --all-targets -- -D warnings
    cargo test --workspace
    cargo doc --workspace --no-deps
    cargo check --workspace --all-targets --no-default-features
    cargo check --workspace --all-targets --all-features
    cargo +1.101.0 check --workspace --all-targets
    cargo clippy --locked --manifest-path crates/project/tests/fixtures/serialization_probe/Cargo.toml --all-targets -- -D warnings
    cargo +1.101.0 check --locked --manifest-path crates/project/tests/fixtures/serialization_probe/Cargo.toml --all-targets
    ;;
  *) usage ;;
esac
