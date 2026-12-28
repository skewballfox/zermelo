use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::io;
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use camino::{Utf8Path, Utf8PathBuf};
use serde::{Deserialize, Serialize};
use zermelo_core::{
    CacheError, Config, Cost, Fact, Facts, Fingerprint, FingerprintBuilder, FunctionId, GetError,
    Outcome, PackageName, Provider, SourcePath, TargetName, TestId, Unknown, known,
};

use crate::functions::{self, SourceFunction};
use crate::run::{for_each_parallel, run_with_timeout, test_command};
use crate::source::{add_cargo_files, source_files};
use crate::test_build::{build_tests, test_build_command};
use crate::{
    BuildGraph, BuildGraphProvider, CargoConfig, FileOwner, InstrumentedTestsError, MissingConfig,
    PackageSource, PerTestCoverage, PerTestCoverageProvider, RegionIndex, Replacement, Scope,
    SourceHashProvider, Span, TestStatus, ToolchainProvider, workspace_copy,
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

fn io_error(path: impl Into<PathBuf>) -> impl FnOnce(io::Error) -> MutantError {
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
/// each mutant, it builds the tests and runs each test whose coverage
/// includes the function. It ignores a test that fails without a mutant.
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
            let mut lab = Lab::new(cargo, &graph)?;
            let Some(baseline) = lab.baseline(&todo)? else {
                return Ok(Outcome::Unknown(
                    Unknown::new("the test build in a copy of the workspace failed")
                        .with_hint(format!("See {} for the compiler output.", lab.log)),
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
                let mutant = lab.test(planned, &baseline)?;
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

/// One test executable in the copy of the workspace.
struct Executable {
    path: Utf8PathBuf,
    manifest_dir: Utf8PathBuf,
}

/// The executables of each target. A library and a binary with the same name
/// are two executables. libtest passes if a name is not in the executable, so
/// zermelo runs the test in both.
type Executables = HashMap<(PackageName, TargetName), Vec<Executable>>;

/// The run time of each test that passes without a mutant.
type Baseline = HashMap<TestId, Duration>;

/// A copy of the workspace in which mutants are built and tested.
struct Lab<'a> {
    cargo: &'a CargoConfig,
    graph: &'a BuildGraph,
    root: Utf8PathBuf,
    target_dir: Utf8PathBuf,
    log: Utf8PathBuf,
    /// The file with the current mutant, and its original text.
    changed: Option<(Utf8PathBuf, String)>,
}

/// A test can be slower with a mutant than without it, also when it does not
/// hang. The machine can also be busy.
const TIMEOUT_FACTOR: u32 = 5;
const TIMEOUT_MINIMUM: Duration = Duration::from_secs(10);

impl<'a> Lab<'a> {
    fn new(cargo: &'a CargoConfig, graph: &'a BuildGraph) -> Result<Self, MutantError> {
        let zermelo_dir = graph.target_dir.join("zermelo");
        let root = zermelo_dir.join("mutants").join("workspace");
        workspace_copy::sync(&graph.workspace_root, &root, &graph.target_dir)
            .map_err(io_error(&root))?;
        let logs = zermelo_dir.join("logs");
        fs::create_dir_all(&logs).map_err(io_error(&logs))?;
        Ok(Self {
            cargo,
            graph,
            root,
            target_dir: zermelo_dir.join("mutants").join("target"),
            log: logs.join("mutant-build.log"),
            changed: None,
        })
    }

    /// Runs the tests of all `mutants` without a mutant. Returns `None` if
    /// the build fails.
    fn baseline(&self, mutants: &[&PlannedMutant<'_>]) -> Result<Option<Baseline>, MutantError> {
        let Some(executables) = self.build()? else {
            return Ok(None);
        };
        let tests: Vec<&TestId> = mutants
            .iter()
            .flat_map(|mutant| mutant.tests.iter().copied())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let limits = vec![self.cargo.test_timeout; tests.len()];
        let runs = self.run(&executables, &tests, &limits)?;
        Ok(Some(
            tests
                .into_iter()
                .zip(runs)
                .filter(|(_, run)| run.status == TestStatus::Passed)
                .map(|(test, run)| (test.clone(), run.time))
                .collect(),
        ))
    }

    fn test(
        &mut self,
        mutant: &PlannedMutant<'_>,
        baseline: &Baseline,
    ) -> Result<Mutant, MutantError> {
        let (tests, limits): (Vec<&TestId>, Vec<Duration>) = mutant
            .tests
            .iter()
            .filter_map(|&test| {
                let limit = (*baseline.get(test)? * TIMEOUT_FACTOR).max(TIMEOUT_MINIMUM);
                Some((test, limit.min(self.cargo.test_timeout)))
            })
            .unzip();
        let outcome = if tests.is_empty() {
            // Without tests, the outcome has no meaning. The caller ignores it.
            MutantOutcome::Survived
        } else {
            self.apply(mutant)?;
            match self.build()? {
                None => MutantOutcome::Unviable,
                Some(executables) => outcome(&tests, &self.run(&executables, &tests, &limits)?),
            }
        };
        Ok(Mutant {
            replacement: mutant.replacement.clone(),
            tests: tests.into_iter().cloned().collect(),
            outcome,
        })
    }

    fn apply(&mut self, mutant: &PlannedMutant<'_>) -> Result<(), MutantError> {
        self.restore()?;
        let path = self.root.join(&mutant.file.path);
        let mut text = mutant.file.text.clone();
        text.replace_range(
            mutant.function.source.body.clone(),
            &format!("{{ {} }}", mutant.replacement),
        );
        self.changed = Some((path.clone(), mutant.file.text.clone()));
        fs::write(&path, text).map_err(io_error(&path))
    }

    /// Removes the current mutant.
    fn restore(&mut self) -> Result<(), MutantError> {
        match self.changed.take() {
            Some((path, text)) => fs::write(&path, text).map_err(io_error(&path)),
            None => Ok(()),
        }
    }

    fn build(&self) -> Result<Option<Executables>, MutantError> {
        let mut rustflags = self.cargo.rustflags.clone();
        // A mutant can have unused variables. `#![deny(warnings)]` must not
        // make it unviable.
        rustflags.push("--cap-lints=allow".to_owned());
        let log = fs::File::create(&self.log).map_err(io_error(&self.log))?;
        let mut command: Command = test_build_command(self.cargo, &self.root.join("Cargo.toml"));
        command
            .env("CARGO_TARGET_DIR", &self.target_dir)
            .env("CARGO_ENCODED_RUSTFLAGS", rustflags.join("\u{1f}"))
            .stderr(log);
        let Some(built) = build_tests(&mut command)? else {
            return Ok(None);
        };
        let mut executables = Executables::new();
        for test in built {
            let Some(manifest_dir) = test.manifest_path.parent() else {
                continue;
            };
            let Some(member) = self.graph.members().find(|member| {
                member
                    .manifest_dir
                    .strip_prefix(&self.graph.workspace_root)
                    .is_ok_and(|relative| self.is_member_dir(relative, manifest_dir))
            }) else {
                continue;
            };
            executables
                .entry((member.name.clone(), test.target))
                .or_default()
                .push(Executable {
                    path: test.executable,
                    manifest_dir: manifest_dir.to_owned(),
                });
        }
        Ok(Some(executables))
    }

    fn is_member_dir(&self, relative: &Utf8Path, manifest_dir: &Utf8Path) -> bool {
        manifest_dir
            .strip_prefix(&self.root)
            .is_ok_and(|dir| dir == relative)
    }

    fn run(
        &self,
        executables: &Executables,
        tests: &[&TestId],
        limits: &[Duration],
    ) -> Result<Vec<TimedRun>, MutantError> {
        let mut runs: Vec<Option<TimedRun>> = tests.iter().map(|_| None).collect();
        let mut first_error = None;
        for_each_parallel(
            self.cargo.jobs,
            tests,
            |index, test| run_test(executables, test, limits[index]),
            |index, result| match result {
                Ok(run) => {
                    runs[index] = Some(run);
                    ControlFlow::Continue(())
                }
                Err(err) => {
                    first_error = Some(err);
                    ControlFlow::Break(())
                }
            },
        );
        match first_error {
            Some(err) => Err(err),
            None => Ok(runs.into_iter().flatten().collect()),
        }
    }
}

struct TimedRun {
    status: TestStatus,
    time: Duration,
}

fn run_test(
    executables: &Executables,
    test: &TestId,
    limit: Duration,
) -> Result<TimedRun, MutantError> {
    let start = Instant::now();
    let candidates = executables
        .get(&(test.package.clone(), test.target.clone()))
        .map_or(&[][..], Vec::as_slice);
    // A test without an executable cannot tell anything about a mutant.
    let mut status = if candidates.is_empty() {
        TestStatus::Failed
    } else {
        TestStatus::Passed
    };
    for executable in candidates {
        let mut command = test_command(
            &executable.path,
            &executable.manifest_dir,
            &test.package,
            &test.name,
        );
        status = run_with_timeout(&mut command, limit).map_err(io_error(&executable.path))?;
        if status != TestStatus::Passed {
            break;
        }
    }
    Ok(TimedRun {
        status,
        time: start.elapsed(),
    })
}

fn outcome(tests: &[&TestId], runs: &[TimedRun]) -> MutantOutcome {
    let killers: Vec<TestId> = tests
        .iter()
        .zip(runs)
        .filter(|(_, run)| run.status != TestStatus::Passed)
        .map(|(&test, _)| test.clone())
        .collect();
    if killers.is_empty() {
        MutantOutcome::Survived
    } else if runs.iter().any(|run| run.status == TestStatus::Failed) {
        MutantOutcome::Killed(killers)
    } else {
        MutantOutcome::TimedOut(killers)
    }
}
