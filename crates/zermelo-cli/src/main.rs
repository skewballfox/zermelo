//! `cargo zermelo`: measure code coverage and find redundant tests.

use std::collections::BTreeSet;
use std::env;
use std::io::{self, Write};
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use camino::{Utf8Path, Utf8PathBuf};
use clap::{Args, Parser, Subcommand, ValueEnum};
use zermelo_cargo::{
    COVERAGE_WRAPPER_VAR, CargoConfig, CoverageScope, DriverSource, InstallPolicy,
    LIBRARY_PATH_VAR, LlvmOverrides, MirConfig, MirDriverProvider, TargetFilter, TargetSelection,
    TestSelection, instrumented_rustc,
};
use zermelo_core::{
    CacheStore, Config, Cx, Facts, FindingId, FsCache, Level, Outcome, PackageName, Soundness,
    TargetName,
};
use zermelo_report::{Format, GapRows};

#[derive(Parser)]
#[command(name = "cargo", bin_name = "cargo")]
enum CargoCli {
    /// Measure code coverage and find redundant tests.
    Zermelo(Cli),
}

#[derive(Args)]
#[command(version, about, args_conflicts_with_subcommands = true)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
    #[command(flatten)]
    run: RunArgs,
    #[command(flatten)]
    common: CommonArgs,
}

#[derive(Subcommand)]
enum Command {
    /// Run the checks and show the report. This is the default command.
    Run(RunArgs),
    /// Show which checks a run does and what they cost, without a run.
    Plan(LevelArgs),
    /// Install the nightly toolchain and the MIR driver now. Runs at
    /// `--level standard` and `deep` do this when needed.
    Setup,
    /// Show the evidence for one finding of the last run.
    Explain {
        /// The finding ID, for example Z3f09a1c2b4.
        id: String,
        #[arg(long, value_enum, default_value_t = FormatArg::Text)]
        format: FormatArg,
    },
    /// Manage the cache.
    Cache {
        #[command(subcommand)]
        action: CacheAction,
    },
}

#[derive(Subcommand)]
enum CacheAction {
    /// Show the cache directory.
    Path,
    /// Remove all cached facts.
    Clear,
}

#[derive(Args, Clone)]
struct LevelArgs {
    /// How much work to do. Each level includes the levels before it.
    #[arg(long, value_enum, default_value_t = LevelArg::Fast)]
    level: LevelArg,
    /// The output format.
    #[arg(long, value_enum, default_value_t = FormatArg::Text)]
    format: FormatArg,
}

#[derive(Args, Clone)]
struct RunArgs {
    #[command(flatten)]
    level: LevelArgs,
    /// Exit with status 1 if a finding has this soundness or a stronger one.
    #[arg(long, value_enum, default_value_t = FailOn::Sound)]
    fail_on: FailOn,
    /// The maximum number of files, and of functions, in the oracle gap list
    /// of a text report at `--level deep`. 0 hides the list.
    #[arg(long, default_value_t = GapRows::default().0)]
    gap_rows: usize,
}

#[derive(Args)]
struct CommonArgs {
    /// The Cargo.toml of the workspace. The default is the nearest Cargo.toml.
    #[arg(long, global = true)]
    manifest_path: Option<Utf8PathBuf>,
    /// The maximum number of tests that run at the same time.
    #[arg(long, short, global = true)]
    jobs: Option<NonZeroUsize>,
    /// Use only the tests of this package. You can give the option many times.
    #[arg(long, short, global = true, value_name = "NAME")]
    package: Vec<String>,
    /// Use only the unit tests of libraries, and other targets that you select.
    #[arg(long, global = true)]
    lib: bool,
    /// Use only this integration test, and other targets that you select.
    #[arg(long, global = true, value_name = "NAME")]
    test: Vec<String>,
    /// Use only the unit tests of this binary, and other targets that you
    /// select.
    #[arg(long, global = true, value_name = "NAME")]
    bin: Vec<String>,
    /// The crates to measure the coverage of. `workspace` is faster if the
    /// workspace has large dependencies. The findings are the same.
    #[arg(long, global = true, value_enum, default_value_t = CoverageArg::All)]
    coverage: CoverageArg,
    /// The maximum time for one test, in seconds.
    #[arg(long, global = true, default_value_t = 300)]
    test_timeout: u64,
    /// Do not show progress messages.
    #[arg(long, short, global = true)]
    quiet: bool,
    /// Do not install the nightly toolchain or the MIR driver. Checks that
    /// need them are skipped. `CARGO_NET_OFFLINE=true` has the same effect.
    #[arg(long, global = true)]
    no_install: bool,
}

#[derive(Clone, Copy, ValueEnum)]
enum CoverageArg {
    /// The workspace and its dependencies.
    All,
    /// Only the workspace.
    Workspace,
}

#[derive(Clone, Copy, ValueEnum)]
enum LevelArg {
    Fast,
    Standard,
    Deep,
}

impl From<LevelArg> for Level {
    fn from(level: LevelArg) -> Self {
        match level {
            LevelArg::Fast => Level::Fast,
            LevelArg::Standard => Level::Standard,
            LevelArg::Deep => Level::Deep,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum FormatArg {
    Text,
    Json,
}

impl From<FormatArg> for Format {
    fn from(format: FormatArg) -> Self {
        match format {
            FormatArg::Text => Format::Text,
            FormatArg::Json => Format::Json,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum FailOn {
    Sound,
    Exact,
    Heuristic,
    Never,
}

impl FailOn {
    fn minimum(self) -> Option<Soundness> {
        match self {
            FailOn::Sound => Some(Soundness::Sound),
            FailOn::Exact => Some(Soundness::ExactRelative),
            FailOn::Heuristic => Some(Soundness::Heuristic),
            FailOn::Never => None,
        }
    }
}

struct Paths {
    cache: Utf8PathBuf,
    last_report: Utf8PathBuf,
}

fn main() -> ExitCode {
    if env::var_os(COVERAGE_WRAPPER_VAR).is_some() {
        return wrap_rustc();
    }
    let CargoCli::Zermelo(cli) = CargoCli::parse();
    match run(cli) {
        Ok(code) => code,
        Err(err) => {
            eprintln!("error: {err:#}");
            ExitCode::from(2)
        }
    }
}

/// Runs rustc for Cargo in a build with `--coverage workspace`.
fn wrap_rustc() -> ExitCode {
    let status = instrumented_rustc(env::args_os().skip(1)).map(|mut rustc| rustc.status());
    match status {
        Some(Ok(status)) if status.success() => ExitCode::SUCCESS,
        Some(Ok(_)) => ExitCode::FAILURE,
        Some(Err(err)) => {
            eprintln!("error: cannot start rustc: {err}");
            ExitCode::from(2)
        }
        None => {
            eprintln!("error: {COVERAGE_WRAPPER_VAR} is set, but there is no rustc command");
            ExitCode::from(2)
        }
    }
}

fn run(cli: Cli) -> Result<ExitCode> {
    let cargo_config = cargo_config(&cli.common)?;
    let paths = paths(&cargo_config)?;
    let command = cli.command.unwrap_or(Command::Run(cli.run));
    let mut stdout = io::stdout().lock();

    match command {
        Command::Run(args) => {
            let mut cx = context(cargo_config, &cli.common, &paths);
            let report = zermelo_checks::analyze(&mut cx, args.level.level.into());
            zermelo_report::save_report(paths.last_report.as_std_path(), &report)?;
            zermelo_report::write_report(
                &mut stdout,
                &report,
                args.level.format.into(),
                GapRows(args.gap_rows),
            )?;
            let failed = args
                .fail_on
                .minimum()
                .is_some_and(|minimum| report.has_findings_at_least(minimum));
            Ok(match (report.has_failures(), failed) {
                (true, _) => ExitCode::from(2),
                (false, true) => ExitCode::from(1),
                (false, false) => ExitCode::SUCCESS,
            })
        }
        Command::Plan(args) => {
            let mut cx = context(cargo_config, &cli.common, &paths);
            let checks = zermelo_checks::all();
            let checks: Vec<_> = checks.iter().map(AsRef::as_ref).collect();
            let plan = zermelo_core::plan(&mut cx, &checks, args.level.into());
            zermelo_report::write_plan(&mut stdout, &plan, args.format.into())?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Setup => {
            let mut cx = context(cargo_config, &cli.common, &paths);
            match cx.get::<MirDriverProvider>(&())? {
                Outcome::Known(driver) => {
                    writeln!(
                        stdout,
                        "Ready: {} ({})",
                        driver.executable, driver.toolchain
                    )?;
                    Ok(ExitCode::SUCCESS)
                }
                Outcome::Unknown(why) => {
                    eprintln!("error: {}", why.reason);
                    if let Some(hint) = why.hint {
                        eprintln!("  {hint}");
                    }
                    Ok(ExitCode::from(2))
                }
            }
        }
        Command::Explain { id, format } => {
            let id: FindingId = id.parse()?;
            let report = zermelo_report::load_report(paths.last_report.as_std_path())
                .context("no report from an earlier run; run `cargo zermelo` first")?;
            let Some(finding) = report.finding(&id) else {
                bail!("the last report has no finding {id}");
            };
            zermelo_report::write_finding(&mut stdout, finding, format.into())?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Cache {
            action: CacheAction::Path,
        } => {
            writeln!(stdout, "{}", paths.cache)?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Cache {
            action: CacheAction::Clear,
        } => {
            FsCache::new(paths.cache.as_std_path()).clear()?;
            writeln!(stdout, "Removed {}", paths.cache)?;
            Ok(ExitCode::SUCCESS)
        }
    }
}

fn context(cargo_config: CargoConfig, args: &CommonArgs, paths: &Paths) -> Cx {
    let mut facts = Facts::new(Box::new(FsCache::new(paths.cache.as_std_path())));
    if !args.quiet {
        facts = facts.with_progress(|message| eprintln!("zermelo: {message}"));
    }
    let mut config = Config::default();
    config.insert(cargo_config);
    config.insert(mir_config(args));
    Cx::new(facts, config)
}

fn mir_config(args: &CommonArgs) -> MirConfig {
    let source_dir = Utf8Path::new(env!("CARGO_MANIFEST_DIR")).join("../zermelo-driver");
    let driver = if source_dir.join("Cargo.toml").is_file() {
        DriverSource::Path(source_dir)
    } else {
        DriverSource::Registry {
            version: env!("CARGO_PKG_VERSION").to_owned(),
        }
    };
    let cargo_home = env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| env::home_dir().map(|home| home.join(".cargo")))
        .and_then(|path| Utf8PathBuf::from_path_buf(path).ok())
        .unwrap_or_else(|| Utf8PathBuf::from(".cargo"));
    let mut config = MirConfig::new(driver, cargo_home.join("zermelo"));
    config.library_path = env::var_os(LIBRARY_PATH_VAR);
    let offline = env::var("CARGO_NET_OFFLINE").is_ok_and(|value| value == "true");
    if args.no_install || offline {
        config.install = InstallPolicy::Forbidden;
    }
    config
}

fn cargo_config(args: &CommonArgs) -> Result<CargoConfig> {
    let manifest = match &args.manifest_path {
        Some(path) => path.clone(),
        None => nearest_manifest()?,
    };
    let mut config = CargoConfig::new(manifest);
    if let Some(cargo) = env::var_os("CARGO") {
        config.cargo = PathBuf::from(cargo);
    }
    if let Some(rustc) = env::var_os("RUSTC") {
        config.rustc = PathBuf::from(rustc);
    }
    config.rustflags = user_rustflags();
    config.llvm = LlvmOverrides {
        profdata: env::var_os("LLVM_PROFDATA").map(PathBuf::from),
        cov: env::var_os("LLVM_COV").map(PathBuf::from),
    };
    if let Some(jobs) = args.jobs {
        config.jobs = jobs;
    }
    config.tests = test_selection(args);
    config.coverage = match args.coverage {
        CoverageArg::All => CoverageScope::AllCrates,
        CoverageArg::Workspace => CoverageScope::Workspace {
            wrapper: env::current_exe().context("cannot find the zermelo executable")?,
        },
    };
    config.test_timeout = Duration::from_secs(args.test_timeout);
    Ok(config)
}

fn test_selection(args: &CommonArgs) -> TestSelection {
    let names =
        |names: &[String]| -> Vec<TargetName> { names.iter().map(TargetName::new).collect() };
    let filters: BTreeSet<TargetFilter> = args
        .lib
        .then_some(TargetFilter::Lib)
        .into_iter()
        .chain(names(&args.test).into_iter().map(TargetFilter::Test))
        .chain(names(&args.bin).into_iter().map(TargetFilter::Bin))
        .collect();
    TestSelection {
        packages: args.package.iter().map(PackageName::new).collect(),
        targets: if filters.is_empty() {
            TargetSelection::All
        } else {
            TargetSelection::Only(filters)
        },
    }
}

fn user_rustflags() -> Vec<String> {
    match env::var("CARGO_ENCODED_RUSTFLAGS") {
        Ok(encoded) if !encoded.is_empty() => encoded.split('\u{1f}').map(str::to_owned).collect(),
        _ => env::var("RUSTFLAGS").map_or_else(
            |_| Vec::new(),
            |flags| flags.split_whitespace().map(str::to_owned).collect(),
        ),
    }
}

fn nearest_manifest() -> Result<Utf8PathBuf> {
    let cwd =
        Utf8PathBuf::try_from(env::current_dir()?).context("the current directory is not UTF-8")?;
    cwd.ancestors()
        .map(|dir| dir.join("Cargo.toml"))
        .find(|candidate| candidate.is_file())
        .with_context(|| format!("no Cargo.toml in {cwd} or a parent directory"))
}

fn paths(config: &CargoConfig) -> Result<Paths> {
    let target = zermelo_cargo::target_dir(&config.cargo, &config.manifest_path)
        .with_context(|| format!("cannot read the workspace of {}", config.manifest_path))?;
    let zermelo = Utf8Path::new(&target).join("zermelo");
    Ok(Paths {
        cache: zermelo.join("cache"),
        last_report: zermelo.join("last-report.json"),
    })
}
