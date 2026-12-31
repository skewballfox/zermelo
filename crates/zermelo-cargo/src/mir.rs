use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use camino::{Utf8Path, Utf8PathBuf};
use cargo_metadata::Message;
use serde::{Deserialize, Serialize};
use zermelo_core::{
    Config, Cost, Fact, Facts, Fingerprint, FingerprintBuilder, GetError, Outcome, Provider,
    Unknown, known,
};
use zermelo_mir::{CrateFacts, CrateName, Hazard};

use crate::process::{CommandError, program_name, stdout_of};
use crate::{
    BuildGraph, BuildGraphProvider, CargoConfig, Membership, MissingConfig, PackageKey,
    SourceHashProvider,
};

/// Where zermelo gets the MIR driver.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum DriverSource {
    /// Build the driver from the crate in this directory.
    Path(Utf8PathBuf),
    /// Install this version of the `zermelo-driver` crate from crates.io.
    Registry {
        /// The exact version.
        version: String,
    },
}

/// Tells if zermelo can install the toolchain and the driver when they are
/// missing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum InstallPolicy {
    /// zermelo installs what is missing.
    Allowed,
    /// zermelo does not install anything. Missing parts make the MIR facts
    /// unknown.
    Forbidden,
}

/// The configuration of the MIR providers.
///
/// Put one value into the [`zermelo_core::Config`] of the run, next to the
/// [`CargoConfig`].
///
/// # Example
///
/// ```
/// use zermelo_cargo::{DriverSource, InstallPolicy, MirConfig};
///
/// let config = MirConfig::new(
///     DriverSource::Registry { version: "0.1.0".to_owned() },
///     "/home/me/.cargo/zermelo".into(),
/// );
/// assert_eq!(config.toolchain, zermelo_mir::TOOLCHAIN);
/// assert_eq!(config.install, InstallPolicy::Allowed);
/// ```
#[derive(Clone, Debug, Serialize)]
pub struct MirConfig {
    /// The pinned nightly toolchain of the driver.
    pub toolchain: String,
    /// The rustup program.
    pub rustup: PathBuf,
    /// Where zermelo gets the driver.
    pub driver: DriverSource,
    /// The directory for driver builds and installs. Many workspaces can
    /// share it.
    pub driver_dir: Utf8PathBuf,
    /// Tells if zermelo can install missing parts.
    pub install: InstallPolicy,
    /// The current value of the dynamic library search path variable
    /// ([`LIBRARY_PATH_VAR`]). zermelo adds the toolchain library directory
    /// in front of it for the analysis build.
    #[serde(skip)]
    pub library_path: Option<OsString>,
}

/// The environment variable for the dynamic library search path on this
/// platform. The MIR driver needs the toolchain library directory in it.
pub const LIBRARY_PATH_VAR: &str = if cfg!(windows) {
    "PATH"
} else if cfg!(target_os = "macos") {
    "DYLD_FALLBACK_LIBRARY_PATH"
} else {
    "LD_LIBRARY_PATH"
};

impl MirConfig {
    /// Makes a configuration with the pinned toolchain, `rustup` from the
    /// program search path, and installation allowed.
    #[must_use]
    pub fn new(driver: DriverSource, driver_dir: Utf8PathBuf) -> Self {
        Self {
            toolchain: zermelo_mir::TOOLCHAIN.to_owned(),
            rustup: PathBuf::from("rustup"),
            driver,
            driver_dir,
            install: InstallPolicy::Allowed,
            library_path: None,
        }
    }
}

/// The configuration does not contain a [`MirConfig`].
#[derive(Debug, thiserror::Error)]
#[error("the run configuration has no MirConfig value")]
pub struct MissingMirConfig;

/// A MIR driver that is ready to use.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MirDriver {
    /// The toolchain of the driver.
    pub toolchain: String,
    /// The driver program.
    pub executable: Utf8PathBuf,
    /// The output of `<driver> rustc -vV`.
    pub rustc_version: String,
    /// The sysroot of the toolchain.
    pub sysroot: Utf8PathBuf,
}

impl Fact for MirDriver {
    const KIND: &'static str = "mir-driver";
}

/// An error from [`MirDriverProvider`] or [`MirFactsProvider`].
#[derive(Debug, thiserror::Error)]
pub enum MirError {
    /// The Cargo configuration is missing.
    #[error(transparent)]
    Config(#[from] MissingConfig),
    /// The MIR configuration is missing.
    #[error(transparent)]
    MirConfig(#[from] MissingMirConfig),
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
    /// A facts file from the driver is not valid.
    #[error("the driver wrote a facts file that is not valid: {path}")]
    Facts {
        /// The file.
        path: Utf8PathBuf,
        /// The cause.
        #[source]
        source: serde_json::Error,
    },
}

fn io_error(path: &Utf8Path) -> impl FnOnce(io::Error) -> MirError + '_ {
    move |source| MirError::Io {
        path: path.to_owned(),
        source,
    }
}

/// Makes sure that the pinned toolchain and the MIR driver are ready, and
/// installs them if they are missing and [`InstallPolicy::Allowed`] is set.
///
/// The provider installs the toolchain with rustup. It builds the driver
/// from source with that toolchain. It holds a file lock in the driver
/// directory, so two runs do not install at the same time.
///
/// It returns [`Outcome::Unknown`] if rustup is missing, if installation is
/// forbidden, or if a step fails.
///
/// ```no_run
/// use zermelo_cargo::{CargoConfig, DriverSource, MirConfig, MirDriverProvider};
/// use zermelo_core::{Config, Cx, Facts, MemoryCache, Outcome};
///
/// let mut config = Config::default();
/// config.insert(CargoConfig::new("Cargo.toml"));
/// config.insert(MirConfig::new(DriverSource::Path("crates/zermelo-driver".into()), "/tmp/zermelo".into()));
/// let mut cx = Cx::new(Facts::new(Box::new(MemoryCache::default())), config);
/// match cx.get::<MirDriverProvider>(&()).unwrap() {
///     Outcome::Known(driver) => println!("driver: {}", driver.executable),
///     Outcome::Unknown(why) => println!("no driver: {}", why.reason),
/// }
/// ```
#[derive(Default)]
pub struct MirDriverProvider;

impl Provider for MirDriverProvider {
    type Key = ();
    type Output = MirDriver;
    type Error = MirError;
    const NAME: &'static str = "mir-driver";
    const PERSIST: bool = false;

    fn fingerprint(&self, _: &mut Facts, _: &Config, (): &()) -> Result<Fingerprint, Self::Error> {
        Ok(Fingerprint::of_str("mir-driver"))
    }

    fn estimate(&self, config: &Config, (): &()) -> Cost {
        let Some(mir) = config.get::<MirConfig>() else {
            return Cost::cheap();
        };
        match toolchain_state(mir) {
            Ok(ToolchainState::Ready { .. }) => {
                Cost::cheap().with_note("builds the driver if it changed")
            }
            _ => Cost::expensive().with_note(format!(
                "one time: installs {} with rustc-dev (about 1 GB)",
                mir.toolchain
            )),
        }
    }

    fn compute(
        &self,
        facts: &mut Facts,
        config: &Config,
        (): &(),
    ) -> Result<Outcome<MirDriver>, Self::Error> {
        let mir = config.get::<MirConfig>().ok_or(MissingMirConfig)?;
        fs::create_dir_all(&mir.driver_dir).map_err(io_error(&mir.driver_dir))?;
        let lock_path = mir.driver_dir.join(".lock");
        let lock = File::create(&lock_path).map_err(io_error(&lock_path))?;
        lock.lock().map_err(io_error(&lock_path))?;

        let toolchain_rustc = known!(ensure_toolchain(facts, mir));
        let executable = known!(ensure_driver(facts, mir)?);

        let driver_rustc = match stdout_of(
            rustup_run(mir)
                .arg(executable.as_str())
                .args(["rustc", "-vV"]),
        ) {
            Ok(out) => out,
            Err(err) => {
                return Ok(Outcome::Unknown(Unknown::failure(format!(
                    "the MIR driver does not start: {err}"
                ))));
            }
        };
        if commit_hash(&driver_rustc) != commit_hash(&toolchain_rustc) {
            return Ok(Outcome::Unknown(
                Unknown::failure(format!(
                    "the MIR driver was built with a different compiler than {}",
                    mir.toolchain
                ))
                .with_hint(format!("Delete {} and run zermelo again.", mir.driver_dir)),
            ));
        }
        let schema = stdout_of(
            rustup_run(mir)
                .arg(executable.as_str())
                .arg(zermelo_mir::SCHEMA_ARG),
        );
        if schema.ok().and_then(|text| text.trim().parse().ok()) != Some(zermelo_mir::SCHEMA) {
            return Ok(Outcome::Unknown(
                Unknown::new("the MIR driver is for a different version of zermelo")
                    .with_hint("Run `cargo zermelo setup`."),
            ));
        }
        let sysroot = match stdout_of(rustup_run(mir).args(["rustc", "--print", "sysroot"])) {
            Ok(out) => Utf8PathBuf::from(out.trim()),
            Err(err) => {
                return Ok(Outcome::Unknown(Unknown::failure(format!(
                    "cannot find the sysroot of {}: {err}",
                    mir.toolchain
                ))));
            }
        };
        Ok(Outcome::Known(MirDriver {
            toolchain: mir.toolchain.clone(),
            executable,
            rustc_version: driver_rustc,
            sysroot,
        }))
    }
}

enum ToolchainState {
    Ready { rustc_version: String },
    Missing,
    NoRustup(String),
}

fn rustup_run(mir: &MirConfig) -> Command {
    let mut command = Command::new(&mir.rustup);
    command.args(["run", &mir.toolchain]);
    command
}

fn toolchain_state(mir: &MirConfig) -> Result<ToolchainState, CommandError> {
    let version = match stdout_of(rustup_run(mir).args(["rustc", "-vV"])) {
        Ok(version) => version,
        Err(CommandError::Spawn { source, .. }) => {
            return Ok(ToolchainState::NoRustup(source.to_string()));
        }
        Err(_) => return Ok(ToolchainState::Missing),
    };
    let sysroot = stdout_of(rustup_run(mir).args(["rustc", "--print", "sysroot"]))?;
    let host = version
        .lines()
        .find_map(|line| line.strip_prefix("host: "))
        .unwrap_or_default()
        .trim();
    let dev_libs = Utf8PathBuf::from(sysroot.trim())
        .join("lib/rustlib")
        .join(host)
        .join("lib");
    let has_rustc_dev = fs::read_dir(&dev_libs)
        .into_iter()
        .flatten()
        .flatten()
        .any(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name.starts_with("librustc_driver-") && name.ends_with(".rmeta")
        });
    Ok(if has_rustc_dev {
        ToolchainState::Ready {
            rustc_version: version,
        }
    } else {
        ToolchainState::Missing
    })
}

fn ensure_toolchain(facts: &Facts, mir: &MirConfig) -> Outcome<String> {
    let install_hint = format!(
        "Run `cargo zermelo setup`, or `rustup toolchain install {} --profile minimal --component {}`.",
        mir.toolchain,
        zermelo_mir::TOOLCHAIN_COMPONENTS.join(",")
    );
    match toolchain_state(mir) {
        Ok(ToolchainState::Ready { rustc_version }) => return Outcome::Known(rustc_version),
        Ok(ToolchainState::NoRustup(err)) => {
            return Outcome::Unknown(
                Unknown::new(format!("rustup is not available ({err})")).with_hint(format!(
                    "Install rustup, or provide {} with the rustc-dev component.",
                    mir.toolchain
                )),
            );
        }
        Ok(ToolchainState::Missing) | Err(_) => {}
    }
    if mir.install == InstallPolicy::Forbidden {
        return Outcome::Unknown(
            Unknown::new(format!(
                "the toolchain {} with rustc-dev is not installed",
                mir.toolchain
            ))
            .with_hint(install_hint),
        );
    }
    facts.progress(&format!(
        "installing {} with rustc-dev (one time, about 1 GB)",
        mir.toolchain
    ));
    let mut install = Command::new(&mir.rustup);
    install.args([
        "toolchain",
        "install",
        &mir.toolchain,
        "--profile",
        "minimal",
    ]);
    for component in zermelo_mir::TOOLCHAIN_COMPONENTS {
        install.args(["--component", component]);
    }
    if let Err(err) = stdout_of(&mut install) {
        return Outcome::Unknown(
            Unknown::failure(format!("cannot install {}: {err}", mir.toolchain))
                .with_hint(install_hint),
        );
    }
    match toolchain_state(mir) {
        Ok(ToolchainState::Ready { rustc_version }) => Outcome::Known(rustc_version),
        _ => Outcome::Unknown(
            Unknown::failure(format!(
                "{} is still not usable after installation",
                mir.toolchain
            ))
            .with_hint(install_hint),
        ),
    }
}

fn ensure_driver(facts: &Facts, mir: &MirConfig) -> Result<Outcome<Utf8PathBuf>, MirError> {
    let log_path = mir.driver_dir.join("driver-build.log");
    let (mut command, executable) = match &mir.driver {
        DriverSource::Path(dir) => {
            let target = mir.driver_dir.join("build");
            let executable = target.join("release").join("zermelo-driver");
            if mir.install == InstallPolicy::Forbidden {
                return Ok(if executable.is_file() {
                    Outcome::Known(executable)
                } else {
                    Outcome::Unknown(
                        Unknown::new("the MIR driver is not built")
                            .with_hint("Run `cargo zermelo setup`."),
                    )
                });
            }
            let mut command = rustup_run(mir);
            command
                .args(["cargo", "build", "--release", "--manifest-path"])
                .arg(dir.join("Cargo.toml"))
                .arg("--target-dir")
                .arg(&target);
            (command, executable)
        }
        DriverSource::Registry { version } => {
            let root = mir.driver_dir.join(version);
            let executable = root.join("bin").join("zermelo-driver");
            if executable.is_file() {
                return Ok(Outcome::Known(executable));
            }
            if mir.install == InstallPolicy::Forbidden {
                return Ok(Outcome::Unknown(
                    Unknown::new(format!("the MIR driver {version} is not installed"))
                        .with_hint("Run `cargo zermelo setup`."),
                ));
            }
            let mut command = rustup_run(mir);
            command
                .args([
                    "cargo",
                    "install",
                    "zermelo-driver",
                    "--locked",
                    "--version",
                ])
                .arg(format!("={version}"))
                .arg("--root")
                .arg(&root);
            (command, executable)
        }
    };
    facts.progress("building the MIR driver");
    let log = File::create(&log_path).map_err(io_error(&log_path))?;
    let status = command
        .stdout(Stdio::null())
        .stderr(log)
        .status()
        .map_err(|source| MirError::Io {
            path: Utf8PathBuf::from(program_name(&command)),
            source,
        })?;
    if !status.success() || !executable.is_file() {
        return Ok(Outcome::Unknown(
            Unknown::failure("the MIR driver build failed")
                .with_hint(format!("See {log_path} for the compiler output.")),
        ));
    }
    Ok(Outcome::Known(executable))
}

fn commit_hash(version_info: &str) -> Option<&str> {
    version_info
        .lines()
        .find_map(|line| line.strip_prefix("commit-hash: "))
        .map(str::trim)
}

/// The MIR facts of all workspace crates.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MirFacts {
    /// The toolchain of the analysis build.
    pub toolchain: String,
    /// The facts of each compiled crate.
    pub crates: Vec<CrateFacts>,
}

impl Fact for MirFacts {
    const KIND: &'static str = "mir-facts";
    const SCHEMA: u32 = zermelo_mir::SCHEMA;
}

impl MirFacts {
    /// Returns all hazards of all crates, without duplicates.
    ///
    /// ```
    /// use zermelo_cargo::MirFacts;
    ///
    /// let facts = MirFacts { toolchain: "nightly".to_owned(), crates: Vec::new() };
    /// assert!(facts.hazards().is_empty());
    /// ```
    #[must_use]
    pub fn hazards(&self) -> Vec<&Hazard> {
        let mut hazards: Vec<&Hazard> = Vec::new();
        for hazard in self.crates.iter().flat_map(|facts| &facts.hazards) {
            if !hazards.contains(&hazard) {
                hazards.push(hazard);
            }
        }
        hazards
    }
}

/// Builds the workspace with the MIR driver and collects the
/// [`CrateFacts`] of each crate.
///
/// The build runs `cargo check --workspace --tests` in
/// `<target>/zermelo/mir`, so it does not change the normal build. It uses
/// the cargo of [`CargoConfig`] with the driver as `RUSTC_WORKSPACE_WRAPPER`. It sets `RUSTC_BOOTSTRAP=-1`, so
/// that the nightly compiler rejects unstable features as a stable compiler
/// does. A stable cargo passes no `-Z` options, so this setting is safe.
///
/// Cargo does not run the driver for a crate that did not change. The provider
/// then uses the facts of the earlier build again. It compiles all crates
/// again if the driver or the list of workspace crates changed, or if a facts
/// file is missing.
///
/// The driver is also `RUSTC` and the `RUSTC_WRAPPER`. It runs the rustc of the
/// pinned toolchain. It sets `RUSTC_BOOTSTRAP=-1` again when a build script
/// removes it, and it removes `-nightly` from the version. Thus build scripts
/// do not enable nightly features. The build does not use another compiler
/// wrapper, such as `sccache`.
///
/// ```no_run
/// use zermelo_cargo::{CargoConfig, DriverSource, MirConfig, MirFactsProvider};
/// use zermelo_core::{Config, Cx, Facts, MemoryCache};
///
/// let mut config = Config::default();
/// config.insert(CargoConfig::new("Cargo.toml"));
/// config.insert(MirConfig::new(DriverSource::Path("crates/zermelo-driver".into()), "/tmp/zermelo".into()));
/// let mut cx = Cx::new(Facts::new(Box::new(MemoryCache::default())), config);
/// let mir = cx.get::<MirFactsProvider>(&()).unwrap().known().unwrap();
/// println!("{} crates analyzed", mir.crates.len());
/// ```
#[derive(Default)]
pub struct MirFactsProvider;

impl Provider for MirFactsProvider {
    type Key = ();
    type Output = MirFacts;
    type Error = MirError;
    const NAME: &'static str = "mir-facts";
    const PERSIST: bool = true;

    fn fingerprint(
        &self,
        facts: &mut Facts,
        config: &Config,
        (): &(),
    ) -> Result<Fingerprint, Self::Error> {
        let mir = config.get::<MirConfig>().ok_or(MissingMirConfig)?;
        let mut builder = FingerprintBuilder::new("mir-facts");
        match facts.get::<SourceHashProvider>(config, &())? {
            Outcome::Known(source) => builder.fingerprint(&source.0),
            Outcome::Unknown(_) => builder.str("source-unknown"),
        };
        builder.str(&mir.toolchain);
        if let DriverSource::Registry { version } = &mir.driver {
            builder.str(version);
        }
        let build = mir.driver_dir.join("build/release/zermelo-driver");
        if let (DriverSource::Path(_), Ok(bytes)) = (&mir.driver, fs::read(&build)) {
            builder.bytes(&bytes);
        }
        Ok(builder.finish())
    }

    fn estimate(&self, _: &Config, (): &()) -> Cost {
        Cost::moderate().with_note("checks the workspace with the MIR driver")
    }

    fn compute(
        &self,
        facts: &mut Facts,
        config: &Config,
        (): &(),
    ) -> Result<Outcome<MirFacts>, Self::Error> {
        let cargo = config.get::<CargoConfig>().ok_or(MissingConfig)?;
        let mir = config.get::<MirConfig>().ok_or(MissingMirConfig)?;
        let driver = known!(facts.get::<MirDriverProvider>(config, &())?);
        let graph = known!(facts.get::<BuildGraphProvider>(config, &())?);

        let zermelo_dir = graph.target_dir.join("zermelo");
        let out_dir = zermelo_dir.join("mir-facts");
        let log_path = zermelo_dir.join("logs").join("mir-build.log");
        let build_dir = zermelo_dir.join("mir");
        let workspace_crates = workspace_crates(&graph);
        let remove_build = || {
            [&out_dir, &build_dir]
                .into_iter()
                .try_for_each(|dir| match fs::remove_dir_all(dir) {
                    Err(err) if err.kind() != io::ErrorKind::NotFound => Err(io_error(dir)(err)),
                    _ => Ok(()),
                })
        };
        fs::create_dir_all(zermelo_dir.join("logs")).map_err(io_error(&zermelo_dir))?;

        // Cargo does not see a change of these inputs.
        let inputs = {
            let mut builder = FingerprintBuilder::new("mir-build");
            builder
                .bytes(&fs::read(&driver.executable).map_err(io_error(&driver.executable))?)
                .str(&workspace_crates);
            builder.finish().to_hex()
        };
        let inputs_path = zermelo_dir.join("mir-build-inputs");
        if fs::read_to_string(&inputs_path).ok().as_deref() != Some(&*inputs) {
            remove_build()?;
            fs::write(&inputs_path, &*inputs).map_err(io_error(&inputs_path))?;
        }

        facts.progress(&format!(
            "checking the workspace with the MIR driver ({})",
            mir.toolchain
        ));
        let rustc =
            driver
                .sysroot
                .join("bin")
                .join(if cfg!(windows) { "rustc.exe" } else { "rustc" });
        let library_dir = driver
            .sysroot
            .join(if cfg!(windows) { "bin" } else { "lib" });
        let library_path = std::env::join_paths(
            std::iter::once(library_dir.into_std_path_buf())
                .chain(mir.library_path.iter().flat_map(std::env::split_paths)),
        )
        .unwrap_or_default();
        let mut command = Command::new(&cargo.cargo);
        command
            .args(["check", "--workspace", "--tests"])
            .args([
                "--message-format=json-render-diagnostics",
                "--manifest-path",
            ])
            .arg(&cargo.manifest_path)
            .env("RUSTC", &driver.executable)
            .env(zermelo_mir::env::RUSTC, rustc)
            .env("RUSTC_WORKSPACE_WRAPPER", &driver.executable)
            .env("RUSTC_WRAPPER", &driver.executable)
            .env(LIBRARY_PATH_VAR, library_path)
            .env("CARGO_TARGET_DIR", &build_dir)
            .env("CARGO_ENCODED_RUSTFLAGS", cargo.rustflags.join("\u{1f}"))
            .env("RUSTC_BOOTSTRAP", "-1")
            .env(zermelo_mir::env::OUT_DIR, &out_dir)
            .env(zermelo_mir::env::WORKSPACE_CRATES, &workspace_crates)
            .env_remove("RUSTFLAGS")
            .env_remove("RUSTUP_TOOLCHAIN")
            .stdout(Stdio::piped());
        let mut check = || -> Result<Option<Vec<Utf8PathBuf>>, MirError> {
            command.stderr(File::create(&log_path).map_err(io_error(&log_path))?);
            let names = facts_file_names(&mut command, &graph)?;
            Ok(names.map(|names| names.iter().map(|name| out_dir.join(name)).collect()))
        };
        let mut files = check()?;
        if files
            .as_ref()
            .is_some_and(|files| files.iter().any(|file| !file.is_file()))
        {
            remove_build()?;
            files = check()?;
        }
        match files {
            Some(files) => {
                remove_other_files(&out_dir, &files);
                read_facts(files, &mir.toolchain)
            }
            None => Ok(Outcome::Unknown(
                Unknown::failure(format!("the analysis build with {} failed", mir.toolchain))
                    .with_hint(format!("See {log_path} for the compiler output.")),
            )),
        }
    }
}

/// Runs the analysis build. Returns the names of the facts files of all
/// workspace crates, also of those that did not change. Returns `None` if the
/// build fails.
fn facts_file_names(
    command: &mut Command,
    graph: &BuildGraph,
) -> Result<Option<BTreeSet<String>>, MirError> {
    let program = Utf8PathBuf::from(program_name(command));
    let mut child = command.spawn().map_err(io_error(&program))?;
    let mut names = BTreeSet::new();
    if let Some(stdout) = child.stdout.take() {
        for message in Message::parse_stream(BufReader::new(stdout)) {
            if let Message::CompilerArtifact(artifact) = message.map_err(io_error(&program))?
                && !artifact.target.is_custom_build()
                && graph
                    .package(&PackageKey::new(artifact.package_id.repr))
                    .is_some_and(|package| package.membership == Membership::Workspace)
            {
                let crate_name = CrateName::from_target(&artifact.target.name);
                names.extend(
                    artifact
                        .filenames
                        .iter()
                        .find_map(|path| extra_filename(path))
                        .map(|extra| zermelo_mir::facts_file_name(&crate_name, extra)),
                );
            }
        }
    }
    let status = child.wait().map_err(io_error(&program))?;
    Ok(status.success().then_some(names))
}

/// Returns the part of a file name that Cargo gives rustc as
/// `-C extra-filename`, for example `-5d41402a` in `libdemo-5d41402a.rmeta`.
fn extra_filename(path: &Utf8Path) -> Option<&str> {
    let stem = path.file_stem()?;
    stem.rfind('-').map(|start| &stem[start..])
}

/// Removes the facts of crates that are no longer in the workspace.
fn remove_other_files(out_dir: &Utf8Path, wanted: &[Utf8PathBuf]) {
    for entry in out_dir.read_dir_utf8().into_iter().flatten().flatten() {
        if !wanted.iter().any(|path| path == entry.path()) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn workspace_crates(graph: &BuildGraph) -> String {
    let mut names: Vec<String> = graph
        .members()
        .flat_map(|member| &member.targets)
        .map(|target| CrateName::from_target(target.as_str()).as_str().to_owned())
        .collect();
    names.sort();
    names.dedup();
    names.join(",")
}

fn read_facts(files: Vec<Utf8PathBuf>, toolchain: &str) -> Result<Outcome<MirFacts>, MirError> {
    let mut crates = Vec::with_capacity(files.len());
    for path in files {
        let bytes = match fs::read(&path) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                return Ok(Outcome::Unknown(Unknown::failure(format!(
                    "the MIR driver did not write {path}"
                ))));
            }
            result => result.map_err(io_error(&path))?,
        };
        let facts: CrateFacts =
            serde_json::from_slice(&bytes).map_err(|source| MirError::Facts {
                path: path.clone(),
                source,
            })?;
        if facts.schema != zermelo_mir::SCHEMA {
            return Ok(Outcome::Unknown(Unknown::failure(format!(
                "the MIR driver writes format {}, but zermelo reads format {}",
                facts.schema,
                zermelo_mir::SCHEMA
            ))));
        }
        crates.push(facts);
    }
    Ok(Outcome::Known(MirFacts {
        toolchain: toolchain.to_owned(),
        crates,
    }))
}
