use std::fmt::Write as _;

use zermelo_cargo::{
    BuildGraph, BuildGraphProvider, MirDriverProvider, MirFacts, MirFactsProvider,
};
use zermelo_core::{
    BoxError, Check, CheckId, Cx, Finding, Level, Outcome, Requirement, Soundness, Subject,
    Unknown, known,
};

use crate::mir_tests::tests;

/// Finds tests that mention no item, type or macro from the workspace.
///
/// No change to workspace code can change the result of such a test. Thus
/// the test checks only the standard library, a dependency, or the language
/// itself.
///
/// The check is sound. It reads the compiler data of each test: paths,
/// method and operator targets, the types and generic arguments of each
/// expression and pattern, constants in types, and the macros that made
/// the code. It makes no claim about a test that can run a workspace binary,
/// for example through `env!("CARGO_BIN_EXE_demo")`. It also makes no claim when a workspace crate can run code without
/// a call, for example through `#[no_mangle]` or `#[global_allocator]`.
///
/// ```
/// use zermelo_checks::NoWorkspaceMentions;
/// use zermelo_core::{Check, Level, Soundness};
///
/// assert_eq!(NoWorkspaceMentions.soundness(), Soundness::Sound);
/// assert_eq!(NoWorkspaceMentions.level(), Level::Standard);
/// ```
pub struct NoWorkspaceMentions;

const ID: CheckId = CheckId::new("no-workspace-mentions");

impl Check for NoWorkspaceMentions {
    fn id(&self) -> CheckId {
        ID
    }

    fn summary(&self) -> &'static str {
        "Finds tests that no change to workspace code can affect."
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
        Ok(no_workspace_mentions(&mir, &graph))
    }
}

/// Returns the findings of [`NoWorkspaceMentions`] for `mir`.
///
/// The result is [`Outcome::Unknown`] if a workspace crate has a hazard: an
/// item that lets its code run without a call from a test.
///
/// ```
/// use zermelo_cargo::{BuildGraph, MirFacts};
///
/// let mir = MirFacts { toolchain: "nightly".to_owned(), crates: Vec::new() };
/// let graph = BuildGraph { workspace_root: "/w".into(), target_dir: "/w/target".into(), packages: Vec::new() };
/// let findings = zermelo_checks::no_workspace_mentions(&mir, &graph).known().unwrap();
/// assert!(findings.is_empty());
/// ```
#[must_use]
pub fn no_workspace_mentions(mir: &MirFacts, graph: &BuildGraph) -> Outcome<Vec<Finding>> {
    let hazards = mir.hazards();
    if !hazards.is_empty() {
        let mut reason = String::from("workspace code can run without a call from a test:");
        for hazard in &hazards {
            let _ = write!(
                reason,
                " {} ({}, {});",
                hazard.item, hazard.kind, hazard.location
            );
        }
        return Outcome::Unknown(
            Unknown::new(reason.trim_end_matches(';'))
                .with_hint("See \"Code that runs before main\" in docs/LIMITATIONS.md."),
        );
    }

    let findings = tests(mir, graph)
        .filter(|test| test.facts.verdict.is_no_workspace_mentions())
        .map(|test| {
            Finding::new(
                ID,
                Soundness::Sound,
                Subject::Test { test: test.id },
                "the test mentions nothing from this workspace, so no change to workspace code can change its result",
            )
            .with_evidence(format!("test function: {}", test.facts.location))
            .with_evidence(
                "checked: paths, method and operator targets, types and generic arguments, \
                 constants in types, and macros, in the test body and its closures",
            )
            .with_evidence(
                "no workspace crate has #[no_mangle], #[export_name], #[used] or #[link_section] items, \
                 or a #[global_allocator]",
            )
            .with_evidence(format!("analyzed with {}", test.rustc_version))
            .with_suggestion(
                "The test checks only the standard library, a dependency, or the language. \
                 Remove it, or move it to the project that it checks.",
            )
        })
        .collect();
    Outcome::Known(findings)
}

#[cfg(test)]
mod tests {
    use zermelo_mir::{Hazard, HazardKind, Location, TestFacts, Verdict};

    use super::*;
    use crate::fixture::{crate_facts, graph, test_facts};

    fn mentions() -> Verdict {
        Verdict::MentionsWorkspace {
            what: "fn demo::add".to_owned(),
            location: Location::new("src/lib.rs", 2, 3),
        }
    }

    fn with_verdict(name: &str, verdict: Verdict) -> TestFacts {
        TestFacts {
            verdict,
            ..test_facts(name)
        }
    }

    #[test]
    fn reports_only_tests_without_mentions_and_maps_crate_to_target() {
        let mir = MirFacts {
            toolchain: "nightly".to_owned(),
            crates: vec![crate_facts(
                "my_tests",
                Vec::new(),
                vec![
                    with_verdict("trims", Verdict::NoWorkspaceMentions),
                    with_verdict("adds", mentions()),
                    with_verdict(
                        "reads",
                        Verdict::Unknown {
                            reason: "include_str!".to_owned(),
                        },
                    ),
                ],
            )],
        };
        let findings = no_workspace_mentions(&mir, &graph()).known().unwrap();
        assert_eq!(findings.len(), 1);
        let test = findings[0].subject.test().unwrap();
        assert_eq!(
            (test.target.as_str(), test.name.as_str()),
            ("my-tests", "trims")
        );
    }

    #[test]
    fn a_hazard_in_any_crate_blocks_every_claim() {
        let hazard = Hazard {
            item: "hook".to_owned(),
            kind: HazardKind::ExportedSymbol,
            location: Location::new("src/lib.rs", 5, 1),
        };
        let mir = MirFacts {
            toolchain: "nightly".to_owned(),
            crates: vec![
                crate_facts("demo", vec![hazard], Vec::new()),
                crate_facts(
                    "my_tests",
                    Vec::new(),
                    vec![with_verdict("trims", Verdict::NoWorkspaceMentions)],
                ),
            ],
        };
        assert!(!no_workspace_mentions(&mir, &graph()).is_known());
    }
}
