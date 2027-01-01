use serde::{Deserialize, Serialize};

use crate::{CheckId, Finding, FindingId, Level, OracleGaps, Soundness, Unknown, UnknownCause};

/// A check that did not run because a fact was unknown.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkippedCheck {
    /// The check name.
    pub check: CheckId,
    /// Why the fact was unknown.
    pub unknown: Unknown,
}

/// A check that failed with an error.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckFailure {
    /// The check name.
    pub check: CheckId,
    /// The error message, with its causes.
    pub message: String,
}

/// A finding that another fact of the same run shows to be wrong.
///
/// ```
/// use zermelo_core::{Level, Report};
///
/// assert!(Report::new(Level::Fast).suppressed.is_empty());
/// ```
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SuppressedFinding {
    /// The finding.
    pub finding: Finding,
    /// Why the finding is wrong.
    pub reason: String,
}

/// The number of coverage regions in a scope, and how many of them ran.
///
/// ```
/// use zermelo_core::RegionCounts;
///
/// let counts = RegionCounts { total: 4, covered: 3 };
/// assert_eq!(counts.percent(), Some(75.0));
/// assert_eq!(RegionCounts::default().percent(), None);
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegionCounts {
    /// All regions.
    pub total: u32,
    /// Regions that at least one test ran.
    pub covered: u32,
}

impl RegionCounts {
    /// Returns the covered part as a percentage, or `None` if there are no
    /// regions.
    #[must_use]
    pub fn percent(&self) -> Option<f64> {
        (self.total > 0).then(|| f64::from(self.covered) * 100.0 / f64::from(self.total))
    }
}

/// A summary of the coverage of a test suite.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoverageSummary {
    /// The number of tests that ran.
    pub tests: u32,
    /// The number of tests that failed.
    pub failed_tests: u32,
    /// Regions in the library code of the workspace. Test code is not
    /// included.
    pub local: RegionCounts,
    /// Regions in the test code of the workspace.
    pub test_code: RegionCounts,
    /// Regions in dependencies.
    pub dependencies: RegionCounts,
}

/// The result of a run.
///
/// # Example
///
/// ```
/// use zermelo_core::{Level, Report, Soundness};
///
/// let report = Report::new(Level::Fast);
/// assert!(!report.has_findings_at_least(Soundness::Heuristic));
/// ```
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Report {
    /// The version of zermelo that made the report.
    pub version: String,
    /// The level of the run.
    pub level: Level,
    /// The coverage summary, if the coverage is known.
    pub coverage: Option<CoverageSummary>,
    /// The code that tests run but do not check, if mutants ran.
    #[serde(default)]
    pub oracle_gaps: Option<OracleGaps>,
    /// The findings, strongest first.
    pub findings: Vec<Finding>,
    /// Findings that a check made, but that another fact shows to be wrong.
    #[serde(default)]
    pub suppressed: Vec<SuppressedFinding>,
    /// Checks that did not run.
    pub skipped: Vec<SkippedCheck>,
    /// Checks that failed.
    pub failures: Vec<CheckFailure>,
}

impl Report {
    /// Makes an empty report.
    #[must_use]
    pub fn new(level: Level) -> Self {
        Self {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            level,
            coverage: None,
            oracle_gaps: None,
            findings: Vec::new(),
            suppressed: Vec::new(),
            skipped: Vec::new(),
            failures: Vec::new(),
        }
    }

    /// Returns `true` if a finding has a soundness of `minimum` or stronger.
    #[must_use]
    pub fn has_findings_at_least(&self, minimum: Soundness) -> bool {
        self.findings
            .iter()
            .any(|finding| finding.soundness >= minimum)
    }

    /// Returns `true` if a check failed, or if zermelo skipped a check because
    /// of a failure, such as a build with errors.
    ///
    /// ```
    /// use zermelo_core::{CheckId, Level, Report, SkippedCheck, Unknown};
    ///
    /// let mut report = Report::new(Level::Fast);
    /// let check = CheckId::new("demo");
    /// report.skipped.push(SkippedCheck { check: check.clone(), unknown: Unknown::new("no tool") });
    /// assert!(!report.has_failures());
    /// report.skipped.push(SkippedCheck { check, unknown: Unknown::failure("no build") });
    /// assert!(report.has_failures());
    /// ```
    #[must_use]
    pub fn has_failures(&self) -> bool {
        !self.failures.is_empty()
            || self
                .skipped
                .iter()
                .any(|skipped| skipped.unknown.cause == UnknownCause::Failure)
    }

    /// Returns the finding with the identifier `id`, if it exists.
    ///
    /// ```
    /// use zermelo_core::{FindingId, Level, Report};
    ///
    /// let id: FindingId = "Z0000000000".parse().unwrap();
    /// assert!(Report::new(Level::Fast).finding(&id).is_none());
    /// ```
    #[must_use]
    pub fn finding(&self, id: &FindingId) -> Option<&Finding> {
        self.findings.iter().find(|finding| &finding.id == id)
    }
}
