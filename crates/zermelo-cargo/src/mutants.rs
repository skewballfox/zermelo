use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::io;
use std::path::PathBuf;
use std::time::Duration;

use camino::{Utf8Path, Utf8PathBuf};
use serde::{Deserialize, Serialize};
use zermelo_core::{
    CacheError, Config, Cost, Fact, Facts, Fingerprint, FingerprintBuilder, FunctionId, GetError,
    Outcome, Provider, SourcePath, TestId, Unknown, known,
};

use crate::functions::{self, SourceFunction};
use crate::lab::{Baseline, Lab, ScheduledTest, TimedRun};
use crate::source::{add_cargo_files, source_files};
use crate::{
    BuildGraph, BuildGraphProvider, CargoConfig, FileOwner, InstrumentedTestsError, MissingConfig,
    PackageSource, PerTestCoverage, PerTestCoverageProvider, RegionIndex, Replacement, Scope,
    SourceHashProvider, Span, TestStatus, ToolchainProvider,
};

/// What the tests did with a mutant.
///
/// ```
/// use zermelo_cargo::MutantOutcome;
///
/// assert!(MutantOutcome::Survived.is_viable());
/// assert!(!MutantOutcome::Unviable.is_viable());
/// assert!(!MutantOutcome::Survived.is_killed());
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "kind", content = "tests")]
pub enum MutantOutcome {
    /// One or more tests failed. The list also contains the tests that
    /// exceeded their time limit.
    Killed(Vec<TestId>),
    /// No test failed, but the tests in the list exceeded their time limit.
    /// This counts as killed.
    TimedOut(Vec<TestId>),
    /// All tests passed.
    Survived,
    /// The mutant does not compile.
    Unviable,
}

impl MutantOutcome {
    /// Returns the tests that detected the mutant.
    ///
    /// ```
    /// use zermelo_cargo::MutantOutcome;
    ///
    /// assert!(MutantOutcome::Survived.killers().is_empty());
    /// ```
    #[must_use]
    pub fn killers(&self) -> &[TestId] {
        match self {
            MutantOutcome::Killed(tests) | MutantOutcome::TimedOut(tests) => tests,
            MutantOutcome::Survived | MutantOutcome::Unviable => &[],
        }
    }

    /// Returns `true` if a test detected the mutant.
    ///
    /// ```
    /// use zermelo_cargo::MutantOutcome;
    ///
    /// assert!(MutantOutcome::TimedOut(Vec::new()).is_killed());
    /// ```
    #[must_use]
    pub fn is_killed(&self) -> bool {
        matches!(self, MutantOutcome::Killed(_) | MutantOutcome::TimedOut(_))
    }

    /// Returns `true` if the mutant compiles.
    ///
    /// ```
    /// use zermelo_cargo::MutantOutcome;
    ///
    /// assert!(!MutantOutcome::Unviable.is_viable());
    /// ```
    #[must_use]
    pub fn is_viable(&self) -> bool {
        !matches!(self, MutantOutcome::Unviable)
    }
}

/// One mutant: a function with a replaced body.
///
/// ```
/// use zermelo_cargo::{Mutant, MutantOutcome, Replacement};
///
/// let mutant = Mutant {
///     replacement: Replacement::new("true"),
///     tests: Vec::new(),
///     outcome: MutantOutcome::Unviable,
/// };
/// assert_eq!(mutant.replacement.as_str(), "true");
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mutant {
    /// The new body.
    pub replacement: Replacement,
    /// The tests for this mutant: each test that passes without the mutant
    /// and runs the function.
    pub tests: Vec<TestId>,
    /// What the tests did.
    pub outcome: MutantOutcome,
}

/// A function and its mutants.
///
/// ```
/// use zermelo_cargo::{LineCol, MutatedFunction, Span};
/// use zermelo_core::{FunctionId, FunctionName, PackageName, SourcePath};
///
/// let function = MutatedFunction {
///     id: FunctionId {
///         package: PackageName::new("demo"),
///         file: SourcePath::new("src/lib.rs"),
///         name: FunctionName::new("add"),
///     },
///     span: Span { start: LineCol { line: 1, col: 1 }, end: LineCol { line: 3, col: 2 } },
///     mutants: Vec::new(),
/// };
/// assert_eq!(function.id.to_string(), "demo src/lib.rs add");
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MutatedFunction {
    /// The function.
    pub id: FunctionId,
    /// The position of the function in its file.
    pub span: Span,
    /// The mutants. The list is not empty.
    pub mutants: Vec<Mutant>,
}

/// The results of a mutation run.
///
/// The fact contains only functions that a passing test runs. It does not
/// contain a function without a trivial replacement.
///
/// ```
/// use zermelo_cargo::MutantResults;
///
/// let results = MutantResults { functions: Vec::new() };
/// assert_eq!(results.mutants().count(), 0);
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MutantResults {
    /// The functions, in the order of their [`FunctionId`].
    pub functions: Vec<MutatedFunction>,
}

impl Fact for MutantResults {
    const KIND: &'static str = "mutant-results";
}

impl MutantResults {
    /// Returns all mutants of all functions.
    ///
    /// ```
    /// use zermelo_cargo::MutantResults;
    ///
    /// let results = MutantResults { functions: Vec::new() };
    /// assert!(results.mutants().next().is_none());
    /// ```
    pub fn mutants(&self) -> impl Iterator<Item = &Mutant> {
        self.functions.iter().flat_map(|function| &function.mutants)
    }
}

/// An error from [`MutantResultsProvider`].
///
/// ```
/// use zermelo_cargo::{MissingConfig, MutantError};
///
/// let error = MutantError::from(MissingConfig);
/// assert_eq!(error.to_string(), MissingConfig.to_string());
/// ```
#[derive(Debug, thiserror::Error)]
pub enum MutantError {
    /// The configuration is missing.
    #[error(transparent)]
    Config(#[from] MissingConfig),
    /// A fact that the provider needs is not available.
    #[error(transparent)]
    Get(#[from] GetError),
    /// The build of the tests did not start.
    #[error(transparent)]
    Build(#[from] InstrumentedTestsError),
    /// The cache store failed.
    #[error(transparent)]
    Cache(#[from] CacheError),
    /// zermelo cannot list the files of the workspace.
    #[error("cannot list the workspace files")]
    Walk(#[from] walkdir::Error),
    /// zermelo cannot convert a value to JSON.
    #[error("cannot serialize a mutant")]
    Serialize(#[from] serde_json::Error),
    /// A file operation failed.
    #[error("cannot use {path}")]
    Io {
        /// The file or directory.
        path: PathBuf,
        /// The cause.
        #[source]
        source: io::Error,
    },
}

pub(crate) fn io_error(path: impl Into<PathBuf>) -> impl FnOnce(io::Error) -> MutantError {
    move |source| MutantError::Io {
        path: path.into(),
        source,
    }
}

/// Replaces the body of each function that the tests run with a trivial
/// value, and runs the tests again.
///
/// The provider never changes the files of the workspace. It makes a copy in
/// `<target>/zermelo/mutants`, and changes one function at a time there. For
/// each mutant, it builds the targets of the tests whose coverage includes the
/// function, and runs these tests. The builds have no debug information. It ignores a test that fails without a mutant.
///
/// The provider keeps the result of each mutant in the cache store. The key
/// contains the function, the functions that its tests run, and all workspace
/// code outside of functions. Thus a change to one function only repeats the
/// mutants that the change can affect.
///
/// The result is [`Outcome::Unknown`] if the copy does not build, or if the
/// workspace has a path dependency outside of its root directory.
///
/// ```no_run
/// use zermelo_cargo::{CargoConfig, MutantResultsProvider};
/// use zermelo_core::{Config, Cx, Facts, MemoryCache};
///
/// let mut config = Config::default();
/// config.insert(CargoConfig::new("Cargo.toml"));
/// let mut cx = Cx::new(Facts::new(Box::new(MemoryCache::default())), config);
/// let results = cx.get::<MutantResultsProvider>(&()).unwrap().known().unwrap();
/// let killed = results.mutants().filter(|mutant| mutant.outcome.is_killed()).count();
/// println!("{killed} mutants killed");
/// ```
#[derive(Default)]
pub struct MutantResultsProvider;

impl Provider for MutantResultsProvider {
    type Key = ();
    type Output = MutantResults;
    type Error = MutantError;
    const NAME: &'static str = "mutant-results";
    const PERSIST: bool = true;

    fn fingerprint(
        &self,
        facts: &mut Facts,
        config: &Config,
        (): &(),
    ) -> Result<Fingerprint, Self::Error> {
        let mut builder = FingerprintBuilder::new("mutant-results");
        match facts.get::<SourceHashProvider>(config, &())? {
            Outcome::Known(source) => builder.fingerprint(&source.0),
            Outcome::Unknown(_) => builder.str("source-unknown"),
        };
        let cargo = config.get::<CargoConfig>().ok_or(MissingConfig)?;
        if cargo.tests.is_partial() {
            builder.serde(&cargo.tests)?;
        }
        Ok(builder.finish())
    }

    fn estimate(&self, _: &Config, (): &()) -> Cost {
        Cost::expensive().with_note("builds and tests the workspace one time for each mutant")
    }

    fn compute(
        &self,
        facts: &mut Facts,
        config: &Config,
        (): &(),
    ) -> Result<Outcome<MutantResults>, Self::Error> {
        let cargo = config.get::<CargoConfig>().ok_or(MissingConfig)?;
        let graph = known!(facts.get::<BuildGraphProvider>(config, &())?);
        if let Some(outside) = graph.packages.iter().find(|package| {
            package.source == PackageSource::Path
                && !package.manifest_dir.starts_with(&graph.workspace_root)
        }) {
            return Ok(Outcome::Unknown(Unknown::new(format!(
                "the path dependency {} is outside of the workspace directory, \
                 so zermelo cannot make a copy of the workspace",
                outside.name
            ))));
        }
        let toolchain = known!(facts.get::<ToolchainProvider>(config, &())?);
        let coverage = known!(facts.get::<PerTestCoverageProvider>(config, &())?);

        let sources = Sources::read(&graph, &coverage)?;
        let index = sources.index(&coverage);
        let environment = {
            let mut builder = FingerprintBuilder::new("mutant-environment");
            builder
                .str(&toolchain.version_info)
                .serde(&cargo.rustflags)?;
            if !cargo.tests.packages.is_empty() {
                // Cargo can enable other features of the dependencies.
                builder.serde(&cargo.tests.packages)?;
            }
            add_cargo_files(&mut builder, &graph);
            sources.add_code_outside_of(&index.covered, &graph, &mut builder)?;
            builder.finish()
        };
        let plan = plan(&sources, &index, &environment);

        let mut done: Vec<Option<Mutant>> = Vec::with_capacity(plan.len());
        for planned in &plan {
            let cached = facts.cache().load(CACHE_KIND, &planned.key)?;
            done.push(cached.and_then(|bytes| serde_json::from_slice(&bytes).ok()));
        }
        if done.iter().any(Option::is_none) {
            let todo: Vec<&PlannedMutant<'_>> = plan
                .iter()
                .zip(&done)
                .filter(|(_, done)| done.is_none())
                .map(|(planned, _)| planned)
                .collect();
            facts.progress("copying the workspace and building its tests for the mutants");
            let tests: BTreeSet<&TestId> = todo
                .iter()
                .flat_map(|mutant| mutant.tests.iter().copied())
                .collect();
            let mut lab = Lab::new(cargo, &graph)?;
            let Some(baseline) = lab.baseline(&tests)? else {
                return Ok(Outcome::Unknown(
                    Unknown::failure("the test build in a copy of the workspace failed")
                        .with_hint(format!("See {} for the compiler output.", lab.log())),
                ));
            };
            let total = todo.len();
            let mut number = 0;
            for (planned, done) in plan.iter().zip(&mut done) {
                if done.is_some() {
                    continue;
                }
                number += 1;
                facts.progress(&format!(
                    "mutant {number} of {total}: {} returns {}",
                    planned.function.id.name, planned.replacement
                ));
                let mutant = test_mutant(&mut lab, planned, &baseline, cargo.test_timeout)?;
                facts
                    .cache_mut()
                    .store(CACHE_KIND, &planned.key, &serde_json::to_vec(&mutant)?)?;
                *done = Some(mutant);
            }
            lab.restore()?;
        }

        let mut functions: BTreeMap<(FunctionId, Span), Vec<Mutant>> = BTreeMap::new();
        for (planned, mutant) in plan.iter().zip(done) {
            if let Some(mutant) = mutant.filter(|mutant| !mutant.tests.is_empty()) {
                functions
                    .entry((planned.function.id.clone(), planned.function.source.span))
                    .or_default()
                    .push(mutant);
            }
        }
        Ok(Outcome::Known(MutantResults {
            functions: functions
                .into_iter()
                .map(|((id, span), mutants)| MutatedFunction { id, span, mutants })
                .collect(),
        }))
    }
}

/// The kind of the cache entries for single mutants. Change the number when
/// the content or the meaning of an entry changes.
const CACHE_KIND: &str = "mutant-1";

/// One workspace function.
struct Function {
    id: FunctionId,
    source: SourceFunction,
}

struct SourceText {
    absolute: Utf8PathBuf,
    /// The path relative to the workspace root.
    path: Utf8PathBuf,
    text: String,
    functions: Vec<Function>,
}

/// The parsed Rust files of the workspace that the coverage data names.
struct Sources {
    files: Vec<SourceText>,
}

/// The position of a function: the file and the function in it.
type FunctionIndex = (usize, usize);

#[derive(Default)]
struct CoverageIndex {
    /// The functions that each passed test runs.
    by_test: Vec<(TestId, BTreeSet<FunctionIndex>)>,
    covered: HashSet<FunctionIndex>,
    /// The functions with a covered region that is library code.
    library: HashSet<FunctionIndex>,
}

impl Sources {
    fn read(graph: &BuildGraph, coverage: &PerTestCoverage) -> Result<Self, MutantError> {
        let mut files = Vec::new();
        for file in &coverage.files {
            let FileOwner::Workspace(package) = &file.owner else {
                continue;
            };
            let Ok(path) = file.path.strip_prefix(&graph.workspace_root) else {
                continue;
            };
            let text = match fs::read_to_string(&file.path) {
                Ok(text) => text,
                // Generated files can be missing.
                Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
                Err(source) => return Err(io_error(&file.path)(source)),
            };
            let Some(functions) = functions::parse(&text) else {
                continue;
            };
            let functions = functions
                .into_iter()
                .map(|source| Function {
                    id: FunctionId {
                        package: package.clone(),
                        file: SourcePath::new(path.as_str()),
                        name: source.name.clone(),
                    },
                    source,
                })
                .collect();
            files.push(SourceText {
                absolute: file.path.clone(),
                path: path.to_owned(),
                text,
                functions,
            });
        }
        Ok(Self { files })
    }

    fn function(&self, (file, function): FunctionIndex) -> &Function {
        &self.files[file].functions[function]
    }

    fn index(&self, coverage: &PerTestCoverage) -> CoverageIndex {
        let by_path: HashMap<&Utf8Path, usize> = self
            .files
            .iter()
            .enumerate()
            .map(|(index, file)| (file.absolute.as_path(), index))
            .collect();
        let file_of: Vec<Option<usize>> = coverage
            .files
            .iter()
            .map(|file| by_path.get(file.path.as_path()).copied())
            .collect();
        let functions: Vec<Option<FunctionIndex>> = coverage
            .regions
            .iter()
            .map(|region| {
                let file = file_of[region.file.get() as usize]?;
                // Inner functions come after the functions around them.
                let function = self.files[file]
                    .functions
                    .iter()
                    .rposition(|function| contains(function.source.span, region.span))?;
                Some((file, function))
            })
            .collect();
        let mut index = CoverageIndex::default();
        for run in &coverage.tests {
            let Some(regions) = run.passed_coverage() else {
                continue;
            };
            let function_of = |region: RegionIndex| functions[region.get() as usize];
            let run_functions: BTreeSet<FunctionIndex> =
                regions.iter().copied().filter_map(function_of).collect();
            index.library.extend(
                coverage
                    .in_scope(regions, Scope::Library)
                    .filter_map(function_of),
            );
            index.covered.extend(&run_functions);
            index.by_test.push((run.id.clone(), run_functions));
        }
        index
    }

    /// Adds all files of the workspace to `builder`, but without the bodies of
    /// the functions in `covered`. A body that a test runs is part of the key
    /// of that test instead. A body that affects other code stays.
    fn add_code_outside_of(
        &self,
        covered: &HashSet<FunctionIndex>,
        graph: &BuildGraph,
        builder: &mut FingerprintBuilder,
    ) -> Result<(), MutantError> {
        let parsed: HashMap<PathBuf, usize> = self
            .files
            .iter()
            .enumerate()
            .map(|(index, file)| (file.absolute.clone().into(), index))
            .collect();
        for path in source_files(graph)? {
            builder.str(&path.to_string_lossy());
            let Some(&index) = parsed.get(&path) else {
                builder.bytes(&fs::read(&path).map_err(io_error(&path))?);
                continue;
            };
            let file = &self.files[index];
            let mut text = String::with_capacity(file.text.len());
            let mut end = 0;
            for (position, function) in file.functions.iter().enumerate() {
                let body = &function.source.body;
                let skipped =
                    covered.contains(&(index, position)) && !function.source.affects_other_code;
                if skipped && body.start >= end {
                    text.push_str(&file.text[end..body.start]);
                    text.push_str("{}");
                    end = body.end;
                }
            }
            text.push_str(&file.text[end..]);
            // Tokens do not contain comments and layout.
            match text.parse::<proc_macro2::TokenStream>() {
                Ok(tokens) => builder.str(&tokens.to_string()),
                Err(_) => builder.str(&text),
            };
        }
        Ok(())
    }
}

fn contains(outer: Span, inner: Span) -> bool {
    outer.start <= inner.start && inner.end <= outer.end
}

/// A mutant to test, and its key in the cache.
struct PlannedMutant<'a> {
    function: &'a Function,
    file: &'a SourceText,
    replacement: &'a Replacement,
    tests: Vec<&'a TestId>,
    key: Fingerprint,
}

fn plan<'a>(
    sources: &'a Sources,
    index: &'a CoverageIndex,
    environment: &Fingerprint,
) -> Vec<PlannedMutant<'a>> {
    let add_function = |builder: &mut FingerprintBuilder, function: &Function| {
        builder
            .str(function.id.file.as_str())
            .str(function.id.name.as_str())
            .str(&function.source.body_tokens);
    };
    let mut tests_of: BTreeMap<FunctionIndex, Vec<(&TestId, Fingerprint)>> = BTreeMap::new();
    for (test, functions) in &index.by_test {
        let mut builder = FingerprintBuilder::new("mutant-test");
        builder
            .str(test.package.as_str())
            .str(test.target.as_str())
            .str(test.name.as_str());
        for &function in functions {
            add_function(&mut builder, sources.function(function));
        }
        let fingerprint = builder.finish();
        for &function in functions.iter().filter(|f| index.library.contains(f)) {
            tests_of
                .entry(function)
                .or_default()
                .push((test, fingerprint));
        }
    }
    tests_of
        .iter()
        .flat_map(|(&position, tests)| {
            let function = sources.function(position);
            function.source.replacements.iter().map(move |replacement| {
                let mut builder = FingerprintBuilder::new("mutant");
                builder.fingerprint(environment);
                add_function(&mut builder, function);
                builder.str(replacement.as_str());
                for (_, fingerprint) in tests {
                    builder.fingerprint(fingerprint);
                }
                PlannedMutant {
                    function,
                    file: &sources.files[position.0],
                    replacement,
                    tests: tests.iter().map(|&(test, _)| test).collect(),
                    key: builder.finish(),
                }
            })
        })
        .collect()
}

/// A test can be slower with a mutant than without it, also when it does not
/// hang. The machine can also be busy.
const TIMEOUT_FACTOR: u32 = 5;
const TIMEOUT_MINIMUM: Duration = Duration::from_secs(10);

fn test_mutant(
    lab: &mut Lab<'_>,
    mutant: &PlannedMutant<'_>,
    baseline: &Baseline,
    test_timeout: Duration,
) -> Result<Mutant, MutantError> {
    let tests: Vec<ScheduledTest<'_>> = mutant
        .tests
        .iter()
        .filter_map(|&id| {
            let expected = baseline.time(id)?;
            let limit = (expected * TIMEOUT_FACTOR).max(TIMEOUT_MINIMUM);
            Some(ScheduledTest {
                id,
                expected,
                limit: limit.min(test_timeout),
            })
        })
        .collect();
    let outcome = if tests.is_empty() {
        // Without tests, the outcome has no meaning. The caller ignores it.
        MutantOutcome::Survived
    } else {
        lab.apply(
            &mutant.file.path,
            &mutant.file.text,
            mutant.function.source.body.clone(),
            &format!("{{ {} }}", mutant.replacement),
        )?;
        lab.test(&baseline.selection(&tests), &tests)?
            .map_or(MutantOutcome::Unviable, |runs| outcome(&tests, &runs))
    };
    Ok(Mutant {
        replacement: mutant.replacement.clone(),
        tests: tests.iter().map(|test| test.id.clone()).collect(),
        outcome,
    })
}

fn outcome(tests: &[ScheduledTest<'_>], runs: &[TimedRun]) -> MutantOutcome {
    let killers: Vec<TestId> = tests
        .iter()
        .zip(runs)
        .filter(|(_, run)| run.status != TestStatus::Passed)
        .map(|(test, _)| test.id.clone())
        .collect();
    if killers.is_empty() {
        MutantOutcome::Survived
    } else if runs.iter().any(|run| run.status == TestStatus::Failed) {
        MutantOutcome::Killed(killers)
    } else {
        MutantOutcome::TimedOut(killers)
    }
}
