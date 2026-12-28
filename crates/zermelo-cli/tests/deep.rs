//! Runs `cargo zermelo --level deep` on `fixtures/mutants`.
//!
//! The test needs the LLVM tools. Without them, it prints a message and
//! passes.

use std::path::Path;
use std::process::Command;

use serde_json::Value;

#[test]
fn only_functions_without_a_check_are_pseudo_tested() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target = std::env::temp_dir().join(format!("zermelo-deep-{}", std::process::id()));
    let output = Command::new(env!("CARGO_BIN_EXE_cargo-zermelo"))
        .args(["zermelo", "--quiet", "--no-install", "--level", "deep"])
        .args(["--fail-on", "never", "--format", "json"])
        .args(["--test-timeout", "3", "--manifest-path"])
        .arg(root.join("fixtures/mutants/Cargo.toml"))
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
    if let Some(skip) = skipped
        .iter()
        .find(|skip| skip["check"] == "pseudo-tested-function")
    {
        eprintln!("skipped, probably no LLVM tools: {skip}");
        return;
    }

    let functions: Vec<&str> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|finding| finding["check"] == "pseudo-tested-function")
        .map(|finding| finding["subject"]["function"]["name"].as_str().unwrap())
        .collect();
    assert_eq!(functions, ["unchecked_total"]);
}
