use serde::{Deserialize, Serialize, Serializer};

use crate::{FunctionId, RegionCounts, SourcePath};

/// The number of mutants that the tests detected, and that they did not.
///
/// Count only mutants that compile.
///
/// ```
/// use zermelo_core::MutationScore;
///
/// let score = MutationScore { killed: 1, survived: 3 };
/// assert_eq!(score.percent(), Some(25.0));
/// assert_eq!(MutationScore::default().percent(), None);
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MutationScore {
    /// Mutants that at least one test detected.
    pub killed: u32,
    /// Mutants that no test detected.
    pub survived: u32,
}

impl MutationScore {
    /// Returns the detected part as a percentage, or `None` if there are no
    /// mutants.
    ///
    /// ```
    /// use zermelo_core::MutationScore;
    ///
    /// assert_eq!(MutationScore { killed: 2, survived: 0 }.percent(), Some(100.0));
    /// ```
    #[must_use]
    pub fn percent(&self) -> Option<f64> {
        RegionCounts {
            total: self.killed + self.survived,
            covered: self.killed,
        }
        .percent()
    }
}

/// There are no regions or no mutants, so there is no gap.
///
/// ```
/// assert_eq!(zermelo_core::EmptyGap.to_string(), "no coverage regions or no mutants");
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("no coverage regions or no mutants")]
pub struct EmptyGap;

/// The difference between the code that tests run and the code that they
/// check, for one file or one function.
///
/// The gap is the coverage percentage minus the mutation score percentage. A
/// large gap shows code that tests run but do not check. The JSON form also
/// contains the percentages and the gap.
///
/// # References
///
/// Jain, Kalburgi, Le Goues and Groce introduced the oracle gap in
/// "[Mind the Gap](https://arxiv.org/abs/2309.02395)".
///
/// ```
/// use zermelo_core::{MutationScore, OracleGap, RegionCounts, SourcePath};
///
/// let gap = OracleGap::new(
///     SourcePath::new("src/lib.rs"),
///     RegionCounts { total: 10, covered: 9 },
///     MutationScore { killed: 1, survived: 1 },
/// )
/// .unwrap();
/// assert_eq!(gap.points(), 40.0);
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(try_from = "Counts<T>")]
pub struct OracleGap<T> {
    subject: T,
    coverage: RegionCounts,
    score: MutationScore,
    coverage_percent: f64,
    score_percent: f64,
}

#[derive(Deserialize)]
struct Counts<T> {
    subject: T,
    coverage: RegionCounts,
    score: MutationScore,
}

impl<T> TryFrom<Counts<T>> for OracleGap<T> {
    type Error = EmptyGap;

    fn try_from(counts: Counts<T>) -> Result<Self, EmptyGap> {
        Self::new(counts.subject, counts.coverage, counts.score)
    }
}

impl<T> OracleGap<T> {
    /// Makes the gap of `subject`.
    ///
    /// # Errors
    ///
    /// Returns [`EmptyGap`] if there are no regions or no mutants.
    ///
    /// ```
    /// use zermelo_core::{EmptyGap, MutationScore, OracleGap, RegionCounts};
    ///
    /// let regions = RegionCounts { total: 1, covered: 1 };
    /// assert_eq!(OracleGap::new("f", regions, MutationScore::default()), Err(EmptyGap));
    /// ```
    pub fn new(subject: T, coverage: RegionCounts, score: MutationScore) -> Result<Self, EmptyGap> {
        let coverage_percent = coverage.percent().ok_or(EmptyGap)?;
        let score_percent = score.percent().ok_or(EmptyGap)?;
        Ok(Self {
            subject,
            coverage,
            score,
            coverage_percent,
            score_percent,
        })
    }

    /// Returns the file or the function.
    ///
    /// ```
    /// use zermelo_core::{MutationScore, OracleGap, RegionCounts};
    ///
    /// let regions = RegionCounts { total: 1, covered: 1 };
    /// let gap = OracleGap::new("f", regions, MutationScore { killed: 1, survived: 0 }).unwrap();
    /// assert_eq!(*gap.subject(), "f");
    /// ```
    pub fn subject(&self) -> &T {
        &self.subject
    }

    /// Returns the coverage percentage.
    ///
    /// ```
    /// use zermelo_core::{MutationScore, OracleGap, RegionCounts};
    ///
    /// let regions = RegionCounts { total: 2, covered: 1 };
    /// let gap = OracleGap::new("f", regions, MutationScore { killed: 1, survived: 0 }).unwrap();
    /// assert_eq!(gap.coverage_percent(), 50.0);
    /// ```
    #[must_use]
    pub fn coverage_percent(&self) -> f64 {
        self.coverage_percent
    }

    /// Returns the mutation score percentage.
    ///
    /// ```
    /// use zermelo_core::{MutationScore, OracleGap, RegionCounts};
    ///
    /// let regions = RegionCounts { total: 2, covered: 1 };
    /// let gap = OracleGap::new("f", regions, MutationScore { killed: 1, survived: 0 }).unwrap();
    /// assert_eq!(gap.score_percent(), 100.0);
    /// ```
    #[must_use]
    pub fn score_percent(&self) -> f64 {
        self.score_percent
    }

    /// Returns the number of mutants behind the score.
    ///
    /// ```
    /// use zermelo_core::{MutationScore, OracleGap, RegionCounts};
    ///
    /// let regions = RegionCounts { total: 2, covered: 1 };
    /// let score = MutationScore { killed: 1, survived: 0 };
    /// assert_eq!(OracleGap::new("f", regions, score).unwrap().score(), score);
    /// ```
    #[must_use]
    pub fn score(&self) -> MutationScore {
        self.score
    }

    /// Returns the gap in percentage points, from -100 to 100. The gap is
    /// negative if the tests check more than the coverage suggests.
    ///
    /// ```
    /// use zermelo_core::{MutationScore, OracleGap, RegionCounts};
    ///
    /// let regions = RegionCounts { total: 2, covered: 1 };
    /// let gap = OracleGap::new("f", regions, MutationScore { killed: 1, survived: 0 }).unwrap();
    /// assert_eq!(gap.points(), -50.0);
    /// ```
    #[must_use]
    pub fn points(&self) -> f64 {
        self.coverage_percent - self.score_percent
    }
}

impl<T: Serialize> Serialize for OracleGap<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Row<'a, T> {
            subject: &'a T,
            gap: f64,
            coverage_percent: f64,
            score_percent: f64,
            coverage: RegionCounts,
            score: MutationScore,
        }
        Row {
            subject: &self.subject,
            gap: self.points(),
            coverage_percent: self.coverage_percent,
            score_percent: self.score_percent,
            coverage: self.coverage,
            score: self.score,
        }
        .serialize(serializer)
    }
}

/// The oracle gap of each file and each function, largest gap first.
///
/// Files and functions without a mutant that compiles are not in the lists.
///
/// ```
/// use zermelo_core::OracleGaps;
///
/// let gaps = OracleGaps::new(Vec::new(), Vec::new());
/// assert!(gaps.files().is_empty());
/// ```
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OracleGaps {
    files: Vec<OracleGap<SourcePath>>,
    functions: Vec<OracleGap<FunctionId>>,
}

impl OracleGaps {
    /// Sorts the gaps. Equal gaps are in the order of their names.
    ///
    /// ```
    /// use zermelo_core::{MutationScore, OracleGap, OracleGaps, RegionCounts, SourcePath};
    ///
    /// let regions = RegionCounts { total: 1, covered: 1 };
    /// let file = |path, killed, survived| {
    ///     OracleGap::new(SourcePath::new(path), regions, MutationScore { killed, survived }).unwrap()
    /// };
    /// let gaps = OracleGaps::new(vec![file("a.rs", 1, 0), file("b.rs", 0, 1)], Vec::new());
    /// assert_eq!(gaps.files()[0].subject().as_str(), "b.rs");
    /// ```
    #[must_use]
    pub fn new(
        mut files: Vec<OracleGap<SourcePath>>,
        mut functions: Vec<OracleGap<FunctionId>>,
    ) -> Self {
        sort(&mut files);
        sort(&mut functions);
        Self { files, functions }
    }

    /// Returns the files, largest gap first.
    ///
    /// ```
    /// use zermelo_core::OracleGaps;
    ///
    /// assert!(OracleGaps::new(Vec::new(), Vec::new()).files().is_empty());
    /// ```
    #[must_use]
    pub fn files(&self) -> &[OracleGap<SourcePath>] {
        &self.files
    }

    /// Returns the functions, largest gap first.
    ///
    /// ```
    /// use zermelo_core::OracleGaps;
    ///
    /// assert!(OracleGaps::new(Vec::new(), Vec::new()).functions().is_empty());
    /// ```
    #[must_use]
    pub fn functions(&self) -> &[OracleGap<FunctionId>] {
        &self.functions
    }
}

fn sort<T: Ord>(gaps: &mut [OracleGap<T>]) {
    gaps.sort_by(|a, b| {
        b.points()
            .total_cmp(&a.points())
            .then_with(|| a.subject.cmp(&b.subject))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_has_the_gap_and_can_be_read_again() {
        let gap = OracleGap::new(
            SourcePath::new("src/lib.rs"),
            RegionCounts {
                total: 4,
                covered: 3,
            },
            MutationScore {
                killed: 1,
                survived: 3,
            },
        )
        .unwrap();
        let json = serde_json::to_value(&gap).unwrap();
        assert_eq!(json["gap"], 50.0);
        let read: OracleGap<SourcePath> = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(read, gap);

        let mut empty = json;
        empty["score"] = serde_json::json!({ "killed": 0, "survived": 0 });
        assert!(serde_json::from_value::<OracleGap<SourcePath>>(empty).is_err());
    }
}
