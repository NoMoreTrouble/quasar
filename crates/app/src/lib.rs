//! `quasar-app`: the Quasar client app shared by desktop and Android.
//!
//! The Slint event loop owns the UI thread; [`net`] runs the network thread
//! (encrypted sessions, pairing, discovery). They talk through events
//! (`invoke_from_event_loop`) and commands (mpsc). Each platform crate only
//! provides a [`Platform`] (configuration directory, device identity, device
//! name) and calls [`run`].
#![forbid(unsafe_code)]

pub mod config;
mod net;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::net::SocketAddr;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use quasar_core::auth::Role;
use quasar_core::containers::{ContainerId, ContainerInfo, ContainerOp, ContainerState};
use quasar_core::layout::LayoutDoc;
use quasar_security::DeviceIdentity;
use quasar_security::pairing::PairingCode;
use quasar_ui::{
    ContainerRow, DiscoveredRow, History, LogRow, MainWindow, Metrics, apply_containers,
    apply_host, apply_snapshot, apply_theme, container_summary, layout_items, widgets_model,
};
use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel};
use tokio::sync::mpsc;

#[doc(inline)]
pub use crate::config::ConfigDir;
use crate::config::Prefs;
use crate::net::{Command, Event};

/// Log lines kept in the log pane.
const MAX_LOG_ROWS: usize = 500;

/// UI-thread state.
struct UiState {
    history: History,
    containers: Vec<ContainerInfo>,
    logs: VecDeque<LogRow>,
    prefs: Rc<RefCell<Prefs>>,
    config: ConfigDir,
    cmd: mpsc::UnboundedSender<Command>,
}

thread_local! {
    static STATE: RefCell<Option<UiState>> = const { RefCell::new(None) };
}

fn with_state<R>(f: impl FnOnce(&mut UiState) -> R) -> Option<R> {
    STATE.with_borrow_mut(|s| s.as_mut().map(f))
}

/// What a platform provides to the shared app.
pub struct Platform {
    /// Where preferences, themes and layouts live.
    pub config: ConfigDir,
    /// This device's long-term identity, already loaded from secure storage.
    pub identity: DeviceIdentity,
    /// The name this device announces to agents during pairing.
    pub device_name: String,
    /// Touch-first device: taller bar, dialogs at the top (keyboard).
    pub touch: bool,
}

/// Builds the main window, starts the network thread and runs the event loop
/// until the window is closed.
///
/// # Errors
/// The window or the network thread could not be created.
pub fn run(platform: Platform) -> anyhow::Result<()> {
    let Platform {
        config,
        identity,
        device_name,
        touch,
    } = platform;
    tracing::info!(fingerprint = %identity.fingerprint(), "device identity");
    let prefs = Rc::new(RefCell::new(config.load_prefs()));
    let themes = config.themes();
    let layout = Rc::new(config.layout(&prefs.borrow().layout));

    let ui = MainWindow::new()?;
    ui.set_version(env!("CARGO_PKG_VERSION").into());
    ui.set_touch(touch);
    setup_themes(&ui, &themes, &prefs, &config);
    refresh_hosts(&ui, &prefs.borrow());

    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel::<Command>();
    STATE.with_borrow_mut(|s| {
        *s = Some(UiState {
            history: History::default(),
            containers: Vec::new(),
            logs: VecDeque::new(),
            prefs: Rc::clone(&prefs),
            config: config.clone(),
            cmd: cmd_tx.clone(),
        });
    });
    let weak = ui.as_weak();
    let deliver: net::Deliver = Arc::new(move |event| {
        let weak = weak.clone();
        slint::invoke_from_event_loop(move || {
            if let Some(ui) = weak.upgrade() {
                handle_event(&ui, event);
            }
        })
        .is_ok()
    });
    net::spawn(deliver, Arc::new(identity), device_name, cmd_rx)?;

    wire_callbacks(&ui, &layout, &prefs, &config, &cmd_tx);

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

    if let Some(host) = prefs.borrow().active_host().cloned() {
        let _ = cmd_tx.send(Command::Connect(host));
    } else {
        ui.global::<Metrics<'_>>()
            .set_status("no agent paired: click “+ Agent”".into());
    }

    ui.show()?;
    relayout(
        &ui,
        &layout,
        ui.get_content_width(),
        ui.get_content_height(),
    );
    if prefs.borrow().hosts.is_empty() {
        ui.invoke_open_pairing();
    }
    ui.run()?;
    Ok(())
}

fn wire_callbacks(
    ui: &MainWindow,
    layout: &Rc<LayoutDoc>,
    prefs: &Rc<RefCell<Prefs>>,
    config: &ConfigDir,
    cmd_tx: &mpsc::UnboundedSender<Command>,
) {
    {
        let weak = ui.as_weak();
        let layout = Rc::clone(layout);
        ui.on_relayout(move |w, h| {
            if let Some(ui) = weak.upgrade() {
                relayout(&ui, &layout, w, h);
            }
        });
    }
    {
        let prefs = Rc::clone(prefs);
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
            match (parse_addr(addr.as_str()), PairingCode::parse(code.as_str())) {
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
    {
        let tx = cmd_tx.clone();
        let weak = ui.as_weak();
        ui.on_container_action(move |id, op| {
            let (Some(container), Some(op)) =
                (ContainerId::parse(id.as_str()), parse_op(op.as_str()))
            else {
                return;
            };
            if let Some(ui) = weak.upgrade() {
                ui.set_action_status(format!("{}…", op.as_str()).into());
            }
            let _ = tx.send(Command::Action { container, op });
        });
    }
    {
        let tx = cmd_tx.clone();
        ui.on_confirm_answer(move |yes| {
            let _ = tx.send(Command::Confirm(yes));
        });
    }
    {
        let tx = cmd_tx.clone();
        let weak = ui.as_weak();
        ui.on_logs_open(move |id, name| {
            let Some(container) = ContainerId::parse(id.as_str()) else {
                return;
            };
            with_state(|s| s.logs.clear());
            if let Some(ui) = weak.upgrade() {
                ui.set_log_rows(ModelRc::from(Rc::new(VecModel::<LogRow>::default())));
                ui.set_logs_title(name);
            }
            let _ = tx.send(Command::FollowLogs(container));
        });
    }
    {
        let tx = cmd_tx.clone();
        let weak = ui.as_weak();
        ui.on_logs_close(move || {
            if let Some(ui) = weak.upgrade() {
                ui.set_logs_title(SharedString::new());
            }
            let _ = tx.send(Command::StopLogs);
        });
    }
}

fn parse_op(s: &str) -> Option<ContainerOp> {
    Some(match s {
        "start" => ContainerOp::Start,
        "stop" => ContainerOp::Stop,
        "restart" => ContainerOp::Restart,
        "pause" => ContainerOp::Pause,
        "unpause" => ContainerOp::Unpause,
        "kill" => ContainerOp::Kill,
        "remove" => ContainerOp::Remove,
        _ => return None,
    })
}

fn parse_addr(s: &str) -> Option<SocketAddr> {
    let s = s.trim();
    s.parse().ok().or_else(|| format!("{s}:7878").parse().ok())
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

fn role_index(role: Role) -> i32 {
    match role {
        Role::Viewer => 0,
        Role::Operator => 1,
        Role::Admin => 2,
    }
}

fn container_rows(list: &[ContainerInfo]) -> Vec<ContainerRow> {
    list.iter()
        .map(|c| ContainerRow {
            id: c.id.to_string().into(),
            name: c.name.as_str().into(),
            image: c.image.as_str().into(),
            summary: container_summary(c).into(),
            running: c.state == ContainerState::Running,
            paused: c.state == ContainerState::Paused,
        })
        .collect()
}

fn handle_event(ui: &MainWindow, event: Event) {
    let metrics = ui.global::<Metrics<'_>>();
    match event {
        Event::Connected(host, role) => {
            with_state(|s| {
                s.history.clear();
                s.containers.clear();
            });
            apply_host(ui, &host);
            ui.set_role(role_index(role));
            metrics.set_connected(true);
            metrics.set_status(format!("connected as {}", role.as_str()).into());
        }
        Event::Snapshot(snap) => {
            with_state(|s| {
                s.history.record(&snap);
                apply_snapshot(ui, &snap, &s.history);
            });
        }
        Event::Containers(list) => {
            apply_containers(ui, &list);
            ui.set_docker_available(list.available);
            ui.set_container_rows(ModelRc::from(Rc::new(VecModel::from(container_rows(
                &list.containers,
            )))));
            with_state(|s| s.containers = list.containers);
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
            with_state(|s| {
                s.prefs.borrow_mut().remember(host.clone());
                save(&s.config, &s.prefs.borrow());
                refresh_hosts(ui, &s.prefs.borrow());
                let _ = s.cmd.send(Command::Connect(host));
            });
        }
        Event::PairFailed(why) => {
            ui.set_pairing_busy(false);
            ui.set_pair_status(why.into());
        }
        Event::AskConfirm { container, op } => {
            let name = with_state(|s| {
                s.containers
                    .iter()
                    .find(|c| c.id == container)
                    .map(|c| c.name.clone())
            })
            .flatten()
            .unwrap_or_else(|| container.short());
            let what = match op {
                ContainerOp::Remove => "remove the container (its volumes are kept)",
                _ => "kill the container immediately (SIGKILL)",
            };
            ui.set_confirm_text(format!("Do you really want to {what} “{name}”?").into());
            ui.invoke_ask_confirm();
        }
        Event::ActionStatus(text) => ui.set_action_status(text.into()),
        Event::Logs(lines) => {
            let rows = with_state(|s| {
                for l in lines {
                    if s.logs.len() == MAX_LOG_ROWS {
                        s.logs.pop_front();
                    }
                    s.logs.push_back(LogRow {
                        stderr: l.stderr,
                        text: l.text.into(),
                    });
                }
                s.logs.iter().cloned().collect::<Vec<_>>()
            })
            .unwrap_or_default();
            ui.set_log_rows(ModelRc::from(Rc::new(VecModel::from(rows))));
        }
    }
}
