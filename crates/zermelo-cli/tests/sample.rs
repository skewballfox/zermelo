//! Runs `cargo zermelo` on `test_cases/sample` in a new target directory.

use std::path::Path;
use std::process::Command;

use serde_json::Value;

fn subject_test(finding: &Value) -> String {
    let test = &finding["subject"]["test"];
    format!(
        "{} {}",
        test["target"].as_str().unwrap(),
        test["name"].as_str().unwrap()
    )
}

#[test]
fn sample_findings_match_its_redundant_tests() {
    check_sample("all");
}

#[test]
fn a_test_build_that_fails_gives_exit_status_2() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target = std::env::temp_dir().join(format!("zermelo-broken-{}", std::process::id()));
    let output = Command::new(env!("CARGO_BIN_EXE_cargo-zermelo"))
        .args(["zermelo", "--quiet", "--format", "json", "--manifest-path"])
        .arg(root.join("test_cases/broken/Cargo.toml"))
        .env("CARGO_TARGET_DIR", &target)
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&target);
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let unknown = &report["skipped"][0]["unknown"];
    if unknown["cause"] == "not-available" {
        eprintln!("skipped, probably no LLVM tools: {unknown}");
        return;
    }
    assert_eq!(unknown["reason"], "the instrumented test build failed");
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn a_wrong_path_of_an_llvm_tool_is_not_ignored() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target = std::env::temp_dir().join(format!("zermelo-llvm-{}", std::process::id()));
    let output = Command::new(env!("CARGO_BIN_EXE_cargo-zermelo"))
        .args(["zermelo", "--quiet", "--format", "json", "--manifest-path"])
        .arg(root.join("test_cases/sample/Cargo.toml"))
        .env("CARGO_TARGET_DIR", &target)
        .env("LLVM_COV", "/nonexistent/llvm-cov")
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&target);
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let reason = report["skipped"][0]["unknown"]["reason"].as_str().unwrap();
    assert!(reason.contains("/nonexistent/llvm-cov"), "{reason}");
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn workspace_coverage_gives_the_same_findings() {
    check_sample("workspace");
}

fn check_sample(coverage: &str) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let manifest = root.join("test_cases/sample/Cargo.toml");
    let target =
        std::env::temp_dir().join(format!("zermelo-sample-{coverage}-{}", std::process::id()));

    let output = Command::new(env!("CARGO_BIN_EXE_cargo-zermelo"))
        .args(["zermelo", "--quiet", "--format", "json"])
        .args(["--coverage", coverage, "--manifest-path"])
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
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();

    let skipped = report["skipped"].as_array().unwrap();
    if !skipped.is_empty() {
        eprintln!("checks skipped, probably no LLVM tools: {skipped:?}");
        return;
    }

    let mut found: Vec<(String, String)> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (f["check"].as_str().unwrap().to_owned(), subject_test(f)))
        .collect();
    found.sort();
    let expected = [
        ("coverage-subsumed", "sample tests::add_again"),
        ("coverage-subsumed", "sample tests::add_works"),
        ("coverage-subsumed", "sample tests::clamp_low"),
        ("no-local-coverage", "integration vec_len"),
        ("no-local-coverage", "sample tests::string_trim"),
    ];
    let expected: Vec<(String, String)> = expected
        .iter()
        .map(|(c, t)| ((*c).to_owned(), (*t).to_owned()))
        .collect();
    assert_eq!(found, expected);

    let coverage = &report["coverage"];
    assert_eq!(coverage["tests"], 7, "the ignored test must not run");
    assert_eq!(coverage["local"]["covered"], coverage["local"]["total"]);
}
