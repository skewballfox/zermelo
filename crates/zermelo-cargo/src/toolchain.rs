use std::fmt;
use std::process::Command;

use camino::Utf8PathBuf;
use serde::{Deserialize, Serialize};
use zermelo_core::{Config, Cost, Fact, Facts, Fingerprint, Outcome, Provider};

use crate::process::{CommandError, stdout_of};
use crate::{CargoConfig, MissingConfig};

/// A target triple, for example `x86_64-unknown-linux-gnu`.
///
/// ```
/// use zermelo_cargo::TargetTriple;
///
/// assert_eq!(TargetTriple::new("x86_64-unknown-linux-gnu").as_str(), "x86_64-unknown-linux-gnu");
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TargetTriple(String);

impl TargetTriple {
    /// Makes a target triple from a string.
    pub fn new(triple: impl Into<String>) -> Self {
        Self(triple.into())
    }

    /// Returns the triple as a string.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for TargetTriple {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The version of LLVM, as a tool prints it.
///
/// ```
/// use zermelo_cargo::LlvmVersion;
///
/// let version = LlvmVersion::parse("LLVM version: 23.1.5").unwrap();
/// assert_eq!(version.major, 23);
/// assert_eq!(version.text, "23.1.5");
/// assert!(LlvmVersion::parse("rustc 1.100.1").is_none());
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LlvmVersion {
    /// The major version.
    pub major: u32,
    /// The full version, for example `23.1.5`.
    pub text: String,
}

impl LlvmVersion {
    /// Finds the LLVM version in the output of `rustc -vV` or of
    /// `llvm-cov --version`. Returns `None` if the text has no version.
    #[must_use]
    pub fn parse(output: &str) -> Option<Self> {
        let rest = output
            .lines()
            .find_map(|line| line.split_once("LLVM version").map(|(_, rest)| rest))?;
        let text = rest
            .trim_start_matches([':', ' '])
            .split_whitespace()
            .next()?;
        let major = text.split('.').next()?.parse().ok()?;
        Some(Self {
            major,
            text: text.to_owned(),
        })
    }
}

/// The Rust toolchain of the workspace.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Toolchain {
    /// The output of `rustc -vV`.
    pub version_info: String,
    /// The host target.
    pub host: TargetTriple,
    /// The LLVM version of rustc.
    pub llvm: Option<LlvmVersion>,
    /// The sysroot of rustc.
    pub sysroot: Utf8PathBuf,
}

impl Fact for Toolchain {
    const KIND: &'static str = "toolchain";
}

/// An error from [`ToolchainProvider`].
#[derive(Debug, thiserror::Error)]
pub enum ToolchainError {
    /// The configuration is missing.
    #[error(transparent)]
    Config(#[from] MissingConfig),
    /// rustc failed.
    #[error(transparent)]
    Command(#[from] CommandError),
    /// The output of `rustc -vV` has no `host:` line.
    #[error("`rustc -vV` did not tell the host target")]
    NoHost,
}

/// Gets the [`Toolchain`] from rustc. rustc runs in the workspace
/// directory, so that a `rust-toolchain.toml` file has its effect.
///
/// ```no_run
/// use zermelo_cargo::{CargoConfig, ToolchainProvider};
/// use zermelo_core::{Config, Cx, Facts, MemoryCache};
///
/// let mut config = Config::default();
/// config.insert(CargoConfig::new("Cargo.toml"));
/// let mut cx = Cx::new(Facts::new(Box::new(MemoryCache::default())), config);
/// let toolchain = cx.get::<ToolchainProvider>(&()).unwrap().known().unwrap();
/// println!("host: {}", toolchain.host);
/// ```
#[derive(Default)]
pub struct ToolchainProvider;

impl Provider for ToolchainProvider {
    type Key = ();
    type Output = Toolchain;
    type Error = ToolchainError;
    const NAME: &'static str = "toolchain";
    const PERSIST: bool = false;

    fn fingerprint(
        &self,
        _: &mut Facts,
        config: &Config,
        (): &(),
    ) -> Result<Fingerprint, Self::Error> {
        let cargo = config.get::<CargoConfig>().ok_or(MissingConfig)?;
        Ok(Fingerprint::of_str(&cargo.rustc.to_string_lossy()))
    }

    fn estimate(&self, _: &Config, (): &()) -> Cost {
        Cost::cheap()
    }

    fn compute(
        &self,
        _: &mut Facts,
        config: &Config,
        (): &(),
    ) -> Result<Outcome<Toolchain>, Self::Error> {
        let cargo = config.get::<CargoConfig>().ok_or(MissingConfig)?;
        let dir = cargo
            .manifest_path
            .parent()
            .filter(|dir| !dir.as_str().is_empty());
        let rustc = |args: &[&str]| {
            let mut command = Command::new(&cargo.rustc);
            command.args(args);
            if let Some(dir) = dir {
                command.current_dir(dir);
            }
            stdout_of(&mut command)
        };
        let version_info = rustc(&["-vV"])?;
        let host = version_info
            .lines()
            .find_map(|line| line.strip_prefix("host: "))
            .map(|host| TargetTriple::new(host.trim()))
            .ok_or(ToolchainError::NoHost)?;
        let llvm = LlvmVersion::parse(&version_info);
        let sysroot = Utf8PathBuf::from(rustc(&["--print", "sysroot"])?.trim());
        Ok(Outcome::Known(Toolchain {
            version_info,
            host,
            llvm,
            sysroot,
        }))
    }
}
