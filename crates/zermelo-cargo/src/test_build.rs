use std::collections::HashSet;
use std::ffi::OsString;
use std::fs;
use std::io::{self, BufReader};
use std::process::{Command, Stdio};

use camino::{Utf8Path, Utf8PathBuf};
use cargo_metadata::{Message, Target, TargetKind};
use serde::{Deserialize, Serialize};
use zermelo_core::{
    Config, Cost, Fact, Facts, Fingerprint, GetError, Outcome, PackageName, Provider, TargetName,
    TestName, Unknown, known,
};

use crate::process::{CommandError, program_name, stdout_of};
use crate::{
    BuildGraphProvider, CargoConfig, CoverageScope, MissingConfig, PackageKey, TargetFilter,
    TargetSelection,
};

/// One test executable that the instrumented build made.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TestBinary {
    /// The package of the executable.
    pub package: PackageName,
    /// The Cargo target of the executable.
    pub target: TargetName,
    /// The path of the executable.
    pub executable: Utf8PathBuf,
    /// The package directory. Tests run in this directory, as with `cargo test`.
    pub manifest_dir: Utf8PathBuf,
    /// The tests in the executable. Ignored tests are not included.
    pub tests: Vec<TestName>,
}

/// A test target that zermelo cannot use, and the reason.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SkippedTarget {
    /// The package of the target.
    pub package: PackageName,
    /// The target.
    pub target: TargetName,
    /// Why zermelo cannot use the target.
    pub reason: String,
}

/// The test executables of the workspace, built with coverage
/// instrumentation.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InstrumentedTests {
    /// The executables that zermelo can use.
    pub binaries: Vec<TestBinary>,
    /// The targets that zermelo cannot use.
    pub skipped: Vec<SkippedTarget>,
}

impl Fact for InstrumentedTests {
    const KIND: &'static str = "instrumented-tests";
}

impl InstrumentedTests {
    /// Returns the number of tests in all executables.
    ///
    /// ```
    /// use zermelo_cargo::InstrumentedTests;
    ///
    /// let tests = InstrumentedTests { binaries: Vec::new(), skipped: Vec::new() };
    /// assert_eq!(tests.test_count(), 0);
    /// ```
    #[must_use]
    pub fn test_count(&self) -> usize {
        self.binaries.iter().map(|binary| binary.tests.len()).sum()
    }
}

/// An error from [`InstrumentedTestsProvider`].
#[derive(Debug, thiserror::Error)]
pub enum InstrumentedTestsError {
    /// The configuration is missing.
    #[error(transparent)]
    Config(#[from] MissingConfig),
    /// A fact that the provider needs is not available.
    #[error(transparent)]
    Get(#[from] GetError),
    /// cargo did not start, or a pipe failed.
    #[error("cannot run the instrumented test build")]
    Io(#[from] io::Error),
    /// A command failed.
    #[error(transparent)]
    Command(#[from] CommandError),
    /// cargo wrote a build artifact for a package that is not in the build graph.
    #[error("cargo built an unknown package {0}")]
    UnknownPackage(PackageKey),
}

const INSTRUMENT_COVERAGE: [&str; 2] = ["-C", "instrument-coverage"];

/// The environment variable that is set when Cargo runs the wrapper program
/// of [`CoverageScope::Workspace`].
///
/// ```
/// assert!(std::env::var_os(zermelo_cargo::COVERAGE_WRAPPER_VAR).is_none());
/// ```
pub const COVERAGE_WRAPPER_VAR: &str = "ZERMELO_COVERAGE_WRAPPER";

/// Makes the rustc command for the wrapper program of
/// [`CoverageScope::Workspace`]. `args` are the arguments of the wrapper,
/// without its own name. The command adds the coverage flag.
///
/// Returns `None` if `args` is empty.
///
/// ```
/// let args = ["rustc", "--crate-name", "demo"].map(Into::into);
/// let command = zermelo_cargo::instrumented_rustc(args).unwrap();
/// assert_eq!(command.get_program(), "rustc");
/// assert_eq!(command.get_args().last().unwrap(), "instrument-coverage");
/// ```
pub fn instrumented_rustc(args: impl IntoIterator<Item = OsString>) -> Option<Command> {
    let mut args = args.into_iter();
    let mut command = Command::new(args.next()?);
    command.args(args).args(INSTRUMENT_COVERAGE);
    Some(command)
}

/// Builds the test executables that [`CargoConfig::tests`] selects with
/// `-C instrument-coverage`, and lists their tests.
///
/// The build uses the directory `<target>/zermelo/instrumented`. Thus it does
/// not change the normal build. The compiler output goes to
/// `<target>/zermelo/logs/test-build.log`.
///
/// If the build fails, the result is [`Outcome::Unknown`].
///
/// ```no_run
/// use zermelo_cargo::{CargoConfig, InstrumentedTestsProvider};
/// use zermelo_core::{Config, Cx, Facts, MemoryCache};
///
/// let mut config = Config::default();
/// config.insert(CargoConfig::new("Cargo.toml"));
/// let mut cx = Cx::new(Facts::new(Box::new(MemoryCache::default())), config);
/// let tests = cx.get::<InstrumentedTestsProvider>(&()).unwrap().known().unwrap();
/// println!("{} tests", tests.test_count());
/// ```
#[derive(Default)]
pub struct InstrumentedTestsProvider;

impl Provider for InstrumentedTestsProvider {
    type Key = ();
    type Output = InstrumentedTests;
    type Error = InstrumentedTestsError;
    const NAME: &'static str = "instrumented-tests";
    const PERSIST: bool = false;

    fn fingerprint(&self, _: &mut Facts, _: &Config, (): &()) -> Result<Fingerprint, Self::Error> {
        Ok(Fingerprint::of_str("instrumented-tests"))
    }

    fn estimate(&self, _: &Config, (): &()) -> Cost {
        Cost::moderate().with_note("builds the tests with coverage instrumentation")
    }

    fn compute(
        &self,
        facts: &mut Facts,
        config: &Config,
        (): &(),
    ) -> Result<Outcome<InstrumentedTests>, Self::Error> {
        let cargo = config.get::<CargoConfig>().ok_or(MissingConfig)?;
        let graph = known!(facts.get::<BuildGraphProvider>(config, &())?);
        // Cargo can also test a dependency, but zermelo cannot.
        let mut packages = cargo.tests.packages.iter();
        if let Some(package) =
            packages.find(|package| !graph.members().any(|member| member.name == **package))
        {
            return Ok(Outcome::Unknown(Unknown::failure(format!(
                "the workspace has no package `{package}`"
            ))));
        }
        let zermelo_dir = graph.target_dir.join("zermelo");
        let log_path = zermelo_dir.join("logs").join("test-build.log");
        fs::create_dir_all(zermelo_dir.join("logs"))?;

        // Build scripts, procedural macros and `--list` runs also write
        // profiles. They have no use, so keep them out of the source tree.
        let unused_profile = zermelo_dir.join("logs").join("unused-%p-%m.profraw");

        facts.progress("building the tests with coverage instrumentation");
        let mut rustflags = cargo.rustflags.clone();
        let mut command = test_build_command(cargo, &cargo.manifest_path, &cargo.tests.targets);
        match &cargo.coverage {
            CoverageScope::AllCrates => {
                rustflags.extend(INSTRUMENT_COVERAGE.map(str::to_owned));
            }
            CoverageScope::Workspace { wrapper } => {
                command
                    .env("RUSTC_WORKSPACE_WRAPPER", wrapper)
                    .env(COVERAGE_WRAPPER_VAR, "1");
            }
        }
        command
            .env("CARGO_TARGET_DIR", zermelo_dir.join("instrumented"))
            .env("CARGO_ENCODED_RUSTFLAGS", rustflags.join("\u{1f}"))
            .env("LLVM_PROFILE_FILE", &unused_profile)
            .stderr(fs::File::create(&log_path)?);
        let Some(built) = build_tests(&mut command)? else {
            return Ok(Outcome::Unknown(
                Unknown::failure("the instrumented test build failed")
                    .with_hint(format!("See {log_path} for the compiler output.")),
            ));
        };

        let mut binaries = Vec::new();
        let mut skipped = Vec::new();
        for BuiltTest {
            key,
            target,
            executable,
            ..
        } in built.tests
        {
            let package = graph
                .package(&key)
                .ok_or_else(|| InstrumentedTestsError::UnknownPackage(key.clone()))?;
            match list_tests(&executable, &package.manifest_dir, &unused_profile) {
                Ok(tests) => binaries.push(TestBinary {
                    package: package.name.clone(),
                    target,
                    executable,
                    manifest_dir: package.manifest_dir.clone(),
                    tests,
                }),
                Err(err) => skipped.push(SkippedTarget {
                    package: package.name.clone(),
                    target,
                    reason: format!("cannot list its tests (custom test harness?): {err}"),
                }),
            }
        }
        remove_unused_profiles(&zermelo_dir.join("logs"));
        Ok(Outcome::Known(InstrumentedTests { binaries, skipped }))
    }
}

/// One test executable from Cargo.
pub struct BuiltTest {
    pub key: PackageKey,
    pub manifest_path: Utf8PathBuf,
    pub target: TargetName,
    pub executable: Utf8PathBuf,
    /// `None` if no filter builds the same executable.
    pub filter: Option<TargetFilter>,
}

fn target_filter(target: &Target) -> Option<TargetFilter> {
    let name = || TargetName::new(target.name.clone());
    match target.kind.first()? {
        TargetKind::Bin => Some(TargetFilter::Bin(name())),
        TargetKind::Test => Some(TargetFilter::Test(name())),
        TargetKind::Bench => Some(TargetFilter::Bench(name())),
        TargetKind::Lib
        | TargetKind::RLib
        | TargetKind::DyLib
        | TargetKind::CDyLib
        | TargetKind::StaticLib
        | TargetKind::ProcMacro => Some(TargetFilter::Lib),
        _ => None,
    }
}

/// A file from a test build that is not a test, but that a test can use.
pub struct Program {
    pub manifest_path: Utf8PathBuf,
    pub kind: ProgramKind,
}

#[derive(Clone, Copy)]
pub enum ProgramKind {
    Example,
    /// A binary, or a library for other languages. Cargo builds it for the
    /// integration tests of its package.
    WithIntegrationTests,
}

impl ProgramKind {
    fn of(target: &Target) -> Option<Self> {
        target.kind.iter().find_map(|kind| match kind {
            TargetKind::Example => Some(Self::Example),
            TargetKind::Bin | TargetKind::DyLib | TargetKind::CDyLib | TargetKind::StaticLib => {
                Some(Self::WithIntegrationTests)
            }
            _ => None,
        })
    }
}

/// The output of a test build.
#[derive(Default)]
pub struct Built {
    pub tests: Vec<BuiltTest>,
    /// The programs of all packages, dependencies included.
    pub programs: Vec<Program>,
}

/// Makes the command that builds the tests of `targets` in the packages that
/// the configuration selects. Use it with [`build_tests`].
pub fn test_build_command(
    cargo: &CargoConfig,
    manifest_path: &Utf8Path,
    targets: &TargetSelection,
) -> Command {
    let mut command = Command::new(&cargo.cargo);
    command
        .args(["test", "--no-run"])
        .args([
            "--message-format=json-render-diagnostics",
            "--manifest-path",
        ])
        .arg(manifest_path)
        .env_remove("RUSTFLAGS")
        .stdout(Stdio::piped());
    if cargo.tests.packages.is_empty() {
        command.arg("--workspace");
    }
    for package in &cargo.tests.packages {
        command.args(["--package", package.as_str()]);
    }
    if let TargetSelection::Only(filters) = targets {
        command.args(filters.iter().flat_map(TargetFilter::args));
    }
    command
}

/// Runs a command from [`test_build_command`]. Returns `None` if the build
/// fails.
pub fn build_tests(command: &mut Command) -> Result<Option<Built>, InstrumentedTestsError> {
    let mut child = command.spawn().map_err(|source| CommandError::Spawn {
        program: program_name(command),
        source,
    })?;
    let mut built = Built::default();
    if let Some(stdout) = child.stdout.take() {
        for message in Message::parse_stream(BufReader::new(stdout)) {
            let Message::CompilerArtifact(artifact) = message? else {
                continue;
            };
            match (artifact.profile.test, artifact.executable) {
                (true, Some(executable)) => built.tests.push(BuiltTest {
                    key: PackageKey::new(artifact.package_id.repr),
                    manifest_path: artifact.manifest_path,
                    filter: target_filter(&artifact.target),
                    target: TargetName::new(artifact.target.name),
                    executable,
                }),
                (true, None) => {}
                (false, _) => {
                    built
                        .programs
                        .extend(ProgramKind::of(&artifact.target).map(|kind| Program {
                            manifest_path: artifact.manifest_path,
                            kind,
                        }));
                }
            }
        }
    }
    Ok(child.wait()?.success().then_some(built))
}

fn list_tests(
    executable: &Utf8Path,
    dir: &Utf8Path,
    profile: &Utf8Path,
) -> Result<Vec<TestName>, CommandError> {
    let list = |ignored: bool| {
        let mut command = Command::new(executable);
        command
            .args(["--list", "--format", "terse"])
            .current_dir(dir)
            .env("LLVM_PROFILE_FILE", profile);
        if ignored {
            command.arg("--ignored");
        }
        stdout_of(&mut command).map(|out| parse_test_list(&out))
    };
    let ignored: HashSet<TestName> = list(true)?.into_iter().collect();
    Ok(list(false)?
        .into_iter()
        .filter(|name| !ignored.contains(name))
        .collect())
}

/// Reads the output of `<test binary> --list --format terse`. Benchmarks are
/// not included.
fn parse_test_list(output: &str) -> Vec<TestName> {
    output
        .lines()
        .filter_map(|line| line.strip_suffix(": test"))
        .map(TestName::new)
        .collect()
}

fn remove_unused_profiles(dir: &Utf8Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("unused-") && name.ends_with(".profraw") {
            let _ = fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_list_keeps_tests_and_drops_benchmarks() {
        let output = "tests::adds: test\nbenches::fast: bench\nit::nested::case: test\n";
        let names: Vec<_> = parse_test_list(output)
            .iter()
            .map(|n| n.as_str().to_owned())
            .collect();
        assert_eq!(names, ["tests::adds", "it::nested::case"]);
    }
}
