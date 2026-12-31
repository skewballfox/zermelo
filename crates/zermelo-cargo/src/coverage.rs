use std::collections::HashMap;
use std::fmt::{self, Write as _};
use std::fs;
use std::io;
use std::ops::ControlFlow;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use camino::{Utf8Path, Utf8PathBuf};
use serde::de::{IgnoredAny, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use zermelo_core::{
    Config, Cost, CoverageSummary, Fact, Facts, Fingerprint, FingerprintBuilder, GetError, Outcome,
    Provider, RegionCounts, TestId, TestName, known,
};

use crate::journal::Journal;
use crate::process::{CommandError, stdout_of};
use crate::run::{for_each_parallel, run_with_timeout, test_command};
use crate::{
    BuildGraph, BuildGraphProvider, CargoConfig, CoverageScope, FileOwner,
    InstrumentedTestsProvider, LlvmTools, LlvmToolsProvider, MissingConfig, SkippedTarget,
    SourceHashProvider, TestBinary,
};

/// The position of a source file in [`PerTestCoverage::files`].
///
/// ```
/// use zermelo_cargo::FileIndex;
///
/// assert_eq!(FileIndex::new(2).get(), 2);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct FileIndex(u32);

impl FileIndex {
    /// Makes an index.
    #[must_use]
    pub const fn new(index: u32) -> Self {
        Self(index)
    }

    /// Returns the index as a number.
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
}

/// The position of a region in [`PerTestCoverage::regions`].
///
/// ```
/// use zermelo_cargo::RegionIndex;
///
/// assert_eq!(RegionIndex::new(7).get(), 7);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RegionIndex(u32);

impl RegionIndex {
    /// Makes an index.
    #[must_use]
    pub const fn new(index: u32) -> Self {
        Self(index)
    }

    /// Returns the index as a number.
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }

    fn slot(self) -> usize {
        self.0 as usize
    }
}

/// A line and a column in a source file. Both start at 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct LineCol {
    /// The line.
    pub line: u32,
    /// The column.
    pub col: u32,
}

/// The start and the end of a region.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Span {
    /// The first position.
    pub start: LineCol,
    /// The position after the last character.
    pub end: LineCol,
}

impl fmt::Display for Span {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}:{}-{}:{}",
            self.start.line, self.start.col, self.end.line, self.end.col
        )
    }
}

/// The kind of code that a region is in.
///
/// ```
/// use zermelo_cargo::Scope;
///
/// assert_ne!(Scope::Library, Scope::TestCode);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Scope {
    /// Library or binary code of a workspace member.
    Library,
    /// Test code of a workspace member: test functions, `tests` modules,
    /// and files in `tests/`, `benches/` or `examples/`.
    TestCode,
    /// Code of a dependency.
    Dependency,
    /// Code of the Rust standard library.
    Std,
    /// Code that no known package owns.
    Unknown,
}

/// A source file in the coverage data.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SourceFile {
    /// The path of the file.
    pub path: Utf8PathBuf,
    /// The package that owns the file.
    pub owner: FileOwner,
}

/// A code region: a part of a source file that LLVM counts as one unit.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Region {
    /// The file of the region.
    pub file: FileIndex,
    /// The position of the region in the file.
    pub span: Span,
    /// The kind of code.
    pub scope: Scope,
}

/// How a test run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TestStatus {
    /// The test passed.
    Passed,
    /// The test failed.
    Failed,
    /// zermelo stopped the test at the timeout.
    TimedOut,
}

/// The coverage data of one test run.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "kind", content = "regions")]
pub enum TestCoverage {
    /// The regions that the test ran, in ascending order.
    Measured(Vec<RegionIndex>),
    /// The test wrote no coverage data, for example because it stopped early.
    Missing,
}

/// One test, how it ended, and its coverage.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TestRun {
    /// The test.
    pub id: TestId,
    /// How the test ended.
    pub status: TestStatus,
    /// The coverage of the test.
    pub coverage: TestCoverage,
}

impl TestRun {
    /// Returns the covered regions if the test passed and has coverage data.
    /// Otherwise returns `None`.
    ///
    /// ```
    /// use zermelo_cargo::{RegionIndex, TestCoverage, TestRun, TestStatus};
    /// use zermelo_core::{PackageName, TargetName, TestId, TestName};
    ///
    /// let id = TestId {
    ///     package: PackageName::new("demo"),
    ///     target: TargetName::new("demo"),
    ///     name: TestName::new("tests::adds"),
    /// };
    /// let run = TestRun {
    ///     id,
    ///     status: TestStatus::Failed,
    ///     coverage: TestCoverage::Measured(vec![RegionIndex::new(0)]),
    /// };
    /// assert!(run.passed_coverage().is_none());
    /// ```
    #[must_use]
    pub fn passed_coverage(&self) -> Option<&[RegionIndex]> {
        match (self.status, &self.coverage) {
            (TestStatus::Passed, TestCoverage::Measured(regions)) => Some(regions),
            _ => None,
        }
    }
}

/// The coverage of each test in the workspace.
///
/// zermelo runs each test in its own process. Thus the coverage of one test
/// does not contain the coverage of another test.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PerTestCoverage {
    /// All source files.
    pub files: Vec<SourceFile>,
    /// All instrumented regions, with or without coverage.
    pub regions: Vec<Region>,
    /// All test runs.
    pub tests: Vec<TestRun>,
    /// The test targets that zermelo cannot use.
    pub skipped: Vec<SkippedTarget>,
}

impl Fact for PerTestCoverage {
    const KIND: &'static str = "per-test-coverage";
}

impl PerTestCoverage {
    /// Returns the region at `index`.
    ///
    /// # Panics
    ///
    /// Panics if `index` does not come from this value.
    #[must_use]
    pub fn region(&self, index: RegionIndex) -> &Region {
        &self.regions[index.slot()]
    }

    /// Returns the file at `index`.
    ///
    /// # Panics
    ///
    /// Panics if `index` does not come from this value.
    #[must_use]
    pub fn file(&self, index: FileIndex) -> &SourceFile {
        &self.files[index.0 as usize]
    }

    /// Returns the regions in `covered` that have the scope `scope`.
    pub fn in_scope<'a>(
        &'a self,
        covered: &'a [RegionIndex],
        scope: Scope,
    ) -> impl Iterator<Item = RegionIndex> + 'a {
        covered
            .iter()
            .copied()
            .filter(move |&index| self.region(index).scope == scope)
    }

    /// Returns, for each region in [`Self::regions`], if a test ran it.
    ///
    /// ```
    /// use zermelo_cargo::PerTestCoverage;
    ///
    /// let empty = PerTestCoverage { files: Vec::new(), regions: Vec::new(), tests: Vec::new(), skipped: Vec::new() };
    /// assert!(empty.covered().is_empty());
    /// ```
    #[must_use]
    pub fn covered(&self) -> Vec<bool> {
        let mut covered = vec![false; self.regions.len()];
        for run in &self.tests {
            if let TestCoverage::Measured(regions) = &run.coverage {
                for index in regions {
                    covered[index.slot()] = true;
                }
            }
        }
        covered
    }

    /// Returns the coverage summary of all tests together.
    #[must_use]
    pub fn summary(&self) -> CoverageSummary {
        let mut summary = CoverageSummary {
            tests: count(self.tests.len()),
            failed_tests: count(
                self.tests
                    .iter()
                    .filter(|run| run.status != TestStatus::Passed)
                    .count(),
            ),
            ..CoverageSummary::default()
        };
        for (region, hit) in self.regions.iter().zip(self.covered()) {
            let counts: &mut RegionCounts = match region.scope {
                Scope::Library => &mut summary.local,
                Scope::TestCode => &mut summary.test_code,
                Scope::Dependency | Scope::Std => &mut summary.dependencies,
                Scope::Unknown => continue,
            };
            counts.total += 1;
            counts.covered += u32::from(hit);
        }
        summary
    }
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// An error from [`PerTestCoverageProvider`].
#[derive(Debug, thiserror::Error)]
pub enum CoverageError {
    /// The configuration is missing.
    #[error(transparent)]
    Config(#[from] MissingConfig),
    /// A fact that the provider needs is not available.
    #[error(transparent)]
    Get(#[from] GetError),
    /// A file operation failed.
    #[error("cannot use {path}")]
    Io {
        /// The file or directory.
        path: Utf8PathBuf,
        /// The cause.
        #[source]
        source: io::Error,
    },
    /// An LLVM tool failed.
    #[error(transparent)]
    Command(#[from] CommandError),
    /// The output of `llvm-cov export` is not valid.
    #[error("cannot read the output of llvm-cov export for {executable}")]
    Export {
        /// The test executable.
        executable: Utf8PathBuf,
        /// The cause.
        #[source]
        source: serde_json::Error,
    },
    /// The provider cannot serialize the configuration.
    #[error("cannot serialize the configuration")]
    Serialize(#[from] serde_json::Error),
    /// There are more regions than an index can hold.
    #[error("the coverage data has more than {} regions", u32::MAX)]
    TooManyRegions,
}

fn io_error(path: &Utf8Path) -> impl FnOnce(io::Error) -> CoverageError + '_ {
    move |source| CoverageError::Io {
        path: path.to_owned(),
        source,
    }
}

/// Runs each test of the workspace in its own process with coverage
/// instrumentation, and makes the [`PerTestCoverage`].
///
/// The provider keeps the result in the cache store. The cache key contains
/// the [`crate::SourceHash`] and the LLVM version. Thus a change to a source
/// file makes the provider run the tests again.
///
/// If the cache store uses a disk, the provider also writes the result of each
/// test to a file in the directory of the store when the test ends. If a run
/// stops, the next run with the same key does not run these tests again.
///
/// ```no_run
/// use zermelo_cargo::{CargoConfig, PerTestCoverageProvider};
/// use zermelo_core::{Config, Cx, Facts, MemoryCache};
///
/// let mut config = Config::default();
/// config.insert(CargoConfig::new("Cargo.toml"));
/// let mut cx = Cx::new(Facts::new(Box::new(MemoryCache::default())), config);
/// let coverage = cx.get::<PerTestCoverageProvider>(&()).unwrap().known().unwrap();
/// let summary = coverage.summary();
/// println!("{} of {} library regions covered", summary.local.covered, summary.local.total);
/// ```
#[derive(Default)]
pub struct PerTestCoverageProvider;

impl Provider for PerTestCoverageProvider {
    type Key = ();
    type Output = PerTestCoverage;
    type Error = CoverageError;
    const NAME: &'static str = "per-test-coverage";
    const PERSIST: bool = true;

    fn fingerprint(
        &self,
        facts: &mut Facts,
        config: &Config,
        (): &(),
    ) -> Result<Fingerprint, Self::Error> {
        let mut builder = FingerprintBuilder::new("per-test-coverage");
        match facts.get::<SourceHashProvider>(config, &())? {
            Outcome::Known(source) => builder.fingerprint(&source.0),
            Outcome::Unknown(_) => builder.str("source-unknown"),
        };
        match facts.get::<LlvmToolsProvider>(config, &())? {
            Outcome::Known(tools) => builder.str(&tools.version.text),
            Outcome::Unknown(_) => builder.str("llvm-unknown"),
        };
        let cargo = config.get::<CargoConfig>().ok_or(MissingConfig)?;
        if cargo.tests.is_partial() {
            builder.serde(&cargo.tests)?;
        }
        match cargo.coverage {
            CoverageScope::AllCrates => {}
            CoverageScope::Workspace { .. } => {
                builder.str("workspace-coverage");
            }
        }
        Ok(builder.finish())
    }

    fn estimate(&self, _: &Config, (): &()) -> Cost {
        Cost::moderate().with_note("runs each test in its own process")
    }

    fn compute(
        &self,
        facts: &mut Facts,
        config: &Config,
        (): &(),
    ) -> Result<Outcome<PerTestCoverage>, Self::Error> {
        let cargo = config.get::<CargoConfig>().ok_or(MissingConfig)?;
        let tools = known!(facts.get::<LlvmToolsProvider>(config, &())?);
        let graph = known!(facts.get::<BuildGraphProvider>(config, &())?);
        let tests = known!(facts.get::<InstrumentedTestsProvider>(config, &())?);

        let profiles = graph.target_dir.join("zermelo").join("profiles");
        if profiles.exists() {
            fs::remove_dir_all(&profiles).map_err(io_error(&profiles))?;
        }
        fs::create_dir_all(&profiles).map_err(io_error(&profiles))?;

        let key = self.fingerprint(facts, config, &())?;
        let cache_dir = facts.cache().location().and_then(Utf8Path::from_path);
        let (mut journal, mut earlier) = open_journal(cache_dir, &key)?;

        let mut interner = Interner::new(&graph);
        let mut runs = Vec::with_capacity(tests.test_count());
        let mut jobs = Vec::new();
        for binary in &tests.binaries {
            let ended: Vec<Option<JobOutcome>> = binary
                .tests
                .iter()
                .map(|test| earlier.remove(&(binary.executable.clone(), test.clone())))
                .collect();
            let mapped = Arc::new(AtomicBool::new(ended.iter().flatten().any(|outcome| {
                matches!(&outcome.export, Some(export) if export.part == MapPart::Complete)
            })));
            for (test, ended) in binary.tests.iter().zip(ended) {
                let job = Job {
                    binary,
                    test,
                    mapped: Arc::clone(&mapped),
                };
                match ended {
                    Some(outcome) => runs.push(interner.add(&job, outcome)?),
                    None => jobs.push(job),
                }
            }
        }
        if !runs.is_empty() {
            facts.progress(&format!(
                "using the results of {} tests from a run that stopped",
                runs.len()
            ));
        }
        facts.progress(&format!(
            "running {} tests, up to {} at a time",
            jobs.len(),
            cargo.jobs
        ));

        let runner = Runner {
            tools: &tools,
            profiles: &profiles,
            timeout: cargo.test_timeout,
        };
        let mut first_error = None;
        for_each_parallel(
            cargo.jobs,
            &jobs,
            |index, job| runner.run(index, job),
            |index, result| match result.and_then(|outcome| {
                let ended = EndedTest {
                    executable: jobs[index].binary.executable.clone(),
                    name: jobs[index].test.clone(),
                    outcome,
                };
                if let Some(journal) = &mut journal {
                    let added = journal.add(&ended);
                    added.map_err(io_error(journal.path()))?;
                }
                interner.add(&jobs[index], ended.outcome)
            }) {
                Ok(run) => {
                    runs.push(run);
                    ControlFlow::Continue(())
                }
                Err(err) => {
                    first_error = Some(err);
                    ControlFlow::Break(())
                }
            },
        );
        if let Some(err) = first_error {
            return Err(err);
        }
        let _ = fs::remove_dir_all(&profiles);
        if let Some(journal) = journal {
            let path = journal.path().to_owned();
            journal.remove().map_err(io_error(&path))?;
        }
        runs.sort_by(|a, b| a.id.cmp(&b.id));
        let (files, regions) = interner.finish();
        Ok(Outcome::Known(PerTestCoverage {
            files,
            regions,
            tests: runs,
            skipped: tests.skipped.clone(),
        }))
    }
}

/// The outcomes of the tests that ended in a run that stopped.
type EarlierOutcomes = HashMap<(Utf8PathBuf, TestName), JobOutcome>;

fn open_journal(
    cache_dir: Option<&Utf8Path>,
    key: &Fingerprint,
) -> Result<(Option<Journal<EndedTest>>, EarlierOutcomes), CoverageError> {
    let Some(cache_dir) = cache_dir else {
        return Ok((None, HashMap::new()));
    };
    let path = cache_dir.join("partial").join("per-test-coverage.jsonl");
    let (journal, ended) = Journal::open(&path, key).map_err(io_error(&path))?;
    let earlier = ended
        .into_iter()
        .map(|test: EndedTest| ((test.executable, test.name), test.outcome))
        .collect();
    Ok((Some(journal), earlier))
}

struct Job<'a> {
    binary: &'a TestBinary,
    test: &'a TestName,
    /// Tells if a test of this binary gave its complete coverage map.
    mapped: Arc<AtomicBool>,
}

/// A test of a run that did not end.
#[derive(Serialize, Deserialize)]
struct EndedTest {
    executable: Utf8PathBuf,
    name: TestName,
    outcome: JobOutcome,
}

#[derive(Serialize, Deserialize)]
struct JobOutcome {
    status: TestStatus,
    export: Option<Export>,
}

struct Runner<'a> {
    tools: &'a LlvmTools,
    profiles: &'a Utf8Path,
    timeout: Duration,
}

impl Runner<'_> {
    fn run(&self, index: usize, job: &Job<'_>) -> Result<JobOutcome, CoverageError> {
        let dir = self.profiles.join(format!("job-{index}"));
        fs::create_dir_all(&dir).map_err(io_error(&dir))?;
        let mut command = test_command(
            &job.binary.executable,
            &job.binary.manifest_dir,
            &job.binary.package,
            job.test,
        );
        command.env("LLVM_PROFILE_FILE", dir.join("%p-%m.profraw"));
        let status = run_with_timeout(&mut command, self.timeout)
            .map_err(io_error(&job.binary.executable))?;

        let raw: Vec<Utf8PathBuf> = fs::read_dir(&dir)
            .map_err(io_error(&dir))?
            .filter_map(Result::ok)
            .filter_map(|entry| Utf8PathBuf::from_path_buf(entry.path()).ok())
            .filter(|path| path.extension() == Some("profraw"))
            .collect();
        if raw.is_empty() {
            return Ok(JobOutcome {
                status,
                export: None,
            });
        }
        let merged = dir.join("merged.profdata");
        stdout_of(
            Command::new(&self.tools.profdata)
                .args(["merge", "-sparse", "-o"])
                .arg(&merged)
                .args(&raw),
        )?;
        let json = stdout_of(
            Command::new(&self.tools.cov)
                .args(["export", "-format=text", "-instr-profile"])
                .arg(&merged)
                .arg(&job.binary.executable),
        )?;
        let mut export: Export =
            serde_json::from_str(&json).map_err(|source| CoverageError::Export {
                executable: job.binary.executable.clone(),
                source,
            })?;
        // All tests of a binary have the same map. One complete map is enough.
        if job.mapped.swap(true, Ordering::Relaxed) {
            export.keep_covered();
        }
        let _ = fs::remove_dir_all(&dir);
        Ok(JobOutcome {
            status,
            export: Some(export),
        })
    }
}

/// The part of the coverage map that an [`Export`] contains.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
enum MapPart {
    #[default]
    Complete,
    /// Only the regions that the test ran.
    Covered,
}

#[derive(Serialize, Deserialize)]
struct Export {
    /// `llvm-cov` always writes the complete map, and not this field.
    #[serde(default)]
    part: MapPart,
    data: Vec<ExportData>,
}

impl Export {
    /// Removes all regions that the test did not run.
    fn keep_covered(&mut self) {
        self.part = MapPart::Covered;
        for data in &mut self.data {
            data.functions.retain_mut(|function| {
                function.regions.retain(|region| region.count > 0);
                !function.regions.is_empty()
            });
        }
    }
}

#[derive(Serialize, Deserialize)]
struct ExportData {
    functions: Vec<ExportFunction>,
}

#[derive(Serialize, Deserialize)]
struct ExportFunction {
    name: String,
    filenames: Vec<String>,
    regions: Vec<RawRegion>,
}

/// One region of `llvm-cov export`:
/// `[line start, col start, line end, col end, count, file id, expanded file id, kind, ...]`.
struct RawRegion {
    span: Span,
    count: u64,
    file_id: usize,
    kind: u64,
}

const CODE_REGION: u64 = 0;

impl Serialize for RawRegion {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let Span { start, end } = self.span;
        let position = [start.line, start.col, end.line, end.col].map(u64::from);
        let expanded_file_id = 0;
        let [line, col, end_line, end_col] = position;
        [
            line,
            col,
            end_line,
            end_col,
            self.count,
            self.file_id as u64,
            expanded_file_id,
            self.kind,
        ]
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for RawRegion {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct RawRegionVisitor;

        impl<'de> Visitor<'de> for RawRegionVisitor {
            type Value = RawRegion;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an llvm-cov region array with at least 8 numbers")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<RawRegion, A::Error> {
                let mut fields = [0u64; 8];
                for (i, field) in fields.iter_mut().enumerate() {
                    *field = seq
                        .next_element()?
                        .ok_or_else(|| serde::de::Error::invalid_length(i, &self))?;
                }
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                let narrow = |value: u64| u32::try_from(value).map_err(serde::de::Error::custom);
                Ok(RawRegion {
                    span: Span {
                        start: LineCol {
                            line: narrow(fields[0])?,
                            col: narrow(fields[1])?,
                        },
                        end: LineCol {
                            line: narrow(fields[2])?,
                            col: narrow(fields[3])?,
                        },
                    },
                    count: fields[4],
                    file_id: usize::try_from(fields[5]).map_err(serde::de::Error::custom)?,
                    kind: fields[7],
                })
            }
        }

        deserializer.deserialize_seq(RawRegionVisitor)
    }
}

/// Gives each file and region one index across all exports.
struct Interner<'g> {
    graph: &'g BuildGraph,
    files: Vec<SourceFile>,
    /// For each file, the scope of its functions that are not in a test module.
    file_scopes: Vec<Scope>,
    file_ids: HashMap<String, FileIndex>,
    regions: Vec<Region>,
    region_ids: HashMap<(FileIndex, Span), RegionIndex>,
    function_files: Vec<FileIndex>,
    /// For each symbol, if it is in a test module.
    test_functions: HashMap<String, bool>,
    demangled: String,
}

impl<'g> Interner<'g> {
    fn new(graph: &'g BuildGraph) -> Self {
        Self {
            graph,
            files: Vec::new(),
            file_scopes: Vec::new(),
            file_ids: HashMap::new(),
            regions: Vec::new(),
            region_ids: HashMap::new(),
            function_files: Vec::new(),
            test_functions: HashMap::new(),
            demangled: String::new(),
        }
    }

    fn add(&mut self, job: &Job<'_>, outcome: JobOutcome) -> Result<TestRun, CoverageError> {
        let id = TestId {
            package: job.binary.package.clone(),
            target: job.binary.target.clone(),
            name: job.test.clone(),
        };
        let Some(export) = outcome.export else {
            return Ok(TestRun {
                id,
                status: outcome.status,
                coverage: TestCoverage::Missing,
            });
        };
        let mut covered = Vec::new();
        for function in export.data.iter().flat_map(|data| &data.functions) {
            self.add_function(function, &mut covered)?;
        }
        covered.sort_unstable();
        covered.dedup();
        Ok(TestRun {
            id,
            status: outcome.status,
            coverage: TestCoverage::Measured(covered),
        })
    }

    fn add_function(
        &mut self,
        function: &ExportFunction,
        covered: &mut Vec<RegionIndex>,
    ) -> Result<(), CoverageError> {
        self.function_files.clear();
        for name in &function.filenames {
            let index = self.file(name)?;
            self.function_files.push(index);
        }
        let test_function = self.is_test_function(&function.name);
        for raw in function
            .regions
            .iter()
            .filter(|raw| raw.kind == CODE_REGION)
        {
            let Some(&file) = self.function_files.get(raw.file_id) else {
                continue;
            };
            let scope = self.scope(file, test_function);
            let index = self.region(file, raw.span, scope)?;
            if raw.count > 0 {
                covered.push(index);
            }
        }
        Ok(())
    }

    fn file(&mut self, name: &str) -> Result<FileIndex, CoverageError> {
        if let Some(&index) = self.file_ids.get(name) {
            return Ok(index);
        }
        let index =
            FileIndex(u32::try_from(self.files.len()).map_err(|_| CoverageError::TooManyRegions)?);
        let path = Utf8PathBuf::from(name);
        let owner = self.graph.owner(&path);
        let source = SourceFile { path, owner };
        self.file_scopes.push(self.file_scope(&source));
        self.files.push(source);
        self.file_ids.insert(name.to_owned(), index);
        Ok(index)
    }

    fn region(
        &mut self,
        file: FileIndex,
        span: Span,
        scope: Scope,
    ) -> Result<RegionIndex, CoverageError> {
        if let Some(&index) = self.region_ids.get(&(file, span)) {
            let region = &mut self.regions[index.slot()];
            if region.scope == Scope::TestCode && scope == Scope::Library {
                region.scope = Scope::Library;
            }
            return Ok(index);
        }
        let index = RegionIndex(
            u32::try_from(self.regions.len()).map_err(|_| CoverageError::TooManyRegions)?,
        );
        self.regions.push(Region { file, span, scope });
        self.region_ids.insert((file, span), index);
        Ok(index)
    }

    fn scope(&self, file: FileIndex, test_function: bool) -> Scope {
        match self.file_scopes[file.0 as usize] {
            Scope::Library if test_function => Scope::TestCode,
            scope => scope,
        }
    }

    fn file_scope(&self, source: &SourceFile) -> Scope {
        match &source.owner {
            FileOwner::Workspace(name) => {
                let in_test_dir = self
                    .graph
                    .members()
                    .find(|member| &member.name == name)
                    .and_then(|member| source.path.strip_prefix(&member.manifest_dir).ok())
                    .and_then(|relative| relative.components().next())
                    .is_some_and(|first| {
                        matches!(first.as_str(), "tests" | "benches" | "examples")
                    });
                if in_test_dir {
                    Scope::TestCode
                } else {
                    Scope::Library
                }
            }
            FileOwner::Dependency(_) => Scope::Dependency,
            FileOwner::Std => Scope::Std,
            FileOwner::Unknown => Scope::Unknown,
        }
    }

    /// Returns `true` if the demangled path of the symbol has a `tests` or
    /// `test` module segment.
    fn is_test_function(&mut self, symbol: &str) -> bool {
        if let Some(&known) = self.test_functions.get(symbol) {
            return known;
        }
        let is_test = self.demangles_to_test_path(symbol);
        self.test_functions.insert(symbol.to_owned(), is_test);
        is_test
    }

    fn demangles_to_test_path(&mut self, symbol: &str) -> bool {
        let mangled = symbol.rsplit_once(':').map_or(symbol, |(_, tail)| tail);
        let Ok(demangled) = rustc_demangle::try_demangle(mangled) else {
            return false;
        };
        self.demangled.clear();
        if write!(self.demangled, "{demangled:#}").is_err() {
            return false;
        }
        is_test_path(&self.demangled)
    }

    fn finish(self) -> (Vec<SourceFile>, Vec<Region>) {
        (self.files, self.regions)
    }
}

fn is_test_path(path: &str) -> bool {
    path.split("::")
        .any(|segment| segment == "tests" || segment == "test")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn region_reader_keeps_code_fields_and_ignores_extra_fields() {
        let region: RawRegion = serde_json::from_str("[3, 5, 7, 2, 11, 1, 0, 0, 99, 100]").unwrap();
        assert_eq!(region.span.start, LineCol { line: 3, col: 5 });
        assert_eq!(region.span.end, LineCol { line: 7, col: 2 });
        assert_eq!(
            (region.count, region.file_id, region.kind),
            (11, 1, CODE_REGION)
        );
    }

    #[test]
    fn a_region_stays_the_same_in_the_file_of_a_stopped_run() {
        let read = |json: &str| serde_json::from_str::<RawRegion>(json).unwrap();
        let json = serde_json::to_string(&read("[3, 5, 7, 2, 11, 1, 0, 4]")).unwrap();
        assert_eq!(json, "[3,5,7,2,11,1,0,4]");
        let region = read(&json);
        assert_eq!((region.count, region.file_id, region.kind), (11, 1, 4));
    }

    #[test]
    fn region_reader_rejects_short_arrays() {
        assert!(serde_json::from_str::<RawRegion>("[1, 2, 3]").is_err());
    }

    #[test]
    fn test_paths_are_recognized_by_module_segment() {
        assert!(is_test_path("demo::tests::adds"));
        assert!(is_test_path("demo::parser::test::helper::{closure#0}"));
        assert!(!is_test_path("demo::testing::adds"));
        assert!(!is_test_path("demo::attest"));
    }
}
