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
mod no_local_coverage;
mod no_workspace_mentions;

pub use coverage_subsumed::{CoverageSubsumed, coverage_subsumed};
pub use no_local_coverage::{NoLocalCoverage, no_local_coverage};
pub use no_workspace_mentions::{NoWorkspaceMentions, no_workspace_mentions};
use zermelo_cargo::PerTestCoverageProvider;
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
    ]
}

/// Runs all checks at `level` and adds the coverage summary to the report.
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
    if let Ok(Outcome::Known(coverage)) = cx.get::<PerTestCoverageProvider>(&()) {
        report.coverage = Some(coverage.summary());
    }
    report
}

#[cfg(test)]
pub(crate) mod fixture {
    use zermelo_cargo::{
        FileIndex, FileOwner, LineCol, PerTestCoverage, Region, RegionIndex, Scope, SourceFile,
        Span, TestCoverage, TestRun, TestStatus,
    };
    use zermelo_core::{PackageName, TargetName, TestId, TestName};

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
                id: TestId {
                    package: PackageName::new("demo"),
                    target: TargetName::new("demo"),
                    name: TestName::new(name),
                },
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
