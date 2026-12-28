//! Output for zermelo: reports, plans and single findings, as text or JSON.
//!
//! # Overview
//!
//! - [`write_report`] writes a [`Report`] for a person or for a program.
//! - [`write_plan`] writes the plan of a run.
//! - [`write_finding`] writes one finding with all its evidence.
//! - [`save_report`] and [`load_report`] keep a report in a file, so that a
//!   later command can read it.
//!
//! # Example
//!
//! ```
//! use zermelo_core::{Level, Report};
//! use zermelo_report::{Format, GapRows, write_report};
//!
//! let report = Report::new(Level::Fast);
//! let mut out = Vec::new();
//! write_report(&mut out, &report, Format::Text, GapRows::default()).unwrap();
//! assert!(String::from_utf8(out).unwrap().contains("No findings."));
//! ```

use std::fmt::Display;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use zermelo_core::{
    CostTier, Finding, OracleGap, OracleGaps, PlanEntry, RegionCounts, Report, Soundness,
};

/// The output format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// Text for a person to read.
    Text,
    /// JSON for a program to read.
    Json,
}

/// The maximum number of files, and of functions, in the list of oracle gaps
/// in a text report. With 0, the report does not show the list. A JSON report
/// always contains all rows.
///
/// ```
/// use zermelo_report::GapRows;
///
/// assert_eq!(GapRows::default(), GapRows(10));
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GapRows(pub usize);

impl Default for GapRows {
    fn default() -> Self {
        Self(10)
    }
}

/// An error from this crate.
#[derive(Debug, thiserror::Error)]
pub enum ReportError {
    /// Writing to the output failed.
    #[error("cannot write the output")]
    Write(#[from] io::Error),
    /// zermelo cannot convert a value to JSON.
    #[error("cannot write JSON")]
    Json(#[from] serde_json::Error),
}

/// An error from [`save_report`] or [`load_report`].
#[derive(Debug, thiserror::Error)]
pub enum ReportFileError {
    /// The file operation failed.
    #[error("cannot use the report file {path}")]
    Io {
        /// The file.
        path: PathBuf,
        /// The cause.
        #[source]
        source: io::Error,
    },
    /// The file does not contain a valid report.
    #[error("the report file {path} is not valid")]
    Json {
        /// The file.
        path: PathBuf,
        /// The cause.
        #[source]
        source: serde_json::Error,
    },
}

/// Writes `report` to `out` in the format `format`.
///
/// The text format shows the coverage summary first, then the findings from
/// the strongest to the weakest, then the skipped and failed checks. If the
/// report has oracle gaps, the text shows up to `rows` files and functions.
///
/// # Errors
///
/// Returns an error if the output fails.
pub fn write_report(
    out: &mut impl Write,
    report: &Report,
    format: Format,
    rows: GapRows,
) -> Result<(), ReportError> {
    match format {
        Format::Json => write_json(out, report),
        Format::Text => Ok(write_report_text(out, report, rows)?),
    }
}

fn write_json(out: &mut impl Write, value: &impl serde::Serialize) -> Result<(), ReportError> {
    serde_json::to_writer_pretty(&mut *out, value)?;
    writeln!(out)?;
    Ok(())
}

fn write_report_text(out: &mut impl Write, report: &Report, rows: GapRows) -> io::Result<()> {
    if let Some(coverage) = &report.coverage {
        writeln!(
            out,
            "Coverage ({} tests, {} failed)",
            coverage.tests, coverage.failed_tests
        )?;
        write_counts(out, "library", coverage.local)?;
        write_counts(out, "test code", coverage.test_code)?;
        write_counts(out, "dependencies", coverage.dependencies)?;
        writeln!(out)?;
    }

    if let Some(gaps) = &report.oracle_gaps {
        write_gaps(out, gaps, rows)?;
    }

    if report.findings.is_empty() {
        writeln!(out, "No findings.")?;
    }
    for soundness in [
        Soundness::Sound,
        Soundness::ExactRelative,
        Soundness::Heuristic,
    ] {
        let group: Vec<&Finding> = report
            .findings
            .iter()
            .filter(|f| f.soundness == soundness)
            .collect();
        if group.is_empty() {
            continue;
        }
        writeln!(
            out,
            "{} findings ({soundness}): {}",
            heading(soundness),
            group.len()
        )?;
        for finding in group {
            writeln!(
                out,
                "  {} [{}] {}",
                finding.id, finding.check, finding.subject
            )?;
            writeln!(out, "      {}", finding.message)?;
        }
        writeln!(out)?;
    }

    for suppressed in &report.suppressed {
        writeln!(
            out,
            "Suppressed {} for {}: {}",
            suppressed.finding.check, suppressed.finding.subject, suppressed.reason
        )?;
    }
    for skipped in &report.skipped {
        writeln!(out, "Skipped {}: {}", skipped.check, skipped.unknown.reason)?;
        if let Some(hint) = &skipped.unknown.hint {
            writeln!(out, "  {hint}")?;
        }
    }
    for failure in &report.failures {
        writeln!(out, "Failed {}: {}", failure.check, failure.message)?;
    }
    if !report.findings.is_empty() {
        writeln!(
            out,
            "Run `cargo zermelo explain <ID>` to see the evidence for a finding."
        )?;
    }
    Ok(())
}

fn write_gaps(out: &mut impl Write, gaps: &OracleGaps, GapRows(rows): GapRows) -> io::Result<()> {
    if rows == 0 || gaps.files().is_empty() {
        return Ok(());
    }
    writeln!(
        out,
        "Oracle gap: code that tests run (coverage) but do not check (mutation score)"
    )?;
    writeln!(out, "     gap  coverage  score  mutants")?;
    write_gap_rows(out, "files", gaps.files(), rows, ToString::to_string)?;
    write_gap_rows(out, "functions", gaps.functions(), rows, |function| {
        format!("{} {}", function.file, function.name)
    })?;
    writeln!(out)
}

fn write_gap_rows<T, D: Display>(
    out: &mut impl Write,
    label: &str,
    gaps: &[OracleGap<T>],
    rows: usize,
    name: impl Fn(&T) -> D,
) -> io::Result<()> {
    writeln!(out, "  {label}")?;
    for gap in gaps.iter().take(rows) {
        let score = gap.score();
        writeln!(
            out,
            "  {:>6.1}    {:>5.1}%  {:>4.0}%  {:>7}  {}",
            gap.points(),
            gap.coverage_percent(),
            gap.score_percent(),
            score.killed + score.survived,
            name(gap.subject())
        )?;
    }
    match gaps.len().saturating_sub(rows) {
        0 => Ok(()),
        hidden => writeln!(out, "    and {hidden} more"),
    }
}

fn heading(soundness: Soundness) -> &'static str {
    match soundness {
        Soundness::Sound => "Proven",
        Soundness::ExactRelative => "Exact",
        Soundness::Heuristic => "Possible",
    }
}

fn write_counts(out: &mut impl Write, label: &str, counts: RegionCounts) -> io::Result<()> {
    match counts.percent() {
        Some(percent) => writeln!(
            out,
            "  {label:<13} {percent:>5.1}%  ({} of {} regions)",
            counts.covered, counts.total
        ),
        None => writeln!(out, "  {label:<13}     -   (no regions)"),
    }
}

/// Writes one finding with all its evidence and its suggestion.
///
/// # Errors
///
/// Returns an error if the output fails.
///
/// ```
/// use zermelo_core::{CheckId, Finding, PackageName, Soundness, Subject, TargetName, TestId, TestName};
/// use zermelo_report::{Format, write_finding};
///
/// let test = TestId {
///     package: PackageName::new("demo"),
///     target: TargetName::new("demo"),
///     name: TestName::new("tests::trims"),
/// };
/// let finding = Finding::new(CheckId::new("demo"), Soundness::Sound, Subject::Test { test }, "a message")
///     .with_evidence("a line of evidence");
/// let mut out = Vec::new();
/// write_finding(&mut out, &finding, Format::Text).unwrap();
/// assert!(String::from_utf8(out).unwrap().contains("a line of evidence"));
/// ```
pub fn write_finding(
    out: &mut impl Write,
    finding: &Finding,
    format: Format,
) -> Result<(), ReportError> {
    if format == Format::Json {
        return write_json(out, finding);
    }
    writeln!(
        out,
        "{} [{}] {}",
        finding.id, finding.soundness, finding.check
    )?;
    writeln!(out, "  {}", finding.subject)?;
    writeln!(out, "  {}", finding.message)?;
    if !finding.evidence.is_empty() {
        writeln!(out, "  Evidence:")?;
        for line in &finding.evidence {
            writeln!(out, "    - {line}")?;
        }
    }
    if let Some(suggestion) = &finding.suggestion {
        writeln!(out, "  Suggestion: {suggestion}")?;
    }
    Ok(())
}

/// Writes a plan: each check, its soundness, and the cost of its facts.
///
/// # Errors
///
/// Returns an error if the output fails.
///
/// ```
/// use zermelo_report::{Format, write_plan};
///
/// let mut out = Vec::new();
/// write_plan(&mut out, &[], Format::Text).unwrap();
/// assert!(String::from_utf8(out).unwrap().contains("No checks"));
/// ```
pub fn write_plan(
    out: &mut impl Write,
    plan: &[PlanEntry],
    format: Format,
) -> Result<(), ReportError> {
    if format == Format::Json {
        return write_json(out, &plan);
    }
    if plan.is_empty() {
        writeln!(out, "No checks run at this level.")?;
        return Ok(());
    }
    let mut highest = CostTier::Trivial;
    for entry in plan {
        writeln!(out, "{} ({})", entry.check, entry.soundness)?;
        writeln!(out, "  {}", entry.summary)?;
        for requirement in &entry.requirements {
            match &requirement.cost {
                Ok(cost) => {
                    highest = highest.max(cost.tier);
                    writeln!(out, "  needs {}: {cost}", requirement.provider)?;
                }
                Err(reason) => writeln!(
                    out,
                    "  needs {}: cost unknown ({reason})",
                    requirement.provider
                )?,
            }
        }
    }
    writeln!(out)?;
    writeln!(out, "Highest cost: {highest}")?;
    Ok(())
}

/// Writes `report` as JSON to the file `path`. The function makes the
/// parent directory if it does not exist.
///
/// # Errors
///
/// Returns an error if the file operation fails.
///
/// ```
/// use zermelo_core::{Level, Report};
///
/// let path = std::env::temp_dir().join(format!("zermelo-report-{}.json", std::process::id()));
/// zermelo_report::save_report(&path, &Report::new(Level::Fast)).unwrap();
/// let loaded = zermelo_report::load_report(&path).unwrap();
/// assert_eq!(loaded.level, Level::Fast);
/// ```
pub fn save_report(path: &Path, report: &Report) -> Result<(), ReportFileError> {
    let io_error = |source| ReportFileError::Io {
        path: path.to_owned(),
        source,
    };
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(io_error)?;
    }
    let bytes = serde_json::to_vec_pretty(report).map_err(|source| ReportFileError::Json {
        path: path.to_owned(),
        source,
    })?;
    fs::write(path, bytes).map_err(io_error)
}

/// Reads a report that [`save_report`] wrote.
///
/// # Errors
///
/// Returns an error if the file does not exist or is not a valid report.
pub fn load_report(path: &Path) -> Result<Report, ReportFileError> {
    let bytes = fs::read(path).map_err(|source| ReportFileError::Io {
        path: path.to_owned(),
        source,
    })?;
    serde_json::from_slice(&bytes).map_err(|source| ReportFileError::Json {
        path: path.to_owned(),
        source,
    })
}
