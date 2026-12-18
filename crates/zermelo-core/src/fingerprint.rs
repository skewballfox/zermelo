use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A 256-bit BLAKE3 hash that identifies a set of inputs.
///
/// zermelo uses a fingerprint as a cache key. If the inputs change, the
/// fingerprint changes. Then the cache does not find the old fact.
///
/// # Example
///
/// ```
/// use zermelo_core::Fingerprint;
///
/// let a = Fingerprint::of_str("hello");
/// let b = Fingerprint::of_str("hello");
/// let c = Fingerprint::of_str("world");
/// assert_eq!(a, b);
/// assert_ne!(a, c);
/// assert_eq!(a.to_hex().len(), 64);
/// ```
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Fingerprint([u8; 32]);

impl Fingerprint {
    /// Makes the fingerprint of a string.
    #[must_use]
    pub fn of_str(text: &str) -> Self {
        FingerprintBuilder::new("str").str(text).finish()
    }

    /// Makes the fingerprint of a value that serde can serialize.
    ///
    /// ```
    /// use zermelo_core::Fingerprint;
    ///
    /// let a = Fingerprint::of(&("pkg", 1)).unwrap();
    /// let b = Fingerprint::of(&("pkg", 2)).unwrap();
    /// assert_ne!(a, b);
    /// ```
    ///
    /// # Errors
    ///
    /// Returns an error if serde cannot serialize the value.
    pub fn of(value: &impl Serialize) -> Result<Self, serde_json::Error> {
        Ok(FingerprintBuilder::new("serde").serde(value)?.finish())
    }

    /// Returns the fingerprint as 64 lowercase hexadecimal characters.
    #[must_use]
    pub fn to_hex(&self) -> String {
        const DIGITS: &[u8; 16] = b"0123456789abcdef";
        self.0
            .iter()
            .flat_map(|b| [DIGITS[usize::from(b >> 4)], DIGITS[usize::from(b & 0xf)]])
            .map(char::from)
            .collect()
    }

    /// Reads a fingerprint from 64 hexadecimal characters.
    ///
    /// ```
    /// use zermelo_core::Fingerprint;
    ///
    /// let a = Fingerprint::of_str("x");
    /// assert_eq!(Fingerprint::from_hex(&a.to_hex()), Some(a));
    /// assert_eq!(Fingerprint::from_hex("not hex"), None);
    /// ```
    #[must_use]
    pub fn from_hex(text: &str) -> Option<Self> {
        if text.len() != 64 || !text.is_ascii() {
            return None;
        }
        let mut bytes = [0u8; 32];
        for (i, byte) in bytes.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).ok()?;
        }
        Some(Self(bytes))
    }
}

impl fmt::Debug for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Fingerprint({})", &self.to_hex()[..16])
    }
}

impl fmt::Display for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl Serialize for Fingerprint {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for Fingerprint {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Fingerprint::from_hex(&text).ok_or_else(|| {
            serde::de::Error::custom("a fingerprint must have 64 hexadecimal characters")
        })
    }
}

/// Makes a [`Fingerprint`] from many inputs.
///
/// The builder writes the length before each input. Thus the inputs
/// `("ab", "c")` and `("a", "bc")` give different fingerprints.
///
/// # Example
///
/// ```
/// use zermelo_core::FingerprintBuilder;
///
/// let a = FingerprintBuilder::new("demo").str("ab").str("c").finish();
/// let b = FingerprintBuilder::new("demo").str("a").str("bc").finish();
/// assert_ne!(a, b);
/// ```
pub struct FingerprintBuilder(blake3::Hasher);

impl FingerprintBuilder {
    /// Starts a builder. The `domain` keeps fingerprints for different
    /// purposes apart.
    #[must_use]
    pub fn new(domain: &str) -> Self {
        let mut hasher = blake3::Hasher::new();
        hasher.update(domain.as_bytes());
        hasher.update(&[0]);
        Self(hasher)
    }

    /// Adds bytes.
    pub fn bytes(&mut self, bytes: &[u8]) -> &mut Self {
        self.0.update(&(bytes.len() as u64).to_le_bytes());
        self.0.update(bytes);
        self
    }

    /// Adds a string.
    pub fn str(&mut self, text: &str) -> &mut Self {
        self.bytes(text.as_bytes())
    }

    /// Adds a value that serde can serialize. The builder uses its JSON form.
    ///
    /// # Errors
    ///
    /// Returns an error if serde cannot serialize the value.
    pub fn serde(&mut self, value: &impl Serialize) -> Result<&mut Self, serde_json::Error> {
        let bytes = serde_json::to_vec(value)?;
        Ok(self.bytes(&bytes))
    }

    /// Adds a fingerprint.
    pub fn fingerprint(&mut self, fingerprint: &Fingerprint) -> &mut Self {
        self.bytes(&fingerprint.0)
    }

    /// Returns the fingerprint of all inputs.
    #[must_use]
    pub fn finish(&self) -> Fingerprint {
        Fingerprint(*self.0.finalize().as_bytes())
    }
}
