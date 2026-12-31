use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::ops::ControlFlow;
use std::time::{Duration, Instant};

use camino::{Utf8Path, Utf8PathBuf};
use zermelo_core::{PackageName, TargetName, TestId};

use crate::mutants::{MutantError, io_error};
use crate::run::{for_each_parallel, run_with_timeout, test_command};
use crate::test_build::{Built, ProgramKind, TargetFilter, build_tests, test_build_command};
use crate::{BuildGraph, CargoConfig, TestStatus, workspace_copy};

/// One test executable in the copy of the workspace.
pub struct Executable {
    path: Utf8PathBuf,
    manifest_dir: Utf8PathBuf,
    filter: Option<TargetFilter>,
}

/// The executables of each target. A library and a binary with the same name
/// are two executables. libtest passes if a name is not in the executable, so
/// zermelo runs the test in both.
type Executables = HashMap<(PackageName, TargetName), Vec<Executable>>;

/// The targets that a build makes.
pub enum Selection {
    All,
    Only(BTreeSet<TargetFilter>),
}

/// The workspace without a mutant.
pub struct Baseline {
    /// The run time of each test that passes.
    times: HashMap<TestId, Duration>,
    executables: Executables,
    /// Targets that each build must include, because Cargo builds the
    /// programs of a package together with its integration tests. Without
    /// them, a test could start a program that contains an earlier mutant.
    /// `None` if only a full build keeps all programs up to date.
    required: Option<BTreeSet<TargetFilter>>,
}

impl Baseline {
    pub fn time(&self, test: &TestId) -> Option<Duration> {
        self.times.get(test).copied()
    }

    /// Returns the targets to build for `tests`.
    pub fn selection(&self, tests: &[ScheduledTest<'_>]) -> Selection {
        let needed = tests
            .iter()
            .filter_map(|test| self.executables.get(&target_of(test.id)))
            .flatten()
            .map(|executable| executable.filter.clone())
            .collect::<Option<BTreeSet<_>>>();
        match (needed, &self.required) {
            (Some(needed), Some(required)) if !needed.is_empty() => {
                Selection::Only(needed.union(required).cloned().collect())
            }
            _ => Selection::All,
        }
    }
}

/// Returns `None` if a filter cannot build one of the programs in `root`
/// again. A mutant does not change the programs of other packages.
fn required_targets(root: &Utf8Path, built: &Built) -> Option<BTreeSet<TargetFilter>> {
    built
        .programs
        .iter()
        .filter(|program| program.manifest_path.starts_with(root))
        .map(|program| match program.kind {
            ProgramKind::Example => None,
            ProgramKind::WithIntegrationTests => built
                .tests
                .iter()
                .filter(|test| test.manifest_path == program.manifest_path)
                .find_map(|test| match &test.filter {
                    Some(filter @ TargetFilter::Test(_)) => Some(filter.clone()),
                    _ => None,
                }),
        })
        .collect()
}

/// A test, and how to run it.
pub struct ScheduledTest<'a> {
    pub id: &'a TestId,
    /// The time that the test probably needs.
    pub expected: Duration,
    pub limit: Duration,
}

pub struct TimedRun {
    pub status: TestStatus,
    time: Duration,
}

/// A copy of the workspace in which mutants are built and tested.
pub struct Lab<'a> {
    cargo: &'a CargoConfig,
    graph: &'a BuildGraph,
    root: Utf8PathBuf,
    target_dir: Utf8PathBuf,
    log: Utf8PathBuf,
    /// The file with the current mutant, and its original text.
    changed: Option<(Utf8PathBuf, String)>,
    /// `false` after Cargo refused a selection that a full build accepts.
    can_select: bool,
}

impl<'a> Lab<'a> {
    pub fn new(cargo: &'a CargoConfig, graph: &'a BuildGraph) -> Result<Self, MutantError> {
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
            can_select: true,
        })
    }

    pub fn log(&self) -> &Utf8Path {
        &self.log
    }

    /// Runs `tests` without a mutant. Returns `None` if the build fails.
    pub fn baseline(&self, tests: &BTreeSet<&TestId>) -> Result<Option<Baseline>, MutantError> {
        let Some(built) = self.build(&Selection::All)? else {
            return Ok(None);
        };
        let required = required_targets(&self.root, &built);
        let executables = self.executables(built);
        let tests: Vec<ScheduledTest<'_>> = tests
            .iter()
            .map(|&id| ScheduledTest {
                id,
                expected: Duration::ZERO,
                limit: self.cargo.test_timeout,
            })
            .collect();
        let runs = self.run(&executables, &tests)?;
        let times = tests
            .iter()
            .zip(runs)
            .filter(|(_, run)| run.status == TestStatus::Passed)
            .map(|(test, run)| (test.id.clone(), run.time))
            .collect();
        Ok(Some(Baseline {
            times,
            executables,
            required,
        }))
    }

    /// Replaces the bytes `body` of the file `path` with `replacement`.
    /// `text` is the original text of the file. Removes the earlier mutant.
    pub fn apply(
        &mut self,
        path: &Utf8Path,
        text: &str,
        body: std::ops::Range<usize>,
        replacement: &str,
    ) -> Result<(), MutantError> {
        self.restore()?;
        let path = self.root.join(path);
        let mut mutated = text.to_owned();
        mutated.replace_range(body, replacement);
        self.changed = Some((path.clone(), text.to_owned()));
        fs::write(&path, mutated).map_err(io_error(&path))
    }

    /// Removes the current mutant.
    pub fn restore(&mut self) -> Result<(), MutantError> {
        match self.changed.take() {
            Some((path, text)) => fs::write(&path, text).map_err(io_error(&path)),
            None => Ok(()),
        }
    }

    /// Builds the current mutant and runs `tests`. Returns `None` if the
    /// mutant does not compile.
    pub fn test(
        &mut self,
        selection: &Selection,
        tests: &[ScheduledTest<'_>],
    ) -> Result<Option<Vec<TimedRun>>, MutantError> {
        let mut built = match selection {
            Selection::Only(_) if self.can_select => self.build(selection)?,
            _ => None,
        };
        // Cargo also refuses some selections, for example if another package
        // has a target with the same name and required features.
        if built.is_none() {
            built = self.build(&Selection::All)?;
            self.can_select &= built.is_none();
        }
        built
            .map(|built| self.run(&self.executables(built), tests))
            .transpose()
    }

    fn build(&self, selection: &Selection) -> Result<Option<Built>, MutantError> {
        let mut rustflags = self.cargo.rustflags.clone();
        // A mutant can have unused variables. `#![deny(warnings)]` must not
        // make it unviable.
        rustflags.push("--cap-lints=allow".to_owned());
        let log = fs::File::create(&self.log).map_err(io_error(&self.log))?;
        let mut command = test_build_command(self.cargo, &self.root.join("Cargo.toml"));
        command
            .env("CARGO_TARGET_DIR", &self.target_dir)
            .env("CARGO_ENCODED_RUSTFLAGS", rustflags.join("\u{1f}"))
            // Nobody debugs a mutant, and debug information makes links slow.
            // With the profile setting, Cargo also removes that of `std`.
            .env("CARGO_PROFILE_DEV_DEBUG", "0")
            .env("CARGO_PROFILE_TEST_DEBUG", "0")
            .stderr(log);
        if let Selection::Only(filters) = selection {
            command.args(filters.iter().flat_map(TargetFilter::args));
        }
        Ok(build_tests(&mut command)?)
    }

    fn executables(&self, built: Built) -> Executables {
        let mut executables = Executables::new();
        for test in built.tests {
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
                    filter: test.filter,
                });
        }
        executables
    }

    fn is_member_dir(&self, relative: &Utf8Path, manifest_dir: &Utf8Path) -> bool {
        manifest_dir
            .strip_prefix(&self.root)
            .is_ok_and(|dir| dir == relative)
    }

    /// Runs `tests`, the slowest first. The results have the order of `tests`.
    fn run(
        &self,
        executables: &Executables,
        tests: &[ScheduledTest<'_>],
    ) -> Result<Vec<TimedRun>, MutantError> {
        let mut order: Vec<usize> = (0..tests.len()).collect();
        order.sort_by_key(|&index| std::cmp::Reverse(tests[index].expected));
        let mut runs: Vec<Option<TimedRun>> = tests.iter().map(|_| None).collect();
        let mut first_error = None;
        for_each_parallel(
            self.cargo.jobs,
            &order,
            |_, &index| run_test(executables, &tests[index]),
            |position, result| match result {
                Ok(run) => {
                    runs[order[position]] = Some(run);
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

fn target_of(test: &TestId) -> (PackageName, TargetName) {
    (test.package.clone(), test.target.clone())
}

fn run_test(executables: &Executables, test: &ScheduledTest<'_>) -> Result<TimedRun, MutantError> {
    let start = Instant::now();
    let candidates = executables
        .get(&target_of(test.id))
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
            &test.id.package,
            &test.id.name,
        );
        status = run_with_timeout(&mut command, test.limit).map_err(io_error(&executable.path))?;
        if status != TestStatus::Passed {
            break;
        }
    }
    Ok(TimedRun {
        status,
        time: start.elapsed(),
    })
}

#[cfg(test)]
mod tests {
    use zermelo_core::TestName;

    use super::*;
    use crate::PackageKey;
    use crate::test_build::{BuiltTest, Program};

    fn built_test(package: &str, filter: TargetFilter) -> BuiltTest {
        BuiltTest {
            key: PackageKey::new(package),
            manifest_path: format!("/copy/{package}/Cargo.toml").into(),
            target: TargetName::new(package),
            executable: "/copy/target/test".into(),
            filter: Some(filter),
        }
    }

    fn program(manifest_path: &str, kind: ProgramKind) -> Program {
        Program {
            manifest_path: manifest_path.into(),
            kind,
        }
    }

    fn integration(name: &str) -> TargetFilter {
        TargetFilter::Test(TargetName::new(name))
    }

    #[test]
    fn programs_need_an_integration_test_of_their_package() {
        let required = |programs| {
            let tests = vec![
                built_test("app", TargetFilter::Lib),
                built_test("app", integration("cli")),
                built_test("tool", TargetFilter::Lib),
            ];
            required_targets("/copy".into(), &Built { tests, programs })
        };
        let binary = ProgramKind::WithIntegrationTests;
        assert_eq!(
            required(vec![program("/copy/app/Cargo.toml", binary)]),
            Some(BTreeSet::from([integration("cli")]))
        );
        assert_eq!(
            required(vec![program("/registry/dep/Cargo.toml", binary)]),
            Some(BTreeSet::new())
        );
        assert_eq!(
            required(vec![program("/copy/tool/Cargo.toml", binary)]),
            None
        );
        assert_eq!(
            required(vec![program("/copy/app/Cargo.toml", ProgramKind::Example)]),
            None
        );
    }

    #[test]
    fn selection_has_the_targets_of_the_tests_and_the_required_targets() {
        let id = TestId {
            package: PackageName::new("app"),
            target: TargetName::new("app"),
            name: TestName::new("works"),
        };
        let executable = |filter| Executable {
            path: Utf8PathBuf::new(),
            manifest_dir: Utf8PathBuf::new(),
            filter,
        };
        let selected = |filter, required| {
            let baseline = Baseline {
                times: HashMap::new(),
                executables: HashMap::from([(target_of(&id), vec![executable(filter)])]),
                required,
            };
            let test = ScheduledTest {
                id: &id,
                expected: Duration::ZERO,
                limit: Duration::ZERO,
            };
            match baseline.selection(&[test]) {
                Selection::All => None,
                Selection::Only(filters) => Some(filters),
            }
        };
        let required = BTreeSet::from([integration("cli")]);
        assert_eq!(
            selected(Some(TargetFilter::Lib), Some(required.clone())),
            Some(BTreeSet::from([TargetFilter::Lib, integration("cli")]))
        );
        assert_eq!(selected(Some(TargetFilter::Lib), None), None);
        assert_eq!(selected(None, Some(required)), None);
    }
}
