//! Which crates and dependencies each layer may reach.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Every package that a normal build of `package` reaches, on any platform.
fn reached(package: &str) -> BTreeSet<String> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let output = Command::new(cargo)
        .args(["tree", "--locked", "--package", package])
        .args([
            "--edges",
            "normal,build",
            "--target",
            "all",
            "--all-features",
        ])
        .args(["--prefix", "none", "--format", "{p}", "--color", "never"])
        .current_dir(repo_root())
        .output()
        .expect("cargo tree runs");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .filter(|name| *name != package)
        .map(str::to_owned)
        .collect()
}

#[test]
fn the_sound_crates_reach_only_what_they_are_allowed() {
    // Outside help is `thiserror`, and `serde` for the shared values that a project saves.
    let derive = [
        "proc-macro2",
        "quote",
        "serde",
        "serde_core",
        "serde_derive",
        "syn",
        "thiserror",
        "thiserror-impl",
        "unicode-ident",
    ];
    for (package, allowed) in [
        ("perty-core", &[][..]),
        ("perty-script", &["perty-core", "libm"]),
        ("perty-engine", &["perty-core", "perty-script", "libm"]),
    ] {
        let extra: Vec<_> = reached(package)
            .into_iter()
            .filter(|name| !allowed.contains(&name.as_str()) && !derive.contains(&name.as_str()))
            .collect();
        assert!(extra.is_empty(), "{package} reaches {extra:?}");
    }
}

#[test]
fn the_document_and_its_files_stay_free_of_engine_devices_and_interface() {
    for package in ["perty-project", "perty-files"] {
        let reached = reached(package);
        assert!(reached.contains("serde_json"), "{package}: {reached:?}");
        for forbidden in [
            "perty-engine",
            "perty-render",
            "pertylizer-studio",
            "pert-ui",
            "cpal",
            "tokio",
            "rmcp",
            // The archive codec is Rust only.
            "libz-sys",
            "libz-ng-sys",
            "bzip2-sys",
            "lzma-sys",
            "zstd-sys",
        ] {
            assert!(
                !reached.contains(forbidden),
                "{package} reaches {forbidden}"
            );
        }
    }
}

/// Shared test documents must not reach a normal build of any crate.
#[test]
fn test_fixture_features_are_enabled_only_for_development() {
    let mut enabled = 0;
    for package in ["engine", "project", "render", "files", "studio"] {
        let manifest = repo_root().join("crates").join(package).join("Cargo.toml");
        let mut section = String::new();
        for line in std::fs::read_to_string(manifest).unwrap().lines() {
            let line = line.trim();
            if line.starts_with('[') {
                line.clone_into(&mut section);
            } else if line.contains("\"test-fixtures\"") {
                assert_eq!(section, "[dev-dependencies]", "{package}: {line}");
                enabled += 1;
            }
        }
    }
    assert!(enabled > 0, "expected at least one development consumer");
}
