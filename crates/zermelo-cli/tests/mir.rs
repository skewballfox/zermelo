//! Runs `cargo zermelo --level standard` on the MIR fixtures.
//!
//! The tests need the pinned nightly toolchain. If it is not installed, they
//! print a message and pass, so that `cargo test` never downloads it.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

fn toolchain_installed() -> bool {
    Command::new("rustup")
        .args(["run", zermelo_mir_toolchain(), "rustc", "--version"])
        .output()
        .is_ok_and(|output| output.status.success())
}

/// The pinned toolchain, read from the driver's `rust-toolchain.toml`.
fn zermelo_mir_toolchain() -> &'static str {
    let path = root().join("crates/zermelo-driver/rust-toolchain.toml");
    let file = std::fs::read_to_string(path).unwrap();
    let channel = file
        .lines()
        .find_map(|line| line.strip_prefix("channel = "))
        .unwrap();
    Box::leak(channel.trim_matches('"').to_owned().into_boxed_str())
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn run_standard(fixture: &str) -> Value {
    let manifest = root().join("fixtures").join(fixture).join("Cargo.toml");
    let target = std::env::temp_dir().join(format!("zermelo-mir-{fixture}-{}", std::process::id()));
    let output = Command::new(env!("CARGO_BIN_EXE_cargo-zermelo"))
        .args([
            "zermelo",
            "--quiet",
            "--level",
            "standard",
            "--fail-on",
            "never",
            "--format",
            "json",
            "--manifest-path",
        ])
        .arg(&manifest)
        .env("CARGO_TARGET_DIR", &target)
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&target);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

/// The names of the tests that `check` reports.
fn reported_by(report: &Value, check: &str) -> Vec<String> {
    let mut names: Vec<String> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|finding| finding["check"] == check)
        .map(|finding| {
            finding["subject"]["test"]["name"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    names.sort();
    names
}

#[test]
fn only_tests_without_workspace_mentions_are_proven() {
    if !toolchain_installed() {
        eprintln!("skipped: {} is not installed", zermelo_mir_toolchain());
        return;
    }
    let report = run_standard("mentions");
    assert_eq!(
        report["skipped"],
        Value::Array(Vec::new()),
        "the MIR check must run"
    );
    assert_eq!(
        reported_by(&report, "no-workspace-mentions"),
        [
            "tests::none_array_length",
            "tests::none_closure",
            "tests::none_import_in_body",
            "tests::none_import_in_test_module",
            "tests::none_should_panic",
            "tests::none_std_only"
        ]
    );
}

#[test]
fn a_hazard_blocks_every_proof() {
    if !toolchain_installed() {
        eprintln!("skipped: {} is not installed", zermelo_mir_toolchain());
        return;
    }
    let report = run_standard("hazard");
    assert_eq!(
        reported_by(&report, "no-workspace-mentions"),
        Vec::<String>::new()
    );
    let skipped = report["skipped"].as_array().unwrap();
    let mir = skipped
        .iter()
        .find(|skip| skip["check"] == "no-workspace-mentions")
        .unwrap();
    assert!(
        mir["unknown"]["reason"]
            .as_str()
            .unwrap()
            .contains("zermelo_fixture_hook")
    );
}

#[test]
fn only_identical_tests_are_duplicates() {
    if !toolchain_installed() {
        eprintln!("skipped: {} is not installed", zermelo_mir_toolchain());
        return;
    }
    let report = run_standard("duplicates");
    assert_eq!(
        reported_by(&report, "duplicate-test"),
        ["tests::duplicate_closures", "tests::duplicate_same_body"]
    );
}

#[test]
fn only_tests_that_cannot_fail_are_vacuous() {
    if !toolchain_installed() {
        eprintln!("skipped: {} is not installed", zermelo_mir_toolchain());
        return;
    }
    let report = run_standard("vacuous");
    assert_eq!(
        reported_by(&report, "vacuous-test"),
        [
            "tests::vacuous_assert_true",
            "tests::vacuous_assert_true_tail",
            "tests::vacuous_comment",
            "tests::vacuous_different_literals",
            "tests::vacuous_empty",
            "tests::vacuous_equal_literals",
            "tests::vacuous_local_const",
            "tests::vacuous_same_local"
        ]
    );
}

#[test]
fn a_dependency_that_probes_for_nightly_does_not_break_the_analysis() {
    if !toolchain_installed() {
        eprintln!("skipped: {} is not installed", zermelo_mir_toolchain());
        return;
    }
    let report = run_standard("nightly-probe");
    assert_eq!(report["skipped"], Value::Array(Vec::new()));
    assert_eq!(
        reported_by(&report, "no-workspace-mentions"),
        ["tests::none_std_only"]
    );

    let dependency = root().join("fixtures/nightly-probe/probe");
    let profiles = std::fs::read_dir(dependency)
        .unwrap()
        .filter(|entry| {
            let path = entry.as_ref().unwrap().path();
            path.extension()
                .is_some_and(|extension| extension == "profraw")
        })
        .count();
    assert_eq!(
        profiles, 0,
        "the profile of the build script must not be in the source tree"
    );
}
