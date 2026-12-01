//! `quasar-agent`: the agent daemon, its local administration commands and a
//! debug client.
#![forbid(unsafe_code)]

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use anyhow::{Context, bail};
use clap::{Parser, Subcommand};
use quasar_agent::client::Client;
use quasar_agent::collector::{MetricsSource, SysinfoCollector};
use quasar_agent::render::render_text;
use quasar_agent::server::{self, DEFAULT_PORT, ServerConfig};
use quasar_core::auth::Role;
use quasar_core::protocol::PROTOCOL_VERSION;
use quasar_net::discovery;
use quasar_security::PublicKey;
use quasar_security::pairing::PairingCode;
use quasar_security::store::{PairingWindow, PeerStore, StatePaths, load_or_create_identity};
use serde::{Deserialize, Serialize};
use tracing_subscriber::EnvFilter;

const DEFAULT_LISTEN: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), DEFAULT_PORT);
const DEFAULT_TARGET: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), DEFAULT_PORT);

/// Quasar agent: network task manager daemon.
#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {
    /// Agent state directory (identity key, paired devices, pairing window).
    /// Default: the platform data directory, e.g. `~/.local/share/quasar`.
    #[arg(long, global = true)]
    state_dir: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Run the agent.
    Run {
        /// Address to listen on. Only LAN peers are accepted whatever the address.
        #[arg(long, default_value_t = DEFAULT_LISTEN)]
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
        /// Do not announce the agent over mDNS.
        #[arg(long)]
        no_mdns: bool,
    },
    /// Open a pairing window and print the one-time code.
    Pair {
        /// Role granted to the device that pairs.
        #[arg(long, default_value = "viewer", value_parser = parse_role)]
        role: Role,
        /// Validity of the code, in minutes (max 10).
        #[arg(long, default_value_t = 2)]
        minutes: u64,
    },
    /// List, revoke or re-role paired devices.
    Peers {
        #[command(subcommand)]
        action: Option<PeersAction>,
    },
    /// Find agents on the LAN via mDNS.
    Discover {
        /// How long to listen, in seconds.
        #[arg(long, default_value_t = 3)]
        seconds: u64,
    },
    /// Debug client: connect to an agent and print its metrics stream.
    Watch {
        /// Agent address.
        #[arg(long, default_value_t = DEFAULT_TARGET)]
        addr: SocketAddr,
        /// Pair first with this code (shown by `quasar-agent pair` on the agent).
        #[arg(long)]
        pair: Option<String>,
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
    /// Print build, protocol and identity information.
    Info,
}

#[derive(Debug, Subcommand)]
enum PeersAction {
    /// List paired devices (default).
    List,
    /// Remove a device (selected by fingerprint prefix).
    Revoke {
        /// Fingerprint prefix (e.g. `1A2B-3C4D` or `1a2b3c4d`).
        fingerprint: String,
    },
    /// Change a device's role.
    Role {
        /// Fingerprint prefix.
        fingerprint: String,
        /// New role.
        #[arg(value_parser = parse_role)]
        role: Role,
    },
}

fn parse_role(s: &str) -> Result<Role, String> {
    Role::parse(s).ok_or_else(|| format!("unknown role `{s}` (viewer, operator, admin)"))
}

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .with_writer(std::io::stderr)
        .init();
    let cli = Cli::parse();
    match run(cli.state_dir, cli.command.unwrap_or(Command::Info)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!("{e:#}");
            ExitCode::FAILURE
        }
    }
}

fn state_paths(dir: Option<PathBuf>) -> anyhow::Result<StatePaths> {
    let dir = match dir {
        Some(d) => d,
        None => directories::ProjectDirs::from("dev", "quasar", "Quasar")
            .context("no home directory: pass --state-dir")?
            .data_dir()
            .to_path_buf(),
    };
    Ok(StatePaths::new(dir))
}

fn run(state_dir: Option<PathBuf>, command: Command) -> anyhow::Result<()> {
    let paths = state_paths(state_dir)?;
    match command {
        Command::Run {
            listen,
            sample_ms,
            max_connections,
            top,
            no_mdns,
        } => run_agent(&paths, listen, sample_ms, max_connections, top, no_mdns),
        Command::Pair { role, minutes } => {
            let identity = load_or_create_identity(&paths.identity())?;
            let (window, code) = PairingWindow::open(role, minutes)?;
            window.save(&paths.pairing())?;
            output(&format!(
                "Pairing code: {}\nValid for {} min, single use, role: {}.\nAgent fingerprint: {}\n\
                 On the other device: quasar-agent watch --addr <this-host>:{DEFAULT_PORT} --pair {}",
                code.as_str(),
                minutes.clamp(1, 10),
                role.as_str(),
                identity.fingerprint(),
                code.as_str(),
            ));
            Ok(())
        }
        Command::Peers { action } => peers(&paths, action.unwrap_or(PeersAction::List)),
        Command::Discover { seconds } => {
            let found = discovery::browse(Duration::from_secs(seconds.clamp(1, 30)))?;
            if found.is_empty() {
                output("no agents found");
            }
            for a in found {
                let addrs: Vec<String> = a.addresses.iter().map(ToString::to_string).collect();
                output(&format!(
                    "{}  id {}  {}",
                    a.name,
                    a.key_id,
                    addrs.join(", ")
                ));
            }
            Ok(())
        }
        Command::Watch {
            addr,
            pair,
            interval_ms,
            json,
            count,
        } => watch(&paths, addr, pair.as_deref(), interval_ms, json, count),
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
            let identity = load_or_create_identity(&paths.identity())?;
            output(&format!(
                "quasar-agent {}\nprotocol v{PROTOCOL_VERSION}\nstate dir {}\nfingerprint {}",
                env!("CARGO_PKG_VERSION"),
                paths.root().display(),
                identity.fingerprint()
            ));
            Ok(())
        }
    }
}

fn run_agent(
    paths: &StatePaths,
    listen: SocketAddr,
    sample_ms: u64,
    max_connections: u32,
    top: usize,
    no_mdns: bool,
) -> anyhow::Result<()> {
    let identity = load_or_create_identity(&paths.identity())
        .with_context(|| format!("identity in {}", paths.root().display()))?;
    let fingerprint = identity.fingerprint();
    let config = ServerConfig {
        sample_interval: Duration::from_millis(sample_ms),
        max_connections: usize::try_from(max_connections)?,
        ..ServerConfig::default()
    };
    let hostname = sysinfo::System::host_name().unwrap_or_else(|_| "quasar".into());
    let _announcer = if no_mdns {
        None
    } else {
        match discovery::announce(&hostname, &hostname, listen.port(), &fingerprint.short()) {
            Ok(a) => Some(a),
            Err(e) => {
                tracing::warn!(error = %e, "mDNS announcement disabled");
                None
            }
        }
    };
    let paths = paths.clone();
    runtime()?.block_on(async move {
        let engine: Option<std::sync::Arc<dyn quasar_agent::docker::ContainerEngine>> =
            match quasar_agent::docker::BollardEngine::connect().await {
                Ok(e) => {
                    tracing::info!("Docker available");
                    Some(std::sync::Arc::new(e))
                }
                Err(e) => {
                    tracing::warn!(error = %e, "Docker not available: container features disabled");
                    None
                }
            };
        let listener = server::bind(listen).await?;
        server::serve(
            listener,
            identity,
            paths,
            move || SysinfoCollector::new(top),
            engine,
            config,
            shutdown_signal(),
        )
        .await?;
        Ok(())
    })
}

fn peers(paths: &StatePaths, action: PeersAction) -> anyhow::Result<()> {
    let mut store = PeerStore::load(&paths.peers())?;
    let select = |store: &PeerStore, prefix: &str| -> anyhow::Result<PublicKey> {
        match store.find_by_fingerprint(prefix).as_slice() {
            [one] => Ok(one.public_key),
            [] => bail!("no paired device matches `{prefix}`"),
            many => bail!(
                "`{prefix}` matches {} devices: use a longer prefix",
                many.len()
            ),
        }
    };
    match action {
        PeersAction::List => {
            if store.peers.is_empty() {
                output("no paired devices (open a window with `quasar-agent pair`)");
            }
            for p in &store.peers {
                output(&format!(
                    "{}  {:<8}  {}",
                    p.public_key.fingerprint(),
                    p.role.as_str(),
                    p.name
                ));
            }
        }
        PeersAction::Revoke { fingerprint } => {
            let key = select(&store, &fingerprint)?;
            store.remove(&key);
            store.save(&paths.peers())?;
            output(&format!("revoked {}", key.fingerprint()));
        }
        PeersAction::Role { fingerprint, role } => {
            let key = select(&store, &fingerprint)?;
            store.set_role(&key, role);
            store.save(&paths.peers())?;
            output(&format!("{} is now {}", key.fingerprint(), role.as_str()));
        }
    }
    Ok(())
}

/// Agents this CLI has paired with (client side), pinned by key.
#[derive(Debug, Default, Serialize, Deserialize)]
struct KnownAgents {
    agents: Vec<KnownAgent>,
}

#[derive(Debug, Serialize, Deserialize)]
struct KnownAgent {
    addr: SocketAddr,
    key: String,
}

fn watch(
    paths: &StatePaths,
    addr: SocketAddr,
    pair: Option<&str>,
    interval_ms: u64,
    json: bool,
    count: Option<u64>,
) -> anyhow::Result<()> {
    // The CLI has its own client identity, separate from the agent's.
    let identity = load_or_create_identity(&paths.root().join("cli-identity.key"))?;
    let known_path = paths.root().join("cli-known-agents.ron");
    let mut known: KnownAgents = std::fs::read_to_string(&known_path)
        .ok()
        .and_then(|t| ron::from_str(&t).ok())
        .unwrap_or_default();

    runtime()?.block_on(async move {
        if let Some(code) = pair {
            let code = PairingCode::parse(code).context("the pairing code is 6 digits")?;
            let (agent_key, role) =
                Client::pair(addr, &identity, &code, "quasar-agent watch").await?;
            known.agents.retain(|a| a.addr != addr);
            known.agents.push(KnownAgent {
                addr,
                key: agent_key.to_hex(),
            });
            let text = ron::ser::to_string_pretty(&known, ron::ser::PrettyConfig::default())?;
            quasar_security::store::write_private(&known_path, text.as_bytes())?;
            tracing::info!(agent = %agent_key.fingerprint(), role = role.as_str(), "paired");
        }
        let pinned = known
            .agents
            .iter()
            .find(|a| a.addr == addr)
            .and_then(|a| PublicKey::from_hex(&a.key));
        if pinned.is_none() {
            tracing::warn!("agent {addr} is not pinned: pair first with --pair <code>");
        }
        let mut client = Client::connect(addr, &identity, pinned, "quasar-agent watch").await?;
        client.subscribe(Duration::from_millis(interval_ms)).await?;
        let mut n = 0u64;
        loop {
            let snap = client.next_metrics().await?;
            if json {
                output(&serde_json::to_string(&snap)?);
            } else {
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
    })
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
