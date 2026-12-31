use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::time::Duration;

use camino::Utf8PathBuf;
use serde::Serialize;

use crate::TestSelection;

/// The configuration of the Cargo providers.
///
/// Put one value into the [`zermelo_core::Config`] of the run. The providers
/// read only this value. They do not read environment variables.
///
/// # Example
///
/// ```
/// use std::time::Duration;
/// use zermelo_cargo::CargoConfig;
///
/// let mut config = CargoConfig::new("Cargo.toml");
/// config.test_timeout = Duration::from_secs(60);
/// config.rustflags.push("--cfg=ci".to_owned());
/// assert_eq!(config.cargo.to_str(), Some("cargo"));
/// ```
#[derive(Clone, Debug, Serialize)]
pub struct CargoConfig {
    /// The `Cargo.toml` of the workspace or of a package in it.
    pub manifest_path: Utf8PathBuf,
    /// The cargo program.
    pub cargo: PathBuf,
    /// The rustc program.
    pub rustc: PathBuf,
    /// Compiler flags of the user. zermelo adds its flags after these flags.
    pub rustflags: Vec<String>,
    /// Paths of LLVM tools that replace the automatic search.
    pub llvm: LlvmOverrides,
    /// The maximum number of tests that run at the same time.
    #[serde(skip)]
    pub jobs: NonZeroUsize,
    /// The tests that zermelo builds and runs.
    pub tests: TestSelection,
    /// The crates whose coverage zermelo measures.
    pub coverage: CoverageScope,
    /// The maximum time for one test. zermelo stops a test that runs longer.
    pub test_timeout: Duration,
}

impl CargoConfig {
    /// Makes a configuration with default values. The default number of jobs
    /// is the number of available CPUs. The default timeout is 300 seconds.
    pub fn new(manifest_path: impl Into<Utf8PathBuf>) -> Self {
        Self {
            manifest_path: manifest_path.into(),
            cargo: PathBuf::from("cargo"),
            rustc: PathBuf::from("rustc"),
            rustflags: Vec::new(),
            llvm: LlvmOverrides::default(),
            jobs: std::thread::available_parallelism().unwrap_or(NonZeroUsize::MIN),
            tests: TestSelection::default(),
            coverage: CoverageScope::AllCrates,
            test_timeout: Duration::from_secs(300),
        }
    }
}

/// The crates whose coverage zermelo measures.
///
/// ```
/// use zermelo_cargo::{CargoConfig, CoverageScope};
///
/// assert_eq!(CargoConfig::new("Cargo.toml").coverage, CoverageScope::AllCrates);
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum CoverageScope {
    /// The workspace and all its dependencies.
    AllCrates,
    /// Only the workspace members. The tests and the LLVM tools are faster,
    /// because they do not process the regions of the dependencies.
    Workspace {
        /// A program that calls [`crate::instrumented_rustc`]. Cargo runs it
        /// as `RUSTC_WORKSPACE_WRAPPER`. It replaces a wrapper of the user.
        wrapper: PathBuf,
    },
}

/// Paths of LLVM tools. A path that is set replaces the automatic search for
/// that tool.
///
/// ```
/// use zermelo_cargo::LlvmOverrides;
///
/// let overrides = LlvmOverrides { profdata: Some("/opt/llvm/bin/llvm-profdata".into()), cov: None };
/// assert!(overrides.cov.is_none());
/// ```
#[derive(Clone, Debug, Default, Serialize)]
pub struct LlvmOverrides {
    /// The `llvm-profdata` program.
    pub profdata: Option<PathBuf>,
    /// The `llvm-cov` program.
    pub cov: Option<PathBuf>,
}

/// The configuration does not contain a [`CargoConfig`].
#[derive(Debug, thiserror::Error)]
#[error("the run configuration has no CargoConfig value")]
pub struct MissingConfig;
