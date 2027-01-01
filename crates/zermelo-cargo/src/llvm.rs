use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};
use zermelo_core::{
    Config, Cost, Fact, Facts, Fingerprint, GetError, Outcome, Provider, Unknown, known,
};

use crate::process::stdout_of;
use crate::{CargoConfig, LlvmVersion, MissingConfig, Toolchain, ToolchainProvider};

/// The LLVM tools that read coverage data.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LlvmTools {
    /// The `llvm-profdata` program.
    pub profdata: PathBuf,
    /// The `llvm-cov` program.
    pub cov: PathBuf,
    /// The LLVM version of the tools.
    pub version: LlvmVersion,
}

impl Fact for LlvmTools {
    const KIND: &'static str = "llvm-tools";
}

/// An error from [`LlvmToolsProvider`].
#[derive(Debug, thiserror::Error)]
pub enum LlvmToolsError {
    /// The configuration is missing.
    #[error(transparent)]
    Config(#[from] MissingConfig),
    /// A fact that the provider needs is not available.
    #[error(transparent)]
    Get(#[from] GetError),
}

/// Finds `llvm-profdata` and `llvm-cov` with the same LLVM major version as
/// rustc.
///
/// The provider tries these locations in this order:
///
/// 1. the `bin` directory of the `llvm-tools-preview` rustup component
/// 2. the program search path, with and without a version suffix
///
/// A path in [`crate::LlvmOverrides`] replaces the search for that tool. If
/// the program at this path does not agree with rustc, the provider does not
/// try other programs.
///
/// If no tools agree with rustc, the result is [`Outcome::Unknown`].
///
/// ```no_run
/// use zermelo_cargo::{CargoConfig, LlvmToolsProvider};
/// use zermelo_core::{Config, Cx, Facts, MemoryCache, Outcome};
///
/// let mut config = Config::default();
/// config.insert(CargoConfig::new("Cargo.toml"));
/// let mut cx = Cx::new(Facts::new(Box::new(MemoryCache::default())), config);
/// match cx.get::<LlvmToolsProvider>(&()).unwrap() {
///     Outcome::Known(tools) => println!("llvm-cov: {}", tools.cov.display()),
///     Outcome::Unknown(why) => println!("no tools: {}", why.reason),
/// }
/// ```
#[derive(Default)]
pub struct LlvmToolsProvider;

impl Provider for LlvmToolsProvider {
    type Key = ();
    type Output = LlvmTools;
    type Error = LlvmToolsError;
    const NAME: &'static str = "llvm-tools";
    const PERSIST: bool = false;

    fn fingerprint(&self, _: &mut Facts, _: &Config, (): &()) -> Result<Fingerprint, Self::Error> {
        Ok(Fingerprint::of_str("llvm-tools"))
    }

    fn estimate(&self, _: &Config, (): &()) -> Cost {
        Cost::cheap()
    }

    fn compute(
        &self,
        facts: &mut Facts,
        config: &Config,
        (): &(),
    ) -> Result<Outcome<LlvmTools>, Self::Error> {
        let cargo = config.get::<CargoConfig>().ok_or(MissingConfig)?;
        let toolchain = known!(facts.get::<ToolchainProvider>(config, &())?);
        let Some(wanted) = toolchain.llvm.as_ref().map(|llvm| llvm.major) else {
            return Ok(Outcome::Unknown(Unknown::new(
                "rustc did not tell its LLVM version",
            )));
        };
        let overrides = [&cargo.llvm.profdata, &cargo.llvm.cov];
        if let Some(reason) = overrides
            .into_iter()
            .flatten()
            .find_map(|path| override_problem(path, wanted))
        {
            return Ok(Outcome::Unknown(Unknown::failure(reason).with_hint(
                "Correct the path, or remove it so that zermelo looks for the LLVM tools.",
            )));
        }
        let found =
            candidates(cargo, &toolchain, wanted)
                .into_iter()
                .find_map(|(profdata, cov)| {
                    let version = tool_version(&profdata).filter(|v| v.major == wanted)?;
                    tool_version(&cov).filter(|v| v.major == wanted)?;
                    Some(LlvmTools {
                        profdata,
                        cov,
                        version,
                    })
                });
        Ok(match found {
            Some(tools) => Outcome::Known(tools),
            None => Outcome::Unknown(
                Unknown::new(format!(
                    "no llvm-profdata and llvm-cov for LLVM {wanted} were found"
                ))
                .with_hint("Install them with `rustup component add llvm-tools-preview`."),
            ),
        })
    }
}

/// Returns the reason that the tool at a path from the user is not usable.
fn override_problem(path: &Path, wanted: u32) -> Option<String> {
    let path_text = path.display();
    match tool_version(path) {
        None => Some(format!(
            "zermelo was told to use {path_text}, but it is not an LLVM tool that starts"
        )),
        Some(version) if version.major != wanted => Some(format!(
            "zermelo was told to use {path_text}, but it has LLVM version {}, and rustc uses LLVM {wanted}",
            version.text
        )),
        Some(_) => None,
    }
}

fn candidates(cargo: &CargoConfig, toolchain: &Toolchain, major: u32) -> Vec<(PathBuf, PathBuf)> {
    let rustup_bin = toolchain
        .sysroot
        .join("lib/rustlib")
        .join(toolchain.host.as_str())
        .join("bin");
    let named = |suffix: &str| {
        (
            PathBuf::from(format!("llvm-profdata{suffix}")),
            PathBuf::from(format!("llvm-cov{suffix}")),
        )
    };
    [
        (
            rustup_bin.join("llvm-profdata").into(),
            rustup_bin.join("llvm-cov").into(),
        ),
        named(""),
        named(&format!("-{major}")),
    ]
    .into_iter()
    .map(|(profdata, cov)| {
        (
            cargo.llvm.profdata.clone().unwrap_or(profdata),
            cargo.llvm.cov.clone().unwrap_or(cov),
        )
    })
    .collect()
}

fn tool_version(program: &Path) -> Option<LlvmVersion> {
    stdout_of(Command::new(program).arg("--version"))
        .ok()
        .and_then(|out| LlvmVersion::parse(&out))
}
