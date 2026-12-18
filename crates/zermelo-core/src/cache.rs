use std::collections::HashMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::Fingerprint;

/// An error from a [`CacheStore`].
#[derive(Debug, thiserror::Error)]
pub enum CacheError {
    /// The store cannot read an entry.
    #[error("cannot read the cache entry {path}")]
    Read {
        /// The path of the entry.
        path: PathBuf,
        /// The cause.
        #[source]
        source: io::Error,
    },
    /// The store cannot write an entry.
    #[error("cannot write the cache entry {path}")]
    Write {
        /// The path of the entry.
        path: PathBuf,
        /// The cause.
        #[source]
        source: io::Error,
    },
    /// The store cannot remove its directory.
    #[error("cannot remove the cache directory {path}")]
    Clear {
        /// The path of the directory.
        path: PathBuf,
        /// The cause.
        #[source]
        source: io::Error,
    },
}

/// A store for serialized facts.
///
/// The store finds an entry by the fact kind and the fingerprint of the
/// inputs. Two implementations are available: [`FsCache`] keeps entries on a
/// disk, and [`MemoryCache`] keeps entries in memory.
///
/// # Errors
///
/// The methods return a [`CacheError`] when the storage medium fails.
///
/// # Example
///
/// ```
/// use zermelo_core::{CacheStore, Fingerprint, MemoryCache};
///
/// let mut cache = MemoryCache::default();
/// let key = Fingerprint::of_str("inputs");
/// assert!(!cache.contains("demo", &key));
/// cache.store("demo", &key, b"data").unwrap();
/// assert_eq!(cache.load("demo", &key).unwrap().as_deref(), Some(&b"data"[..]));
/// ```
pub trait CacheStore: Send + Sync {
    /// Returns the bytes of an entry, or `None` if the entry does not exist.
    ///
    /// # Errors
    ///
    /// Returns an error if the entry exists but the store cannot read it.
    fn load(&self, kind: &str, key: &Fingerprint) -> Result<Option<Vec<u8>>, CacheError>;

    /// Writes the bytes of an entry. The store replaces an old entry with
    /// the same key.
    ///
    /// # Errors
    ///
    /// Returns an error if the store cannot write the entry.
    fn store(&mut self, kind: &str, key: &Fingerprint, bytes: &[u8]) -> Result<(), CacheError>;

    /// Returns `true` if an entry exists.
    fn contains(&self, kind: &str, key: &Fingerprint) -> bool;

    /// Removes all entries.
    ///
    /// # Errors
    ///
    /// Returns an error if the store cannot remove the entries.
    fn clear(&mut self) -> Result<(), CacheError>;

    /// Returns the directory of the store, if the store uses a disk.
    fn location(&self) -> Option<&Path> {
        None
    }
}

/// A [`CacheStore`] that keeps entries in memory. The entries go away when
/// you drop the value.
///
/// Use this store in tests, or to disable the disk cache.
///
/// ```
/// use zermelo_core::{CacheStore, MemoryCache};
///
/// assert!(MemoryCache::default().location().is_none());
/// ```
#[derive(Default)]
pub struct MemoryCache {
    entries: HashMap<(String, Fingerprint), Vec<u8>>,
}

impl CacheStore for MemoryCache {
    fn load(&self, kind: &str, key: &Fingerprint) -> Result<Option<Vec<u8>>, CacheError> {
        Ok(self.entries.get(&(kind.to_owned(), *key)).cloned())
    }

    fn store(&mut self, kind: &str, key: &Fingerprint, bytes: &[u8]) -> Result<(), CacheError> {
        self.entries.insert((kind.to_owned(), *key), bytes.to_vec());
        Ok(())
    }

    fn contains(&self, kind: &str, key: &Fingerprint) -> bool {
        self.entries.contains_key(&(kind.to_owned(), *key))
    }

    fn clear(&mut self) -> Result<(), CacheError> {
        self.entries.clear();
        Ok(())
    }
}

/// A [`CacheStore`] that keeps each entry in a file.
///
/// The path of an entry is `<root>/<kind>/<2 hex digits>/<fingerprint>.json`.
/// The store writes to a temporary file first and then renames it. Thus a
/// stopped run cannot leave a partial entry.
///
/// # Example
///
/// ```
/// use zermelo_core::{CacheStore, Fingerprint, FsCache};
///
/// let dir = std::env::temp_dir().join(format!("zermelo-doc-{}", std::process::id()));
/// let mut cache = FsCache::new(&dir);
/// let key = Fingerprint::of_str("inputs");
/// cache.store("demo", &key, b"{}").unwrap();
/// assert!(cache.contains("demo", &key));
/// cache.clear().unwrap();
/// assert!(!cache.contains("demo", &key));
/// ```
pub struct FsCache {
    root: PathBuf,
}

impl FsCache {
    /// Makes a store in the directory `root`. The store makes the directory
    /// when it writes the first entry.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    fn path(&self, kind: &str, key: &Fingerprint) -> PathBuf {
        let hex = key.to_hex();
        self.root
            .join(kind)
            .join(&hex[..2])
            .join(format!("{hex}.json"))
    }
}

impl CacheStore for FsCache {
    fn load(&self, kind: &str, key: &Fingerprint) -> Result<Option<Vec<u8>>, CacheError> {
        let path = self.path(kind, key);
        match fs::read(&path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(source) => Err(CacheError::Read { path, source }),
        }
    }

    fn store(&mut self, kind: &str, key: &Fingerprint, bytes: &[u8]) -> Result<(), CacheError> {
        let path = self.path(kind, key);
        let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
        let write = || -> io::Result<()> {
            if let Some(dir) = path.parent() {
                fs::create_dir_all(dir)?;
            }
            let mut file = fs::File::create(&tmp)?;
            file.write_all(bytes)?;
            file.sync_all()?;
            fs::rename(&tmp, &path)
        };
        write().map_err(|source| CacheError::Write {
            path: path.clone(),
            source,
        })
    }

    fn contains(&self, kind: &str, key: &Fingerprint) -> bool {
        self.path(kind, key).is_file()
    }

    fn clear(&mut self) -> Result<(), CacheError> {
        match fs::remove_dir_all(&self.root) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(source) => Err(CacheError::Clear {
                path: self.root.clone(),
                source,
            }),
        }
    }

    fn location(&self) -> Option<&Path> {
        Some(&self.root)
    }
}
