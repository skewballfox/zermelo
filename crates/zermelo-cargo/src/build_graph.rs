use std::fmt;

use camino::{Utf8Path, Utf8PathBuf};
use cargo_metadata::semver::Version;
use cargo_metadata::{CrateType, MetadataCommand, Package};
use serde::{Deserialize, Serialize};
use zermelo_core::{
    Config, Cost, Fact, Facts, Fingerprint, Outcome, PackageName, Provider, TargetName,
};

use crate::{CargoConfig, MissingConfig};

/// The Cargo identifier of a package, for example
/// `registry+https://github.com/rust-lang/crates.io-index#serde@1.0.229`.
///
/// ```
/// use zermelo_cargo::PackageKey;
///
/// let key = PackageKey::new("path+file:///work/demo#0.1.0");
/// assert_eq!(key.as_str(), "path+file:///work/demo#0.1.0");
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PackageKey(String);

impl PackageKey {
    /// Makes a package key from a string.
    pub fn new(key: impl Into<String>) -> Self {
        Self(key.into())
    }

    /// Returns the key as a string.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for PackageKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Where a package comes from.
///
/// ```
/// use zermelo_cargo::PackageSource;
///
/// assert_eq!(PackageSource::parse(None), PackageSource::Path);
/// assert!(matches!(
///     PackageSource::parse(Some("registry+https://github.com/rust-lang/crates.io-index")),
///     PackageSource::Registry { .. }
/// ));
/// assert!(matches!(PackageSource::parse(Some("git+https://example.com/a.git#abc")), PackageSource::Git { .. }));
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "kind")]
pub enum PackageSource {
    /// A local directory.
    Path,
    /// A package registry, such as crates.io.
    Registry {
        /// The registry index.
        index: String,
    },
    /// A git repository.
    Git {
        /// The repository URL with the revision.
        url: String,
    },
    /// A source that zermelo does not know.
    Other {
        /// The source as Cargo writes it.
        repr: String,
    },
}

impl PackageSource {
    /// Reads the source field of `cargo metadata`. `None` means a local path.
    #[must_use]
    pub fn parse(repr: Option<&str>) -> Self {
        let Some(repr) = repr else {
            return PackageSource::Path;
        };
        if let Some(index) = repr
            .strip_prefix("registry+")
            .or_else(|| repr.strip_prefix("sparse+"))
        {
            PackageSource::Registry {
                index: index.to_owned(),
            }
        } else if let Some(url) = repr.strip_prefix("git+") {
            PackageSource::Git {
                url: url.to_owned(),
            }
        } else {
            PackageSource::Other {
                repr: repr.to_owned(),
            }
        }
    }
}

/// Tells if a package is a member of the workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Membership {
    /// The package is a workspace member.
    Workspace,
    /// The package is a dependency.
    Dependency,
}

/// One package in the build graph.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PackageInfo {
    /// The Cargo identifier.
    pub key: PackageKey,
    /// The package name.
    pub name: PackageName,
    /// The package version.
    pub version: Version,
    /// The directory that contains the `Cargo.toml` of the package.
    pub manifest_dir: Utf8PathBuf,
    /// Tells if the package is a workspace member.
    pub membership: Membership,
    /// Where the package comes from.
    pub source: PackageSource,
    /// The names of the Cargo targets of the package.
    pub targets: Vec<TargetName>,
    /// The name of the library target, if the package has a library.
    pub library: Option<TargetName>,
}

/// The package that owns a source file.
///
/// ```
/// use zermelo_cargo::FileOwner;
/// use zermelo_core::PackageName;
///
/// let owner = FileOwner::Workspace(PackageName::new("demo"));
/// assert!(owner.is_workspace());
/// assert!(!FileOwner::Std.is_workspace());
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "kind", content = "package")]
pub enum FileOwner {
    /// A workspace member owns the file.
    Workspace(PackageName),
    /// A dependency owns the file.
    Dependency(PackageName),
    /// The file is part of the Rust standard library.
    Std,
    /// No known package owns the file.
    Unknown,
}

impl FileOwner {
    /// Returns `true` if a workspace member owns the file.
    #[must_use]
    pub fn is_workspace(&self) -> bool {
        matches!(self, FileOwner::Workspace(_))
    }
}

/// The packages of a workspace and of its dependencies.
///
/// # Example
///
/// ```
/// use camino::Utf8Path;
/// use zermelo_cargo::{BuildGraph, FileOwner, Membership, PackageInfo, PackageKey, PackageSource};
/// use zermelo_core::PackageName;
///
/// let package = |name: &str, dir: &str, membership| PackageInfo {
///     key: PackageKey::new(name),
///     name: PackageName::new(name),
///     version: "1.0.0".parse().unwrap(),
///     manifest_dir: dir.into(),
///     membership,
///     source: PackageSource::Path,
///     targets: Vec::new(),
///     library: None,
/// };
/// let graph = BuildGraph {
///     workspace_root: "/work".into(),
///     target_dir: "/work/target".into(),
///     packages: vec![
///         package("app", "/work", Membership::Workspace),
///         package("inner", "/work/crates/inner", Membership::Workspace),
///         package("dep", "/home/u/.cargo/registry/src/dep-1.0.0", Membership::Dependency),
///     ],
/// };
///
/// let owner = |path: &str| graph.owner(Utf8Path::new(path));
/// assert_eq!(owner("/work/crates/inner/src/lib.rs"), FileOwner::Workspace(PackageName::new("inner")));
/// assert_eq!(owner("/work/src/main.rs"), FileOwner::Workspace(PackageName::new("app")));
/// assert_eq!(owner("/home/u/.cargo/registry/src/dep-1.0.0/src/lib.rs"), FileOwner::Dependency(PackageName::new("dep")));
/// assert_eq!(owner("/rustc/abc123/library/core/src/option.rs"), FileOwner::Std);
/// assert_eq!(owner("/tmp/other.rs"), FileOwner::Unknown);
/// ```
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BuildGraph {
    /// The workspace root directory.
    pub workspace_root: Utf8PathBuf,
    /// The target directory of the workspace.
    pub target_dir: Utf8PathBuf,
    /// All packages.
    pub packages: Vec<PackageInfo>,
}

impl Fact for BuildGraph {
    const KIND: &'static str = "build-graph";
}

impl BuildGraph {
    /// Returns the package that owns the file `path`. If the directories of
    /// two packages contain the file, the deeper directory wins.
    #[must_use]
    pub fn owner(&self, path: &Utf8Path) -> FileOwner {
        if is_std_path(path) {
            return FileOwner::Std;
        }
        let best = self
            .packages
            .iter()
            .filter(|package| path.starts_with(&package.manifest_dir))
            .max_by_key(|package| package.manifest_dir.components().count());
        match best {
            Some(package) if package.membership == Membership::Workspace => {
                FileOwner::Workspace(package.name.clone())
            }
            Some(package) => FileOwner::Dependency(package.name.clone()),
            None => FileOwner::Unknown,
        }
    }

    /// Returns the workspace members.
    pub fn members(&self) -> impl Iterator<Item = &PackageInfo> {
        self.packages
            .iter()
            .filter(|package| package.membership == Membership::Workspace)
    }

    /// Returns the package with the key `key`, if it exists.
    #[must_use]
    pub fn package(&self, key: &PackageKey) -> Option<&PackageInfo> {
        self.packages.iter().find(|package| &package.key == key)
    }
}

fn is_std_path(path: &Utf8Path) -> bool {
    path.starts_with("/rustc/") || path.as_str().contains("/lib/rustlib/src/rust/")
}

/// An error from [`BuildGraphProvider`].
#[derive(Debug, thiserror::Error)]
pub enum BuildGraphError {
    /// The configuration is missing.
    #[error(transparent)]
    Config(#[from] MissingConfig),
    /// `cargo metadata` failed.
    #[error("cannot read the workspace metadata")]
    Metadata(#[from] cargo_metadata::Error),
}

/// Gets the [`BuildGraph`] from `cargo metadata`.
///
/// The provider does not keep the graph in the cache store. `cargo metadata`
/// is fast, and the graph must agree with the current lock file.
///
/// ```no_run
/// use zermelo_cargo::{BuildGraphProvider, CargoConfig};
/// use zermelo_core::{Config, Cx, Facts, MemoryCache};
///
/// let mut config = Config::default();
/// config.insert(CargoConfig::new("Cargo.toml"));
/// let mut cx = Cx::new(Facts::new(Box::new(MemoryCache::default())), config);
/// let graph = cx.get::<BuildGraphProvider>(&()).unwrap().known().unwrap();
/// for member in graph.members() {
///     println!("{}", member.name);
/// }
/// ```
#[derive(Default)]
pub struct BuildGraphProvider;

impl Provider for BuildGraphProvider {
    type Key = ();
    type Output = BuildGraph;
    type Error = BuildGraphError;
    const NAME: &'static str = "build-graph";
    const PERSIST: bool = false;

    fn fingerprint(
        &self,
        _: &mut Facts,
        config: &Config,
        (): &(),
    ) -> Result<Fingerprint, Self::Error> {
        let cargo = config.get::<CargoConfig>().ok_or(MissingConfig)?;
        Ok(Fingerprint::of_str(cargo.manifest_path.as_str()))
    }

    fn estimate(&self, _: &Config, (): &()) -> Cost {
        Cost::cheap()
    }

    fn compute(
        &self,
        _: &mut Facts,
        config: &Config,
        (): &(),
    ) -> Result<Outcome<BuildGraph>, Self::Error> {
        let cargo = config.get::<CargoConfig>().ok_or(MissingConfig)?;
        let metadata = MetadataCommand::new()
            .cargo_path(&cargo.cargo)
            .manifest_path(&cargo.manifest_path)
            .exec()?;
        let packages = metadata
            .packages
            .iter()
            .map(|package| package_info(package, metadata.workspace_members.contains(&package.id)))
            .collect();
        Ok(Outcome::Known(BuildGraph {
            workspace_root: metadata.workspace_root.clone(),
            target_dir: metadata.target_directory.clone(),
            packages,
        }))
    }
}

fn package_info(package: &Package, member: bool) -> PackageInfo {
    PackageInfo {
        key: PackageKey::new(package.id.repr.clone()),
        name: PackageName::new(package.name.to_string()),
        version: package.version.clone(),
        manifest_dir: package
            .manifest_path
            .parent()
            .map_or_else(Utf8PathBuf::new, Utf8PathBuf::from),
        membership: if member {
            Membership::Workspace
        } else {
            Membership::Dependency
        },
        source: PackageSource::parse(package.source.as_ref().map(|source| source.repr.as_str())),
        targets: package
            .targets
            .iter()
            .map(|target| TargetName::new(target.name.clone()))
            .collect(),
        library: package
            .targets
            .iter()
            .find(|target| !target.is_example() && !target.crate_types.contains(&CrateType::Bin))
            .map(|target| TargetName::new(target.name.clone())),
    }
}

/// Returns the target directory of the workspace. This function runs
/// `cargo metadata --no-deps`, which is fast.
///
/// Use this function to find a directory for the cache store before you
/// make the run context.
///
/// # Errors
///
/// Returns an error if `cargo metadata` fails.
///
/// ```no_run
/// let dir = zermelo_cargo::target_dir("cargo".as_ref(), "Cargo.toml".as_ref()).unwrap();
/// println!("{dir}");
/// ```
pub fn target_dir(
    cargo: &std::path::Path,
    manifest_path: &Utf8Path,
) -> Result<Utf8PathBuf, cargo_metadata::Error> {
    let metadata = MetadataCommand::new()
        .cargo_path(cargo)
        .manifest_path(manifest_path)
        .no_deps()
        .exec()?;
    Ok(metadata.target_directory)
}
