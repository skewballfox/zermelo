//! Runs `cargo zermelo --level deep` on the mutant test cases.
//!
//! The tests need the LLVM tools. Without them, they print a message and
//! pass.

use std::path::Path;
use std::process::Command;

use serde_json::Value;

/// Returns `None` if a tool for the mutants is missing.
fn run_deep(fixture: &str) -> Option<Value> {
    let report = run_deep_with(fixture, &[]);
    let skip = report["skipped"]
        .as_array()
        .unwrap()
        .iter()
        .find(|skip| skip["check"] == "pseudo-tested-function");
    if let Some(skip) = skip {
        eprintln!("skipped, probably no LLVM tools: {skip}");
        return None;
    }
    Some(report)
}

fn run_deep_with(fixture: &str, options: &[&str]) -> Value {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target = std::env::temp_dir().join(format!(
        "zermelo-deep-{fixture}-{}-{}",
        options.concat(),
        std::process::id()
    ));
    let output = Command::new(env!("CARGO_BIN_EXE_cargo-zermelo"))
        .args(["zermelo", "--quiet", "--no-install", "--level", "deep"])
        .args(["--fail-on", "never", "--format", "json"])
        .args(options)
        .args(["--test-timeout", "3", "--manifest-path"])
        .arg(root.join("test_cases").join(fixture).join("Cargo.toml"))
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

/// The names of the tests or functions in the findings of `check`.
fn reported_by<'a>(findings: impl Iterator<Item = &'a Value>, check: &str) -> Vec<&'a str> {
    let mut names: Vec<&str> = findings
        .filter(|finding| finding["check"] == check)
        .map(|finding| {
            let subject = finding["subject"].as_object().unwrap();
            subject
                .values()
                .find_map(|value| value["name"].as_str())
                .unwrap()
        })
        .collect();
    names.sort_unstable();
    names
}

#[test]
fn only_functions_without_a_check_are_pseudo_tested() {
    let Some(report) = run_deep("mutants") else {
        return;
    };
    let findings = report["findings"].as_array().unwrap();
    assert_eq!(
        reported_by(findings.iter(), "pseudo-tested-function"),
        ["unchecked_total"]
    );
}

#[test]
fn tests_are_compared_by_the_mutants_that_they_kill() {
    let Some(report) = run_deep("kills") else {
        return;
    };
    let findings = report["findings"].as_array().unwrap();
    let suppressed = report["suppressed"].as_array().unwrap();
    assert_eq!(
        reported_by(findings.iter(), "mutation-subsumed"),
        ["tests::equal_b"]
    );
    assert_eq!(
        reported_by(findings.iter(), "kills-no-mutant"),
        ["tests::total_runs"]
    );
    assert_eq!(
        reported_by(findings.iter(), "coverage-subsumed"),
        ["tests::equal_b", "tests::total_runs"]
    );
    assert_eq!(
        reported_by(
            suppressed.iter().map(|entry| &entry["finding"]),
            "coverage-subsumed"
        ),
        ["tests::small_low"]
    );
}

#[test]
fn files_with_unchecked_code_have_the_largest_gap() {
    let Some(report) = run_deep("oracle-gap") else {
        return;
    };
    let gaps = |kind: &str| -> Vec<(String, f64)> {
        report["oracle_gaps"][kind]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                let subject = &row["subject"];
                let name = subject["name"].as_str().or_else(|| subject.as_str());
                (name.unwrap().to_owned(), row["gap"].as_f64().unwrap())
            })
            .collect()
    };
    let expected = |rows: &[(&str, f64)]| -> Vec<(String, f64)> {
        rows.iter()
            .map(|&(name, gap)| (name.to_owned(), gap))
            .collect()
    };
    assert_eq!(
        gaps("files"),
        expected(&[("src/unchecked.rs", 100.0), ("src/checked.rs", 0.0)])
    );
    assert_eq!(
        gaps("functions"),
        expected(&[("triple", 100.0), ("double", 0.0)])
    );
}

#[test]
fn a_build_that_cargo_refuses_does_not_make_a_mutant_unviable() {
    let Some(report) = run_deep("selection") else {
        return;
    };
    let functions = report["oracle_gaps"]["functions"].as_array().unwrap();
    let scores: Vec<(&str, &Value)> = functions
        .iter()
        .map(|row| {
            let name = row["subject"]["name"].as_str().unwrap();
            (name, &row["score"]["killed"])
        })
        .collect();
    assert_eq!(
        scores,
        [("add", &Value::from(2)), ("add_three", &Value::from(2))]
    );
}

#[test]
fn a_part_of_the_tests_gives_no_claim_about_functions() {
    let report = run_deep_with("mutants", &["--lib"]);
    if report["coverage"].is_null() {
        eprintln!("skipped, probably no LLVM tools");
        return;
    }
    let skipped = report["skipped"].as_array().unwrap();
    let skip = skipped
        .iter()
        .find(|skip| skip["check"] == "pseudo-tested-function")
        .unwrap();
    let reason = skip["unknown"]["reason"].as_str().unwrap();
    assert!(
        reason.starts_with("only a part of the tests ran"),
        "{reason}"
    );
    assert!(report["oracle_gaps"].is_null());
    assert!(
        skipped
            .iter()
            .all(|skip| skip["check"] != "kills-no-mutant")
    );
}
