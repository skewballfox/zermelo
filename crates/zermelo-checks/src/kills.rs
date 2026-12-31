use std::collections::{BTreeMap, BTreeSet};

use zermelo_cargo::{Mutant, MutantResults, MutatedFunction};
use zermelo_core::TestId;

/// The position of a mutant in [`MutantResults::mutants`].
type MutantIndex = usize;

/// The mutants that each test ran with, and those that it killed.
pub struct Kills<'a> {
    mutants: Vec<(&'a MutatedFunction, &'a Mutant)>,
    killed_by: BTreeMap<&'a TestId, BTreeSet<MutantIndex>>,
    ran_with: BTreeMap<&'a TestId, Vec<MutantIndex>>,
}

impl<'a> Kills<'a> {
    /// Ignores mutants that do not compile.
    pub fn new(results: &'a MutantResults) -> Self {
        let mutants: Vec<_> = results
            .functions
            .iter()
            .flat_map(|function| {
                function
                    .mutants
                    .iter()
                    .map(move |mutant| (function, mutant))
            })
            .filter(|(_, mutant)| mutant.outcome.is_viable())
            .collect();
        let mut killed_by: BTreeMap<_, BTreeSet<_>> = BTreeMap::new();
        let mut ran_with: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for (index, (_, mutant)) in mutants.iter().enumerate() {
            for test in &mutant.tests {
                killed_by.entry(test).or_default();
                ran_with.entry(test).or_default().push(index);
            }
            for test in mutant.outcome.killers() {
                killed_by.entry(test).or_default().insert(index);
            }
        }
        Self {
            mutants,
            killed_by,
            ran_with,
        }
    }

    /// Returns each test that ran with a mutant, and the mutants that it
    /// killed, in the order of the test names.
    pub fn tests(&self) -> impl Iterator<Item = (&'a TestId, &BTreeSet<MutantIndex>)> {
        self.killed_by.iter().map(|(&test, killed)| (test, killed))
    }

    /// Returns the mutants that `test` ran with.
    pub fn ran_with(&self, test: &TestId) -> impl Iterator<Item = MutantIndex> {
        self.ran_with.get(test).into_iter().flatten().copied()
    }

    /// Returns the first mutant that `test` killed and no other test killed.
    pub fn only_killed_by(&self, test: &TestId) -> Option<MutantIndex> {
        self.killed_by
            .get(test)?
            .iter()
            .copied()
            .find(|&index| self.mutants[index].1.outcome.killers() == std::slice::from_ref(test))
    }

    /// Describes a mutant for a person.
    pub fn describe(&self, index: MutantIndex) -> String {
        let (function, mutant) = self.mutants[index];
        format!(
            "{} ({}:{}) with the body `{}`",
            function.id.name, function.id.file, function.span.start.line, mutant.replacement
        )
    }
}
