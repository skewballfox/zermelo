use zermelo_cargo::{PerTestCoverage, PerTestCoverageProvider, Scope};
use zermelo_core::{
    BoxError, Check, CheckId, Cx, Finding, Level, Outcome, Requirement, Soundness, Subject, known,
};

/// Finds passed tests that run no library code of the workspace.
///
/// Such a test usually checks only a dependency or the standard library.
///
/// The check is a heuristic. A test can check a constant, a type layout, or
/// code that a macro made. These things have no coverage regions. A later
/// check that reads compiler data will be sound.
///
/// ```
/// use zermelo_checks::NoLocalCoverage;
/// use zermelo_core::{Check, Soundness};
///
/// assert_eq!(NoLocalCoverage.soundness(), Soundness::Heuristic);
/// ```
pub struct NoLocalCoverage;

const ID: CheckId = CheckId::new("no-local-coverage");

impl Check for NoLocalCoverage {
    fn id(&self) -> CheckId {
        ID
    }

    fn summary(&self) -> &'static str {
        "Finds tests that run no library code of the workspace."
    }

    fn level(&self) -> Level {
        Level::Fast
    }

    fn soundness(&self) -> Soundness {
        Soundness::Heuristic
    }

    fn requires(&self) -> Vec<Requirement> {
        vec![Requirement::of::<PerTestCoverageProvider>(())]
    }

    fn run(&self, cx: &mut Cx) -> Result<Outcome<Vec<Finding>>, BoxError> {
        let coverage = known!(cx.get::<PerTestCoverageProvider>(&())?);
        Ok(Outcome::Known(no_local_coverage(&coverage)))
    }
}

/// Returns the findings of [`NoLocalCoverage`] for `coverage`.
///
/// The function ignores tests that failed or that have no coverage data.
///
/// ```
/// use zermelo_cargo::PerTestCoverage;
///
/// let empty = PerTestCoverage { files: Vec::new(), regions: Vec::new(), tests: Vec::new(), skipped: Vec::new() };
/// assert!(zermelo_checks::no_local_coverage(&empty).is_empty());
/// ```
#[must_use]
pub fn no_local_coverage(coverage: &PerTestCoverage) -> Vec<Finding> {
    coverage
        .tests
        .iter()
        .filter_map(|run| {
            let covered = run.passed_coverage()?;
            if coverage.in_scope(covered, Scope::Library).next().is_some() {
                return None;
            }
            let dependency =
                coverage.in_scope(covered, Scope::Dependency).count() + coverage.in_scope(covered, Scope::Std).count();
            let test_code = coverage.in_scope(covered, Scope::TestCode).count();
            Some(
                Finding::new(
                    ID,
                    Soundness::Heuristic,
                    Subject::Test { test: run.id.clone() },
                    "the test runs no library code of this workspace",
                )
                .with_evidence(format!(
                    "covered regions: 0 library, {test_code} test code, {dependency} dependency"
                ))
                .with_evidence("not tracked yet: constants, type layouts, and code that macros make")
                .with_suggestion(
                    "If the test checks only a dependency or the standard library, remove it or move it to that project.",
                ),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use zermelo_cargo::{Scope, TestStatus};

    use super::*;
    use crate::fixture::coverage;

    #[test]
    fn reports_only_passed_tests_without_library_regions() {
        let data = coverage(
            &[Scope::Library, Scope::TestCode, Scope::Dependency],
            &[
                ("uses_library", TestStatus::Passed, &[0, 1]),
                ("only_dependency", TestStatus::Passed, &[1, 2]),
                ("failed_dependency", TestStatus::Failed, &[1, 2]),
            ],
        );
        let findings = no_local_coverage(&data);
        let names: Vec<_> = findings
            .iter()
            .map(|finding| match &finding.subject {
                Subject::Test { test } => test.name.as_str(),
            })
            .collect();
        assert_eq!(names, ["only_dependency"]);
        assert_eq!(
            findings[0].evidence[0],
            "covered regions: 0 library, 1 test code, 1 dependency"
        );
    }
}
