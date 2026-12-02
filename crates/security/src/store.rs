//! Persistent security state: identity key file, paired devices and the
//! pairing window. Files are written atomically and, on Unix, with mode 0600.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use quasar_core::auth::Role;
use quasar_core::metrics::{limits::MAX_LABEL_LEN, truncate_label};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::identity::{DeviceIdentity, PublicKey};
use crate::pairing::PairingCode;

/// Maximum number of paired devices.
pub const MAX_PEERS: usize = 256;
/// Largest state file accepted, in bytes.
pub const MAX_FILE_LEN: u64 = 256 * 1024;
/// Failed pairing attempts after which the window closes.
pub const MAX_PAIRING_FAILURES: u32 = 5;
/// Longest pairing window allowed.
pub const MAX_PAIRING_MINUTES: u64 = 10;

/// Errors of the persistent stores.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// File system error.
    #[error("i/o: {0}")]
    Io(#[from] std::io::Error),
    /// Invalid file content.
    #[error("invalid {what}: {why}")]
    Invalid {
        /// Which file.
        what: &'static str,
        /// What is wrong.
        why: String,
    },
    /// No more random bytes from the OS.
    #[error("random number generator: {0}")]
    Rng(getrandom::Error),
}

/// Unix seconds now.
pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Writes `data` to `path` atomically (temp file + rename) with mode 0600.
///
/// # Errors
/// File system errors.
pub fn write_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(dir)?;
    let tmp = path.with_extension("tmp");
    {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
    }
    std::fs::rename(tmp, path)
}

fn read_limited(path: &Path, what: &'static str) -> Result<Option<Vec<u8>>, StoreError> {
    match std::fs::metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
        Ok(m) if m.len() > MAX_FILE_LEN => {
            return Err(StoreError::Invalid {
                what,
                why: format!("file too large ({} bytes)", m.len()),
            });
        }
        Ok(_) => {}
    }
    Ok(Some(std::fs::read(path)?))
}

/// Loads the identity stored in `path`, or creates and saves a new one.
///
/// # Errors
/// File system errors, an invalid key file, or no randomness.
pub fn load_or_create_identity(path: &Path) -> Result<DeviceIdentity, StoreError> {
    if let Some(bytes) = read_limited(path, "identity key")? {
        let bytes = Zeroizing::new(bytes);
        let secret: [u8; 32] = bytes
            .as_slice()
            .try_into()
            .map_err(|_| StoreError::Invalid {
                what: "identity key",
                why: "expected 32 bytes".into(),
            })?;
        let secret = Zeroizing::new(secret);
        return Ok(DeviceIdentity::from_secret_bytes(&secret));
    }
    let id = DeviceIdentity::generate().map_err(StoreError::Rng)?;
    write_private(path, id.secret_bytes().as_ref())?;
    Ok(id)
}

/// Encrypts small secrets with a key the app cannot read, such as an Android
/// Keystore key (ADR-0013). Implementations must authenticate the data: a
/// tampered blob has to fail in [`Sealer::open`].
pub trait Sealer {
    /// Encrypts `plain`.
    ///
    /// # Errors
    /// The platform refused or failed the operation.
    fn seal(&self, plain: &[u8]) -> Result<Vec<u8>, String>;
    /// Decrypts what [`Sealer::seal`] produced.
    ///
    /// # Errors
    /// The key is gone, or the data was altered or is not ours.
    fn open(&self, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, String>;
}

/// How [`load_or_create_sealed_identity`] obtained the identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SealedOrigin {
    /// Unsealed from the existing file.
    Existing,
    /// First run: a new identity was created and sealed.
    Created,
    /// The existing file could not be unsealed (reason inside): it was kept
    /// aside as `*.unreadable` and a new identity was created, so the device
    /// must be paired again.
    Replaced(String),
}

/// Loads the identity sealed in `path`, or creates, seals and saves a new one.
/// The plaintext key never touches the disk.
///
/// # Errors
/// File system errors, sealing a new identity failed, or no randomness.
pub fn load_or_create_sealed_identity(
    path: &Path,
    sealer: &dyn Sealer,
) -> Result<(DeviceIdentity, SealedOrigin), StoreError> {
    let mut origin = SealedOrigin::Created;
    if let Some(sealed) = read_limited(path, "sealed identity")? {
        match sealer
            .open(&sealed)
            .and_then(|plain| identity_from_bytes(&plain))
        {
            Ok(id) => return Ok((id, SealedOrigin::Existing)),
            Err(why) => {
                std::fs::rename(path, path.with_extension("unreadable"))?;
                origin = SealedOrigin::Replaced(why);
            }
        }
    }
    let id = DeviceIdentity::generate().map_err(StoreError::Rng)?;
    let blob = sealer
        .seal(id.secret_bytes().as_ref())
        .map_err(|why| StoreError::Invalid {
            what: "sealed identity",
            why: format!("cannot seal: {why}"),
        })?;
    write_private(path, &blob)?;
    Ok((id, origin))
}

fn identity_from_bytes(bytes: &[u8]) -> Result<DeviceIdentity, String> {
    let secret: Zeroizing<[u8; 32]> = Zeroizing::new(
        bytes
            .try_into()
            .map_err(|_| "unsealed key is not 32 bytes".to_owned())?,
    );
    Ok(DeviceIdentity::from_secret_bytes(&secret))
}

mod hex_key {
    use serde::{Deserialize, Deserializer, Serializer, de::Error as _};

    use crate::identity::PublicKey;

    pub(super) fn serialize<S: Serializer>(k: &PublicKey, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&k.to_hex())
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<PublicKey, D::Error> {
        let s = String::deserialize(d)?;
        PublicKey::from_hex(&s).ok_or_else(|| D::Error::custom("invalid public key"))
    }
}

/// A paired device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Peer {
    /// Its static public key (hex in files).
    #[serde(with = "hex_key")]
    pub public_key: PublicKey,
    /// Name it gave when pairing.
    pub name: String,
    /// Granted role.
    pub role: Role,
    /// Pairing time, Unix seconds.
    pub paired_at: u64,
}

/// The set of paired devices.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerStore {
    /// Paired devices.
    pub peers: Vec<Peer>,
}

impl PeerStore {
    /// Loads `path`; a missing file is an empty store.
    ///
    /// # Errors
    /// File system errors or invalid content.
    pub fn load(path: &Path) -> Result<Self, StoreError> {
        let Some(bytes) = read_limited(path, "peer store")? else {
            return Ok(Self::default());
        };
        let text = String::from_utf8(bytes).map_err(|_| StoreError::Invalid {
            what: "peer store",
            why: "not UTF-8".into(),
        })?;
        let store: Self = ron::from_str(&text).map_err(|e| StoreError::Invalid {
            what: "peer store",
            why: e.to_string(),
        })?;
        if store.peers.len() > MAX_PEERS {
            return Err(StoreError::Invalid {
                what: "peer store",
                why: format!("more than {MAX_PEERS} peers"),
            });
        }
        Ok(store)
    }

    /// Saves to `path` (atomic, 0600).
    ///
    /// # Errors
    /// File system errors.
    pub fn save(&self, path: &Path) -> Result<(), StoreError> {
        let text =
            ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default()).map_err(|e| {
                StoreError::Invalid {
                    what: "peer store",
                    why: e.to_string(),
                }
            })?;
        Ok(write_private(path, text.as_bytes())?)
    }

    /// The peer with this key, if paired.
    pub fn get(&self, key: &PublicKey) -> Option<&Peer> {
        self.peers.iter().find(|p| p.public_key == *key)
    }

    /// Adds or re-pairs a device (a re-pair replaces name and role).
    ///
    /// # Errors
    /// [`StoreError::Invalid`] when the store is full.
    pub fn insert(&mut self, key: PublicKey, name: &str, role: Role) -> Result<(), StoreError> {
        self.peers.retain(|p| p.public_key != key);
        if self.peers.len() >= MAX_PEERS {
            return Err(StoreError::Invalid {
                what: "peer store",
                why: "full".into(),
            });
        }
        self.peers.push(Peer {
            public_key: key,
            name: truncate_label(name),
            role,
            paired_at: now_unix(),
        });
        Ok(())
    }

    /// Peers whose fingerprint (short hex or formatted) starts with `prefix`
    /// (case-insensitive, dashes ignored).
    pub fn find_by_fingerprint(&self, prefix: &str) -> Vec<&Peer> {
        let wanted: String = prefix
            .chars()
            .filter(|c| *c != '-')
            .collect::<String>()
            .to_lowercase();
        if wanted.is_empty() {
            return Vec::new();
        }
        self.peers
            .iter()
            .filter(|p| {
                p.public_key
                    .fingerprint()
                    .to_string()
                    .replace('-', "")
                    .to_lowercase()
                    .starts_with(&wanted)
            })
            .collect()
    }

    /// Removes a device; returns whether it was present.
    pub fn remove(&mut self, key: &PublicKey) -> bool {
        let before = self.peers.len();
        self.peers.retain(|p| p.public_key != *key);
        before != self.peers.len()
    }

    /// Changes a device's role; returns whether it was present.
    pub fn set_role(&mut self, key: &PublicKey, role: Role) -> bool {
        self.peers
            .iter_mut()
            .find(|p| p.public_key == *key)
            .map(|p| p.role = role)
            .is_some()
    }
}

/// An open pairing window, written by `quasar-agent pair` and consumed by the
/// running agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingWindow {
    /// The one-time code.
    pub code: String,
    /// Expiry, Unix seconds.
    pub expires_at: u64,
    /// Role granted to the device that pairs.
    pub role: Role,
}

impl PairingWindow {
    /// Opens a new window with a random code.
    ///
    /// # Errors
    /// No randomness available.
    pub fn open(role: Role, minutes: u64) -> Result<(Self, PairingCode), StoreError> {
        let code = PairingCode::generate().map_err(StoreError::Rng)?;
        let minutes = minutes.clamp(1, MAX_PAIRING_MINUTES);
        Ok((
            Self {
                code: code.as_str().to_owned(),
                expires_at: now_unix() + minutes * 60,
                role,
            },
            code,
        ))
    }

    /// Reads the window at `path` if it exists, is valid and has not expired.
    /// Expired or invalid windows are deleted.
    pub fn load_active(path: &Path) -> Option<(Self, PairingCode)> {
        let bytes = read_limited(path, "pairing window").ok().flatten()?;
        let parsed = String::from_utf8(bytes)
            .ok()
            .and_then(|t| ron::from_str::<Self>(&t).ok())
            .and_then(|w| PairingCode::parse(&w.code).map(|c| (w, c)));
        match parsed {
            Some((w, c))
                if w.expires_at > now_unix()
                    && w.expires_at <= now_unix() + MAX_PAIRING_MINUTES * 60 =>
            {
                Some((w, c))
            }
            _ => {
                let _ = std::fs::remove_file(path);
                None
            }
        }
    }

    /// Saves the window (atomic, 0600).
    ///
    /// # Errors
    /// File system errors.
    pub fn save(&self, path: &Path) -> Result<(), StoreError> {
        let text =
            ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default()).map_err(|e| {
                StoreError::Invalid {
                    what: "pairing window",
                    why: e.to_string(),
                }
            })?;
        Ok(write_private(path, text.as_bytes())?)
    }

    /// Closes the window.
    pub fn close(path: &Path) {
        let _ = std::fs::remove_file(path);
    }
}

/// Standard file names inside a state directory.
#[derive(Debug, Clone)]
pub struct StatePaths {
    root: PathBuf,
}

impl StatePaths {
    /// Uses `root` as state directory.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// The directory.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// `identity.key`: the 32-byte secret.
    pub fn identity(&self) -> PathBuf {
        self.root.join("identity.key")
    }

    /// `peers.ron`: paired devices.
    pub fn peers(&self) -> PathBuf {
        self.root.join("peers.ron")
    }

    /// `pairing.ron`: the open pairing window, if any.
    pub fn pairing(&self) -> PathBuf {
        self.root.join("pairing.ron")
    }
}

/// Ensures `name` fits the label limit (used for display names).
pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= MAX_LABEL_LEN
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_is_created_once_with_private_permissions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub/identity.key");
        let a = load_or_create_identity(&path).unwrap();
        let b = load_or_create_identity(&path).unwrap();
        assert_eq!(a.public_key(), b.public_key());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        std::fs::write(&path, b"short").unwrap();
        assert!(load_or_create_identity(&path).is_err());
    }

    #[test]
    fn peer_store_roundtrip_and_operations() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("peers.ron");
        assert_eq!(PeerStore::load(&path).unwrap(), PeerStore::default());

        let k = DeviceIdentity::generate().unwrap().public_key();
        let mut s = PeerStore::default();
        s.insert(k, "laptop", Role::Viewer).unwrap();
        s.insert(k, "laptop-renamed", Role::Admin).unwrap(); // re-pair replaces
        assert_eq!(s.peers.len(), 1);
        s.save(&path).unwrap();
        let loaded = PeerStore::load(&path).unwrap();
        assert_eq!(loaded, s);
        assert_eq!(loaded.get(&k).unwrap().role, Role::Admin);

        let prefix = &k.fingerprint().short()[..6];
        assert_eq!(s.find_by_fingerprint(prefix).len(), 1);
        assert_eq!(s.find_by_fingerprint("").len(), 0);
        assert!(s.set_role(&k, Role::Operator));
        assert!(s.remove(&k));
        assert!(!s.remove(&k));
    }

    #[test]
    fn invalid_peer_files_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("peers.ron");
        std::fs::write(
            &path,
            "PeerStore(peers: [(public_key: \"zz\", name: \"x\", role: Admin, paired_at: 0)])",
        )
        .unwrap();
        assert!(PeerStore::load(&path).is_err());
        std::fs::write(&path, vec![b' '; 300_000]).unwrap();
        assert!(PeerStore::load(&path).is_err());
    }

    #[test]
    fn pairing_window_lifecycle() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pairing.ron");
        assert!(PairingWindow::load_active(&path).is_none());

        let (w, code) = PairingWindow::open(Role::Operator, 2).unwrap();
        w.save(&path).unwrap();
        let (loaded, loaded_code) = PairingWindow::load_active(&path).unwrap();
        assert_eq!(loaded.role, Role::Operator);
        assert_eq!(loaded_code, code);

        // Expired windows are deleted.
        let expired = PairingWindow {
            expires_at: 1,
            ..w.clone()
        };
        expired.save(&path).unwrap();
        assert!(PairingWindow::load_active(&path).is_none());
        assert!(!path.exists());

        // Windows too far in the future (tampering) are rejected too.
        let far = PairingWindow {
            expires_at: now_unix() + 86_400,
            ..w
        };
        far.save(&path).unwrap();
        assert!(PairingWindow::load_active(&path).is_none());
    }

    /// Test sealer: XOR with a key byte plus a one-byte checksum, so that
    /// tampering and a "lost key" (different key byte) are detected.
    struct XorSealer(u8);

    impl Sealer for XorSealer {
        fn seal(&self, plain: &[u8]) -> Result<Vec<u8>, String> {
            let mut out: Vec<u8> = plain.iter().map(|b| b ^ self.0).collect();
            out.push(plain.iter().fold(self.0, |a, b| a.wrapping_add(*b)));
            Ok(out)
        }
        fn open(&self, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
            let (body, sum) = sealed.split_at(sealed.len().checked_sub(1).ok_or("empty")?);
            let plain: Vec<u8> = body.iter().map(|b| b ^ self.0).collect();
            if plain.iter().fold(self.0, |a, b| a.wrapping_add(*b)) != sum[0] {
                return Err("authentication failed".into());
            }
            Ok(Zeroizing::new(plain))
        }
    }

    #[test]
    fn sealed_identity_is_created_once_and_never_stored_in_clear() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("identity.sealed");
        let (a, o1) = load_or_create_sealed_identity(&path, &XorSealer(0x5a)).unwrap();
        let (b, o2) = load_or_create_sealed_identity(&path, &XorSealer(0x5a)).unwrap();
        assert_eq!((o1, o2), (SealedOrigin::Created, SealedOrigin::Existing));
        assert_eq!(a.public_key(), b.public_key());
        let on_disk = std::fs::read(&path).unwrap();
        assert_ne!(&on_disk[..32], a.secret_bytes().as_ref());
    }

    #[test]
    fn unreadable_sealed_identity_is_replaced_and_kept_aside() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("identity.sealed");
        let (a, _) = load_or_create_sealed_identity(&path, &XorSealer(1)).unwrap();
        // The Keystore key is gone: a different key cannot open the file.
        let (b, origin) = load_or_create_sealed_identity(&path, &XorSealer(2)).unwrap();
        assert!(matches!(origin, SealedOrigin::Replaced(_)));
        assert_ne!(a.public_key(), b.public_key());
        assert!(path.with_extension("unreadable").exists());
        // Tampering is detected the same way.
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[0] ^= 0xff;
        std::fs::write(&path, bytes).unwrap();
        let (_, origin) = load_or_create_sealed_identity(&path, &XorSealer(2)).unwrap();
        assert!(matches!(origin, SealedOrigin::Replaced(_)));
    }

    #[test]
    fn sealing_failure_is_an_error_and_writes_nothing() {
        struct Broken;
        impl Sealer for Broken {
            fn seal(&self, _: &[u8]) -> Result<Vec<u8>, String> {
                Err("keystore unavailable".into())
            }
            fn open(&self, _: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
                Err("keystore unavailable".into())
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("identity.sealed");
        assert!(load_or_create_sealed_identity(&path, &Broken).is_err());
        assert!(!path.exists());
    }
}
