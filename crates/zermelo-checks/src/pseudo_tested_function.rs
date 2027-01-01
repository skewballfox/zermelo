use std::collections::BTreeSet;

use zermelo_cargo::{MutantResults, MutantResultsProvider, MutatedFunction};
use zermelo_core::{
    BoxError, Check, CheckId, Cx, Finding, Level, Outcome, Requirement, Soundness, Subject, TestId,
    Unknown, known,
};

use crate::tests_are_partial;

/// Finds functions that tests run, but whose result no test checks.
///
/// zermelo replaces the body of the function with trivial values, such as
/// `0` or `Default::default()`. The check reports the function if all tests
/// still pass with each replacement that compiles.
///
/// The check is exact relative to the trivial replacements that zermelo
/// tried. A finding is about missing checks. It does not say that a test is
/// redundant.
///
/// # References
///
/// Niedermayr, Juergens and Wagner introduced the term and the method in
/// "[Will My Tests Tell Me If I Break This Code?](https://arxiv.org/abs/1611.07163)".
/// Vera-Pérez, Danglot, Monperrus and Baudry continued this work in
/// "[A Comprehensive Study of Pseudo-tested Methods](https://arxiv.org/abs/1807.05030)".
///
/// ```
/// use zermelo_checks::PseudoTestedFunction;
/// use zermelo_core::{Check, Level};
///
/// assert_eq!(PseudoTestedFunction.level(), Level::Deep);
/// ```
pub struct PseudoTestedFunction;

const ID: CheckId = CheckId::new("pseudo-tested-function");
const SHOWN_TESTS: usize = 5;

impl Check for PseudoTestedFunction {
    fn id(&self) -> CheckId {
        ID
    }

    fn summary(&self) -> &'static str {
        "Finds functions that tests run, but whose result no test checks."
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
        if tests_are_partial(cx) {
            return Ok(Outcome::Unknown(Unknown::new(
                "only a part of the tests ran, and another test can check the functions",
            )));
        }
        let results = known!(cx.get::<MutantResultsProvider>(&())?);
        Ok(Outcome::Known(pseudo_tested_function(&results)))
    }
}

/// Returns the findings of [`PseudoTestedFunction`] for `results`.
///
/// The function ignores mutants that do not compile.
///
/// ```
/// use zermelo_cargo::MutantResults;
///
/// let empty = MutantResults { functions: Vec::new() };
/// assert!(zermelo_checks::pseudo_tested_function(&empty).is_empty());
/// ```
#[must_use]
pub fn pseudo_tested_function(results: &MutantResults) -> Vec<Finding> {
    results.functions.iter().filter_map(finding).collect()
}

fn finding(function: &MutatedFunction) -> Option<Finding> {
    let viable: Vec<_> = function
        .mutants
        .iter()
        .filter(|mutant| mutant.outcome.is_viable())
        .collect();
    if viable.is_empty() || viable.iter().any(|mutant| mutant.outcome.is_killed()) {
        return None;
    }
    let replacements: Vec<String> = viable
        .iter()
        .map(|mutant| format!("`{}`", mutant.replacement))
        .collect();
    let tests: BTreeSet<&TestId> = viable.iter().flat_map(|mutant| &mutant.tests).collect();
    let finding = Finding::new(
        ID,
        Soundness::ExactRelative,
        Subject::Function {
            function: function.id.clone(),
        },
        "tests run the function, but all of them pass when its body is a trivial value",
    )
    .with_evidence(format!(
        "location: {}:{}",
        function.id.file, function.span.start.line
    ))
    .with_evidence(format!(
        "compared with the trivial replacements that zermelo tried: {}",
        replacements.join(", ")
    ))
    .with_evidence(format!("tests that run the function: {}", tests.len()));
    Some(
        tests
            .iter()
            .take(SHOWN_TESTS)
            .fold(finding, |finding, test| {
                finding.with_evidence(format!("run by {test}"))
            })
            .with_suggestion("Add an assertion on the result or the effect of the function."),
    )
}

#[cfg(test)]
mod tests {
    use zermelo_cargo::MutantOutcome;

    use super::*;
    use crate::fixture::{mutant_results, test_id};

    fn reported(results: &MutantResults) -> Vec<String> {
        pseudo_tested_function(results)
            .iter()
            .map(|finding| finding.subject.to_string())
            .collect()
    }

    #[test]
    fn a_function_is_reported_only_if_no_viable_mutant_is_killed() {
        let killed = || MutantOutcome::Killed(vec![test_id("a")]);
        let results = mutant_results(vec![
            (
                "one_killed",
                vec![(&["a"], MutantOutcome::Survived), (&["a"], killed())],
            ),
            (
                "timed_out",
                vec![(&["a"], MutantOutcome::TimedOut(vec![test_id("a")]))],
            ),
            ("unviable", vec![(&["a"], MutantOutcome::Unviable)]),
            (
                "unchecked",
                vec![
                    (&["a"], MutantOutcome::Survived),
                    (&["a"], MutantOutcome::Unviable),
                ],
            ),
        ]);
        assert_eq!(reported(&results), ["function demo src/lib.rs unchecked"]);
    }
}
