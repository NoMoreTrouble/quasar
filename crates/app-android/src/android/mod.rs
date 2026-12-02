//! Android entry point.

mod bridge;
mod logcat;

use anyhow::Context as _;
use quasar_app::{ConfigDir, Platform};
use quasar_security::store::{SealedOrigin, load_or_create_sealed_identity};
use slint::android::AndroidApp;

use self::bridge::Bridge;

/// File (in the app's private storage) holding the Keystore-sealed identity.
const SEALED_IDENTITY: &str = "identity.sealed";

/// Called by `android-activity` on its own thread once the activity exists.
// SAFETY: the symbol must keep this exact name: `android-activity` looks it up
// when the native library is loaded. Nothing else exports `android_main`.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    logcat::init();
    if let Err(e) = run(app) {
        tracing::error!("{e:#}");
    }
}

fn run(app: AndroidApp) -> anyhow::Result<()> {
    let data = app
        .internal_data_path()
        .context("the app has no private storage")?;
    let bridge = Bridge::new(&app);

    let (identity, origin) = load_or_create_sealed_identity(&data.join(SEALED_IDENTITY), &bridge)
        .context("cannot load the device identity")?;
    match origin {
        SealedOrigin::Existing => {}
        SealedOrigin::Created => tracing::info!("new device identity created"),
        SealedOrigin::Replaced(why) => tracing::warn!(
            %why,
            "the stored identity could not be unsealed: a new one was created, pair again"
        ),
    }
    tracing::info!(storage = %bridge.key_security_level(), "identity wrapping key");

    if let Err(e) = bridge.set_multicast(true) {
        tracing::warn!(error = %e, "no multicast lock: LAN discovery may not work");
    }
    let device_name = format!("{} (android)", bridge.device_name());

    slint::android::init(app).map_err(|e| anyhow::anyhow!("cannot start Slint: {e}"))?;
    let result = quasar_app::run(Platform {
        config: ConfigDir::new(data),
        identity,
        device_name,
        touch: true,
    });
    let _ = bridge.set_multicast(false);
    result
}
