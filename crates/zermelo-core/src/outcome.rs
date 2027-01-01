use serde::{Deserialize, Serialize};

/// The result of a step that can fail for a known reason.
///
/// A step returns `Known` when it has a result. It returns `Unknown` when it
/// cannot get a result, for example because a tool is not installed.
/// `Unknown` is not an error. It tells the caller to make no claim.
///
/// # Example
///
/// ```
/// use zermelo_core::{Outcome, Unknown};
///
/// let value: Outcome<u32> = Outcome::Known(3);
/// assert_eq!(value.map(|n| n + 1).known(), Some(4));
///
/// let missing: Outcome<u32> = Outcome::Unknown(Unknown::new("no data"));
/// assert_eq!(missing.known(), None);
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome<T> {
    /// The step has a result.
    Known(T),
    /// The step has no result. The value tells why.
    Unknown(Unknown),
}

impl<T> Outcome<T> {
    /// Changes the known value with the function `f`. An unknown value stays
    /// the same.
    ///
    /// ```
    /// use zermelo_core::Outcome;
    ///
    /// assert_eq!(Outcome::Known(2).map(|n| n * 10).known(), Some(20));
    /// ```
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> Outcome<U> {
        match self {
            Outcome::Known(value) => Outcome::Known(f(value)),
            Outcome::Unknown(unknown) => Outcome::Unknown(unknown),
        }
    }

    /// Returns the known value, or `None`.
    ///
    /// ```
    /// use zermelo_core::Outcome;
    ///
    /// assert_eq!(Outcome::Known("a").known(), Some("a"));
    /// ```
    pub fn known(self) -> Option<T> {
        match self {
            Outcome::Known(value) => Some(value),
            Outcome::Unknown(_) => None,
        }
    }

    /// Returns `true` if the outcome has a value.
    ///
    /// ```
    /// use zermelo_core::Outcome;
    ///
    /// assert!(Outcome::Known(1).is_known());
    /// ```
    pub fn is_known(&self) -> bool {
        matches!(self, Outcome::Known(_))
    }
}

/// Tells if a step without a result failed.
///
/// ```
/// use zermelo_core::{Unknown, UnknownCause};
///
/// assert_eq!(Unknown::new("not installed").cause, UnknownCause::NotAvailable);
/// assert_eq!(Unknown::failure("the build failed").cause, UnknownCause::Failure);
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UnknownCause {
    /// The step cannot run here, or it cannot make a claim. An example is a
    /// tool that is not installed.
    #[default]
    NotAvailable,
    /// The step started and failed. An example is a build with errors.
    Failure,
}

/// The reason that a step has no result, and an optional instruction to
/// correct the cause.
///
/// # Example
///
/// ```
/// use zermelo_core::Unknown;
///
/// let unknown = Unknown::new("llvm-cov is not installed")
///     .with_hint("Run `rustup component add llvm-tools-preview`.");
/// assert_eq!(unknown.reason, "llvm-cov is not installed");
/// assert!(unknown.hint.is_some());
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unknown {
    /// The reason that the step has no result.
    pub reason: String,
    /// Tells if the step failed.
    #[serde(default)]
    pub cause: UnknownCause,
    /// An instruction to correct the cause, if one is available.
    pub hint: Option<String>,
}

impl Unknown {
    /// Makes an `Unknown` with a reason and no hint.
    #[must_use]
    pub fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            cause: UnknownCause::NotAvailable,
            hint: None,
        }
    }

    /// Makes an `Unknown` for a step that started and failed.
    ///
    /// ```
    /// use zermelo_core::Unknown;
    ///
    /// assert_eq!(Unknown::failure("the build failed").reason, "the build failed");
    /// ```
    #[must_use]
    pub fn failure(reason: impl Into<String>) -> Self {
        Self {
            cause: UnknownCause::Failure,
            ..Self::new(reason)
        }
    }

    /// Adds a hint to the `Unknown`.
    #[must_use]
    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }
}
