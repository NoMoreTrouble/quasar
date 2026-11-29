//! Quasar agent daemon.
//!
//! Milestone 0 skeleton: it parses the command line, sets up logging and
//! reports its build information. Metrics collection and the network API
//! arrive in Milestone 1 (see `PROGRESS.md`).
#![forbid(unsafe_code)]

use clap::{Parser, Subcommand};
use quasar_core::protocol::PROTOCOL_VERSION;
use quasar_security::DeviceIdentity;
use tracing_subscriber::EnvFilter;

/// Quasar agent: network task manager daemon.
#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Print build and protocol information.
    Info,
    /// Generate a throw-away device identity and print its fingerprint
    /// (debug helper; persistent identities arrive in Milestone 3).
    Fingerprint,
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .with_writer(std::io::stderr)
        .init();

    match Cli::parse().command.unwrap_or(Command::Info) {
        Command::Info => {
            tracing::info!(
                version = env!("CARGO_PKG_VERSION"),
                protocol = PROTOCOL_VERSION,
                "quasar-agent (milestone 0 skeleton)"
            );
        }
        Command::Fingerprint => match DeviceIdentity::generate() {
            Ok(id) => {
                tracing::info!(fingerprint = %id.fingerprint(), "generated ephemeral identity");
            }
            Err(e) => {
                tracing::error!(error = %e, "system RNG unavailable");
                std::process::exit(1);
            }
        },
    }
}
