//! Runs the mutants of `test_cases/mutants`.
//!
//! The test needs the LLVM tools. Without them, it prints a message and
//! passes.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use camino::{Utf8Path, Utf8PathBuf};
use zermelo_cargo::{CargoConfig, MutantOutcome, MutantResults, MutantResultsProvider};
use zermelo_core::{Config, Cx, Facts, FsCache, Outcome};

/// Runs the mutants. Returns the results and the number of mutants that
/// were built.
fn run(workspace: &Utf8Path) -> Option<(MutantResults, usize)> {
    let mut cargo = CargoConfig::new(workspace.join("Cargo.toml"));
    cargo.test_timeout = Duration::from_secs(3);
    let mut config = Config::default();
    config.insert(cargo);
    let built = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&built);
    let facts = Facts::new(Box::new(FsCache::new(
        workspace.join("target/cache").as_std_path(),
    )))
    .with_progress(move |message| {
        if message.starts_with("mutant ") {
            counter.fetch_add(1, Ordering::Relaxed);
        }
    });
    match Cx::new(facts, config)
        .get::<MutantResultsProvider>(&())
        .unwrap()
    {
        Outcome::Known(results) => Some(((*results).clone(), built.load(Ordering::Relaxed))),
        Outcome::Unknown(why) => {
            eprintln!("skipped: {}", why.reason);
            None
        }
    }
}

fn describe(results: &MutantResults) -> Vec<String> {
    results
        .functions
        .iter()
        .flat_map(|function| {
            function.mutants.iter().map(|mutant| {
                let outcome = match &mutant.outcome {
                    MutantOutcome::Killed(_) => "killed",
                    MutantOutcome::TimedOut(_) => "timed out",
                    MutantOutcome::Survived => "survived",
                    MutantOutcome::Unviable => "unviable",
                };
                let killers: Vec<&str> = mutant
                    .outcome
                    .killers()
                    .iter()
                    .map(|test| test.name.as_str().trim_start_matches("tests::"))
                    .collect();
                format!(
                    "{} {} {outcome} [{}]",
                    function.id.name,
                    mutant.replacement,
                    killers.join(" ")
                )
            })
        })
        .collect()
}

/// Removes the directory at the end of the test.
struct TempWorkspace(Utf8PathBuf);

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn each_mutant_has_its_outcome_and_only_affected_mutants_run_again() {
    let fixture = Utf8Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test_cases/mutants");
    let temp = Utf8PathBuf::from_path_buf(std::env::temp_dir()).unwrap();
    let workspace = TempWorkspace(temp.join(format!("zermelo-mutants-{}", std::process::id())));
    std::fs::create_dir_all(workspace.0.join("src")).unwrap();
    for file in ["Cargo.toml", "Cargo.lock", "src/lib.rs"] {
        std::fs::copy(fixture.join(file), workspace.0.join(file)).unwrap();
    }
    let source = workspace.0.join("src/lib.rs");
    let original = std::fs::read_to_string(&source).unwrap();

    let Some((results, built)) = run(&workspace.0) else {
        return;
    };
    assert_eq!(
        describe(&results),
        [
            "checked_add 0 killed [adds adds_and_more]",
            "checked_add 1 killed [adds adds_and_more]",
            "checked_count 0 killed [counts]",
            "checked_count 1 killed [counts]",
            "checked_is_even true survived []",
            "checked_is_even false killed [adds_and_more]",
            "checked_next 0 timed out [counts]",
            "checked_next 1 timed out [counts]",
            "unchecked_total 0 survived []",
            "unchecked_total 1 survived []",
            "unviable_point Default::default() unviable []",
        ]
    );
    assert_eq!(built, results.mutants().count());
    assert_eq!(std::fs::read_to_string(&source).unwrap(), original);

    // `adds_and_more` runs `checked_is_even` and `checked_add`.
    let changed = original.replace("n % 2 == 0", "n.is_multiple_of(2)");
    std::fs::write(&source, format!("// A comment.\n{changed}")).unwrap();
    let (again, built) = run(&workspace.0).unwrap();
    assert_eq!(describe(&again), describe(&results));
    assert_eq!(
        built, 4,
        "only checked_add and checked_is_even are affected"
    );
}
