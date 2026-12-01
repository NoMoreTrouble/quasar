//! Static X25519 device identity and its fingerprint.

use core::fmt;

use sha2::{Digest, Sha256};
use x25519_dalek::StaticSecret;
use zeroize::Zeroizing;

/// Domain separation tag for fingerprints.
const FINGERPRINT_DOMAIN: &[u8] = b"quasar/v1/device-fingerprint/x25519";

/// A device public key (X25519, 32 bytes).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PublicKey(pub [u8; 32]);

impl PublicKey {
    /// Builds a key from a slice; `None` unless it is exactly 32 bytes.
    pub fn from_slice(bytes: &[u8]) -> Option<Self> {
        bytes.try_into().ok().map(Self)
    }

    /// Fingerprint of this key.
    pub fn fingerprint(&self) -> Fingerprint {
        Fingerprint::of(self)
    }

    /// Lower-case hex encoding (64 characters).
    pub fn to_hex(&self) -> String {
        hex(&self.0)
    }

    /// Parses 64 hex characters.
    pub fn from_hex(s: &str) -> Option<Self> {
        if s.len() != 64 || !s.is_ascii() {
            return None;
        }
        let mut out = [0u8; 32];
        for (i, byte) in out.iter_mut().enumerate() {
            *byte = u8::from_str_radix(s.get(i * 2..i * 2 + 2)?, 16).ok()?;
        }
        Some(Self(out))
    }
}

impl fmt::Debug for PublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PublicKey({})", self.fingerprint())
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    use fmt::Write as _;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
}

/// Long-term identity of a device: a static X25519 key pair. The secret is
/// zeroized on drop and never printed.
pub struct DeviceIdentity {
    secret: StaticSecret,
}

impl DeviceIdentity {
    /// Generates a fresh identity from the operating system CSPRNG.
    ///
    /// # Errors
    /// Fails only if the operating system cannot provide random bytes.
    pub fn generate() -> Result<Self, getrandom::Error> {
        let mut secret = Zeroizing::new([0u8; 32]);
        getrandom::fill(secret.as_mut())?;
        Ok(Self::from_secret_bytes(&secret))
    }

    /// Restores an identity from its 32-byte secret.
    pub fn from_secret_bytes(secret: &[u8; 32]) -> Self {
        Self {
            secret: StaticSecret::from(*secret),
        }
    }

    /// The secret bytes, e.g. to persist them or hand them to the Noise builder.
    pub fn secret_bytes(&self) -> Zeroizing<[u8; 32]> {
        Zeroizing::new(self.secret.to_bytes())
    }

    /// Public half of the identity, safe to share.
    pub fn public_key(&self) -> PublicKey {
        PublicKey(x25519_dalek::PublicKey::from(&self.secret).to_bytes())
    }

    /// Fingerprint of the public key.
    pub fn fingerprint(&self) -> Fingerprint {
        self.public_key().fingerprint()
    }
}

impl fmt::Debug for DeviceIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeviceIdentity")
            .field("fingerprint", &self.fingerprint())
            .finish_non_exhaustive()
    }
}

/// SHA-256 fingerprint of a device public key.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Fingerprint([u8; 32]);

impl Fingerprint {
    /// Computes the fingerprint of `key`.
    pub fn of(key: &PublicKey) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(FINGERPRINT_DOMAIN);
        hasher.update(key.0);
        Self(hasher.finalize().into())
    }

    /// Raw digest bytes.
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// First 8 bytes as 16 lower-case hex digits: a short, non-secret id
    /// used in mDNS announcements and CLI selectors.
    pub fn short(&self) -> String {
        hex(self.0.get(..8).unwrap_or_default())
    }
}

impl fmt::Display for Fingerprint {
    /// Human-comparable form: the first 128 bits as eight groups of four
    /// uppercase hex digits, e.g. `1A2B-3C4D-…`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, pair) in self.0.as_chunks::<2>().0.iter().take(8).enumerate() {
            if i > 0 {
                f.write_str("-")?;
            }
            for byte in pair {
                write!(f, "{byte:02X}")?;
            }
        }
        Ok(())
    }
}

impl fmt::Debug for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Fingerprint({self})")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identities_are_unique_and_restorable() {
        let a = DeviceIdentity::generate().unwrap();
        let b = DeviceIdentity::generate().unwrap();
        assert_ne!(a.public_key(), b.public_key());
        let restored = DeviceIdentity::from_secret_bytes(&a.secret_bytes());
        assert_eq!(restored.public_key(), a.public_key());
    }

    #[test]
    fn x25519_matches_rfc7748_vector() {
        // RFC 7748 §6.1, Alice.
        let sk =
            PublicKey::from_hex("77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a")
                .unwrap();
        let id = DeviceIdentity::from_secret_bytes(&sk.0);
        assert_eq!(
            id.public_key().to_hex(),
            "8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a"
        );
    }

    #[test]
    fn hex_roundtrip_and_rejects() {
        let k = DeviceIdentity::generate().unwrap().public_key();
        assert_eq!(PublicKey::from_hex(&k.to_hex()), Some(k));
        assert_eq!(PublicKey::from_hex("zz"), None);
        assert_eq!(PublicKey::from_hex(&"g".repeat(64)), None);
        assert_eq!(PublicKey::from_hex(&"é".repeat(32)), None);
    }

    #[test]
    fn fingerprint_formats() {
        let fp = DeviceIdentity::from_secret_bytes(&[1u8; 32]).fingerprint();
        let s = fp.to_string();
        assert_eq!(s.len(), 8 * 4 + 7);
        assert_eq!(fp.short().len(), 16);
        assert!(s.replace('-', "").to_lowercase().starts_with(&fp.short()));
    }

    #[test]
    fn debug_does_not_leak_secret() {
        let seed = [0xABu8; 32];
        let dbg = format!("{:?}", DeviceIdentity::from_secret_bytes(&seed));
        assert!(!dbg.to_lowercase().contains("abababab"));
        assert!(dbg.contains("fingerprint"));
    }
}
