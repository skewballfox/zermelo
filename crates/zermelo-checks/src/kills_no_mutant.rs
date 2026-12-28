use zermelo_cargo::{MutantResults, MutantResultsProvider};
use zermelo_core::{
    BoxError, Check, CheckId, Cx, Finding, Level, Outcome, Requirement, Soundness, Subject, known,
};

use crate::kills::Kills;

/// Finds passed tests that run changed functions, but detect no change.
///
/// The check is a heuristic. A test can be useful without an assertion, for
/// example a test that makes sure that the code does not panic.
///
/// ```
/// use zermelo_checks::KillsNoMutant;
/// use zermelo_core::{Check, Level};
///
/// assert_eq!(KillsNoMutant.level(), Level::Deep);
/// ```
pub struct KillsNoMutant;

const ID: CheckId = CheckId::new("kills-no-mutant");
const SHOWN_MUTANTS: usize = 5;

impl Check for KillsNoMutant {
    fn id(&self) -> CheckId {
        ID
    }

    fn summary(&self) -> &'static str {
        "Finds tests that run mutated functions, but detect no mutant."
    }

    fn level(&self) -> Level {
        Level::Deep
    }

    fn soundness(&self) -> Soundness {
        Soundness::Heuristic
    }

    fn requires(&self) -> Vec<Requirement> {
        vec![Requirement::of::<MutantResultsProvider>(())]
    }

    fn run(&self, cx: &mut Cx) -> Result<Outcome<Vec<Finding>>, BoxError> {
        let results = known!(cx.get::<MutantResultsProvider>(&())?);
        Ok(Outcome::Known(kills_no_mutant(&results)))
    }
}

/// Returns the findings of [`KillsNoMutant`] for `results`.
///
/// ```
/// use zermelo_cargo::MutantResults;
///
/// let empty = MutantResults { functions: Vec::new() };
/// assert!(zermelo_checks::kills_no_mutant(&empty).is_empty());
/// ```
#[must_use]
pub fn kills_no_mutant(results: &MutantResults) -> Vec<Finding> {
    let kills = Kills::new(results);
    kills
        .tests()
        .filter(|(_, killed)| killed.is_empty())
        .map(|(test, _)| {
            let ran: Vec<_> = kills.ran_with(test).collect();
            let finding = Finding::new(
                ID,
                Soundness::Heuristic,
                Subject::Test { test: test.clone() },
                "the test passes with every mutant of the functions that it runs",
            )
            .with_evidence(format!("mutants that the test ran with: {}", ran.len()));
            ran.iter()
                .take(SHOWN_MUTANTS)
                .fold(finding, |finding, &mutant| {
                    finding.with_evidence(format!("does not detect {}", kills.describe(mutant)))
                })
                .with_suggestion(
                    "Add an assertion on the result. If the test only makes sure that the code does not panic, keep it.",
                )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use zermelo_cargo::MutantOutcome;

    use super::*;
    use crate::fixture::{mutant_results, reported, test_id};

    #[test]
    fn a_test_needs_a_viable_mutant_and_no_kill() {
        let results = mutant_results(vec![
            (
                "f",
                vec![(
                    &["kills", "smoke"],
                    MutantOutcome::Killed(vec![test_id("kills")]),
                )],
            ),
            ("g", vec![(&["only_unviable"], MutantOutcome::Unviable)]),
        ]);
        assert_eq!(reported(&kills_no_mutant(&results)), ["demo smoke"]);
    }
}
