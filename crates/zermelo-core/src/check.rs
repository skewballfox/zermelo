use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{
    BoxError, CheckId, Config, Cost, Cx, Facts, Finding, GetError, Outcome, Provider, Report,
    Soundness,
};

/// How much work a run does. Each level contains the checks of the levels
/// before it.
///
/// ```
/// use zermelo_core::Level;
///
/// assert!(Level::Fast < Level::Deep);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Level {
    /// Coverage and the static checks. A run takes about as long as one run
    /// of the test suite.
    Fast,
    /// Analyses of compiler data and contracts, in addition to `Fast`.
    Standard,
    /// Mutation testing, dependency test suites and model checking, in
    /// addition to `Standard`.
    Deep,
}

impl fmt::Display for Level {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Level::Fast => "fast",
            Level::Standard => "standard",
            Level::Deep => "deep",
        })
    }
}

/// A rule that reads facts and makes findings.
///
/// A check must return [`Outcome::Unknown`] when a fact that it needs is
/// unknown. It must not guess.
///
/// # Example
///
/// ```
/// use zermelo_core::{BoxError, Check, CheckId, Cx, Finding, Level, Outcome, Requirement, Soundness};
///
/// struct NoFindings;
///
/// impl Check for NoFindings {
///     fn id(&self) -> CheckId {
///         CheckId::new("no-findings")
///     }
///     fn summary(&self) -> &'static str {
///         "Makes no findings."
///     }
///     fn level(&self) -> Level {
///         Level::Fast
///     }
///     fn soundness(&self) -> Soundness {
///         Soundness::Sound
///     }
///     fn requires(&self) -> Vec<Requirement> {
///         Vec::new()
///     }
///     fn run(&self, _cx: &mut Cx) -> Result<Outcome<Vec<Finding>>, BoxError> {
///         Ok(Outcome::Known(Vec::new()))
///     }
/// }
///
/// assert_eq!(NoFindings.id().as_str(), "no-findings");
/// ```
pub trait Check {
    /// The name of the check.
    fn id(&self) -> CheckId;
    /// One sentence that tells what the check finds.
    fn summary(&self) -> &'static str;
    /// The lowest level that runs the check.
    fn level(&self) -> Level;
    /// The soundness of the findings of the check.
    fn soundness(&self) -> Soundness;
    /// The facts that the check reads.
    fn requires(&self) -> Vec<Requirement>;
    /// Runs the check.
    ///
    /// # Errors
    ///
    /// Returns an error for a failure that the check did not expect.
    fn run(&self, cx: &mut Cx) -> Result<Outcome<Vec<Finding>>, BoxError>;
}

type Probe = Box<dyn Fn(&mut Facts, &Config) -> Result<Cost, GetError>>;

/// A fact that a check reads. A plan uses it to find the cost of a check.
///
/// # Example
///
/// ```
/// use zermelo_core::{Config, Cost, Facts, Fact, Fingerprint, MemoryCache, Outcome, Provider, Requirement};
///
/// #[derive(serde::Serialize, serde::Deserialize)]
/// struct Empty;
/// impl Fact for Empty {
///     const KIND: &'static str = "empty";
/// }
///
/// #[derive(Default)]
/// struct EmptyProvider;
/// impl Provider for EmptyProvider {
///     type Key = ();
///     type Output = Empty;
///     type Error = std::convert::Infallible;
///     const NAME: &'static str = "empty";
///     const PERSIST: bool = false;
///     fn fingerprint(&self, _: &mut Facts, _: &Config, _: &()) -> Result<Fingerprint, Self::Error> {
///         Ok(Fingerprint::of_str("empty"))
///     }
///     fn estimate(&self, _: &Config, _: &()) -> Cost {
///         Cost::cheap()
///     }
///     fn compute(&self, _: &mut Facts, _: &Config, _: &()) -> Result<Outcome<Empty>, Self::Error> {
///         Ok(Outcome::Known(Empty))
///     }
/// }
///
/// let requirement = Requirement::of::<EmptyProvider>(());
/// assert_eq!(requirement.provider(), "empty");
/// ```
pub struct Requirement {
    provider: &'static str,
    probe: Probe,
}

impl Requirement {
    /// Makes a requirement for the fact of provider `P` for `key`.
    #[must_use]
    pub fn of<P: Provider>(key: P::Key) -> Self {
        Self {
            provider: P::NAME,
            probe: Box::new(move |facts, config| facts.estimate::<P>(config, &key)),
        }
    }

    /// Returns the provider name.
    #[must_use]
    pub fn provider(&self) -> &'static str {
        self.provider
    }
}

/// One requirement in a plan, with its cost.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PlannedRequirement {
    /// The provider name.
    pub provider: String,
    /// The cost, or the reason that zermelo cannot find the cost.
    pub cost: Result<Cost, String>,
}

/// One check in a plan.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PlanEntry {
    /// The check name.
    pub check: CheckId,
    /// What the check finds.
    pub summary: String,
    /// The soundness of the findings.
    pub soundness: Soundness,
    /// The facts that the check reads, with their costs.
    pub requirements: Vec<PlannedRequirement>,
}

/// Returns the plan for the checks at `level`, without a run of the checks.
///
/// A plan can compute cheap facts to find fingerprints, for example the
/// build graph. It does not compute expensive facts.
///
/// ```
/// use zermelo_core::{Check, Config, Cx, Facts, Level, MemoryCache, plan};
///
/// let mut cx = Cx::new(Facts::new(Box::new(MemoryCache::default())), Config::default());
/// let checks: Vec<&dyn Check> = Vec::new();
/// assert!(plan(&mut cx, &checks, Level::Deep).is_empty());
/// ```
pub fn plan(cx: &mut Cx, checks: &[&dyn Check], level: Level) -> Vec<PlanEntry> {
    checks
        .iter()
        .filter(|check| check.level() <= level)
        .map(|check| PlanEntry {
            check: check.id(),
            summary: check.summary().to_owned(),
            soundness: check.soundness(),
            requirements: check
                .requires()
                .iter()
                .map(|requirement| PlannedRequirement {
                    provider: requirement.provider.to_owned(),
                    cost: (requirement.probe)(&mut cx.facts, &cx.config)
                        .map_err(|err| error_chain(&err)),
                })
                .collect(),
        })
        .collect()
}

/// Runs the checks at `level` and collects the results in a [`Report`].
///
/// A check that fails does not stop the run. The report records the failure.
///
/// ```
/// use zermelo_core::{Check, Config, Cx, Facts, Level, MemoryCache, run_checks};
///
/// let mut cx = Cx::new(Facts::new(Box::new(MemoryCache::default())), Config::default());
/// let checks: Vec<&dyn Check> = Vec::new();
/// let report = run_checks(&mut cx, &checks, Level::Fast);
/// assert!(report.findings.is_empty());
/// ```
pub fn run_checks(cx: &mut Cx, checks: &[&dyn Check], level: Level) -> Report {
    let mut report = Report::new(level);
    for check in checks.iter().filter(|check| check.level() <= level) {
        cx.facts.progress(&format!("running check {}", check.id()));
        match check.run(cx) {
            Ok(Outcome::Known(findings)) => report.findings.extend(findings),
            Ok(Outcome::Unknown(unknown)) => report.skipped.push(crate::SkippedCheck {
                check: check.id(),
                unknown,
            }),
            Err(err) => report.failures.push(crate::CheckFailure {
                check: check.id(),
                message: error_chain(err.as_ref()),
            }),
        }
    }
    report
        .findings
        .sort_by(|a, b| b.soundness.cmp(&a.soundness).then_with(|| a.id.cmp(&b.id)));
    report
}

/// Returns the message of an error and of all its causes, separated by `: `.
///
/// ```
/// use zermelo_core::error_chain;
///
/// let err = std::io::Error::other("disk full");
/// assert_eq!(error_chain(&err), "disk full");
/// ```
#[must_use]
pub fn error_chain(err: &(dyn std::error::Error + 'static)) -> String {
    let mut message = err.to_string();
    let mut source = err.source();
    while let Some(cause) = source {
        message.push_str(": ");
        message.push_str(&cause.to_string());
        source = cause.source();
    }
    message
}
