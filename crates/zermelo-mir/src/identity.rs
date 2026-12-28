use std::fmt;

use serde::{Deserialize, Serialize};

use crate::Location;

/// A Rust type, as rustc prints it.
///
/// ```
/// use zermelo_mir::TypeName;
///
/// assert_eq!(TypeName::new("demo::Entry").to_string(), "demo::Entry");
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TypeName(String);

impl TypeName {
    /// Makes a type name from its text.
    ///
    /// ```
    /// assert_eq!(zermelo_mir::TypeName::new("u8").as_str(), "u8");
    /// ```
    pub fn new(name: impl Into<String>) -> Self {
        Self(name.into())
    }

    /// Returns the name as a string.
    ///
    /// ```
    /// assert_eq!(zermelo_mir::TypeName::new("str").as_str(), "str");
    /// ```
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for TypeName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A comparison of two pointers in a test, and the places that can make an
/// object for them.
///
/// # When the types imply the assertion
///
/// The two pointers can point to different objects only if the test makes two
/// objects. Count the sites in [`Origins::Known`]:
///
/// - For [`PointerKind::Arc`] and [`PointerKind::Rc`], count the sites with
///   [`SiteKind::Allocate`] and [`SiteKind::Constant`]. A clone of the pointer
///   keeps the object.
/// - For [`PointerKind::Reference`], count the sites with
///   [`SiteKind::Construct`], [`SiteKind::CloneValue`] and
///   [`SiteKind::Constant`].
///
/// The types imply an [`ExpectedIdentity::Same`] assertion only if the count
/// is one and the site has [`Runs::AtMostOnce`]. With [`Origins::Unknown`],
/// make no claim. Also make no claim if the crate has a [`crate::Hazard`].
///
/// ```
/// use zermelo_mir::{
///     ExpectedIdentity, Location, OriginSite, Origins, PointerAssertion, PointerKind, Runs,
///     SiteKind, TypeName,
/// };
///
/// let assertion = PointerAssertion {
///     location: Location::new("src/lib.rs", 9, 5),
///     pointer: PointerKind::Arc,
///     expected: ExpectedIdentity::Same,
///     pointee: TypeName::new("Entry"),
///     origins: Origins::Known {
///         sites: vec![OriginSite {
///             kind: SiteKind::Allocate,
///             location: Location::new("src/lib.rs", 3, 5),
///             runs: Runs::AtMostOnce,
///         }],
///     },
/// };
/// assert_eq!(assertion.pointee.as_str(), "Entry");
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PointerAssertion {
    /// The position of the comparison.
    pub location: Location,
    /// The function that compares the pointers.
    pub pointer: PointerKind,
    /// The result that the test expects.
    pub expected: ExpectedIdentity,
    /// The type that the pointers point to.
    pub pointee: TypeName,
    /// The places that can make an object of this type.
    pub origins: Origins,
}

/// The function that compares two pointers.
///
/// ```
/// assert_eq!(zermelo_mir::PointerKind::Arc.to_string(), "Arc::ptr_eq");
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PointerKind {
    /// `std::ptr::eq`.
    Reference,
    /// `Arc::ptr_eq`.
    Arc,
    /// `Rc::ptr_eq`.
    Rc,
}

impl fmt::Display for PointerKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            PointerKind::Reference => "std::ptr::eq",
            PointerKind::Arc => "Arc::ptr_eq",
            PointerKind::Rc => "Rc::ptr_eq",
        })
    }
}

/// The result that a test expects from a pointer comparison.
///
/// ```
/// use zermelo_mir::ExpectedIdentity;
///
/// assert_ne!(ExpectedIdentity::Same, ExpectedIdentity::Different);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExpectedIdentity {
    /// `assert!(ptr_eq(a, b))`.
    Same,
    /// `assert!(!ptr_eq(a, b))`.
    Different,
    /// The comparison is not the full condition of an `assert!`.
    NotAsserted,
}

/// The places that can make an object of one type while a test runs.
///
/// ```
/// use zermelo_mir::{Origins, UnknownOrigins};
///
/// let unknown = Origins::Unknown { reason: UnknownOrigins::WorkLimit { functions: 10 } };
/// assert_ne!(unknown, Origins::Known { sites: Vec::new() });
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "kind")]
pub enum Origins {
    /// The driver found all functions that the test can call.
    Known {
        /// The places. No place is missing.
        sites: Vec<OriginSite>,
    },
    /// The driver cannot find all functions that the test can call.
    Unknown {
        /// Why.
        reason: UnknownOrigins,
    },
}

/// A place in the source that makes or shares an object.
///
/// ```
/// use zermelo_mir::{Location, OriginSite, Runs, SiteKind};
///
/// let site = OriginSite {
///     kind: SiteKind::Construct,
///     location: Location::new("src/lib.rs", 3, 5),
///     runs: Runs::MaybeRepeated,
/// };
/// assert_eq!(site.location.line, 3);
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OriginSite {
    /// What the place does.
    pub kind: SiteKind,
    /// The position. It is in the standard library if library code makes the
    /// object, for example with `Option::map(Arc::new)`.
    pub location: Location,
    /// How often the place can run in one run of the test.
    pub runs: Runs,
}

/// What an [`OriginSite`] does with the type `T` that the pointers point to.
///
/// ```
/// use zermelo_mir::SiteKind;
///
/// assert_eq!(SiteKind::Allocate.to_string(), "allocates a shared pointer");
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SiteKind {
    /// Makes a value of type `T`, for example with `T { .. }`.
    Construct,
    /// Calls `T::clone`.
    CloneValue,
    /// Clones an `Arc<T>` or `Rc<T>`. Both pointers point to the same object.
    CloneShared,
    /// Allocates memory for a new `Arc<T>` or `Rc<T>`.
    Allocate,
    /// Uses a constant that holds a `T`.
    Constant,
}

impl fmt::Display for SiteKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            SiteKind::Construct => "makes a value",
            SiteKind::CloneValue => "clones the value",
            SiteKind::CloneShared => "clones a shared pointer",
            SiteKind::Allocate => "allocates a shared pointer",
            SiteKind::Constant => "uses a constant",
        })
    }
}

/// How often a place can run in one run of a test.
///
/// A place can run again if it is in a loop, in a recursive function, or in a
/// function that two call paths reach. The driver does not compare the
/// conditions of the paths. Thus [`Runs::MaybeRepeated`] can be too careful,
/// but [`Runs::AtMostOnce`] is always correct.
///
/// ```
/// use zermelo_mir::Runs;
///
/// assert_ne!(Runs::AtMostOnce, Runs::MaybeRepeated);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Runs {
    /// The place runs zero times or one time.
    AtMostOnce,
    /// The place can run two or more times.
    MaybeRepeated,
}

/// Why the driver cannot find all places that make an object.
///
/// ```
/// use zermelo_mir::UnknownOrigins;
///
/// let reason = UnknownOrigins::WorkLimit { functions: 2000 };
/// assert_eq!(reason.to_string(), "the test can reach more than 2000 functions");
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "kind")]
pub enum UnknownOrigins {
    /// The code calls a method of a `dyn Trait` value.
    DynamicCall {
        /// The position of the call.
        location: Location,
    },
    /// The code calls a function pointer.
    FunctionPointer {
        /// The position of the call.
        location: Location,
    },
    /// The compiler cannot tell which function the code calls.
    UnresolvedCall {
        /// The position of the call.
        location: Location,
    },
    /// The code calls a function whose body the driver cannot read, for
    /// example a function of a dependency.
    MissingBody {
        /// The path of the function.
        function: String,
        /// The position of the call.
        location: Location,
    },
    /// The code can catch a panic, so code after a panic can run.
    CaughtPanic {
        /// The position of the call.
        location: Location,
    },
    /// The code contains inline assembly.
    InlineAssembly {
        /// The position of the assembly.
        location: Location,
    },
    /// The code runs an `async` block or function.
    AsyncCode {
        /// The position of the code.
        location: Location,
    },
    /// The code uses a static that can hold an object of the type. Other
    /// tests can put objects there.
    SharedStatic {
        /// The path of the static.
        item: String,
        /// The position of the use.
        location: Location,
    },
    /// The pointers point to an unsized type, such as `dyn Trait` or `str`.
    UnsizedPointee,
    /// The references point to a `Copy` type. The compiler can copy the value
    /// at any place.
    CopyPointee,
    /// The test can reach too many functions.
    WorkLimit {
        /// The largest number of functions that the driver reads.
        functions: usize,
    },
}

impl fmt::Display for UnknownOrigins {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DynamicCall { location } => {
                write!(f, "{location} calls a method of a `dyn` value")
            }
            Self::FunctionPointer { location } => {
                write!(f, "{location} calls a function pointer")
            }
            Self::UnresolvedCall { location } => {
                write!(f, "{location} calls a function that is not known")
            }
            Self::MissingBody { function, location } => {
                write!(
                    f,
                    "{location} calls {function}, whose body is not available"
                )
            }
            Self::CaughtPanic { location } => write!(f, "{location} can catch a panic"),
            Self::InlineAssembly { location } => {
                write!(f, "{location} contains inline assembly")
            }
            Self::AsyncCode { location } => write!(f, "{location} runs async code"),
            Self::SharedStatic { item, location } => {
                write!(f, "{location} uses the static {item}")
            }
            Self::UnsizedPointee => f.write_str("the pointers point to an unsized type"),
            Self::CopyPointee => f.write_str("the references point to a `Copy` type"),
            Self::WorkLimit { functions } => {
                write!(f, "the test can reach more than {functions} functions")
            }
        }
    }
}
