//! The checks that zermelo runs on a test suite.
//!
//! # Overview
//!
//! Each check reads facts from the [`zermelo_core::Cx`] and makes
//! [`zermelo_core::Finding`]s. The logic of each check is also available as a
//! function of the facts. Use the function to test the logic without Cargo.
//!
//! | Check | Level | Soundness | Finds |
//! |---|---|---|---|
//! | [`NoLocalCoverage`] | fast | heuristic | tests that run no library code of the workspace |
//! | [`CoverageSubsumed`] | fast | heuristic | tests whose library coverage another test also has |
//! | [`NoWorkspaceMentions`] | standard | sound | tests that no change to workspace code can affect |
//! | [`VacuousTest`] | standard | sound | tests that cannot fail |
//! | [`DuplicateTest`] | standard | exact-relative | tests with a body identical to another test |
//! | [`PseudoTestedFunction`] | deep | exact-relative | functions that tests run, but whose result no test checks |
//! | [`MutationSubsumed`] | deep | exact-relative | tests that detect only mutants that one other test also detects |
//! | [`KillsNoMutant`] | deep | heuristic | tests that run mutated functions, but detect no mutant |
//!
//! # Example
//!
//! ```no_run
//! use zermelo_cargo::CargoConfig;
//! use zermelo_core::{Config, Cx, Facts, FsCache, Level};
//!
//! let mut config = Config::default();
//! config.insert(CargoConfig::new("Cargo.toml"));
//! let mut cx = Cx::new(Facts::new(Box::new(FsCache::new("target/zermelo/cache"))), config);
//! let report = zermelo_checks::analyze(&mut cx, Level::Fast);
//! for finding in &report.findings {
//!     println!("{} {}", finding.id, finding.message);
//! }
//! ```

mod coverage_subsumed;
mod duplicate_test;
mod kills;
mod kills_no_mutant;
mod mir_tests;
mod mutation_subsumed;
mod no_local_coverage;
mod no_workspace_mentions;
mod oracle_gaps;
mod pseudo_tested_function;
mod vacuous_test;

pub use coverage_subsumed::{CoverageSubsumed, coverage_subsumed, suppress_unique_kills};
pub use duplicate_test::{DuplicateTest, duplicate_test};
pub use kills_no_mutant::{KillsNoMutant, kills_no_mutant};
pub use mutation_subsumed::{MutationSubsumed, mutation_subsumed};
pub use no_local_coverage::{NoLocalCoverage, no_local_coverage};
pub use no_workspace_mentions::{NoWorkspaceMentions, no_workspace_mentions};
pub use oracle_gaps::oracle_gaps;
pub use pseudo_tested_function::{PseudoTestedFunction, pseudo_tested_function};
pub use vacuous_test::{VacuousTest, vacuous_test};
use zermelo_cargo::{
    BuildGraphProvider, CargoConfig, MutantResultsProvider, PerTestCoverageProvider,
};
use zermelo_core::{Check, Cx, Level, Outcome, Report, run_checks};

/// Returns all checks, in the order of their level.
///
/// ```
/// let checks = zermelo_checks::all();
/// assert!(checks.iter().any(|check| check.id().as_str() == "no-local-coverage"));
/// ```
#[must_use]
pub fn all() -> Vec<Box<dyn Check>> {
    vec![
        Box::new(NoLocalCoverage),
        Box::new(CoverageSubsumed),
        Box::new(NoWorkspaceMentions),
        Box::new(VacuousTest),
        Box::new(DuplicateTest),
        Box::new(PseudoTestedFunction),
        Box::new(MutationSubsumed),
        Box::new(KillsNoMutant),
    ]
}

/// Runs all checks at `level` and adds the coverage summary to the report.
///
/// At [`Level::Deep`], the function also uses the mutant results to suppress
/// wrong findings, and adds the oracle gaps to the report. See
/// [`suppress_unique_kills`] and [`oracle_gaps`].
///
/// If [`CargoConfig::tests`] leaves out tests, the report has only findings
/// for the selected tests, and no findings about functions.
///
/// The function does not stop at a failure. The report records failures and
/// skipped checks.
///
/// ```no_run
/// use zermelo_cargo::CargoConfig;
/// use zermelo_core::{Config, Cx, Facts, Level, MemoryCache};
///
/// let mut config = Config::default();
/// config.insert(CargoConfig::new("Cargo.toml"));
/// let mut cx = Cx::new(Facts::new(Box::new(MemoryCache::default())), config);
/// let report = zermelo_checks::analyze(&mut cx, Level::Fast);
/// println!("{} findings", report.findings.len());
/// ```
pub fn analyze(cx: &mut Cx, level: Level) -> Report {
    let checks = all();
    let checks: Vec<&dyn Check> = checks.iter().map(AsRef::as_ref).collect();
    let mut report = run_checks(cx, &checks, level);
    // The compiler data contains all tests of the workspace.
    if tests_are_partial(cx)
        && let Ok(Outcome::Known(graph)) = cx.get::<BuildGraphProvider>(&())
        && let Some(cargo) = cx.config.get::<CargoConfig>()
    {
        report.findings.retain(|finding| {
            finding
                .subject
                .test()
                .is_none_or(|test| cargo.tests.contains(&graph, test))
        });
    }
    if let Ok(Outcome::Known(coverage)) = cx.get::<PerTestCoverageProvider>(&()) {
        report.coverage = Some(coverage.summary());
    }
    let mutants_failed = report
        .failures
        .iter()
        .any(|failure| failure.check == PseudoTestedFunction.id());
    if level >= PseudoTestedFunction.level()
        && !mutants_failed
        && let Ok(Outcome::Known(results)) = cx.get::<MutantResultsProvider>(&())
    {
        suppress_unique_kills(&mut report, &results);
        if !tests_are_partial(cx)
            && let (Ok(Outcome::Known(graph)), Ok(Outcome::Known(coverage))) = (
                cx.get::<BuildGraphProvider>(&()),
                cx.get::<PerTestCoverageProvider>(&()),
            )
        {
            report.oracle_gaps = Some(oracle_gaps(&graph, &coverage, &results));
        }
    }
    report
}

/// Returns `true` if the run leaves out tests of the workspace.
fn tests_are_partial(cx: &Cx) -> bool {
    cx.config
        .get::<CargoConfig>()
        .is_some_and(|cargo| cargo.tests.is_partial())
}

#[cfg(test)]
pub(crate) mod fixture {
    use zermelo_cargo::{
        BuildGraph, FileIndex, FileOwner, LineCol, Membership, Mutant, MutantOutcome,
        MutantResults, MutatedFunction, PackageInfo, PackageKey, PackageSource, PerTestCoverage,
        Region, RegionIndex, Replacement, Scope, SourceFile, Span, TestCoverage, TestRun,
        TestStatus,
    };
    use zermelo_core::{
        Finding, FunctionId, FunctionName, PackageName, SourcePath, TargetName, TestId, TestName,
    };
    use zermelo_mir::{
        BodyHash, CrateFacts, CrateName, Hazard, Location, TestFacts, Vacuity, Verdict,
    };

    /// The package `demo` with the targets `demo` and `my-tests`.
    pub fn graph() -> BuildGraph {
        BuildGraph {
            workspace_root: "/w".into(),
            target_dir: "/w/target".into(),
            packages: vec![PackageInfo {
                key: PackageKey::new("demo"),
                name: PackageName::new("demo"),
                version: "0.1.0".parse().unwrap(),
                manifest_dir: "/w".into(),
                membership: Membership::Workspace,
                source: PackageSource::Path,
                targets: vec![TargetName::new("demo"), TargetName::new("my-tests")],
                library: Some(TargetName::new("demo")),
            }],
        }
    }

    pub fn crate_facts(
        crate_name: &str,
        hazards: Vec<Hazard>,
        tests: Vec<TestFacts>,
    ) -> CrateFacts {
        CrateFacts {
            schema: zermelo_mir::SCHEMA,
            driver_version: "0.1.0".to_owned(),
            rustc_version: "rustc nightly".to_owned(),
            package: PackageName::new("demo"),
            crate_name: CrateName::new(crate_name),
            test_harness: true,
            hazards,
            tests,
        }
    }

    /// A test that no MIR check reports. Its body hash is its name.
    pub fn test_facts(name: &str) -> TestFacts {
        TestFacts {
            name: TestName::new(name),
            location: Location::new("src/lib.rs", 1, 1),
            verdict: Verdict::Unknown {
                reason: "not analyzed".to_owned(),
            },
            vacuity: Vacuity::NotProven,
            body: BodyHash::new(name),
            pointer_assertions: Vec::new(),
        }
    }

    /// The target and the name of each reported test.
    pub fn reported(findings: &[Finding]) -> Vec<String> {
        findings
            .iter()
            .filter_map(|finding| finding.subject.test())
            .map(|test| format!("{} {}", test.target, test.name))
            .collect()
    }

    pub fn test_id(name: &str) -> TestId {
        TestId {
            package: PackageName::new("demo"),
            target: TargetName::new("demo"),
            name: TestName::new(name),
        }
    }

    /// The tests that run for a mutant, and its outcome.
    pub type MutantSpec<'a> = (&'a [&'a str], MutantOutcome);

    /// Mutants for each function name.
    pub fn mutant_results(functions: Vec<(&str, Vec<MutantSpec<'_>>)>) -> MutantResults {
        let position = LineCol { line: 1, col: 1 };
        MutantResults {
            functions: functions
                .into_iter()
                .map(|(name, mutants)| MutatedFunction {
                    id: FunctionId {
                        package: PackageName::new("demo"),
                        file: SourcePath::new("src/lib.rs"),
                        name: FunctionName::new(name),
                    },
                    span: Span {
                        start: position,
                        end: position,
                    },
                    mutants: mutants
                        .into_iter()
                        .map(|(tests, outcome)| Mutant {
                            replacement: Replacement::new("0"),
                            tests: tests.iter().copied().map(test_id).collect(),
                            outcome,
                        })
                        .collect(),
                })
                .collect(),
        }
    }

    /// Coverage with one region for each scope in `scopes`, and one test for
    /// each entry in `tests`: (name, status, covered region numbers).
    pub fn coverage(scopes: &[Scope], tests: &[(&str, TestStatus, &[u32])]) -> PerTestCoverage {
        let file = FileIndex::new(0);
        let regions = scopes
            .iter()
            .zip(1..)
            .map(|(&scope, line)| Region {
                file,
                span: Span {
                    start: LineCol { line, col: 1 },
                    end: LineCol { line, col: 10 },
                },
                scope,
            })
            .collect();
        let tests = tests
            .iter()
            .map(|&(name, status, covered)| TestRun {
                id: test_id(name),
                status,
                coverage: TestCoverage::Measured(
                    covered.iter().copied().map(RegionIndex::new).collect(),
                ),
            })
            .collect();
        PerTestCoverage {
            files: vec![SourceFile {
                path: "/work/src/lib.rs".into(),
                owner: FileOwner::Workspace(PackageName::new("demo")),
            }],
            regions,
            tests,
            skipped: Vec::new(),
        }
    }
}
