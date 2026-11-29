//! Device identity, pairing and key management.
//!
//! Every Quasar node (agent, app, ESP32 panel) owns an Ed25519 key pair
//! generated locally (see `docs/security/threat-model.md`). Discovery never
//! implies trust: a peer becomes trusted only after an explicit pairing, whose
//! design is tracked for Milestone 3. At Milestone 0 this crate only provides
//! identity generation and the human-comparable fingerprint.
#![forbid(unsafe_code)]

use core::fmt;

use ed25519_dalek::{SECRET_KEY_LENGTH, SigningKey, VerifyingKey};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

/// Domain separation tag for fingerprints, so that the hash can never be
/// confused with a hash of the same key computed for another purpose.
const FINGERPRINT_DOMAIN: &[u8] = b"quasar/v0/device-fingerprint";

/// Long-term identity of a device. The secret key is zeroized on drop and is
/// never printed (the `Debug` implementation shows only the fingerprint).
pub struct DeviceIdentity {
    signing: SigningKey,
}

impl DeviceIdentity {
    /// Generates a fresh identity from the operating system CSPRNG.
    ///
    /// # Errors
    /// Fails only if the operating system cannot provide random bytes.
    pub fn generate() -> Result<Self, getrandom::Error> {
        let mut secret = Zeroizing::new([0u8; SECRET_KEY_LENGTH]);
        getrandom::fill(secret.as_mut())?;
        Ok(Self::from_secret_bytes(&secret))
    }

    /// Restores an identity from its 32-byte secret seed (e.g. read from the
    /// system keyring).
    pub fn from_secret_bytes(secret: &[u8; 32]) -> Self {
        Self {
            signing: SigningKey::from_bytes(secret),
        }
    }

    /// Public half of the identity, safe to share.
    pub fn public_key(&self) -> VerifyingKey {
        self.signing.verifying_key()
    }

    /// Fingerprint of the public key, shown on screen during pairing.
    pub fn fingerprint(&self) -> Fingerprint {
        Fingerprint::of(&self.public_key())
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
    pub fn of(key: &VerifyingKey) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(FINGERPRINT_DOMAIN);
        hasher.update(key.as_bytes());
        Self(hasher.finalize().into())
    }

    /// Raw digest bytes.
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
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
    fn identities_are_unique() {
        assert_ne!(
            DeviceIdentity::generate().unwrap().fingerprint(),
            DeviceIdentity::generate().unwrap().fingerprint()
        );
    }

    #[test]
    fn restore_from_seed_is_deterministic() {
        let seed = [7u8; 32];
        assert_eq!(
            DeviceIdentity::from_secret_bytes(&seed).fingerprint(),
            DeviceIdentity::from_secret_bytes(&seed).fingerprint()
        );
    }

    #[test]
    fn fingerprint_format() {
        let s = DeviceIdentity::from_secret_bytes(&[1u8; 32])
            .fingerprint()
            .to_string();
        assert_eq!(s.len(), 8 * 4 + 7);
        assert!(s.split('-').all(|g| {
            g.len() == 4
                && g.chars()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_lowercase())
        }));
    }

    #[test]
    fn debug_does_not_leak_secret() {
        let seed = [0xABu8; 32];
        let dbg = format!("{:?}", DeviceIdentity::from_secret_bytes(&seed));
        assert!(!dbg.contains("ABABABAB") && !dbg.contains("abababab"));
        assert!(dbg.contains("fingerprint"));
    }
}
