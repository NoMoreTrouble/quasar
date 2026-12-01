//! The desktop app's device identity: kept in the system keyring (Secret
//! Service / Keychain / Credential Manager), with a private file as fallback
//! when no keyring is available (ADR-0011).

use std::path::Path;

use quasar_security::DeviceIdentity;
use quasar_security::store::load_or_create_identity;
use zeroize::Zeroizing;

const SERVICE: &str = "dev.quasar.Quasar";
const ACCOUNT: &str = "device-identity";

/// Where the identity came from (shown in logs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Origin {
    Keyring,
    File,
}

/// Loads the identity, creating it on first run.
///
/// # Errors
/// Neither the keyring nor the fallback file could be used.
pub(crate) fn load(fallback_dir: &Path) -> anyhow::Result<(DeviceIdentity, Origin)> {
    match from_keyring() {
        Ok(id) => return Ok((id, Origin::Keyring)),
        Err(e) => tracing::warn!(error = %e, "system keyring unavailable; using a private file"),
    }
    let id = load_or_create_identity(&fallback_dir.join("identity.key"))?;
    Ok((id, Origin::File))
}

fn from_keyring() -> anyhow::Result<DeviceIdentity> {
    let entry = keyring::Entry::new(SERVICE, ACCOUNT)?;
    match entry.get_secret() {
        Ok(bytes) => {
            let bytes = Zeroizing::new(bytes);
            let secret: Zeroizing<[u8; 32]> = Zeroizing::new(
                bytes
                    .as_slice()
                    .try_into()
                    .map_err(|_| anyhow::anyhow!("keyring entry is not a 32-byte key"))?,
            );
            Ok(DeviceIdentity::from_secret_bytes(&secret))
        }
        Err(keyring::Error::NoEntry) => {
            let id = DeviceIdentity::generate()?;
            entry.set_secret(id.secret_bytes().as_ref())?;
            Ok(id)
        }
        Err(e) => Err(e.into()),
    }
}
