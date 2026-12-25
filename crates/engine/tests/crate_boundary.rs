//! Workspace crate boundaries and dependency invariants.
//!
//! Enforces strict layering across the workspace crates:
//! - core: pure units & identities (`thiserror` only)
//! - script: YAMS compiler & VM (`core`, `thiserror`, `libm` only)
//! - engine: real-time Sound Core (`core`, `script`, `thiserror` only; no serde/OS/GUI)
//! - project: canonical model & archives (no normal engine or GUI edge; pure Rust ZIP codec)
//! - files: `same-file` stays Windows-only
//! - independent `serialization_probe` consumer & 8-way `serde_json` feature-union matrix

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

const CORE_CRATE: &str = "perty-core";
const CORE_DIR: &str = "crates/core";
const SCRIPT_CRATE: &str = "perty-script";
const SCRIPT_DIR: &str = "crates/script";
const ENGINE_CRATE: &str = "perty-engine";
const ENGINE_DIR: &str = "crates/engine";
const PROJECT_CRATE: &str = "perty-project";
const PROJECT_DIR: &str = "crates/project";
const RENDER_CRATE: &str = "perty-render";
const RENDER_DIR: &str = "crates/render";
const FILES_CRATE: &str = "perty-files";
const FILES_DIR: &str = "crates/files";
const STUDIO_CRATE: &str = "pertylizer-studio";
const STUDIO_DIR: &str = "crates/studio";

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crate sits two levels below the workspace root")
        .to_path_buf()
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()))
}

fn cargo_bin() -> String {
    std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned())
}

fn rust_sources(root: &Path) -> Vec<PathBuf> {
    let mut stack = vec![root.to_path_buf()];
    let mut sources = Vec::new();
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name();
            if path.is_dir() {
                if name != "target" && name != "fixtures" {
                    stack.push(path);
                }
            } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                sources.push(path);
            }
        }
    }
    sources.sort();
    sources
}

fn dependency_names(manifest: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut inside = false;
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            inside = line == "[dependencies]";
            continue;
        }
        if !inside || line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((key, _)) = line.split_once('=') {
            names.push(key.trim().to_owned());
        }
    }
    names
}

fn dependents(edges: &str, flags: &[&str]) -> Vec<String> {
    let output = Command::new(cargo_bin())
        .args([
            "tree",
            "--workspace",
            "--edges",
            edges,
            "--invert",
            ENGINE_CRATE,
            "--target",
            "all",
            "--color",
            "never",
        ])
        .args(flags.iter().copied())
        .current_dir(repo_root())
        .output()
        .expect("cargo tree runs");
    assert!(
        output.status.success(),
        "cargo tree --edges {edges} {flags:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .skip(1)
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| {
            line.trim_start_matches(['└', '├', '─', '│', ' '])
                .split_whitespace()
                .next()
                .unwrap_or("")
                .to_owned()
        })
        .filter(|name| !name.is_empty() && !name.starts_with('['))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn resolved_graph(manifest: &Path, edges: &str, workspace: bool) -> BTreeSet<(String, String)> {
    let mut command = Command::new(cargo_bin());
    command
        .args(["tree", "--locked", "--manifest-path"])
        .arg(manifest)
        .args([
            "--edges",
            edges,
            "--all-features",
            "--target",
            "all",
            "--prefix",
            "none",
            "--format",
            "{p}",
            "--color",
            "never",
        ]);
    if workspace {
        command.arg("--workspace");
    }
    let output = command
        .current_dir(repo_root())
        .output()
        .expect("cargo tree resolves dependency graph");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    let packages: BTreeSet<_> = stdout
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let name = fields.next()?;
            let version = fields.next()?;
            assert!(
                version.starts_with('v'),
                "unexpected dependency output: {line}"
            );
            Some((name.to_owned(), version.to_owned()))
        })
        .collect();
    assert!(!packages.is_empty(), "dependency graph cannot be empty");
    packages
}

#[test]
fn workspace_lists_all_seven_crates() {
    let workspace = read(&repo_root().join("Cargo.toml"));
    for member in [
        CORE_DIR,
        SCRIPT_DIR,
        ENGINE_DIR,
        PROJECT_DIR,
        RENDER_DIR,
        FILES_DIR,
        STUDIO_DIR,
    ] {
        assert!(
            workspace.contains(&format!("\"{member}\"")),
            "workspace Cargo.toml must list {member}"
        );
    }
}

#[test]
fn core_reaches_only_thiserror_and_stays_serde_free() {
    let root = repo_root();
    let crate_root = root.join(CORE_DIR);
    let manifest_path = crate_root.join("Cargo.toml");
    let manifest = read(&manifest_path);
    assert_eq!(dependency_names(&manifest), vec!["thiserror".to_owned()]);
    assert!(!manifest.contains("[build-dependencies]"));
    assert!(read(&crate_root.join("src/lib.rs")).contains("#![forbid(unsafe_code)]"));

    let graph = resolved_graph(&manifest_path, "normal,build", false);
    let names: BTreeSet<_> = graph.iter().map(|(name, _)| name.as_str()).collect();
    assert!(names.contains(CORE_CRATE));
    assert!(names.contains("thiserror"));
    for forbidden in [
        "serde",
        "serde_json",
        "schemars",
        "cpal",
        "pert-ui",
        SCRIPT_CRATE,
        ENGINE_CRATE,
        PROJECT_CRATE,
    ] {
        assert!(
            !names.contains(forbidden),
            "{CORE_CRATE} must not reach {forbidden}: {graph:?}"
        );
    }
}

#[test]
fn script_reaches_only_core_thiserror_and_libm() {
    let root = repo_root();
    let crate_root = root.join(SCRIPT_DIR);
    let manifest_path = crate_root.join("Cargo.toml");
    let manifest = read(&manifest_path);
    let mut deps = dependency_names(&manifest);
    deps.sort();
    let mut expected = vec![
        "libm".to_owned(),
        CORE_CRATE.to_owned(),
        "thiserror".to_owned(),
    ];
    expected.sort();
    assert_eq!(deps, expected);
    assert!(!manifest.contains("[build-dependencies]"));
    assert!(read(&crate_root.join("src/lib.rs")).contains("#![forbid(unsafe_code)]"));

    let graph = resolved_graph(&manifest_path, "normal,build", false);
    let names: BTreeSet<_> = graph.iter().map(|(name, _)| name.as_str()).collect();
    for required in [SCRIPT_CRATE, CORE_CRATE, "thiserror", "libm"] {
        assert!(names.contains(required), "missing {required}: {graph:?}");
    }
    for forbidden in [
        "serde",
        "serde_json",
        "schemars",
        "cpal",
        "pert-ui",
        ENGINE_CRATE,
        PROJECT_CRATE,
    ] {
        assert!(
            !names.contains(forbidden),
            "{SCRIPT_CRATE} must not reach {forbidden}: {graph:?}"
        );
    }
}

#[test]
fn engine_depends_only_on_core_script_and_thiserror() {
    let root = repo_root();
    let manifest_path = root.join(ENGINE_DIR).join("Cargo.toml");
    let manifest = read(&manifest_path);
    let deps = dependency_names(&manifest);
    assert!(!deps.is_empty());
    let allowed = [CORE_CRATE, SCRIPT_CRATE, "thiserror"];
    for dep in &deps {
        assert!(
            allowed.contains(&dep.as_str()),
            "{ENGINE_CRATE} has unapproved dependency `{dep}`"
        );
    }
    let graph = resolved_graph(&manifest_path, "normal,build", false);
    let names: BTreeSet<_> = graph.iter().map(|(name, _)| name.as_str()).collect();
    for forbidden in [
        "serde",
        "serde_json",
        "cpal",
        "tokio",
        "rmcp",
        "hound",
        "zip",
        "pert-ui",
        PROJECT_CRATE,
    ] {
        assert!(
            !names.contains(forbidden),
            "{ENGINE_CRATE} must not reach {forbidden}: {graph:?}"
        );
    }
}

#[test]
fn path_attributes_stay_in_their_package() {
    let mut checked = 0;
    for package in [
        CORE_DIR,
        SCRIPT_DIR,
        ENGINE_DIR,
        PROJECT_DIR,
        RENDER_DIR,
        FILES_DIR,
        STUDIO_DIR,
    ] {
        let root = repo_root().join(package);
        let canonical_root = std::fs::canonicalize(&root).expect("workspace crate exists");
        for source in rust_sources(&root) {
            for line in read(&source).lines() {
                let Some(attribute) = line.trim().strip_prefix("#[path") else {
                    continue;
                };
                checked += 1;
                let (_, quoted) = attribute.split_once('"').expect("opening quote");
                let (relative, _) = quoted.split_once('"').expect("closing quote");
                let target = source.parent().expect("parent").join(relative);
                let canonical_target = std::fs::canonicalize(&target)
                    .unwrap_or_else(|e| panic!("{}: {e}", target.display()));
                assert!(
                    canonical_target.starts_with(&canonical_root),
                    "{} includes source outside {package}: {}",
                    source.display(),
                    canonical_target.display()
                );
            }
        }
    }
    assert!(checked > 0, "expected at least one #[path] attribute");
}

/// Shared test documents must not reach a normal build of any crate.
#[test]
fn test_fixture_features_are_enabled_only_for_development() {
    let mut enabled = 0;
    for package in [ENGINE_DIR, PROJECT_DIR, RENDER_DIR, FILES_DIR, STUDIO_DIR] {
        let manifest = read(&repo_root().join(package).join("Cargo.toml"));
        let mut section = "";
        for line in manifest.lines().map(str::trim) {
            if line.starts_with('[') {
                section = line;
            } else if line.contains("\"test-fixtures\"") {
                assert_eq!(section, "[dev-dependencies]", "{package}: {line}");
                enabled += 1;
            }
        }
    }
    assert!(enabled > 0, "expected at least one development consumer");
}

#[test]
fn only_studio_and_render_depend_on_engine_normally() {
    let mut expected_normal = vec![STUDIO_CRATE.to_owned(), RENDER_CRATE.to_owned()];
    expected_normal.sort();
    assert_eq!(dependents("normal", &[]), expected_normal);
    assert_eq!(dependents("normal", &["--all-features"]), expected_normal);
    assert!(dependents("build", &["--all-features"]).is_empty());
}

fn assert_headless_serialization_graph(packages: &BTreeSet<(String, String)>, root: &str) {
    let names: BTreeSet<_> = packages.iter().map(|(name, _)| name.as_str()).collect();
    for expected in [root, PROJECT_CRATE, CORE_CRATE, SCRIPT_CRATE, "serde_json"] {
        assert!(
            names.contains(expected),
            "missing positive dependency control {expected}: {packages:?}"
        );
    }
    for forbidden in [
        ENGINE_CRATE,
        RENDER_CRATE,
        FILES_CRATE,
        STUDIO_CRATE,
        "pert-ui",
        "cpal",
        "tokio",
        "rmcp",
    ] {
        assert!(
            !names.contains(forbidden),
            "independent authoring serialization reaches {forbidden}: {packages:?}"
        );
    }
}

fn check_consumer_format(root: &Path, fixture: &Path) {
    let formatted = Command::new(cargo_bin())
        .args(["fmt", "--manifest-path"])
        .arg(fixture)
        .arg("--check")
        .current_dir(root)
        .output()
        .expect("consumer rustfmt runs");
    assert!(
        formatted.status.success(),
        "{}{}",
        String::from_utf8_lossy(&formatted.stdout),
        String::from_utf8_lossy(&formatted.stderr)
    );
}

fn run_normal_consumer(
    root: &Path,
    fixture: &Path,
    target_name: &str,
    features: &str,
    filter: Option<&str>,
) -> String {
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("target"));
    let target = if target.is_absolute() {
        target
    } else {
        root.join(target)
    }
    .join(target_name);
    let mut command = Command::new(cargo_bin());
    command
        .args(["test", "--locked", "--offline", "--manifest-path"])
        .arg(fixture)
        .args(["--all-targets", "--color", "never"]);
    if !features.is_empty() {
        command.args(["--features", features]);
    }
    if let Some(filter) = filter {
        command.arg(filter).args(["--", "--nocapture"]);
    }
    let output = command
        .env("CARGO_TARGET_DIR", target)
        .env("CARGO_PROFILE_DEV_DEBUG", "0")
        .current_dir(root)
        .output()
        .expect("normal-dependency consumer runs");
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn project_document_serializes_in_an_independent_normal_dependency_consumer() {
    let root = repo_root();
    let model = root.join(PROJECT_DIR).join("Cargo.toml");
    let fixture = root
        .join(PROJECT_DIR)
        .join("tests/fixtures/serialization_probe/Cargo.toml");
    let model_graph = resolved_graph(&model, "normal,build", false);
    assert_headless_serialization_graph(&model_graph, PROJECT_CRATE);
    let graph = resolved_graph(&fixture, "normal,build,dev", false);
    assert_headless_serialization_graph(&graph, "project_serialization_probe");
    let workspace = resolved_graph(&root.join("Cargo.toml"), "normal,build,dev", true);
    for package in &graph {
        assert!(
            package.0 == "project_serialization_probe" || workspace.contains(package),
            "consumer resolved a different package/version from the workspace: {package:?}"
        );
    }
    check_consumer_format(&root, &fixture);
    let stdout = run_normal_consumer(&root, &fixture, "project-serialization-probe", "", None);
    for test in [
        "tests::captured_authoring_serializes_after_its_asset_bank_is_destroyed",
        "tests::authored_words_are_data_and_unknown_runtime_fields_are_refused",
        "tagged_tuning::tagged_tuning_round_trips_the_complete_native_document_under_json_feature_unions",
        "strict_json::all_native_kinds_hidden_scripts_and_named_authoring_reload_through_public_json",
    ] {
        assert!(
            stdout.contains(&format!("test {test} ... ok")),
            "constructive witness did not execute: {stdout}"
        );
    }
}

#[test]
#[ignore = "slow 8-way serde_json feature-union matrix (run via scripts/gate.sh json)"]
fn project_tagged_tuning_reader_survives_json_feature_unions() {
    let root = repo_root();
    let fixture = root
        .join(PROJECT_DIR)
        .join("tests/fixtures/serialization_probe/Cargo.toml");
    check_consumer_format(&root, &fixture);
    let mut baseline = None;
    for features in [
        "",
        "preserve-order",
        "arbitrary-precision",
        "preserve-order,arbitrary-precision",
        "float-roundtrip",
        "float-roundtrip,arbitrary-precision",
        "preserve-order,float-roundtrip",
        "preserve-order,float-roundtrip,arbitrary-precision",
    ] {
        let stdout = run_normal_consumer(
            &root,
            &fixture,
            "project-tuning-feature-probe",
            features,
            Some("tagged_tuning::"),
        );
        for name in [
            "tagged_tuning_round_trips_the_complete_native_document_under_json_feature_unions",
            "tagged_cents_leaf_retains_signed_zero_and_refuses_synthetic_number_objects",
        ] {
            assert!(
                stdout.contains(&format!("test tagged_tuning::{name} ...")),
                "{features}: {stdout}"
            );
        }
        assert!(
            stdout.contains("test result: ok. 2 passed; 0 failed"),
            "{features}: {stdout}"
        );
        let digest = stdout
            .lines()
            .find_map(|line| {
                line.find("TAGGED_TUNING_DIGEST ")
                    .map(|start| &line[start..])
            })
            .expect("semantic digest witness executes");
        if let Some(expected) = &baseline {
            assert_eq!(digest, expected, "{features}");
        } else {
            baseline = Some(digest.to_owned());
        }
    }
}

#[test]
fn production_project_archive_uses_approved_rust_codec_dependencies() {
    let root = repo_root();
    let fixture = root
        .join(PROJECT_DIR)
        .join("tests/fixtures/serialization_probe/Cargo.toml");
    let graph = resolved_graph(&fixture, "normal,build", false);
    assert!(
        graph
            .iter()
            .any(|(name, version)| name == "zip" && version.starts_with("v9.")),
        "native production dependencies must use ZIP 9: {graph:?}"
    );
    for expected in ["zip", "flate2", "crc32fast", "zlib-rs"] {
        assert!(
            graph.iter().any(|(name, _)| name == expected),
            "missing production codec: {expected}"
        );
    }
    for forbidden in [
        "libz-sys",
        "libz-ng-sys",
        "bzip2-sys",
        "lzma-sys",
        "zstd-sys",
    ] {
        assert!(
            !graph.iter().any(|(name, _)| name == forbidden),
            "archive gained a native compression backend: {forbidden}"
        );
    }
}

#[test]
fn application_file_identity_dependency_is_only_a_windows_normal_edge() {
    let manifest = read(&repo_root().join(FILES_DIR).join("Cargo.toml"));
    assert_eq!(manifest.matches("same-file").count(), 1);
    let mut section = "";
    let mut declarations = 0;
    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') && line.ends_with(']') {
            section = line;
        }
        if line == "same-file.workspace = true" || line == "same-file = { workspace = true }" {
            assert_eq!(section, "[target.'cfg(windows)'.dependencies]");
            declarations += 1;
        }
    }
    assert_eq!(declarations, 1);
}
