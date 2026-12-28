use zermelo_cargo::{
    BuildGraph, BuildGraphProvider, MirDriverProvider, MirFacts, MirFactsProvider,
};
use zermelo_core::{
    BoxError, Check, CheckId, Cx, Finding, Level, Outcome, Requirement, Soundness, Subject, known,
};
use zermelo_mir::Vacuity;

use crate::mir_tests::tests;

/// Finds tests that cannot fail and that check nothing.
///
/// Such a test has an empty body, or each of its assertions is always true.
/// Examples are `assert!(true)`, `assert_eq!(1, 1)` and `assert_eq!(x, x)`.
///
/// The check is sound. The driver accepts only these forms, and bindings that
/// run no code. A test with any other statement is not reported. For example,
/// a test that calls `unwrap` and has no assertion is not reported.
///
/// ```
/// use zermelo_checks::VacuousTest;
/// use zermelo_core::{Check, Level, Soundness};
///
/// assert_eq!(VacuousTest.soundness(), Soundness::Sound);
/// assert_eq!(VacuousTest.level(), Level::Standard);
/// ```
pub struct VacuousTest;

const ID: CheckId = CheckId::new("vacuous-test");

impl Check for VacuousTest {
    fn id(&self) -> CheckId {
        ID
    }

    fn summary(&self) -> &'static str {
        "Finds tests that cannot fail and that check nothing."
    }

    fn level(&self) -> Level {
        Level::Standard
    }

    fn soundness(&self) -> Soundness {
        Soundness::Sound
    }

    fn requires(&self) -> Vec<Requirement> {
        vec![
            Requirement::of::<BuildGraphProvider>(()),
            Requirement::of::<MirDriverProvider>(()),
            Requirement::of::<MirFactsProvider>(()),
        ]
    }

    fn run(&self, cx: &mut Cx) -> Result<Outcome<Vec<Finding>>, BoxError> {
        let graph = known!(cx.get::<BuildGraphProvider>(&())?);
        let mir = known!(cx.get::<MirFactsProvider>(&())?);
        Ok(Outcome::Known(vacuous_test(&mir, &graph)))
    }
}

/// Returns the findings of [`VacuousTest`] for `mir`.
///
/// ```
/// use zermelo_cargo::{BuildGraph, MirFacts};
///
/// let mir = MirFacts { toolchain: "nightly".to_owned(), crates: Vec::new() };
/// let graph = BuildGraph { workspace_root: "/w".into(), target_dir: "/w/target".into(), packages: Vec::new() };
/// assert!(zermelo_checks::vacuous_test(&mir, &graph).is_empty());
/// ```
#[must_use]
pub fn vacuous_test(mir: &MirFacts, graph: &BuildGraph) -> Vec<Finding> {
    tests(mir, graph)
        .filter_map(|test| match test.facts.vacuity {
            Vacuity::Vacuous { reason } => Some((test, reason)),
            Vacuity::NotProven => None,
        })
        .map(|(test, reason)| {
            Finding::new(
                ID,
                Soundness::Sound,
                Subject::Test { test: test.id },
                "the test cannot fail and checks nothing",
            )
            .with_evidence(reason.to_string())
            .with_evidence(format!("test function: {}", test.facts.location))
            .with_evidence(format!("analyzed with {}", test.rustc_version))
            .with_suggestion("Remove the test, or add an assertion about your code.")
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use zermelo_mir::{TestFacts, VacuousReason};

    use super::*;
    use crate::fixture::{crate_facts, graph, reported, test_facts};

    #[test]
    fn reports_only_proven_tests() {
        let vacuous = TestFacts {
            vacuity: Vacuity::Vacuous {
                reason: VacuousReason::EmptyBody,
            },
            ..test_facts("empty")
        };
        let mir = MirFacts {
            toolchain: "nightly".to_owned(),
            crates: vec![crate_facts(
                "demo",
                Vec::new(),
                vec![vacuous, test_facts("useful")],
            )],
        };
        assert_eq!(reported(&vacuous_test(&mir, &graph())), ["demo empty"]);
    }
}
