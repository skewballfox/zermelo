//! Runs `cargo zermelo --level standard` on the MIR test cases.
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
    run_standard_in(&TempDir::new(fixture), fixture)
}

/// A new temporary directory. The value removes the directory at the end.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        Self(std::env::temp_dir().join(format!("zermelo-mir-{name}-{}", std::process::id())))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run_standard_in(target: &TempDir, fixture: &str) -> Value {
    let manifest = root().join("test_cases").join(fixture).join("Cargo.toml");
    run_standard_on(target, &manifest, &[])
}

fn run_standard_on(target: &TempDir, manifest: &Path, options: &[&str]) -> Value {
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
        .arg(manifest)
        .args(options)
        .env("CARGO_TARGET_DIR", &target.0)
        .output()
        .unwrap();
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

    let dependency = root().join("test_cases/nightly-probe/probe");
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

/// The start of the test name that agrees with the facts of an `Arc`, `Rc` or
/// reference comparison. See `zermelo_mir::PointerAssertion` for the rule.
fn expected_prefix(assertion: &Value) -> &'static str {
    let origins = &assertion["origins"];
    if origins["kind"] == "unknown" {
        return "unknown_";
    }
    let counted: &[&str] = match assertion["pointer"].as_str().unwrap() {
        "reference" => &["construct", "clone-value", "constant"],
        _ => &["allocate", "constant"],
    };
    let sites: Vec<&Value> = origins["sites"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|site| counted.contains(&site["kind"].as_str().unwrap()))
        .collect();
    match sites.as_slice() {
        [] => "none_",
        [site] if site["runs"] == "at-most-once" => "one_",
        _ => "more_",
    }
}

#[test]
fn pointer_assertions_have_all_places_that_make_an_object() {
    if !toolchain_installed() {
        eprintln!("skipped: {} is not installed", zermelo_mir_toolchain());
        return;
    }
    let target = TempDir::new("identity");
    run_standard_in(&target, "identity");
    let assertions: Vec<(String, Value)> =
        std::fs::read_dir(target.0.join("zermelo").join("mir-facts"))
            .unwrap()
            .map(|entry| std::fs::read(entry.unwrap().path()).unwrap())
            .flat_map(|bytes| {
                let mut facts: Value = serde_json::from_slice(&bytes).unwrap();
                let Value::Array(tests) = facts["tests"].take() else {
                    panic!("the facts have no list of tests");
                };
                tests
            })
            .map(|test| {
                let name = test["name"].as_str().unwrap();
                let [assertion] = test["pointer_assertions"].as_array().unwrap().as_slice() else {
                    panic!("{name} must have one pointer comparison");
                };
                let name = name.trim_start_matches("tests::").to_owned();
                (name, assertion.clone())
            })
            .collect();
    assert_eq!(assertions.len(), 14);

    for (name, assertion) in &assertions {
        let prefix = expected_prefix(assertion);
        assert!(
            name.starts_with(prefix),
            "{name} is {prefix}: {assertion:#}"
        );
    }
    let find = |name: &str| {
        let (_, assertion) = assertions.iter().find(|(test, _)| test == name).unwrap();
        assertion
    };
    for (name, expected) in [
        ("one_shared_entry", "same"),
        ("more_cloned_pointee", "different"),
        ("more_on_two_paths", "not-asserted"),
    ] {
        assert_eq!(find(name)["expected"], expected, "{name}");
    }
    for (name, reason) in [
        ("unknown_dyn", "dynamic-call"),
        ("unknown_function_pointer", "function-pointer"),
        ("unknown_caught_panic", "caught-panic"),
        ("unknown_copy", "copy-pointee"),
        ("unknown_unsized", "unsized-pointee"),
    ] {
        assert_eq!(find(name)["origins"]["reason"]["kind"], reason, "{name}");
    }
}

#[test]
fn findings_of_unchanged_crates_stay_and_those_of_removed_targets_go() {
    if !toolchain_installed() {
        eprintln!("skipped: {} is not installed", zermelo_mir_toolchain());
        return;
    }
    // zermelo does not read sources in the target directory.
    let target = TempDir::new("unchanged-target");
    let workspace_dir = TempDir::new("unchanged-workspace");
    let workspace = &workspace_dir.0;
    let copy = |file: &str| {
        let to = workspace.join(file);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(root().join("test_cases/unchanged").join(file), to).unwrap();
    };
    for file in [
        "Cargo.toml",
        "Cargo.lock",
        "a/Cargo.toml",
        "a/src/lib.rs",
        "b/Cargo.toml",
        "b/src/lib.rs",
        "b/tests/removed.rs",
    ] {
        copy(file);
    }
    let vacuous = || {
        let report = run_standard_on(&target, &workspace.join("Cargo.toml"), &[]);
        reported_by(&report, "vacuous-test")
    };
    let all = ["vacuous_a", "vacuous_b", "vacuous_removed"];
    assert_eq!(vacuous(), all);

    let library = workspace.join("a/src/lib.rs");
    let source = std::fs::read_to_string(&library).unwrap();
    std::fs::write(&library, format!("{source}// A comment.\n")).unwrap();
    assert_eq!(vacuous(), all, "after a change to `a`");

    let selected = |options: &[&str]| {
        let report = run_standard_on(&target, &workspace.join("Cargo.toml"), options);
        reported_by(&report, "vacuous-test")
    };
    assert_eq!(selected(&["-p", "a"]), all[..1]);
    assert_eq!(selected(&["--lib"]), all[..2]);
    assert_eq!(selected(&["-p", "b", "--test", "removed"]), all[2..]);

    let zermelo = target.0.join("zermelo");
    std::fs::remove_dir_all(zermelo.join("cache")).unwrap();
    assert_eq!(vacuous(), all, "without the cache");

    std::fs::remove_dir_all(zermelo.join("cache")).unwrap();
    std::fs::remove_dir_all(zermelo.join("mir-facts")).unwrap();
    assert_eq!(vacuous(), all, "without the facts files");

    std::fs::remove_file(workspace.join("b/tests/removed.rs")).unwrap();
    assert_eq!(vacuous(), all[..2]);
}

#[test]
fn tests_that_can_run_a_workspace_binary_are_not_proven() {
    if !toolchain_installed() {
        eprintln!("skipped: {} is not installed", zermelo_mir_toolchain());
        return;
    }
    let report = run_standard("programs");
    assert_eq!(report["skipped"], Value::Array(Vec::new()));
    assert_eq!(
        reported_by(&report, "no-workspace-mentions"),
        ["none_concat", "none_std_only"]
    );
}
