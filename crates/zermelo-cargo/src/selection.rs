use std::collections::BTreeSet;

use serde::Serialize;
use zermelo_core::{PackageName, TargetName, TestId};

use crate::BuildGraph;

/// The tests that a run uses. The default is all tests of the workspace.
///
/// ```
/// use zermelo_cargo::{TargetFilter, TargetSelection, TestSelection};
/// use zermelo_core::PackageName;
///
/// let mut selection = TestSelection::default();
/// assert!(!selection.is_partial());
/// selection.packages.insert(PackageName::new("demo"));
/// selection.targets = TargetSelection::Only([TargetFilter::Lib].into());
/// assert!(selection.is_partial());
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct TestSelection {
    /// The workspace members to test. An empty set selects all members.
    pub packages: BTreeSet<PackageName>,
    /// The targets to test in these packages.
    pub targets: TargetSelection,
}

impl TestSelection {
    /// Returns `true` if the selection can leave out tests. Then a check must
    /// not claim that no test does something.
    ///
    /// ```
    /// assert!(!zermelo_cargo::TestSelection::default().is_partial());
    /// ```
    #[must_use]
    pub fn is_partial(&self) -> bool {
        !self.packages.is_empty() || self.targets != TargetSelection::All
    }

    /// Returns `true` if the selection contains `test`.
    ///
    /// ```
    /// use zermelo_cargo::{BuildGraph, TestSelection};
    /// use zermelo_core::{PackageName, TargetName, TestId, TestName};
    ///
    /// let graph = BuildGraph { workspace_root: "/w".into(), target_dir: "/w/target".into(), packages: Vec::new() };
    /// let test = TestId {
    ///     package: PackageName::new("demo"),
    ///     target: TargetName::new("demo"),
    ///     name: TestName::new("tests::adds"),
    /// };
    /// let mut selection = TestSelection::default();
    /// assert!(selection.contains(&graph, &test));
    /// selection.packages.insert(PackageName::new("other"));
    /// assert!(!selection.contains(&graph, &test));
    /// ```
    #[must_use]
    pub fn contains(&self, graph: &BuildGraph, test: &TestId) -> bool {
        let in_package = self.packages.is_empty() || self.packages.contains(&test.package);
        let in_target = || match &self.targets {
            TargetSelection::All => true,
            TargetSelection::Only(filters) => filters.iter().any(|filter| match filter {
                TargetFilter::Lib => graph.members().any(|member| {
                    member.name == test.package && member.library.as_ref() == Some(&test.target)
                }),
                TargetFilter::Bin(name) | TargetFilter::Test(name) | TargetFilter::Bench(name) => {
                    *name == test.target
                }
            }),
        };
        in_package && in_target()
    }
}

/// The Cargo targets whose tests a build makes.
///
/// ```
/// use zermelo_cargo::TargetSelection;
///
/// assert_eq!(TargetSelection::default(), TargetSelection::All);
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum TargetSelection {
    /// All targets that `cargo test` builds.
    #[default]
    All,
    /// Only the targets that one of the filters selects.
    Only(BTreeSet<TargetFilter>),
}

/// An option of `cargo test` that selects targets.
///
/// ```
/// use zermelo_cargo::TargetFilter;
/// use zermelo_core::TargetName;
///
/// let filter = TargetFilter::Test(TargetName::new("cli"));
/// assert_eq!(filter.args().collect::<Vec<_>>(), ["--test", "cli"]);
/// ```
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum TargetFilter {
    /// The unit tests of libraries.
    Lib,
    /// The unit tests of a binary.
    Bin(TargetName),
    /// An integration test.
    Test(TargetName),
    /// A benchmark.
    Bench(TargetName),
}

impl TargetFilter {
    /// Returns the arguments for `cargo test`.
    ///
    /// ```
    /// use zermelo_cargo::TargetFilter;
    ///
    /// assert_eq!(TargetFilter::Lib.args().collect::<Vec<_>>(), ["--lib"]);
    /// ```
    pub fn args(&self) -> impl Iterator<Item = &str> {
        let (option, name) = match self {
            Self::Lib => ("--lib", None),
            Self::Bin(name) => ("--bin", Some(name)),
            Self::Test(name) => ("--test", Some(name)),
            Self::Bench(name) => ("--bench", Some(name)),
        };
        std::iter::once(option).chain(name.map(TargetName::as_str))
    }
}
