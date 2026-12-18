use std::fmt::Write as _;

use zermelo_cargo::{
    BuildGraph, BuildGraphProvider, MirDriverProvider, MirFacts, MirFactsProvider,
};
use zermelo_core::{
    BoxError, Check, CheckId, Cx, Finding, Level, Outcome, Requirement, Soundness, Subject,
    TargetName, TestId, Unknown, known,
};
use zermelo_mir::CrateName;

/// Finds tests that mention no item, type or macro from the workspace.
///
/// No change to workspace code can change the result of such a test. Thus
/// the test checks only the standard library, a dependency, or the language
/// itself.
///
/// The check is sound. It reads the compiler data of each test: paths,
/// method and operator targets, the types and generic arguments of each
/// expression and pattern, constants in types, and the macros that made
/// the code. It makes no claim when a workspace crate can run code without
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

    let mut findings = Vec::new();
    for crate_facts in mir.crates.iter().filter(|facts| facts.test_harness) {
        let target = target_name(graph, crate_facts.package.as_str(), &crate_facts.crate_name);
        for test in crate_facts
            .tests
            .iter()
            .filter(|test| test.verdict.is_no_workspace_mentions())
        {
            let id = TestId {
                package: crate_facts.package.clone(),
                target: target.clone(),
                name: test.name.clone(),
            };
            findings.push(
                Finding::new(
                    ID,
                    Soundness::Sound,
                    Subject::Test { test: id },
                    "the test mentions nothing from this workspace, so no change to workspace code can change its result",
                )
                .with_evidence(format!("test function: {}", test.location))
                .with_evidence(
                    "checked: paths, method and operator targets, types and generic arguments, \
                     constants in types, and macros, in the test body and its closures",
                )
                .with_evidence(
                    "no workspace crate has #[no_mangle], #[export_name], #[used] or #[link_section] items, \
                     or a #[global_allocator]",
                )
                .with_evidence(format!("analyzed with {}", crate_facts.rustc_version))
                .with_suggestion(
                    "The test checks only the standard library, a dependency, or the language. \
                     Remove it, or move it to the project that it checks.",
                ),
            );
        }
    }
    Outcome::Known(findings)
}

/// Returns the Cargo target whose crate name is `crate_name`. If no target
/// agrees, the crate name is used.
fn target_name(graph: &BuildGraph, package: &str, crate_name: &CrateName) -> TargetName {
    graph
        .members()
        .filter(|member| member.name.as_str() == package)
        .flat_map(|member| &member.targets)
        .find(|target| &CrateName::from_target(target.as_str()) == crate_name)
        .cloned()
        .unwrap_or_else(|| TargetName::new(crate_name.as_str()))
}

#[cfg(test)]
mod tests {
    use zermelo_cargo::{Membership, PackageInfo, PackageKey, PackageSource};
    use zermelo_core::{PackageName, TestName};
    use zermelo_mir::{CrateFacts, Hazard, HazardKind, Location, TestFacts, Verdict};

    use super::*;

    fn graph() -> BuildGraph {
        BuildGraph {
            workspace_root: "/w".into(),
            target_dir: "/w/target".into(),
            packages: vec![PackageInfo {
                key: PackageKey::new("demo"),
                name: PackageName::new("demo"),
                version: "0.1.0".parse().unwrap(),
                manifest_dir: "/w".into(),
                membership: Membership::Workspace,
                source: PackageSource::Path,
                targets: vec![TargetName::new("demo"), TargetName::new("my-tests")],
            }],
        }
    }

    fn crate_facts(
        crate_name: &str,
        hazards: Vec<Hazard>,
        tests: &[(&str, Verdict)],
    ) -> CrateFacts {
        CrateFacts {
            schema: zermelo_mir::SCHEMA,
            driver_version: "0.1.0".to_owned(),
            rustc_version: "rustc nightly".to_owned(),
            package: PackageName::new("demo"),
            crate_name: CrateName::new(crate_name),
            test_harness: true,
            hazards,
            tests: tests
                .iter()
                .map(|(name, verdict)| TestFacts {
                    name: TestName::new(*name),
                    location: Location::new("src/lib.rs", 1, 1),
                    verdict: verdict.clone(),
                })
                .collect(),
        }
    }

    fn mentions() -> Verdict {
        Verdict::MentionsWorkspace {
            what: "fn demo::add".to_owned(),
            location: Location::new("src/lib.rs", 2, 3),
        }
    }

    #[test]
    fn reports_only_tests_without_mentions_and_maps_crate_to_target() {
        let mir = MirFacts {
            toolchain: "nightly".to_owned(),
            crates: vec![crate_facts(
                "my_tests",
                Vec::new(),
                &[
                    ("trims", Verdict::NoWorkspaceMentions),
                    ("adds", mentions()),
                    (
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
        let Subject::Test { test } = &findings[0].subject;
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
                crate_facts("demo", vec![hazard], &[]),
                crate_facts(
                    "my_tests",
                    Vec::new(),
                    &[("trims", Verdict::NoWorkspaceMentions)],
                ),
            ],
        };
        assert!(!no_workspace_mentions(&mir, &graph()).is_known());
    }
}
