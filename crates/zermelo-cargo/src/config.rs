use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::time::Duration;

use camino::Utf8PathBuf;
use serde::Serialize;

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
            test_timeout: Duration::from_secs(300),
        }
    }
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
