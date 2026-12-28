use std::fs;
use std::io;
use std::path::PathBuf;

use camino::Utf8PathBuf;
use serde::{Deserialize, Serialize};
use walkdir::WalkDir;
use zermelo_core::{
    Config, Cost, Fact, Facts, Fingerprint, FingerprintBuilder, GetError, Outcome, Provider, known,
};

use crate::{BuildGraph, BuildGraphProvider, CargoConfig, MissingConfig, ToolchainProvider};

/// A fingerprint of the workspace sources, the lock file, the toolchain and
/// the compiler flags.
///
/// A fact that depends on the compiled workspace uses this fingerprint as an
/// input. Then a change to a source file makes the cache compute the fact
/// again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceHash(pub Fingerprint);

impl Fact for SourceHash {
    const KIND: &'static str = "source-hash";
}

/// An error from [`SourceHashProvider`].
#[derive(Debug, thiserror::Error)]
pub enum SourceHashError {
    /// The configuration is missing.
    #[error(transparent)]
    Config(#[from] MissingConfig),
    /// A fact that the provider needs is not available.
    #[error(transparent)]
    Get(#[from] GetError),
    /// The provider cannot list a directory.
    #[error("cannot list the workspace files")]
    Walk(#[from] walkdir::Error),
    /// The provider cannot read a file.
    #[error("cannot read {path}")]
    Read {
        /// The file.
        path: PathBuf,
        /// The cause.
        #[source]
        source: io::Error,
    },
    /// The provider cannot serialize the configuration.
    #[error("cannot serialize the configuration")]
    Serialize(#[from] serde_json::Error),
}

/// Makes the [`SourceHash`] of the workspace.
///
/// The provider reads all files in the directories of the workspace members.
/// It does not read the target directory, or directories with a name that
/// starts with a dot. It also reads `Cargo.lock` and `.cargo/config.toml`
/// in the workspace root.
///
/// ```no_run
/// use zermelo_cargo::{CargoConfig, SourceHashProvider};
/// use zermelo_core::{Config, Cx, Facts, MemoryCache};
///
/// let mut config = Config::default();
/// config.insert(CargoConfig::new("Cargo.toml"));
/// let mut cx = Cx::new(Facts::new(Box::new(MemoryCache::default())), config);
/// let hash = cx.get::<SourceHashProvider>(&()).unwrap().known().unwrap();
/// println!("{}", hash.0);
/// ```
#[derive(Default)]
pub struct SourceHashProvider;

impl Provider for SourceHashProvider {
    type Key = ();
    type Output = SourceHash;
    type Error = SourceHashError;
    const NAME: &'static str = "source-hash";
    const PERSIST: bool = false;

    fn fingerprint(&self, _: &mut Facts, _: &Config, (): &()) -> Result<Fingerprint, Self::Error> {
        Ok(Fingerprint::of_str("source-hash"))
    }

    fn estimate(&self, _: &Config, (): &()) -> Cost {
        Cost::cheap().with_note("reads the workspace files")
    }

    fn compute(
        &self,
        facts: &mut Facts,
        config: &Config,
        (): &(),
    ) -> Result<Outcome<SourceHash>, Self::Error> {
        let cargo = config.get::<CargoConfig>().ok_or(MissingConfig)?;
        let graph = known!(facts.get::<BuildGraphProvider>(config, &())?);
        let toolchain = known!(facts.get::<ToolchainProvider>(config, &())?);

        let mut builder = FingerprintBuilder::new("source-hash");
        builder
            .str(&toolchain.version_info)
            .serde(&cargo.rustflags)?
            .serde(&cargo.test_timeout)?;
        add_cargo_files(&mut builder, &graph);
        for path in source_files(&graph)? {
            let bytes = fs::read(&path).map_err(|source| SourceHashError::Read {
                path: path.clone(),
                source,
            })?;
            builder.str(&path.to_string_lossy()).bytes(&bytes);
        }
        Ok(Outcome::Known(SourceHash(builder.finish())))
    }
}

/// Adds the lock file and the Cargo configuration of the workspace.
pub(crate) fn add_cargo_files(builder: &mut FingerprintBuilder, graph: &BuildGraph) {
    for extra in ["Cargo.lock", ".cargo/config.toml", ".cargo/config"] {
        if let Ok(bytes) = fs::read(graph.workspace_root.join(extra)) {
            builder.str(extra).bytes(&bytes);
        }
    }
}

/// Lists the files of all workspace members, in a stable order. The list does
/// not contain hidden files and the target directory.
pub(crate) fn source_files(graph: &BuildGraph) -> Result<Vec<PathBuf>, walkdir::Error> {
    let mut roots: Vec<Utf8PathBuf> = graph
        .members()
        .map(|member| member.manifest_dir.clone())
        .collect();
    roots.sort();
    roots.dedup_by(|inner, outer| inner.starts_with(&*outer));

    let mut files = Vec::new();
    for root in &roots {
        let walker = WalkDir::new(root)
            .sort_by_file_name()
            .into_iter()
            .filter_entry(|entry| {
                let hidden =
                    entry.depth() > 0 && entry.file_name().to_string_lossy().starts_with('.');
                !hidden && !entry.path().starts_with(&graph.target_dir)
            });
        for entry in walker {
            let entry = entry?;
            if entry.file_type().is_file() {
                files.push(entry.into_path());
            }
        }
    }
    Ok(files)
}
