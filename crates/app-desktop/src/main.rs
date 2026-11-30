//! `quasar`: desktop dashboard for the local agent.
//!
//! The Slint event loop owns the UI thread; a background thread runs a tokio
//! runtime that keeps a session with the agent (reconnecting with backoff)
//! and hands each snapshot to the UI thread via `invoke_from_event_loop`.
#![forbid(unsafe_code)]
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod config;

use std::cell::RefCell;
use std::net::SocketAddr;
use std::process::ExitCode;
use std::rc::Rc;
use std::time::Duration;

use quasar_core::layout::LayoutDoc;
use quasar_core::metrics::{HostInfo, MetricsSnapshot};
use quasar_net::client::Client;
use quasar_ui::{
    History, MainWindow, Metrics, apply_host, apply_snapshot, apply_theme, layout_items,
    widgets_model,
};
use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel};
use tracing_subscriber::EnvFilter;

use crate::config::ConfigDir;

thread_local! {
    /// Sparkline history; lives on the UI thread only.
    static HISTORY: RefCell<History> = RefCell::new(History::default());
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

fn run() -> anyhow::Result<()> {
    let config = ConfigDir::platform();
    let prefs = config
        .as_ref()
        .map(ConfigDir::load_prefs)
        .unwrap_or_default();
    let themes = config
        .as_ref()
        .map_or_else(|| quasar_core::theme::builtin().into(), ConfigDir::themes);
    let layout = Rc::new(
        config
            .as_ref()
            .map_or_else(quasar_core::layout::default_layout, |c| {
                c.layout(&prefs.layout)
            }),
    );
    let prefs = Rc::new(RefCell::new(prefs));

    let ui = MainWindow::new()?;
    ui.set_version(env!("CARGO_PKG_VERSION").into());
    let names: Vec<SharedString> = themes.iter().map(|t| t.name.as_str().into()).collect();
    ui.set_theme_names(ModelRc::from(Rc::new(VecModel::from(names))));
    let index = themes
        .iter()
        .position(|t| t.name == prefs.borrow().theme)
        .unwrap_or(0);
    ui.set_theme_index(i32::try_from(index).unwrap_or(0));
    if let Some(t) = themes.get(index) {
        apply_theme(&ui, t);
    }

    // Theme picker: apply and persist.
    {
        let weak = ui.as_weak();
        let prefs = Rc::clone(&prefs);
        let config = config.clone();
        ui.on_theme_selected(move |i| {
            let (Some(ui), Some(t)) = (
                weak.upgrade(),
                usize::try_from(i).ok().and_then(|i| themes.get(i)),
            ) else {
                return;
            };
            apply_theme(&ui, t);
            prefs.borrow_mut().theme.clone_from(&t.name);
            if let Some(c) = &config
                && let Err(e) = c.save_prefs(&prefs.borrow())
            {
                tracing::warn!(error = %e, "cannot save preferences");
            }
        });
    }

    // Layout engine on every resize.
    {
        let weak = ui.as_weak();
        let layout = Rc::clone(&layout);
        ui.on_relayout(move |w, h| {
            if let Some(ui) = weak.upgrade() {
                relayout(&ui, &layout, w, h);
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

    spawn_network(ui.as_weak(), prefs.borrow().agent)?;

    ui.show()?;
    let size = ui.window().size().to_logical(ui.window().scale_factor());
    relayout(&ui, &layout, size.width, size.height - 36.0);
    ui.run()?;
    Ok(())
}

fn relayout(ui: &MainWindow, layout: &LayoutDoc, width: f32, height: f32) {
    let items = layout_items(layout, width, height, ui.window().scale_factor());
    ui.set_widgets(widgets_model(items));
}

/// UI-thread updates sent by the network thread.
enum Event {
    Connected(Box<HostInfo>),
    Snapshot(Box<MetricsSnapshot>),
    Disconnected(String),
}

fn deliver(weak: &slint::Weak<MainWindow>, event: Event) -> bool {
    let weak = weak.clone();
    slint::invoke_from_event_loop(move || {
        let Some(ui) = weak.upgrade() else { return };
        let metrics = ui.global::<Metrics<'_>>();
        match event {
            Event::Connected(host) => {
                HISTORY.with_borrow_mut(History::clear);
                apply_host(&ui, &host);
                metrics.set_connected(true);
                metrics.set_status("connected".into());
            }
            Event::Snapshot(s) => {
                HISTORY.with_borrow_mut(|h| {
                    h.record(&s);
                    apply_snapshot(&ui, &s, h);
                });
            }
            Event::Disconnected(why) => {
                metrics.set_connected(false);
                metrics.set_status(why.into());
            }
        }
    })
    .is_ok()
}

fn spawn_network(weak: slint::Weak<MainWindow>, agent: SocketAddr) -> std::io::Result<()> {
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
            rt.block_on(network_loop(weak, agent));
        })
        .map(|_| ())
}

async fn network_loop(weak: slint::Weak<MainWindow>, agent: SocketAddr) {
    let mut backoff = Duration::from_secs(1);
    loop {
        match session(&weak, agent).await {
            Ok(()) => return, // UI gone
            Err(e) => {
                tracing::info!(%agent, error = %e, "agent session ended");
                let msg = format!("agent {agent} unreachable — retrying");
                if !deliver(&weak, Event::Disconnected(msg)) {
                    return;
                }
            }
        }
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(Duration::from_secs(10));
    }
}

/// One session; `Ok` means the UI has gone away and we should stop.
async fn session(weak: &slint::Weak<MainWindow>, agent: SocketAddr) -> anyhow::Result<()> {
    let mut client = Client::connect(agent, "quasar-desktop").await?;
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
