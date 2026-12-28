use zermelo_cargo::{MutantResults, MutantResultsProvider};
use zermelo_core::{
    BoxError, Check, CheckId, Cx, Finding, Level, Outcome, Requirement, Soundness, Subject, known,
};

use crate::kills::Kills;

/// Finds tests that detect only mutants that one other test also detects.
///
/// The check compares the mutants that each test killed. It reports a test if
/// it killed one or more mutants, and one other test killed all of them. When
/// two tests killed the same mutants, the check reports only the test with
/// the greater name. Thus the check never suggests that you remove both.
///
/// The check is exact relative to the mutants that zermelo tried. A test can
/// detect other errors.
///
/// # References
///
/// Shi, Gyori, Gligoric, Zaytsev and Marinov use killed mutants to find
/// redundant tests in
/// "[Balancing Trade-Offs in Test-Suite Reduction](https://doi.org/10.1145/2635868.2635921)".
/// They compare a test with all other tests together. This check compares it
/// with one other test.
///
/// ```
/// use zermelo_checks::MutationSubsumed;
/// use zermelo_core::{Check, Level};
///
/// assert_eq!(MutationSubsumed.level(), Level::Deep);
/// ```
pub struct MutationSubsumed;

const ID: CheckId = CheckId::new("mutation-subsumed");
const SHOWN_MUTANTS: usize = 5;

impl Check for MutationSubsumed {
    fn id(&self) -> CheckId {
        ID
    }

    fn summary(&self) -> &'static str {
        "Finds tests that detect only mutants that one other test also detects."
    }

    fn level(&self) -> Level {
        Level::Deep
    }

    fn soundness(&self) -> Soundness {
        Soundness::ExactRelative
    }

    fn requires(&self) -> Vec<Requirement> {
        vec![Requirement::of::<MutantResultsProvider>(())]
    }

    fn run(&self, cx: &mut Cx) -> Result<Outcome<Vec<Finding>>, BoxError> {
        let results = known!(cx.get::<MutantResultsProvider>(&())?);
        Ok(Outcome::Known(mutation_subsumed(&results)))
    }
}

/// Returns the findings of [`MutationSubsumed`] for `results`.
///
/// ```
/// use zermelo_cargo::MutantResults;
///
/// let empty = MutantResults { functions: Vec::new() };
/// assert!(zermelo_checks::mutation_subsumed(&empty).is_empty());
/// ```
#[must_use]
pub fn mutation_subsumed(results: &MutantResults) -> Vec<Finding> {
    let kills = Kills::new(results);
    kills
        .tests()
        .filter(|(_, killed)| !killed.is_empty())
        .filter_map(|(test, killed)| {
            let (other, more) = kills.tests().find(|&(other, more)| {
                other != test
                    && killed.is_subset(more)
                    && (killed.len() < more.len() || other < test)
            })?;
            let finding = Finding::new(
                ID,
                Soundness::ExactRelative,
                Subject::Test { test: test.clone() },
                "one other test detects every mutant that the test detects",
            )
            .with_evidence(format!(
                "{other} detects the same mutants, and {} more",
                more.len() - killed.len()
            ))
            .with_evidence(format!(
                "compared with the mutants that zermelo tried; mutants that the test detects: {}",
                killed.len()
            ));
            Some(
                killed
                    .iter()
                    .take(SHOWN_MUTANTS)
                    .fold(finding, |finding, &mutant| {
                        finding.with_evidence(format!("detects {}", kills.describe(mutant)))
                    })
                    .with_suggestion(
                        "Make sure that the test checks a value or a result that the other test does not check. If not, remove it.",
                    ),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use zermelo_cargo::MutantOutcome;

    use super::*;
    use crate::fixture::{mutant_results, reported, test_id};

    fn killed(tests: &[&str]) -> MutantOutcome {
        MutantOutcome::Killed(tests.iter().copied().map(test_id).collect())
    }

    #[test]
    fn a_strict_subset_is_reported_and_no_kills_is_not() {
        let all: &[&str] = &["large", "none", "small"];
        let results = mutant_results(vec![(
            "f",
            vec![
                (all, killed(&["large", "small"])),
                (all, killed(&["large"])),
            ],
        )]);
        assert_eq!(reported(&mutation_subsumed(&results)), ["demo small"]);
    }

    #[test]
    fn equal_sets_report_all_but_the_first_name() {
        let all: &[&str] = &["a", "b", "c"];
        let results = mutant_results(vec![("f", vec![(all, killed(all))])]);
        assert_eq!(reported(&mutation_subsumed(&results)), ["demo b", "demo c"]);
    }

    #[test]
    fn two_tests_together_do_not_subsume_a_test() {
        let all: &[&str] = &["a", "b", "both"];
        let results = mutant_results(vec![(
            "f",
            vec![
                (all, killed(&["a", "both"])),
                (all, killed(&["b", "both"])),
                (all, killed(&["a"])),
                (all, killed(&["b"])),
            ],
        )]);
        assert_eq!(reported(&mutation_subsumed(&results)), Vec::<String>::new());
    }
}
