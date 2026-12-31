use std::collections::{BTreeMap, HashMap};
use zermelo_cargo::{BuildGraph, MutantResults, MutatedFunction, PerTestCoverage, Region, Scope};
use zermelo_core::{MutationScore, OracleGap, OracleGaps, RegionCounts, SourcePath};

/// Compares the coverage of each file and function with its mutation score.
///
/// The coverage counts library regions, as in the coverage summary. The score
/// counts mutants that compile. `graph` must be the graph of the workspace
/// that `coverage` and `results` come from.
///
/// ```
/// use zermelo_cargo::{BuildGraph, MutantResults, PerTestCoverage};
///
/// let graph = BuildGraph { workspace_root: "/w".into(), target_dir: "/w/target".into(), packages: Vec::new() };
/// let coverage = PerTestCoverage { files: Vec::new(), regions: Vec::new(), tests: Vec::new(), skipped: Vec::new() };
/// let gaps = zermelo_checks::oracle_gaps(&graph, &coverage, &MutantResults { functions: Vec::new() });
/// assert!(gaps.files().is_empty());
/// ```
#[must_use]
pub fn oracle_gaps(
    graph: &BuildGraph,
    coverage: &PerTestCoverage,
    results: &MutantResults,
) -> OracleGaps {
    let mut files: BTreeMap<&SourcePath, Vec<&MutatedFunction>> = BTreeMap::new();
    for function in &results.functions {
        files.entry(&function.id.file).or_default().push(function);
    }
    let mut library_regions: HashMap<&str, Vec<(&Region, bool)>> = HashMap::new();
    for (region, hit) in coverage.regions.iter().zip(coverage.covered()) {
        if region.scope == Scope::Library {
            let path = coverage.file(region.file).path.as_str();
            library_regions.entry(path).or_default().push((region, hit));
        }
    }

    let mut file_gaps = Vec::new();
    let mut function_gaps = Vec::new();
    for (path, functions) in files {
        let absolute = graph.workspace_root.join(path.as_str());
        let regions = library_regions
            .get(absolute.as_str())
            .map_or(&[][..], Vec::as_slice);
        file_gaps.extend(OracleGap::new(
            path.clone(),
            count(regions.iter().copied()),
            score(functions.iter().copied()),
        ));
        function_gaps.extend(functions.iter().filter_map(|function| {
            let inside = regions.iter().copied().filter(|(region, _)| {
                function.span.start <= region.span.start && region.span.end <= function.span.end
            });
            OracleGap::new(
                function.id.clone(),
                count(inside),
                score(std::iter::once(*function)),
            )
            .ok()
        }));
    }
    OracleGaps::new(file_gaps, function_gaps)
}

fn count<'a>(regions: impl Iterator<Item = (&'a Region, bool)>) -> RegionCounts {
    regions.fold(RegionCounts::default(), |counts, (_, hit)| RegionCounts {
        total: counts.total + 1,
        covered: counts.covered + u32::from(hit),
    })
}

fn score<'a>(functions: impl Iterator<Item = &'a MutatedFunction>) -> MutationScore {
    functions
        .flat_map(|function| &function.mutants)
        .filter(|mutant| mutant.outcome.is_viable())
        .fold(MutationScore::default(), |score, mutant| {
            let killed = u32::from(mutant.outcome.is_killed());
            MutationScore {
                killed: score.killed + killed,
                survived: score.survived + 1 - killed,
            }
        })
}

#[cfg(test)]
mod tests {
    use zermelo_cargo::{LineCol, MutantOutcome, Span, TestStatus};

    use super::*;
    use crate::fixture::{coverage, graph, mutant_results, test_id};

    /// Four library regions, one on each line. The test runs lines 1 to 3.
    /// `first` has lines 1 and 2, and `second` has lines 3 and 4.
    fn gaps(first: Vec<MutantOutcome>, second: Vec<MutantOutcome>) -> OracleGaps {
        let mut coverage = coverage(
            &[Scope::Library; 4],
            &[("t", TestStatus::Passed, &[0, 1, 2])],
        );
        coverage.files[0].path = "/w/src/lib.rs".into();
        let with_test = |outcomes: Vec<MutantOutcome>| {
            outcomes
                .into_iter()
                .map(|outcome| (&["t"][..], outcome))
                .collect()
        };
        let mut results = mutant_results(vec![
            ("first", with_test(first)),
            ("second", with_test(second)),
        ]);
        for (function, line) in results.functions.iter_mut().zip([1, 3]) {
            function.span = Span {
                start: LineCol { line, col: 1 },
                end: LineCol {
                    line: line + 1,
                    col: 10,
                },
            };
        }
        oracle_gaps(&graph(), &coverage, &results)
    }

    fn killed() -> MutantOutcome {
        MutantOutcome::Killed(vec![test_id("t")])
    }

    #[test]
    fn gap_is_coverage_minus_the_score_of_viable_mutants() {
        let gaps = gaps(
            vec![MutantOutcome::Survived, killed(), MutantOutcome::Unviable],
            vec![killed(), MutantOutcome::TimedOut(vec![test_id("t")])],
        );
        let functions: Vec<(&str, f64)> = gaps
            .functions()
            .iter()
            .map(|gap| (gap.subject().name.as_str(), gap.points()))
            .collect();
        assert_eq!(functions, [("first", 50.0), ("second", -50.0)]);
        // 3 of 4 regions, and 3 of 4 mutants.
        assert_eq!(gaps.files()[0].points(), 0.0);
    }

    #[test]
    fn files_and_functions_without_viable_mutants_have_no_gap() {
        let gaps = gaps(vec![MutantOutcome::Unviable], Vec::new());
        assert_eq!(gaps, OracleGaps::new(Vec::new(), Vec::new()));
    }
}
