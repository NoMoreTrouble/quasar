//! `quasar-agent`: the agent daemon and its debug CLI.
#![forbid(unsafe_code)]

use std::net::{Ipv4Addr, SocketAddr};
use std::process::ExitCode;
use std::time::Duration;

use clap::{Parser, Subcommand};
use quasar_agent::client::Client;
use quasar_agent::collector::{MetricsSource, SysinfoCollector};
use quasar_agent::render::render_text;
use quasar_agent::server::{self, DEFAULT_PORT, ServerConfig};
use quasar_core::protocol::PROTOCOL_VERSION;
use quasar_security::DeviceIdentity;
use tracing_subscriber::EnvFilter;

const DEFAULT_ADDR: SocketAddr =
    SocketAddr::new(std::net::IpAddr::V4(Ipv4Addr::LOCALHOST), DEFAULT_PORT);

/// Quasar agent: network task manager daemon.
#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Run the agent (loopback only until the encrypted channel lands in M3).
    Run {
        /// Address to listen on; must be a loopback address.
        #[arg(long, default_value_t = DEFAULT_ADDR)]
        listen: SocketAddr,
        /// Sampling interval in milliseconds.
        #[arg(long, default_value_t = 1000, value_parser = clap::value_parser!(u64).range(100..=60_000))]
        sample_ms: u64,
        /// Maximum concurrent sessions.
        #[arg(long, default_value_t = 32, value_parser = clap::value_parser!(u32).range(1..=1024))]
        max_connections: u32,
        /// Number of top processes reported.
        #[arg(long, default_value_t = 15)]
        top: usize,
    },
    /// Connect to an agent and print its metrics stream (debug client).
    Watch {
        /// Agent address.
        #[arg(long, default_value_t = DEFAULT_ADDR)]
        addr: SocketAddr,
        /// Requested interval in milliseconds.
        #[arg(long, default_value_t = 1000)]
        interval_ms: u64,
        /// Print one JSON object per line instead of the text dashboard.
        #[arg(long)]
        json: bool,
        /// Stop after this many snapshots.
        #[arg(long)]
        count: Option<u64>,
    },
    /// Take one local snapshot without any server and print it.
    Snapshot {
        /// Print JSON instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Print build and protocol information.
    Info,
    /// Generate a throw-away device identity and print its fingerprint.
    Fingerprint,
}

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .with_writer(std::io::stderr)
        .init();

    match run(&Cli::parse().command.unwrap_or(Command::Info)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!("{e:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(command: &Command) -> anyhow::Result<()> {
    match *command {
        Command::Run {
            listen,
            sample_ms,
            max_connections,
            top,
        } => {
            let config = ServerConfig {
                sample_interval: Duration::from_millis(sample_ms),
                max_connections: usize::try_from(max_connections)?,
                ..ServerConfig::default()
            };
            runtime()?.block_on(async move {
                let listener = server::bind(listen).await?;
                server::serve(
                    listener,
                    move || SysinfoCollector::new(top),
                    config,
                    shutdown_signal(),
                )
                .await?;
                Ok(())
            })
        }
        Command::Watch {
            addr,
            interval_ms,
            json,
            count,
        } => runtime()?.block_on(async move {
            let mut client = Client::connect(addr, "quasar-agent watch").await?;
            client.subscribe(Duration::from_millis(interval_ms)).await?;
            let mut n = 0u64;
            loop {
                let snap = client.next_metrics().await?;
                if json {
                    output(&serde_json::to_string(&snap)?);
                } else {
                    // Clear the screen and redraw.
                    output(&format!(
                        "\x1b[2J\x1b[H{}",
                        render_text(client.host(), &snap)
                    ));
                }
                n += 1;
                if count.is_some_and(|c| n >= c) {
                    return Ok(());
                }
            }
        }),
        Command::Snapshot { json } => {
            let mut c = SysinfoCollector::new(15);
            std::thread::sleep(
                sysinfo::MINIMUM_CPU_UPDATE_INTERVAL.max(Duration::from_millis(500)),
            );
            let snap = c.sample();
            if json {
                output(&serde_json::to_string_pretty(&serde_json::json!({
                    "host": c.host_info(),
                    "metrics": snap,
                }))?);
            } else {
                output(&render_text(&c.host_info(), &snap));
            }
            Ok(())
        }
        Command::Info => {
            tracing::info!(
                version = env!("CARGO_PKG_VERSION"),
                protocol = PROTOCOL_VERSION,
                "quasar-agent"
            );
            Ok(())
        }
        Command::Fingerprint => {
            let id = DeviceIdentity::generate()?;
            output(&id.fingerprint().to_string());
            Ok(())
        }
    }
}

/// Writes CLI output to stdout (the only place that prints).
#[allow(clippy::print_stdout)]
fn output(s: &str) {
    println!("{s}");
}

fn runtime() -> std::io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
}

async fn shutdown_signal() {
    if let Err(e) = tokio::signal::ctrl_c().await {
        tracing::error!(error = %e, "cannot listen for Ctrl-C; running until killed");
        std::future::pending::<()>().await;
    }
    tracing::info!("shutdown requested");
}
