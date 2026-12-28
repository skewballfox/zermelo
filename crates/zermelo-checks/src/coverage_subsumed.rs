use zermelo_cargo::{MutantResults, PerTestCoverage, PerTestCoverageProvider, RegionIndex, Scope};
use zermelo_core::{
    BoxError, Check, CheckId, Cx, Finding, Level, Outcome, Report, Requirement, Soundness, Subject,
    SuppressedFinding, TestId, known,
};

use crate::kills::Kills;

/// Finds passed tests whose library coverage is a subset of the library
/// coverage of one other passed test.
///
/// The check is a heuristic. Two tests can run the same code with different
/// values, or check different results.
///
/// If the run also has mutant results, use [`suppress_unique_kills`] to remove
/// findings that the results show to be wrong.
///
/// When two tests have the same coverage, the check reports only the test
/// with the greater name. Thus the check never suggests that you remove both.
///
/// # References
///
/// Harrold, Gupta and Soffa remove tests that meet no additional requirement in
/// "[A Methodology for Controlling the Size of a Test Suite](https://doi.org/10.1145/152388.152391)".
/// Koochakzadeh and Garousi report false positives of coverage data in
/// "[A Tester-Assisted Methodology for Test Redundancy Detection](https://doi.org/10.1155/2010/932686)".
///
/// ```
/// use zermelo_checks::CoverageSubsumed;
/// use zermelo_core::{Check, Level};
///
/// assert_eq!(CoverageSubsumed.level(), Level::Fast);
/// ```
pub struct CoverageSubsumed;

pub(crate) const ID: CheckId = CheckId::new("coverage-subsumed");
const SHOWN_SUPERSETS: usize = 3;

impl Check for CoverageSubsumed {
    fn id(&self) -> CheckId {
        ID
    }

    fn summary(&self) -> &'static str {
        "Finds tests whose library coverage another test also has."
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
        Ok(Outcome::Known(coverage_subsumed(&coverage)))
    }
}

struct LibrarySet<'a> {
    test: &'a TestId,
    regions: Vec<RegionIndex>,
}

/// Returns the findings of [`CoverageSubsumed`] for `coverage`.
///
/// The function ignores tests that failed, tests without coverage data, and
/// tests that run no library code.
///
/// ```
/// use zermelo_cargo::PerTestCoverage;
///
/// let empty = PerTestCoverage { files: Vec::new(), regions: Vec::new(), tests: Vec::new(), skipped: Vec::new() };
/// assert!(zermelo_checks::coverage_subsumed(&empty).is_empty());
/// ```
#[must_use]
pub fn coverage_subsumed(coverage: &PerTestCoverage) -> Vec<Finding> {
    let mut sets: Vec<LibrarySet<'_>> = coverage
        .tests
        .iter()
        .filter_map(|run| {
            let regions: Vec<_> = coverage
                .in_scope(run.passed_coverage()?, Scope::Library)
                .collect();
            (!regions.is_empty()).then_some(LibrarySet {
                test: &run.id,
                regions,
            })
        })
        .collect();
    sets.sort_by(|a, b| {
        a.regions
            .len()
            .cmp(&b.regions.len())
            .then_with(|| a.test.cmp(b.test))
    });

    let mut findings = Vec::new();
    let mut supersets = Vec::new();
    for (i, small) in sets.iter().enumerate() {
        supersets.clear();
        for (j, large) in sets
            .iter()
            .enumerate()
            .skip_while(|&(_, large)| large.regions.len() < small.regions.len())
        {
            if i == j || !is_subset(&small.regions, &large.regions) {
                continue;
            }
            let same = small.regions.len() == large.regions.len();
            if same && small.test < large.test {
                continue;
            }
            supersets.push(large);
        }
        if supersets.is_empty() {
            continue;
        }
        let mut finding = Finding::new(
            ID,
            Soundness::Heuristic,
            Subject::Test {
                test: small.test.clone(),
            },
            match supersets.len() {
                1 => "every library region that the test runs, another test also runs".to_owned(),
                n => format!(
                    "every library region that the test runs, each of {n} other tests also runs"
                ),
            },
        )
        .with_evidence(format!(
            "library regions of this test: {}",
            small.regions.len()
        ));
        for large in supersets.iter().take(SHOWN_SUPERSETS) {
            finding = finding.with_evidence(format!(
                "also run by {} ({} library regions)",
                large.test,
                large.regions.len()
            ));
        }
        findings.push(finding.with_suggestion(
            "Make sure that the test checks a value or a result that the other tests do not check. If not, remove it.",
        ));
    }
    findings
}

/// Suppresses each finding of [`CoverageSubsumed`] for a test that detects a
/// mutant that no other test detects.
///
/// The function moves these findings to [`Report::suppressed`] and gives the
/// mutant as the reason. It does not change other findings.
///
/// ```
/// use zermelo_cargo::MutantResults;
/// use zermelo_core::{Level, Report};
///
/// let mut report = Report::new(Level::Deep);
/// let results = MutantResults { functions: Vec::new() };
/// zermelo_checks::suppress_unique_kills(&mut report, &results);
/// assert!(report.suppressed.is_empty());
/// ```
pub fn suppress_unique_kills(report: &mut Report, results: &MutantResults) {
    let kills = Kills::new(results);
    for finding in std::mem::take(&mut report.findings) {
        let unique = (finding.check == ID)
            .then(|| kills.only_killed_by(finding.subject.test()?))
            .flatten();
        match unique {
            Some(mutant) => report.suppressed.push(SuppressedFinding {
                reason: format!(
                    "only this test detects the mutant {}",
                    kills.describe(mutant)
                ),
                finding,
            }),
            None => report.findings.push(finding),
        }
    }
}

/// Returns `true` if every element of `small` is in `large`. Both slices
/// must be in ascending order.
fn is_subset(small: &[RegionIndex], large: &[RegionIndex]) -> bool {
    let mut large = large.iter();
    small
        .iter()
        .all(|item| large.any(|candidate| candidate == item))
}

#[cfg(test)]
mod tests {
    use zermelo_cargo::{MutantOutcome, Scope, TestStatus};

    use super::*;
    use crate::fixture::{coverage, mutant_results, test_id};

    fn reported(findings: &[Finding]) -> Vec<&str> {
        findings
            .iter()
            .filter_map(|finding| Some(finding.subject.test()?.name.as_str()))
            .collect()
    }

    #[test]
    fn strict_subset_is_reported_and_superset_is_not() {
        let lib = [Scope::Library; 3];
        let data = coverage(
            &lib,
            &[
                ("all", TestStatus::Passed, &[0, 1, 2]),
                ("low", TestStatus::Passed, &[1]),
            ],
        );
        assert_eq!(reported(&coverage_subsumed(&data)), ["low"]);
    }

    #[test]
    fn equal_sets_report_only_one_test() {
        let lib = [Scope::Library; 2];
        let data = coverage(
            &lib,
            &[
                ("a", TestStatus::Passed, &[0, 1]),
                ("b", TestStatus::Passed, &[0, 1]),
            ],
        );
        assert_eq!(reported(&coverage_subsumed(&data)), ["b"]);
    }

    #[test]
    fn non_library_regions_and_failed_tests_are_ignored() {
        let scopes = [Scope::Library, Scope::TestCode, Scope::Dependency];
        let data = coverage(
            &scopes,
            &[
                ("with_extra", TestStatus::Passed, &[0, 1, 2]),
                ("plain", TestStatus::Passed, &[0]),
                ("failed_superset", TestStatus::Failed, &[0, 1, 2]),
            ],
        );
        assert_eq!(reported(&coverage_subsumed(&data)), ["with_extra"]);
    }

    #[test]
    fn only_a_test_with_a_unique_kill_is_suppressed() {
        let data = coverage(
            &[Scope::Library; 2],
            &[
                ("all", TestStatus::Passed, &[0, 1]),
                ("shared", TestStatus::Passed, &[0]),
                ("unique", TestStatus::Passed, &[0]),
            ],
        );
        let mut report = Report::new(Level::Deep);
        report.findings = coverage_subsumed(&data);
        assert_eq!(reported(&report.findings), ["shared", "unique"]);

        let killed =
            |names: &[&str]| MutantOutcome::Killed(names.iter().copied().map(test_id).collect());
        let tests: &[&str] = &["all", "shared", "unique"];
        let results = mutant_results(vec![(
            "f",
            vec![
                (tests, killed(&["all", "shared"])),
                (tests, killed(&["unique"])),
            ],
        )]);
        suppress_unique_kills(&mut report, &results);
        assert_eq!(reported(&report.findings), ["shared"]);
        assert_eq!(report.suppressed.len(), 1);
    }

    #[test]
    fn subset_check_needs_every_element() {
        let r = |v: &[u32]| v.iter().copied().map(RegionIndex::new).collect::<Vec<_>>();
        assert!(is_subset(&r(&[1, 3]), &r(&[0, 1, 2, 3])));
        assert!(!is_subset(&r(&[1, 4]), &r(&[0, 1, 2, 3])));
        assert!(is_subset(&r(&[]), &r(&[0])));
    }
}
