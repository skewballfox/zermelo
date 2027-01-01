//! The core of zermelo: a fact graph with a cache, and the checks that use it.
//!
//! # Overview
//!
//! zermelo divides its work into two parts:
//!
//! - A **fact** is the result of an expensive step. Examples are the build
//!   graph, the per-test coverage, and a set of mutants. A [`Provider`]
//!   computes one type of fact.
//! - A **check** is a small rule that reads facts and makes [`Finding`]s.
//!   A [`Check`] is usually fast, because the facts contain the expensive data.
//!
//! The context [`Cx`] has two parts. [`Facts`] keeps the facts of a run and
//! uses a [`CacheStore`]. [`Config`] keeps typed configuration values. A
//! provider reads its configuration from `Config`. It does not read
//! environment variables or files.
//!
//! # Unknown results
//!
//! A provider can fail to compute a fact for a known reason. For example, a
//! tool is not installed. Then the provider returns [`Outcome::Unknown`].
//! A check that gets an unknown fact must not make a claim. This rule keeps
//! the findings free of false positives.
//!
//! # Example
//!
//! This example makes a provider and gets its fact two times. The provider
//! computes the fact one time only.
//!
//! ```
//! use zermelo_core::{Config, Cost, Cx, Fact, Facts, Fingerprint, MemoryCache, Outcome, Provider};
//!
//! #[derive(serde::Serialize, serde::Deserialize)]
//! struct Answer(u32);
//!
//! impl Fact for Answer {
//!     const KIND: &'static str = "answer";
//! }
//!
//! #[derive(Default)]
//! struct AnswerProvider;
//!
//! impl Provider for AnswerProvider {
//!     type Key = ();
//!     type Output = Answer;
//!     type Error = std::convert::Infallible;
//!     const NAME: &'static str = "answer";
//!     const PERSIST: bool = true;
//!
//!     fn fingerprint(&self, _: &mut Facts, _: &Config, _: &()) -> Result<Fingerprint, Self::Error> {
//!         Ok(Fingerprint::of_str("answer-inputs-v1"))
//!     }
//!
//!     fn estimate(&self, _: &Config, _: &()) -> Cost {
//!         Cost::cheap()
//!     }
//!
//!     fn compute(&self, _: &mut Facts, _: &Config, _: &()) -> Result<Outcome<Answer>, Self::Error> {
//!         Ok(Outcome::Known(Answer(42)))
//!     }
//! }
//!
//! let mut cx = Cx::new(Facts::new(Box::new(MemoryCache::default())), Config::default());
//! let first = cx.get::<AnswerProvider>(&()).unwrap();
//! assert_eq!(first.known().unwrap().0, 42);
//! assert!(cx.facts.is_cached::<AnswerProvider>(&cx.config, &()).unwrap());
//! ```

mod cache;
mod check;
mod cost;
mod cx;
mod finding;
mod fingerprint;
mod oracle_gap;
mod outcome;
mod report;

pub use cache::{CacheError, CacheStore, FsCache, MemoryCache};
pub use check::{
    Check, Level, PlanEntry, PlannedRequirement, Requirement, error_chain, plan, run_checks,
};
pub use cost::{Cost, CostTier};
pub use cx::{BoxError, Config, Cx, Fact, Facts, GetError, Provider};
pub use finding::{
    CheckId, Finding, FindingId, FunctionId, FunctionName, PackageName, ParseFindingIdError,
    Soundness, SourcePath, Subject, TargetName, TestId, TestName,
};
pub use fingerprint::{Fingerprint, FingerprintBuilder};
pub use oracle_gap::{EmptyGap, MutationScore, OracleGap, OracleGaps};
pub use outcome::{Outcome, Unknown, UnknownCause};
pub use report::{
    CheckFailure, CoverageSummary, RegionCounts, Report, SkippedCheck, SuppressedFinding,
};

/// Gets the value from an [`Outcome::Known`], or returns early with the
/// [`Outcome::Unknown`].
///
/// Use this macro in a function that returns `Result<Outcome<T>, E>`.
///
/// # Example
///
/// ```
/// use zermelo_core::{Outcome, Unknown, known};
///
/// fn double(input: Outcome<u32>) -> Result<Outcome<u32>, std::convert::Infallible> {
///     let value = known!(input);
///     Ok(Outcome::Known(value * 2))
/// }
///
/// assert_eq!(double(Outcome::Known(4)).unwrap().known(), Some(8));
/// let missing = Outcome::Unknown(Unknown::new("the tool is not installed"));
/// assert!(!double(missing).unwrap().is_known());
/// ```
#[macro_export]
macro_rules! known {
    ($outcome:expr) => {
        match $outcome {
            $crate::Outcome::Known(value) => value,
            $crate::Outcome::Unknown(unknown) => return Ok($crate::Outcome::Unknown(unknown)),
        }
    };
}
