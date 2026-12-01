//! `quasar`: desktop dashboard for the agents on the LAN.
//!
//! All the app logic lives in `quasar-app`; this binary only sets up logging,
//! loads the identity from the system keyring and names the device.
#![forbid(unsafe_code)]
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod identity;

use std::process::ExitCode;

use quasar_app::{ConfigDir, Platform};
use tracing_subscriber::EnvFilter;

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .with_writer(std::io::stderr)
        .init();
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!("{e:#}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> anyhow::Result<()> {
    let config = ConfigDir::platform().ok_or_else(|| anyhow::anyhow!("no home directory"))?;
    let (identity, origin) = identity::load(config.root())?;
    tracing::info!(?origin, "identity loaded");
    quasar_app::run(Platform {
        config,
        identity,
        device_name: device_name(),
        touch: false,
    })
}

/// Name this device gives itself.
fn device_name() -> String {
    std::env::var("HOSTNAME")
        .ok()
        .filter(|h| !h.is_empty())
        .map_or_else(|| "quasar-desktop".to_owned(), |h| format!("{h} (desktop)"))
}
