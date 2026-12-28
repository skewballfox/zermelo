use zermelo_cargo::{BuildGraph, MirFacts};
use zermelo_core::{TargetName, TestId};
use zermelo_mir::{CrateFacts, CrateName, TestFacts};

/// One test in the MIR facts, with the identity that Cargo gives it.
pub struct MirTest<'a> {
    pub id: TestId,
    pub facts: &'a TestFacts,
    pub rustc_version: &'a str,
}

/// Returns the tests of all crates in `mir`.
pub fn tests<'a>(mir: &'a MirFacts, graph: &BuildGraph) -> impl Iterator<Item = MirTest<'a>> {
    mir.crates
        .iter()
        .filter(|facts| facts.test_harness)
        .flat_map(|facts| {
            let target = target_name(graph, facts);
            facts.tests.iter().map(move |test| MirTest {
                id: TestId {
                    package: facts.package.clone(),
                    target: target.clone(),
                    name: test.name.clone(),
                },
                facts: test,
                rustc_version: &facts.rustc_version,
            })
        })
}

/// Returns the Cargo target that made the crate. If no target agrees, the
/// crate name is used.
fn target_name(graph: &BuildGraph, facts: &CrateFacts) -> TargetName {
    graph
        .members()
        .filter(|member| member.name == facts.package)
        .flat_map(|member| &member.targets)
        .find(|target| CrateName::from_target(target.as_str()) == facts.crate_name)
        .cloned()
        .unwrap_or_else(|| TargetName::new(facts.crate_name.as_str()))
}
