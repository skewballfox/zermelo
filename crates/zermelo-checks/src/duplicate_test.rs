use std::collections::{BTreeMap, HashSet};

use zermelo_cargo::{
    BuildGraph, BuildGraphProvider, MirDriverProvider, MirFacts, MirFactsProvider,
};
use zermelo_core::{
    BoxError, Check, CheckId, Cx, Finding, Level, Outcome, PackageName, Requirement, Soundness,
    Subject, known,
};
use zermelo_mir::BodyHash;

use crate::mir_tests::{MirTest, tests};

/// Finds tests whose body is identical to the body of another test in the
/// same package.
///
/// The check is exact for this reference: the two bodies are identical after
/// macro expansion and name resolution. The harness attributes `#[ignore]`
/// and `#[should_panic]` must also be identical. Local variable names can be
/// different.
///
/// Identical bodies can still behave differently. The causes are shared
/// global state, the environment, the thread (its name is the test name), and
/// the source position of the caller. Thus the check is not sound. A sound
/// check must show that no function that the test can reach reads one of
/// these. That needs the call graph of the test, with its dependencies.
///
/// In each group of identical tests, the check keeps the test with the
/// smallest name and reports the others. It does not report a test that is
/// compiled into more than one target, because a removal of its one source
/// function removes all copies.
///
/// ```
/// use zermelo_checks::DuplicateTest;
/// use zermelo_core::{Check, Level, Soundness};
///
/// assert_eq!(DuplicateTest.soundness(), Soundness::ExactRelative);
/// assert_eq!(DuplicateTest.level(), Level::Standard);
/// ```
pub struct DuplicateTest;

const ID: CheckId = CheckId::new("duplicate-test");

impl Check for DuplicateTest {
    fn id(&self) -> CheckId {
        ID
    }

    fn summary(&self) -> &'static str {
        "Finds tests with a body identical to another test."
    }

    fn level(&self) -> Level {
        Level::Standard
    }

    fn soundness(&self) -> Soundness {
        Soundness::ExactRelative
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
        Ok(Outcome::Known(duplicate_test(&mir, &graph)))
    }
}

/// Returns the findings of [`DuplicateTest`] for `mir`.
///
/// ```
/// use zermelo_cargo::{BuildGraph, MirFacts};
///
/// let mir = MirFacts { toolchain: "nightly".to_owned(), crates: Vec::new() };
/// let graph = BuildGraph { workspace_root: "/w".into(), target_dir: "/w/target".into(), packages: Vec::new() };
/// assert!(zermelo_checks::duplicate_test(&mir, &graph).is_empty());
/// ```
#[must_use]
pub fn duplicate_test(mir: &MirFacts, graph: &BuildGraph) -> Vec<Finding> {
    let mut groups: BTreeMap<(PackageName, &BodyHash), Vec<MirTest<'_>>> = BTreeMap::new();
    for test in tests(mir, graph) {
        groups
            .entry((test.id.package.clone(), &test.facts.body))
            .or_default()
            .push(test);
    }
    groups.into_values().flat_map(group_findings).collect()
}

/// Reports all tests of one group but the first.
fn group_findings(mut group: Vec<MirTest<'_>>) -> Vec<Finding> {
    group.sort_by(|a, b| a.id.cmp(&b.id));
    let mut seen = HashSet::new();
    group.retain(|test| seen.insert(&test.facts.location));
    let mut group = group.into_iter();
    let Some(kept) = group.next() else {
        return Vec::new();
    };
    group
        .map(|test| {
            Finding::new(
                ID,
                Soundness::ExactRelative,
                Subject::Test { test: test.id },
                format!("the test body is identical to the body of {}", kept.id),
            )
            .with_evidence(format!("test function: {}", test.facts.location))
            .with_evidence(format!("identical test function: {}", kept.facts.location))
            .with_evidence(
                "compared: the code after macro expansion and name resolution, its closures, \
                 #[ignore] and #[should_panic]",
            )
            .with_evidence(format!("analyzed with {}", test.rustc_version))
            .with_suggestion(
                "Remove one of the two tests, or change this test to check something else.",
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use zermelo_mir::{CrateFacts, Location, TestFacts};

    use super::*;
    use crate::fixture::{crate_facts, graph, reported, test_facts};

    fn with_body(name: &str, body: &str, line: u32) -> TestFacts {
        TestFacts {
            body: BodyHash::new(body),
            location: Location::new("src/lib.rs", line, 1),
            ..test_facts(name)
        }
    }

    fn mir(crates: Vec<CrateFacts>) -> MirFacts {
        MirFacts {
            toolchain: "nightly".to_owned(),
            crates,
        }
    }

    #[test]
    fn keeps_the_smallest_name_of_each_group() {
        let facts = mir(vec![
            crate_facts(
                "my_tests",
                Vec::new(),
                vec![with_body("a", "same", 1), with_body("z", "other", 2)],
            ),
            crate_facts(
                "demo",
                Vec::new(),
                vec![with_body("c", "same", 3), with_body("b", "same", 4)],
            ),
        ]);
        let mut names = reported(&duplicate_test(&facts, &graph()));
        names.sort();
        assert_eq!(names, ["demo c", "my-tests a"]);
    }

    #[test]
    fn packages_are_separate() {
        let mut other = crate_facts("other", Vec::new(), vec![with_body("b", "same", 2)]);
        other.package = PackageName::new("other");
        let demo = crate_facts("demo", Vec::new(), vec![with_body("a", "same", 1)]);
        let facts = mir(vec![demo, other]);
        assert_eq!(
            reported(&duplicate_test(&facts, &graph())),
            Vec::<String>::new()
        );
    }

    #[test]
    fn one_source_function_in_two_targets_is_not_a_duplicate() {
        let shared = || vec![with_body("common::works", "same", 1)];
        let facts = mir(vec![
            crate_facts("demo", Vec::new(), shared()),
            crate_facts("my_tests", Vec::new(), shared()),
        ]);
        assert_eq!(
            reported(&duplicate_test(&facts, &graph())),
            Vec::<String>::new()
        );
    }
}
