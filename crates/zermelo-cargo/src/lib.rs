//! Cargo and LLVM providers for the zermelo fact graph.
//!
//! # Overview
//!
//! This crate gives the facts that come from Cargo, rustc and the LLVM tools:
//!
//! | Provider | Fact | Kept in the cache store |
//! |---|---|---|
//! | [`BuildGraphProvider`] | [`BuildGraph`]: packages, members, dependencies | no |
//! | [`ToolchainProvider`] | [`Toolchain`]: rustc version, host, LLVM version | no |
//! | [`SourceHashProvider`] | [`SourceHash`]: a fingerprint of the sources | no |
//! | [`LlvmToolsProvider`] | [`LlvmTools`]: `llvm-profdata` and `llvm-cov` | no |
//! | [`InstrumentedTestsProvider`] | [`InstrumentedTests`]: test executables and test names | no |
//! | [`PerTestCoverageProvider`] | [`PerTestCoverage`]: the regions that each test ran | yes |
//! | [`MutantResultsProvider`] | [`MutantResults`]: what the tests do when a function returns a trivial value | yes |
//! | [`MirDriverProvider`] | [`MirDriver`]: the pinned toolchain and the MIR driver, installed when missing | no |
//! | [`MirFactsProvider`] | [`MirFacts`]: the results of the MIR driver for each crate | yes |
//!
//! # Configuration
//!
//! Put a [`CargoConfig`] into the [`zermelo_core::Config`] of the run. The MIR
//! providers also need a [`MirConfig`]. The providers read only these values. They do not read environment variables.
//!
//! # Example
//!
//! This example prints the coverage of each test in a workspace.
//!
//! ```no_run
//! use zermelo_cargo::{CargoConfig, PerTestCoverageProvider, Scope};
//! use zermelo_core::{Config, Cx, Facts, FsCache, Outcome};
//!
//! let mut config = Config::default();
//! config.insert(CargoConfig::new("Cargo.toml"));
//! let cache = FsCache::new("target/zermelo/cache");
//! let mut cx = Cx::new(Facts::new(Box::new(cache)), config);
//!
//! match cx.get::<PerTestCoverageProvider>(&()).unwrap() {
//!     Outcome::Known(coverage) => {
//!         for run in &coverage.tests {
//!             let Some(covered) = run.passed_coverage() else { continue };
//!             let library = coverage.in_scope(covered, Scope::Library).count();
//!             println!("{}: {library} library regions", run.id);
//!         }
//!     }
//!     Outcome::Unknown(why) => eprintln!("no coverage: {}", why.reason),
//! }
//! ```

mod build_graph;
mod config;
mod coverage;
mod functions;
mod journal;
mod lab;
mod llvm;
mod mir;
mod mutants;
mod process;
mod run;
mod selection;
mod source;
mod test_build;
mod toolchain;
mod workspace_copy;

pub use build_graph::{
    BuildGraph, BuildGraphError, BuildGraphProvider, FileOwner, Membership, PackageInfo,
    PackageKey, PackageSource, target_dir,
};
pub use config::{CargoConfig, CoverageScope, LlvmOverrides, MissingConfig};
pub use coverage::{
    CoverageError, FileIndex, LineCol, PerTestCoverage, PerTestCoverageProvider, Region,
    RegionIndex, Scope, SourceFile, Span, TestCoverage, TestRun, TestStatus,
};
pub use functions::Replacement;
pub use llvm::{LlvmTools, LlvmToolsError, LlvmToolsProvider};
pub use mir::{
    DriverSource, InstallPolicy, LIBRARY_PATH_VAR, MirConfig, MirDriver, MirDriverProvider,
    MirError, MirFacts, MirFactsProvider, MissingMirConfig,
};
pub use mutants::{
    Mutant, MutantError, MutantOutcome, MutantResults, MutantResultsProvider, MutatedFunction,
};
pub use process::CommandError;
pub use selection::{TargetFilter, TargetSelection, TestSelection};
pub use source::{SourceHash, SourceHashError, SourceHashProvider};
pub use test_build::{
    COVERAGE_WRAPPER_VAR, InstrumentedTests, InstrumentedTestsError, InstrumentedTestsProvider,
    SkippedTarget, TestBinary, instrumented_rustc,
};
pub use toolchain::{LlvmVersion, TargetTriple, Toolchain, ToolchainError, ToolchainProvider};
