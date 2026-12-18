use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::sync::Arc;

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::{CacheError, CacheStore, Cost, Fingerprint, FingerprintBuilder, Outcome};

/// An error type that hides the concrete type of its cause.
pub type BoxError = Box<dyn std::error::Error + Send + Sync + 'static>;

/// The result of an expensive step that zermelo can keep in a cache.
///
/// `KIND` names the fact. The disk cache uses it as a directory name.
/// Increase `SCHEMA` when you change the serialized form. Then the cache
/// ignores old entries.
///
/// # Example
///
/// ```
/// use zermelo_core::Fact;
///
/// #[derive(serde::Serialize, serde::Deserialize)]
/// struct LineCount(u64);
///
/// impl Fact for LineCount {
///     const KIND: &'static str = "line-count";
///     const SCHEMA: u32 = 2;
/// }
///
/// assert_eq!(LineCount::KIND, "line-count");
/// ```
pub trait Fact: Serialize + DeserializeOwned + Send + Sync + 'static {
    /// The name of the fact.
    const KIND: &'static str;
    /// The version of the serialized form.
    const SCHEMA: u32 = 1;
}

/// A step that computes one type of [`Fact`].
///
/// A provider has three parts:
///
/// - `fingerprint` hashes all inputs except the key. It must be fast.
/// - `estimate` tells the approximate cost of `compute`.
/// - `compute` makes the fact. It can get other facts from `facts`.
///
/// Do not call a provider directly. Use [`Facts::get`] or [`Cx::get`]. These
/// functions use the cache.
///
/// See the crate documentation for a full example.
pub trait Provider: Default + 'static {
    /// The value that selects one fact of this type, for example a package.
    type Key: Serialize + Clone + Send + Sync + 'static;
    /// The fact that the provider makes.
    type Output: Fact;
    /// The error that the provider returns.
    type Error: std::error::Error + Send + Sync + 'static;

    /// A short name for progress messages and plans.
    const NAME: &'static str;
    /// If `true`, the fact goes into the [`CacheStore`]. If `false`, the fact
    /// stays in memory for one run only.
    const PERSIST: bool;

    /// Returns the fingerprint of all inputs except `key`.
    ///
    /// # Errors
    ///
    /// Returns an error if the provider cannot read its inputs.
    fn fingerprint(
        &self,
        facts: &mut Facts,
        config: &Config,
        key: &Self::Key,
    ) -> Result<Fingerprint, Self::Error>;

    /// Returns the approximate cost of [`Provider::compute`].
    fn estimate(&self, config: &Config, key: &Self::Key) -> Cost;

    /// Makes the fact.
    ///
    /// # Errors
    ///
    /// Returns an error for a failure that the provider did not expect.
    /// Return [`Outcome::Unknown`] for a known cause, such as a missing tool.
    fn compute(
        &self,
        facts: &mut Facts,
        config: &Config,
        key: &Self::Key,
    ) -> Result<Outcome<Self::Output>, Self::Error>;
}

/// An error from [`Facts::get`].
#[derive(Debug, thiserror::Error)]
pub enum GetError {
    /// zermelo cannot serialize the key of a provider.
    #[error("cannot make the key of `{provider}`")]
    Key {
        /// The provider name.
        provider: &'static str,
        /// The cause.
        #[source]
        source: serde_json::Error,
    },
    /// zermelo cannot serialize a fact for the cache.
    #[error("cannot encode the `{kind}` fact")]
    Encode {
        /// The fact kind.
        kind: &'static str,
        /// The cause.
        #[source]
        source: serde_json::Error,
    },
    /// The provider failed.
    #[error("`{provider}` failed")]
    Provider {
        /// The provider name.
        provider: &'static str,
        /// The cause.
        #[source]
        source: BoxError,
    },
    /// The cache failed.
    #[error(transparent)]
    Cache(#[from] CacheError),
}

impl GetError {
    fn provider<P: Provider>(source: P::Error) -> Self {
        GetError::Provider {
            provider: P::NAME,
            source: Box::new(source),
        }
    }
}

/// Typed configuration values, one value for each type.
///
/// An application puts its configuration here. A provider reads the value of
/// the type that it needs. Thus a provider does not read environment
/// variables or files.
///
/// # Example
///
/// ```
/// use zermelo_core::Config;
///
/// struct Jobs(usize);
///
/// let mut config = Config::default();
/// assert!(config.get::<Jobs>().is_none());
/// config.insert(Jobs(4));
/// assert_eq!(config.get::<Jobs>().map(|jobs| jobs.0), Some(4));
/// ```
#[derive(Default)]
pub struct Config {
    values: HashMap<TypeId, Box<dyn Any + Send + Sync>>,
}

impl Config {
    /// Adds a value. The value replaces an old value of the same type.
    pub fn insert<T: Any + Send + Sync>(&mut self, value: T) {
        self.values.insert(TypeId::of::<T>(), Box::new(value));
    }

    /// Returns the value of type `T`, if it exists.
    #[must_use]
    pub fn get<T: Any + Send + Sync>(&self) -> Option<&T> {
        self.values
            .get(&TypeId::of::<T>())
            .and_then(|value| value.downcast_ref())
    }
}

type MemoKey = (TypeId, Fingerprint);
type ProgressFn = Box<dyn Fn(&str) + Send + Sync>;

/// The facts of one run: a memory table and a [`CacheStore`].
///
/// [`Facts::get`] looks for a fact in this order:
///
/// 1. the memory table of this run
/// 2. the cache store, if the provider sets `PERSIST`
/// 3. the provider, which computes the fact
///
/// zermelo does not keep an [`Outcome::Unknown`] in the cache store. The cause
/// can go away before the next run.
pub struct Facts {
    cache: Box<dyn CacheStore>,
    memo: HashMap<MemoKey, Arc<dyn Any + Send + Sync>>,
    progress: Option<ProgressFn>,
}

impl Facts {
    /// Makes an empty set of facts that uses `cache`.
    ///
    /// ```
    /// use zermelo_core::{Facts, MemoryCache};
    ///
    /// let facts = Facts::new(Box::new(MemoryCache::default()));
    /// assert!(facts.cache().location().is_none());
    /// ```
    #[must_use]
    pub fn new(cache: Box<dyn CacheStore>) -> Self {
        Self {
            cache,
            memo: HashMap::new(),
            progress: None,
        }
    }

    /// Sets a function that receives progress messages.
    #[must_use]
    pub fn with_progress(mut self, progress: impl Fn(&str) + Send + Sync + 'static) -> Self {
        self.progress = Some(Box::new(progress));
        self
    }

    /// Sends a progress message to the progress function, if one is set.
    pub fn progress(&self, message: &str) {
        if let Some(progress) = &self.progress {
            progress(message);
        }
    }

    /// Returns the cache store.
    #[must_use]
    pub fn cache(&self) -> &dyn CacheStore {
        self.cache.as_ref()
    }

    /// Returns the cache store for changes.
    pub fn cache_mut(&mut self) -> &mut dyn CacheStore {
        self.cache.as_mut()
    }

    /// Returns the fact of provider `P` for `key`.
    ///
    /// # Errors
    ///
    /// Returns an error if the provider fails, or if the cache store fails.
    pub fn get<P: Provider>(
        &mut self,
        config: &Config,
        key: &P::Key,
    ) -> Result<Outcome<Arc<P::Output>>, GetError> {
        let memo_key = memo_key::<P>(key)?;
        if let Some(hit) = self
            .memo
            .get(&memo_key)
            .and_then(|v| v.downcast_ref::<Outcome<Arc<P::Output>>>())
        {
            return Ok(hit.clone());
        }
        let provider = P::default();
        let outcome = if P::PERSIST {
            self.get_persistent(&provider, config, key)?
        } else {
            self.compute(&provider, config, key)?
        };
        self.memo.insert(memo_key, Arc::new(outcome.clone()));
        Ok(outcome)
    }

    /// Returns `true` if the fact of provider `P` for `key` is in memory or
    /// in the cache store.
    ///
    /// # Errors
    ///
    /// Returns an error if the provider cannot make its fingerprint.
    pub fn is_cached<P: Provider>(
        &mut self,
        config: &Config,
        key: &P::Key,
    ) -> Result<bool, GetError> {
        if self.memo.contains_key(&memo_key::<P>(key)?) {
            return Ok(true);
        }
        if !P::PERSIST {
            return Ok(false);
        }
        let id = self.cache_id(&P::default(), config, key)?;
        Ok(self.cache.contains(<P::Output as Fact>::KIND, &id))
    }

    /// Returns the cost to get the fact of provider `P` for `key`. The cost is
    /// trivial if the fact is in the cache.
    ///
    /// # Errors
    ///
    /// Returns an error if the provider cannot make its fingerprint.
    pub fn estimate<P: Provider>(
        &mut self,
        config: &Config,
        key: &P::Key,
    ) -> Result<Cost, GetError> {
        if self.is_cached::<P>(config, key)? {
            return Ok(Cost::trivial().with_note("cached"));
        }
        Ok(P::default().estimate(config, key))
    }

    fn cache_id<P: Provider>(
        &mut self,
        provider: &P,
        config: &Config,
        key: &P::Key,
    ) -> Result<Fingerprint, GetError> {
        let inputs = provider
            .fingerprint(self, config, key)
            .map_err(GetError::provider::<P>)?;
        let mut builder = FingerprintBuilder::new("fact");
        builder
            .str(<P::Output as Fact>::KIND)
            .bytes(&<P::Output as Fact>::SCHEMA.to_le_bytes())
            .fingerprint(&inputs)
            .serde(key)
            .map_err(|source| GetError::Key {
                provider: P::NAME,
                source,
            })?;
        Ok(builder.finish())
    }

    fn get_persistent<P: Provider>(
        &mut self,
        provider: &P,
        config: &Config,
        key: &P::Key,
    ) -> Result<Outcome<Arc<P::Output>>, GetError> {
        let kind = <P::Output as Fact>::KIND;
        let id = self.cache_id(provider, config, key)?;
        let cached = self
            .cache
            .load(kind, &id)?
            .and_then(|bytes| serde_json::from_slice::<P::Output>(&bytes).ok());
        if let Some(fact) = cached {
            return Ok(Outcome::Known(Arc::new(fact)));
        }
        let outcome = self.compute(provider, config, key)?;
        if let Outcome::Known(fact) = &outcome {
            let bytes = serde_json::to_vec(fact.as_ref())
                .map_err(|source| GetError::Encode { kind, source })?;
            self.cache.store(kind, &id, &bytes)?;
        }
        Ok(outcome)
    }

    fn compute<P: Provider>(
        &mut self,
        provider: &P,
        config: &Config,
        key: &P::Key,
    ) -> Result<Outcome<Arc<P::Output>>, GetError> {
        self.progress(&format!("computing {}", P::NAME));
        let outcome = provider
            .compute(self, config, key)
            .map_err(GetError::provider::<P>)?;
        Ok(outcome.map(Arc::new))
    }
}

fn memo_key<P: Provider>(key: &P::Key) -> Result<MemoKey, GetError> {
    let fingerprint = Fingerprint::of(key).map_err(|source| GetError::Key {
        provider: P::NAME,
        source,
    })?;
    Ok((TypeId::of::<P>(), fingerprint))
}

/// The context of a run: the [`Facts`] and the [`Config`].
///
/// The two parts are separate fields. Thus code can read the configuration
/// and change the facts at the same time.
///
/// # Example
///
/// ```
/// use zermelo_core::{Config, Cx, Facts, MemoryCache};
///
/// struct Verbose(bool);
///
/// let mut config = Config::default();
/// config.insert(Verbose(true));
/// let cx = Cx::new(Facts::new(Box::new(MemoryCache::default())), config);
/// assert!(cx.config.get::<Verbose>().is_some_and(|v| v.0));
/// ```
pub struct Cx {
    /// The facts of the run.
    pub facts: Facts,
    /// The configuration of the run.
    pub config: Config,
}

impl Cx {
    /// Makes a context.
    #[must_use]
    pub fn new(facts: Facts, config: Config) -> Self {
        Self { facts, config }
    }

    /// Returns the fact of provider `P` for `key`. This is the same as
    /// [`Facts::get`] with the configuration of the context.
    ///
    /// # Errors
    ///
    /// Returns an error if the provider fails, or if the cache store fails.
    pub fn get<P: Provider>(&mut self, key: &P::Key) -> Result<Outcome<Arc<P::Output>>, GetError> {
        self.facts.get::<P>(&self.config, key)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use crate::{MemoryCache, Unknown};

    thread_local! {
        static COMPUTES: Cell<u32> = const { Cell::new(0) };
    }

    #[derive(serde::Serialize, serde::Deserialize)]
    struct Number(u32);

    impl Fact for Number {
        const KIND: &'static str = "number";
    }

    #[derive(Default)]
    struct Counting;

    struct Available(bool);

    impl Provider for Counting {
        type Key = u32;
        type Output = Number;
        type Error = std::convert::Infallible;
        const NAME: &'static str = "counting";
        const PERSIST: bool = true;

        fn fingerprint(
            &self,
            _: &mut Facts,
            _: &Config,
            _: &u32,
        ) -> Result<Fingerprint, Self::Error> {
            Ok(Fingerprint::of_str("v1"))
        }

        fn estimate(&self, _: &Config, _: &u32) -> Cost {
            Cost::expensive()
        }

        fn compute(
            &self,
            _: &mut Facts,
            config: &Config,
            key: &u32,
        ) -> Result<Outcome<Number>, Self::Error> {
            COMPUTES.with(|c| c.set(c.get() + 1));
            if config.get::<Available>().is_some_and(|a| a.0) {
                Ok(Outcome::Known(Number(key * 2)))
            } else {
                Ok(Outcome::Unknown(Unknown::new("not available")))
            }
        }
    }

    fn computes() -> u32 {
        COMPUTES.with(Cell::get)
    }

    #[test]
    fn persisted_fact_survives_a_new_run() {
        COMPUTES.with(|c| c.set(0));
        let mut config = Config::default();
        config.insert(Available(true));
        let mut facts = Facts::new(Box::new(MemoryCache::default()));
        assert!(facts.get::<Counting>(&config, &3).unwrap().is_known());
        assert!(facts.get::<Counting>(&config, &3).unwrap().is_known());
        assert_eq!(computes(), 1);

        let cache = std::mem::replace(&mut facts.cache, Box::new(MemoryCache::default()));
        let mut next_run = Facts::new(cache);
        assert!(next_run.is_cached::<Counting>(&config, &3).unwrap());
        assert_eq!(
            next_run
                .get::<Counting>(&config, &3)
                .unwrap()
                .known()
                .map(|n| n.0),
            Some(6)
        );
        assert_eq!(computes(), 1);
    }

    #[test]
    fn unknown_is_not_persisted() {
        COMPUTES.with(|c| c.set(0));
        let mut facts = Facts::new(Box::new(MemoryCache::default()));
        let config = Config::default();
        assert!(!facts.get::<Counting>(&config, &1).unwrap().is_known());
        let mut available = Config::default();
        available.insert(Available(true));
        let mut next_run = Facts::new(std::mem::replace(
            &mut facts.cache,
            Box::new(MemoryCache::default()),
        ));
        assert!(next_run.get::<Counting>(&available, &1).unwrap().is_known());
        assert_eq!(computes(), 2);
    }

    #[test]
    fn keys_are_cached_separately() {
        let mut config = Config::default();
        config.insert(Available(true));
        let mut facts = Facts::new(Box::new(MemoryCache::default()));
        facts.get::<Counting>(&config, &1).unwrap();
        assert!(!facts.is_cached::<Counting>(&config, &2).unwrap());
        assert_eq!(
            facts.estimate::<Counting>(&config, &2).unwrap().tier,
            crate::CostTier::Expensive
        );
    }
}
