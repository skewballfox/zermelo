use std::borrow::Cow;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::FingerprintBuilder;

/// How strong the proof behind a finding is.
///
/// The values are in order from the weakest to the strongest.
///
/// ```
/// use zermelo_core::Soundness;
///
/// assert!(Soundness::Sound > Soundness::ExactRelative);
/// assert!(Soundness::ExactRelative > Soundness::Heuristic);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Soundness {
    /// The finding comes from a signal that can be wrong. Show it as
    /// information only.
    Heuristic,
    /// The finding is exact for a stated reference, such as a set of mutants.
    ExactRelative,
    /// The finding is always correct. It is safe to stop a CI job on it.
    Sound,
}

impl fmt::Display for Soundness {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Soundness::Heuristic => "heuristic",
            Soundness::ExactRelative => "exact-relative",
            Soundness::Sound => "sound",
        })
    }
}

macro_rules! name_newtype {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            /// Makes the name from a string.
            pub fn new(name: impl Into<String>) -> Self {
                Self(name.into())
            }

            /// Returns the name as a string.
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

name_newtype!(
    /// The name of a Cargo package.
    ///
    /// ```
    /// use zermelo_core::PackageName;
    ///
    /// assert_eq!(PackageName::new("serde").as_str(), "serde");
    /// ```
    PackageName
);

name_newtype!(
    /// The name of a Cargo target, for example a library or an integration test file.
    ///
    /// ```
    /// use zermelo_core::TargetName;
    ///
    /// assert_eq!(TargetName::new("parse").to_string(), "parse");
    /// ```
    TargetName
);

name_newtype!(
    /// The full path of a test function in its test binary, for example `tests::adds`.
    ///
    /// ```
    /// use zermelo_core::TestName;
    ///
    /// assert_eq!(TestName::new("tests::adds").as_str(), "tests::adds");
    /// ```
    TestName
);

name_newtype!(
    /// The path of a source file, relative to the workspace root.
    ///
    /// ```
    /// use zermelo_core::SourcePath;
    ///
    /// assert_eq!(SourcePath::new("src/lib.rs").as_str(), "src/lib.rs");
    /// ```
    SourcePath
);

name_newtype!(
    /// The name of a function in its file, with its inline modules and its
    /// type, for example `parser::Lexer::next`.
    ///
    /// ```
    /// use zermelo_core::FunctionName;
    ///
    /// assert_eq!(FunctionName::new("Lexer::next").as_str(), "Lexer::next");
    /// ```
    FunctionName
);

/// The identity of one function: the package, the file, and the name.
///
/// # Example
///
/// ```
/// use zermelo_core::{FunctionId, FunctionName, PackageName, SourcePath};
///
/// let id = FunctionId {
///     package: PackageName::new("demo"),
///     file: SourcePath::new("src/lib.rs"),
///     name: FunctionName::new("add"),
/// };
/// assert_eq!(id.to_string(), "demo src/lib.rs add");
/// ```
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct FunctionId {
    /// The package that contains the function.
    pub package: PackageName,
    /// The file that contains the function.
    pub file: SourcePath,
    /// The name of the function in the file.
    pub name: FunctionName,
}

impl fmt::Display for FunctionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {} {}", self.package, self.file, self.name)
    }
}

/// The identity of one test: the package, the target, and the test name.
///
/// # Example
///
/// ```
/// use zermelo_core::{PackageName, TargetName, TestId, TestName};
///
/// let id = TestId {
///     package: PackageName::new("demo"),
///     target: TargetName::new("demo"),
///     name: TestName::new("tests::adds"),
/// };
/// assert_eq!(id.to_string(), "demo/demo tests::adds");
/// ```
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct TestId {
    /// The package that contains the test.
    pub package: PackageName,
    /// The target that contains the test.
    pub target: TargetName,
    /// The path of the test function in the target.
    pub name: TestName,
}

impl fmt::Display for TestId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{} {}", self.package, self.target, self.name)
    }
}

/// The name of a check, in kebab case.
///
/// ```
/// use zermelo_core::CheckId;
///
/// const ID: CheckId = CheckId::new("coverage-subsumed");
/// assert_eq!(ID.as_str(), "coverage-subsumed");
/// ```
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CheckId(Cow<'static, str>);

impl CheckId {
    /// Makes a check name from a static string.
    #[must_use]
    pub const fn new(name: &'static str) -> Self {
        Self(Cow::Borrowed(name))
    }

    /// Returns the name as a string.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CheckId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The thing that a finding is about.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "kind")]
pub enum Subject {
    /// One test.
    Test {
        /// The test.
        test: TestId,
    },
    /// One function that is not a test.
    Function {
        /// The function.
        function: FunctionId,
    },
}

impl Subject {
    /// Returns the test, if the subject is a test.
    ///
    /// ```
    /// use zermelo_core::{PackageName, Subject, TargetName, TestId, TestName};
    ///
    /// let test = TestId {
    ///     package: PackageName::new("demo"),
    ///     target: TargetName::new("demo"),
    ///     name: TestName::new("tests::adds"),
    /// };
    /// assert_eq!(Subject::Test { test: test.clone() }.test(), Some(&test));
    /// ```
    #[must_use]
    pub fn test(&self) -> Option<&TestId> {
        match self {
            Subject::Test { test } => Some(test),
            Subject::Function { .. } => None,
        }
    }
}

impl fmt::Display for Subject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Subject::Test { test } => write!(f, "test {test}"),
            Subject::Function { function } => write!(f, "function {function}"),
        }
    }
}

/// A short, stable identifier of a finding, for example `Z3f09a1c2b4`.
///
/// The identifier depends only on the check and the subject. Thus it stays
/// the same from one run to the next.
///
/// # Example
///
/// ```
/// use zermelo_core::FindingId;
///
/// let id: FindingId = "Z3f09a1c2b4".parse().unwrap();
/// assert_eq!(id.to_string(), "Z3f09a1c2b4");
/// assert!("3f09a1c2b4".parse::<FindingId>().is_err());
/// ```
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct FindingId(String);

const FINDING_ID_HEX: usize = 10;

/// An error from parsing a [`FindingId`].
#[derive(Debug, thiserror::Error)]
#[error(
    "a finding id is `Z` and {FINDING_ID_HEX} lowercase hexadecimal digits, for example `Z3f09a1c2b4`"
)]
pub struct ParseFindingIdError;

impl FromStr for FindingId {
    type Err = ParseFindingIdError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let hex = text.strip_prefix('Z').ok_or(ParseFindingIdError)?;
        let valid = hex.len() == FINDING_ID_HEX
            && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        if valid {
            Ok(Self(text.to_owned()))
        } else {
            Err(ParseFindingIdError)
        }
    }
}

impl TryFrom<String> for FindingId {
    type Error = ParseFindingIdError;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl From<FindingId> for String {
    fn from(id: FindingId) -> Self {
        id.0
    }
}

impl fmt::Display for FindingId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// One result of a check.
///
/// # Example
///
/// ```
/// use zermelo_core::{CheckId, Finding, PackageName, Soundness, Subject, TargetName, TestId, TestName};
///
/// let test = TestId {
///     package: PackageName::new("demo"),
///     target: TargetName::new("demo"),
///     name: TestName::new("tests::trims"),
/// };
/// let finding = Finding::new(
///     CheckId::new("no-local-coverage"),
///     Soundness::Heuristic,
///     Subject::Test { test },
///     "the test runs no code from this workspace",
/// )
/// .with_evidence("covered regions: 0 local, 12 in dependencies");
///
/// assert!(finding.id.to_string().starts_with('Z'));
/// assert_eq!(finding.evidence.len(), 1);
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    /// The stable identifier.
    pub id: FindingId,
    /// The check that made the finding.
    pub check: CheckId,
    /// How strong the proof is.
    pub soundness: Soundness,
    /// The thing that the finding is about.
    pub subject: Subject,
    /// One sentence that tells the result.
    pub message: String,
    /// The data that supports the result.
    pub evidence: Vec<String>,
    /// An action that the user can do.
    pub suggestion: Option<String>,
}

impl Finding {
    /// Makes a finding. The identifier comes from the check and the subject.
    ///
    /// # Panics
    ///
    /// Does not panic. A subject always serializes.
    pub fn new(
        check: CheckId,
        soundness: Soundness,
        subject: Subject,
        message: impl Into<String>,
    ) -> Self {
        let mut builder = FingerprintBuilder::new("finding");
        builder.str(check.as_str());
        builder
            .serde(&subject)
            .expect("a subject always serializes");
        let hex = builder.finish().to_hex();
        let id = FindingId(format!("Z{}", &hex[..FINDING_ID_HEX]));
        Self {
            id,
            check,
            soundness,
            subject,
            message: message.into(),
            evidence: Vec::new(),
            suggestion: None,
        }
    }

    /// Adds one line of evidence.
    #[must_use]
    pub fn with_evidence(mut self, line: impl Into<String>) -> Self {
        self.evidence.push(line.into());
        self
    }

    /// Sets the suggestion.
    #[must_use]
    pub fn with_suggestion(mut self, suggestion: impl Into<String>) -> Self {
        self.suggestion = Some(suggestion.into());
        self
    }
}
