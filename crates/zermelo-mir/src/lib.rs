//! The data format between the zermelo MIR driver and zermelo.
//!
//! # Overview
//!
//! The driver is a rustc driver that runs as `RUSTC_WORKSPACE_WRAPPER`. It
//! compiles each workspace crate with a pinned nightly toolchain. For each
//! crate, it writes one [`CrateFacts`] value as a JSON file into the
//! directory in the environment variable [`env::OUT_DIR`].
//!
//! Both sides use this crate. Thus the driver and zermelo always agree on the
//! format.
//!
//! # Example
//!
//! ```
//! use zermelo_core::{PackageName, TestName};
//! use zermelo_mir::{BodyHash, CrateFacts, CrateName, Location, TestFacts, Vacuity, Verdict};
//!
//! let facts = CrateFacts {
//!     schema: zermelo_mir::SCHEMA,
//!     driver_version: "0.1.0".to_owned(),
//!     rustc_version: "rustc 1.102.0-nightly".to_owned(),
//!     package: PackageName::new("demo"),
//!     crate_name: CrateName::new("demo"),
//!     test_harness: true,
//!     hazards: Vec::new(),
//!     tests: vec![TestFacts {
//!         name: TestName::new("tests::trims"),
//!         location: Location::new("src/lib.rs", 40, 5),
//!         verdict: Verdict::NoWorkspaceMentions,
//!         vacuity: Vacuity::NotProven,
//!         body: BodyHash::new("5d41402abc4b2a76"),
//!         pointer_assertions: Vec::new(),
//!     }],
//! };
//! assert!(facts.tests[0].verdict.is_no_workspace_mentions());
//! ```

mod identity;

use std::fmt;

use serde::{Deserialize, Serialize};
use zermelo_core::{PackageName, TestName};

pub use identity::{
    ExpectedIdentity, OriginSite, Origins, PointerAssertion, PointerKind, Runs, SiteKind, TypeName,
    UnknownOrigins,
};

/// The version of the format. Increase it when you change a type in this
/// crate, or how zermelo and the driver use the environment variables and
/// the facts files.
pub const SCHEMA: u32 = 7;

/// The argument that makes the driver print [`SCHEMA`] and stop. zermelo uses
/// it to find a driver that is too old.
pub const SCHEMA_ARG: &str = "--zermelo-schema";

/// The nightly toolchain that the driver is built with. It must agree with
/// `crates/zermelo-driver/rust-toolchain.toml`.
pub const TOOLCHAIN: &str = "nightly-2026-12-16";

/// The rustup components that the driver needs.
pub const TOOLCHAIN_COMPONENTS: &[&str] = &["rustc-dev", "llvm-tools", "rust-src"];

/// The environment variables between zermelo and the driver.
pub mod env {
    /// The directory for the [`super::CrateFacts`] files. The name of a file
    /// is [`super::facts_file_name`].
    pub const OUT_DIR: &str = "ZERMELO_MIR_OUT";
    /// The path of rustc. zermelo gives the driver as `RUSTC` to Cargo, and
    /// the driver runs this program.
    pub const RUSTC: &str = "ZERMELO_RUSTC";
    /// The crate names of all workspace members, separated by commas.
    pub const WORKSPACE_CRATES: &str = "ZERMELO_WORKSPACE_CRATES";
}

/// Returns the name of the facts file of a crate.
///
/// `extra_filename` is the value of the rustc option `-C extra-filename`.
/// Cargo gives a different value to each crate that it compiles, and uses it
/// in the names of the compiled files.
///
/// ```
/// use zermelo_mir::{CrateName, facts_file_name};
///
/// assert_eq!(facts_file_name(&CrateName::new("demo"), "-5d41402a"), "demo-5d41402a.json");
/// ```
#[must_use]
pub fn facts_file_name(crate_name: &CrateName, extra_filename: &str) -> String {
    format!("{crate_name}{extra_filename}.json")
}

/// The name of a crate as rustc knows it. It uses `_` where the Cargo
/// target name uses `-`.
///
/// ```
/// use zermelo_mir::CrateName;
///
/// assert_eq!(CrateName::from_target("my-tests").as_str(), "my_tests");
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CrateName(String);

impl CrateName {
    /// Makes a crate name from a string.
    pub fn new(name: impl Into<String>) -> Self {
        Self(name.into())
    }

    /// Makes the crate name of a Cargo target.
    #[must_use]
    pub fn from_target(target: &str) -> Self {
        Self(target.replace('-', "_"))
    }

    /// Returns the name as a string.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CrateName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A position in a source file. The line and the column start at 1.
///
/// ```
/// use zermelo_mir::Location;
///
/// assert_eq!(Location::new("src/lib.rs", 3, 9).to_string(), "src/lib.rs:3:9");
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Location {
    /// The file, as rustc names it.
    pub file: String,
    /// The line.
    pub line: u32,
    /// The column.
    pub col: u32,
}

impl Location {
    /// Makes a location.
    pub fn new(file: impl Into<String>, line: u32, col: u32) -> Self {
        Self {
            file: file.into(),
            line,
            col,
        }
    }
}

impl fmt::Display for Location {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}:{}", self.file, self.line, self.col)
    }
}

/// The kind of item that lets workspace code run without a call from a
/// test.
///
/// ```
/// use zermelo_mir::HazardKind;
///
/// assert_eq!(HazardKind::GlobalAllocator.to_string(), "#[global_allocator]");
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HazardKind {
    /// An item with a fixed symbol name, for example from `#[no_mangle]` or
    /// `#[export_name]`. Other code can call it by that name.
    ExportedSymbol,
    /// A `#[link_section]` item. Startup code or a linker-built list can use it.
    LinkSection,
    /// A `#[used]` static. Startup code or a linker-built list can use it.
    Used,
    /// The crate sets the global allocator. Every allocation runs its code.
    GlobalAllocator,
}

impl fmt::Display for HazardKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            HazardKind::ExportedSymbol => "#[no_mangle] or #[export_name]",
            HazardKind::LinkSection => "#[link_section]",
            HazardKind::Used => "#[used]",
            HazardKind::GlobalAllocator => "#[global_allocator]",
        })
    }
}

/// An item that lets workspace code run without a call from a test.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hazard {
    /// The path of the item.
    pub item: String,
    /// The kind of hazard.
    pub kind: HazardKind,
    /// The position of the item.
    pub location: Location,
}

/// The result of the mention analysis for one test.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "kind")]
pub enum Verdict {
    /// The test body and its closures mention no item, type or macro from
    /// the workspace.
    NoWorkspaceMentions,
    /// The test mentions workspace code. The fields give the first mention.
    MentionsWorkspace {
        /// What the test mentions, for example `fn sample::add`.
        what: String,
        /// Where the test mentions it.
        location: Location,
    },
    /// The driver cannot decide.
    Unknown {
        /// Why the driver cannot decide.
        reason: String,
    },
}

impl Verdict {
    /// Returns `true` for [`Verdict::NoWorkspaceMentions`].
    ///
    /// ```
    /// use zermelo_mir::Verdict;
    ///
    /// assert!(!Verdict::Unknown { reason: "include!".to_owned() }.is_no_workspace_mentions());
    /// ```
    #[must_use]
    pub fn is_no_workspace_mentions(&self) -> bool {
        matches!(self, Verdict::NoWorkspaceMentions)
    }
}

/// Why a test cannot fail.
///
/// ```
/// use zermelo_mir::VacuousReason;
///
/// assert_eq!(VacuousReason::EmptyBody.to_string(), "the test body is empty");
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VacuousReason {
    /// The body has no statements.
    EmptyBody,
    /// The body has one or more assertions, and each assertion is always
    /// true. An example is `assert!(true)`. The body can also have bindings
    /// that run no code.
    TrivialAssertions,
}

impl fmt::Display for VacuousReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            VacuousReason::EmptyBody => "the test body is empty",
            VacuousReason::TrivialAssertions => "each assertion in the test is always true",
        })
    }
}

/// Tells if a test is vacuous. A vacuous test cannot fail, and it checks
/// nothing.
///
/// ```
/// use zermelo_mir::{Vacuity, VacuousReason};
///
/// let vacuity = Vacuity::Vacuous { reason: VacuousReason::EmptyBody };
/// assert_ne!(vacuity, Vacuity::NotProven);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "kind")]
pub enum Vacuity {
    /// The driver proved that the test is vacuous.
    Vacuous {
        /// Why the test cannot fail.
        reason: VacuousReason,
    },
    /// The driver has no proof. The test can be useful.
    NotProven,
}

/// A hash of what a test does.
///
/// The hash contains the resolved, macro-expanded code of the test and its
/// closures. It also contains the attributes `#[ignore]` and
/// `#[should_panic]`. It does not contain local variable names or source
/// positions.
///
/// Compare hashes only if they come from the same run of the driver.
///
/// ```
/// use zermelo_mir::BodyHash;
///
/// assert_eq!(BodyHash::new("5d41402a").as_str(), "5d41402a");
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct BodyHash(String);

impl BodyHash {
    /// Makes a body hash from its text.
    pub fn new(hash: impl Into<String>) -> Self {
        Self(hash.into())
    }

    /// Returns the hash as a string.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The analysis of one test function.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestFacts {
    /// The test name, as the test harness reports it.
    pub name: TestName,
    /// The position of the test function.
    pub location: Location,
    /// The result of the mention analysis.
    pub verdict: Verdict,
    /// Tells if the test is vacuous.
    pub vacuity: Vacuity,
    /// The hash of the test body.
    pub body: BodyHash,
    /// The pointer comparisons in the test, in the order of the source.
    pub pointer_assertions: Vec<PointerAssertion>,
}

/// The facts of one compiled crate.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrateFacts {
    /// The format version, [`SCHEMA`].
    pub schema: u32,
    /// The version of the driver.
    pub driver_version: String,
    /// The version of the compiler in the driver.
    pub rustc_version: String,
    /// The package of the crate.
    pub package: PackageName,
    /// The crate name.
    pub crate_name: CrateName,
    /// `true` if rustc built the crate with `--test`.
    pub test_harness: bool,
    /// Items in this crate that let its code run without a call.
    pub hazards: Vec<Hazard>,
    /// The tests in this crate. The list is empty if `test_harness` is `false`.
    pub tests: Vec<TestFacts>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_toolchain_agrees_with_driver_toolchain_file() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../zermelo-driver/rust-toolchain.toml"
        );
        let file = std::fs::read_to_string(path).unwrap();
        assert!(
            file.contains(&format!("channel = \"{TOOLCHAIN}\"")),
            "{path} must pin {TOOLCHAIN}"
        );
        for component in TOOLCHAIN_COMPONENTS {
            assert!(
                file.contains(&format!("\"{component}\"")),
                "{path} must list {component}"
            );
        }
    }

    #[test]
    fn verdict_uses_kebab_case_tags() {
        let json = serde_json::to_string(&Verdict::NoWorkspaceMentions).unwrap();
        assert_eq!(json, r#"{"kind":"no-workspace-mentions"}"#);
    }
}
