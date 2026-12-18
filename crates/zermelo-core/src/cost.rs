use std::fmt;

use serde::{Deserialize, Serialize};

/// An approximate cost class for a step.
///
/// The classes are in order from the lowest cost to the highest cost.
///
/// ```
/// use zermelo_core::CostTier;
///
/// assert!(CostTier::Trivial < CostTier::Expensive);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CostTier {
    /// The result is in the cache, or the step takes almost no time.
    Trivial,
    /// The step takes some seconds.
    Cheap,
    /// The step takes about as long as one run of the test suite.
    Moderate,
    /// The step takes many runs of the test suite, or more.
    Expensive,
}

impl fmt::Display for CostTier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            CostTier::Trivial => "trivial",
            CostTier::Cheap => "cheap",
            CostTier::Moderate => "moderate",
            CostTier::Expensive => "expensive",
        })
    }
}

/// An estimate of the cost of a step, with an optional note.
///
/// # Example
///
/// ```
/// use zermelo_core::{Cost, CostTier};
///
/// let cost = Cost::moderate().with_note("runs each test in its own process");
/// assert_eq!(cost.tier, CostTier::Moderate);
/// assert_eq!(cost.to_string(), "moderate (runs each test in its own process)");
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cost {
    /// The cost class.
    pub tier: CostTier,
    /// A short note that tells why the step has this cost.
    pub note: Option<String>,
}

impl Cost {
    /// Makes a cost of class [`CostTier::Trivial`].
    #[must_use]
    pub fn trivial() -> Self {
        Self {
            tier: CostTier::Trivial,
            note: None,
        }
    }

    /// Makes a cost of class [`CostTier::Cheap`].
    #[must_use]
    pub fn cheap() -> Self {
        Self {
            tier: CostTier::Cheap,
            note: None,
        }
    }

    /// Makes a cost of class [`CostTier::Moderate`].
    #[must_use]
    pub fn moderate() -> Self {
        Self {
            tier: CostTier::Moderate,
            note: None,
        }
    }

    /// Makes a cost of class [`CostTier::Expensive`].
    #[must_use]
    pub fn expensive() -> Self {
        Self {
            tier: CostTier::Expensive,
            note: None,
        }
    }

    /// Adds a note to the cost.
    #[must_use]
    pub fn with_note(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into());
        self
    }
}

impl fmt::Display for Cost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.note {
            Some(note) => write!(f, "{} ({note})", self.tier),
            None => write!(f, "{}", self.tier),
        }
    }
}
