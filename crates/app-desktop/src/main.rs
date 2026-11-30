//! `quasar`: desktop dashboard for the agents on the LAN.
//!
//! The Slint event loop owns the UI thread. A background thread runs a tokio
//! runtime that keeps an encrypted session with the selected agent
//! (reconnecting with backoff), pairs with new agents and browses the LAN;
//! it talks to the UI through `invoke_from_event_loop` (events) and an mpsc
//! channel (commands).
#![forbid(unsafe_code)]
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod config;
mod identity;

use std::cell::RefCell;
use std::net::SocketAddr;
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use quasar_core::layout::LayoutDoc;
use quasar_core::metrics::{HostInfo, MetricsSnapshot};
use quasar_net::client::{Client, ClientError};
use quasar_net::discovery::{self, DiscoveredAgent};
use quasar_security::pairing::PairingCode;
use quasar_security::{DeviceIdentity, PublicKey};
use quasar_ui::{
    DiscoveredRow, History, MainWindow, Metrics, apply_host, apply_snapshot, apply_theme,
    layout_items, widgets_model,
};
use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel};
use tokio::sync::mpsc;
use tracing_subscriber::EnvFilter;

use crate::config::{ConfigDir, KnownHost, Prefs};

thread_local! {
    /// Sparkline history; lives on the UI thread only.
    static HISTORY: RefCell<History> = RefCell::new(History::default());
}

/// Name this device gives itself when pairing.
fn device_name() -> String {
    std::env::var("HOSTNAME")
        .ok()
        .filter(|h| !h.is_empty())
        .map_or_else(|| "quasar-desktop".to_owned(), |h| format!("{h} (desktop)"))
}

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

/// Commands from the UI thread to the network thread.
enum Command {
    Connect(KnownHost),
    Pair { addr: SocketAddr, code: PairingCode },
    Discover,
}

/// Events from the network thread to the UI thread.
enum Event {
    Connected(Box<HostInfo>),
    Snapshot(Box<MetricsSnapshot>),
    Disconnected(String),
    Discovered(Vec<DiscoveredAgent>),
    Paired(KnownHost),
    PairFailed(String),
}

fn run() -> anyhow::Result<()> {
    let config = ConfigDir::platform().ok_or_else(|| anyhow::anyhow!("no home directory"))?;
    let (identity, origin) = identity::load(config.root())?;
    tracing::info!(fingerprint = %identity.fingerprint(), ?origin, "device identity");
    let prefs = Rc::new(RefCell::new(config.load_prefs()));
    let themes = config.themes();
    let layout = Rc::new(config.layout(&prefs.borrow().layout));

    let ui = MainWindow::new()?;
    ui.set_version(env!("CARGO_PKG_VERSION").into());
    setup_themes(&ui, &themes, &prefs, &config);
    refresh_hosts(&ui, &prefs.borrow());

    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel::<Command>();
    spawn_network(ui.as_weak(), Arc::new(identity), cmd_rx)?;

    {
        let weak = ui.as_weak();
        let layout = Rc::clone(&layout);
        ui.on_relayout(move |w, h| {
            if let Some(ui) = weak.upgrade() {
                relayout(&ui, &layout, w, h);
            }
        });
    }
    {
        let prefs = Rc::clone(&prefs);
        let config = config.clone();
        let tx = cmd_tx.clone();
        ui.on_host_selected(move |i| {
            let host = usize::try_from(i)
                .ok()
                .and_then(|i| prefs.borrow().hosts.get(i).cloned());
            if let Some(host) = host {
                prefs.borrow_mut().active = Some(host.key.clone());
                save(&config, &prefs.borrow());
                let _ = tx.send(Command::Connect(host));
            }
        });
    }
    {
        let tx = cmd_tx.clone();
        ui.on_pair_dialog_opened(move || {
            let _ = tx.send(Command::Discover);
        });
    }
    {
        let weak = ui.as_weak();
        let tx = cmd_tx.clone();
        ui.on_pair_requested(move |addr, code| {
            let Some(ui) = weak.upgrade() else { return };
            let addr = parse_addr(addr.as_str());
            let code = PairingCode::parse(code.as_str());
            match (addr, code) {
                (Some(addr), Some(code)) => {
                    ui.set_pairing_busy(true);
                    ui.set_pair_status("Pairing…".into());
                    let _ = tx.send(Command::Pair { addr, code });
                }
                (None, _) => ui.set_pair_status("Invalid address (host:port).".into()),
                (_, None) => ui.set_pair_status("The code has 6 digits.".into()),
            }
        });
    }

    // Wall clock.
    let clock = Timer::default();
    {
        let weak = ui.as_weak();
        let tick = move || {
            if let Some(ui) = weak.upgrade() {
                let now = jiff::ZonedDateTime::now().strftime("%H:%M:%S").to_string();
                ui.global::<Metrics<'_>>().set_clock(now.into());
            }
        };
        tick();
        clock.start(TimerMode::Repeated, Duration::from_secs(1), tick);
    }

    // Events from the network thread.
    EVENTS.with(|e| {
        *e.borrow_mut() = Some(EventCtx {
            prefs: Rc::clone(&prefs),
            config: config.clone(),
            cmd: cmd_tx.clone(),
        });
    });

    if let Some(host) = prefs.borrow().active_host().cloned() {
        let _ = cmd_tx.send(Command::Connect(host));
    } else {
        ui.global::<Metrics<'_>>()
            .set_status("no agent paired: click “+ Agent”".into());
    }

    ui.show()?;
    let size = ui.window().size().to_logical(ui.window().scale_factor());
    relayout(&ui, &layout, size.width, size.height - 36.0);
    if prefs.borrow().hosts.is_empty() {
        ui.invoke_open_pairing();
    }
    ui.run()?;
    Ok(())
}

/// UI-thread context used when handling network events.
struct EventCtx {
    prefs: Rc<RefCell<Prefs>>,
    config: ConfigDir,
    cmd: mpsc::UnboundedSender<Command>,
}

thread_local! {
    static EVENTS: RefCell<Option<EventCtx>> = const { RefCell::new(None) };
}

fn parse_addr(s: &str) -> Option<SocketAddr> {
    let s = s.trim();
    s.parse()
        .ok()
        .or_else(|| format!("{s}:{}", 7878).parse().ok())
}

fn save(config: &ConfigDir, prefs: &Prefs) {
    if let Err(e) = config.save_prefs(prefs) {
        tracing::warn!(error = %e, "cannot save preferences");
    }
}

fn setup_themes(
    ui: &MainWindow,
    themes: &[quasar_core::theme::Theme],
    prefs: &Rc<RefCell<Prefs>>,
    config: &ConfigDir,
) {
    let names: Vec<SharedString> = themes.iter().map(|t| t.name.as_str().into()).collect();
    ui.set_theme_names(ModelRc::from(Rc::new(VecModel::from(names))));
    let index = themes
        .iter()
        .position(|t| t.name == prefs.borrow().theme)
        .unwrap_or(0);
    ui.set_theme_index(i32::try_from(index).unwrap_or(0));
    if let Some(t) = themes.get(index) {
        apply_theme(ui, t);
    }
    let weak = ui.as_weak();
    let prefs = Rc::clone(prefs);
    let config = config.clone();
    let themes = themes.to_vec();
    ui.on_theme_selected(move |i| {
        let (Some(ui), Some(t)) = (
            weak.upgrade(),
            usize::try_from(i).ok().and_then(|i| themes.get(i)),
        ) else {
            return;
        };
        apply_theme(&ui, t);
        prefs.borrow_mut().theme.clone_from(&t.name);
        save(&config, &prefs.borrow());
    });
}

fn refresh_hosts(ui: &MainWindow, prefs: &Prefs) {
    let names: Vec<SharedString> = prefs.hosts.iter().map(|h| h.name.as_str().into()).collect();
    ui.set_host_names(ModelRc::from(Rc::new(VecModel::from(names))));
    let index = prefs
        .active
        .as_ref()
        .and_then(|k| prefs.hosts.iter().position(|h| &h.key == k))
        .map_or(-1, |i| i32::try_from(i).unwrap_or(-1));
    ui.set_host_index(index);
}

fn relayout(ui: &MainWindow, layout: &LayoutDoc, width: f32, height: f32) {
    let items = layout_items(layout, width, height, ui.window().scale_factor());
    ui.set_widgets(widgets_model(items));
}

fn deliver(weak: &slint::Weak<MainWindow>, event: Event) -> bool {
    let weak = weak.clone();
    slint::invoke_from_event_loop(move || {
        if let Some(ui) = weak.upgrade() {
            handle_event(&ui, event);
        }
    })
    .is_ok()
}

fn handle_event(ui: &MainWindow, event: Event) {
    let metrics = ui.global::<Metrics<'_>>();
    match event {
        Event::Connected(host) => {
            HISTORY.with_borrow_mut(History::clear);
            apply_host(ui, &host);
            metrics.set_connected(true);
            metrics.set_status("connected".into());
        }
        Event::Snapshot(s) => {
            HISTORY.with_borrow_mut(|h| {
                h.record(&s);
                apply_snapshot(ui, &s, h);
            });
        }
        Event::Disconnected(why) => {
            metrics.set_connected(false);
            metrics.set_status(why.into());
        }
        Event::Discovered(agents) => {
            let rows: Vec<DiscoveredRow> = agents
                .iter()
                .filter_map(|a| {
                    a.addresses.first().map(|addr| DiscoveredRow {
                        name: a.name.as_str().into(),
                        address: addr.to_string().into(),
                        key_id: a.key_id.as_str().into(),
                    })
                })
                .collect();
            ui.set_discovered(ModelRc::from(Rc::new(VecModel::from(rows))));
        }
        Event::Paired(host) => {
            ui.set_pairing_busy(false);
            ui.set_pair_status(format!("Paired with {}.", host.name).into());
            EVENTS.with_borrow(|ctx| {
                if let Some(ctx) = ctx {
                    ctx.prefs.borrow_mut().remember(host.clone());
                    save(&ctx.config, &ctx.prefs.borrow());
                    refresh_hosts(ui, &ctx.prefs.borrow());
                    let _ = ctx.cmd.send(Command::Connect(host));
                }
            });
        }
        Event::PairFailed(why) => {
            ui.set_pairing_busy(false);
            ui.set_pair_status(why.into());
        }
    }
}

fn spawn_network(
    weak: slint::Weak<MainWindow>,
    identity: Arc<DeviceIdentity>,
    cmd_rx: mpsc::UnboundedReceiver<Command>,
) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("quasar-net".into())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    tracing::error!(error = %e, "cannot start the network runtime");
                    return;
                }
            };
            rt.block_on(network_loop(weak, identity, cmd_rx));
        })
        .map(|_| ())
}

async fn network_loop(
    weak: slint::Weak<MainWindow>,
    identity: Arc<DeviceIdentity>,
    mut cmd_rx: mpsc::UnboundedReceiver<Command>,
) {
    let mut current: Option<KnownHost> = None;
    let mut backoff = Duration::from_secs(1);
    loop {
        let Some(host) = current.clone() else {
            match cmd_rx.recv().await {
                Some(cmd) => current = handle_command(cmd, &weak, &identity, current),
                None => return,
            }
            continue;
        };
        tokio::select! {
            result = session(&weak, &identity, &host) => {
                match result {
                    Ok(()) => return, // UI gone
                    Err(e) => {
                        tracing::info!(host = %host.name, error = %e, "agent session ended");
                        let msg = match &e {
                            ClientError::Rejected(quasar_core::protocol::ErrorCode::NotPaired) => {
                                format!("{}: this device is no longer paired", host.name)
                            }
                            ClientError::AgentKeyMismatch { .. } => {
                                format!("{}: agent key changed — possible impersonation", host.name)
                            }
                            _ => format!("{} unreachable — retrying", host.name),
                        };
                        if !deliver(&weak, Event::Disconnected(msg)) {
                            return;
                        }
                    }
                }
                // Back off, but react to commands meanwhile.
                tokio::select! {
                    () = tokio::time::sleep(backoff) => {
                        backoff = (backoff * 2).min(Duration::from_secs(10));
                    }
                    cmd = cmd_rx.recv() => match cmd {
                        Some(cmd) => {
                            current = handle_command(cmd, &weak, &identity, current);
                            backoff = Duration::from_secs(1);
                        }
                        None => return,
                    },
                }
            }
            cmd = cmd_rx.recv() => match cmd {
                Some(cmd) => {
                    current = handle_command(cmd, &weak, &identity, current);
                    backoff = Duration::from_secs(1);
                }
                None => return,
            },
        }
    }
}

/// Handles a command; returns the host to stay connected to.
fn handle_command(
    cmd: Command,
    weak: &slint::Weak<MainWindow>,
    identity: &Arc<DeviceIdentity>,
    current: Option<KnownHost>,
) -> Option<KnownHost> {
    match cmd {
        Command::Connect(host) => Some(host),
        Command::Discover => {
            let weak = weak.clone();
            tokio::task::spawn_blocking(move || match discovery::browse(Duration::from_secs(3)) {
                Ok(found) => {
                    deliver(&weak, Event::Discovered(found));
                }
                Err(e) => tracing::warn!(error = %e, "LAN discovery failed"),
            });
            current
        }
        Command::Pair { addr, code } => {
            let weak = weak.clone();
            let identity = Arc::clone(identity);
            tokio::spawn(async move {
                let event = match Client::pair(addr, &identity, &code, &device_name()).await {
                    Ok((key, role)) => {
                        // Fetch the host name over a normal, pinned session.
                        let name = match Client::connect(addr, &identity, Some(key), &device_name())
                            .await
                        {
                            Ok(c) => c.host().hostname.clone(),
                            Err(_) => addr.to_string(),
                        };
                        tracing::info!(%addr, agent = %key.fingerprint(), role = role.as_str(), "paired");
                        Event::Paired(KnownHost {
                            name,
                            addr,
                            key: key.to_hex(),
                        })
                    }
                    Err(e) => Event::PairFailed(pair_error_text(&e)),
                };
                deliver(&weak, event);
            });
            current
        }
    }
}

fn pair_error_text(e: &ClientError) -> String {
    use quasar_core::protocol::ErrorCode;
    match e {
        ClientError::Rejected(ErrorCode::PairingClosed) => {
            "No pairing window open: run `quasar-agent pair` on the agent.".into()
        }
        ClientError::Rejected(ErrorCode::PairingFailed) | ClientError::Pairing(_) => {
            "Wrong code (or someone is interfering). Try again.".into()
        }
        ClientError::Timeout | ClientError::Transport(_) => "Agent unreachable.".into(),
        other => format!("Pairing failed: {other}"),
    }
}

/// One session; `Ok` means the UI has gone away and we should stop.
async fn session(
    weak: &slint::Weak<MainWindow>,
    identity: &DeviceIdentity,
    host: &KnownHost,
) -> Result<(), ClientError> {
    let pinned = PublicKey::from_hex(&host.key);
    let mut client = Client::connect(host.addr, identity, pinned, &device_name()).await?;
    if !deliver(weak, Event::Connected(Box::new(client.host().clone()))) {
        return Ok(());
    }
    client.subscribe(Duration::from_secs(1)).await?;
    loop {
        let snap = client.next_metrics().await?;
        if !deliver(weak, Event::Snapshot(Box::new(snap))) {
            return Ok(());
        }
    }
}
