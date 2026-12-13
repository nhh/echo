//! echo-client: der Sprachchat-Client fuer Windows, Linux und macOS.
//!
//! `echo-client [--data <ordner>] [--shot bild.png [--view chat|getrennt|verbinden|hostschluessel|einstellungen|bildschirm|schmal|andocken|kanal|bannen|dateien|dateien-laden|dateien-leer|galerie|reagieren|emojis|timeline|thread|timeline-fotos|ziehen-kanal|ziehen-dateien] [--dark] [--size BxH]]`

// Ohne Konsolenfenster, ausser im Debug-Build (Meldungen beim Entwickeln).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
// --selftest berichtet auf der Konsole.
#![allow(clippy::print_stdout)]

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use anyhow::{Context as _, anyhow};
use clap::Parser;
use echo_client::paths::ClientPaths;
use echo_client::screen::LiveScreen;
use echo_client::shot::{self, Shot, View};
use echo_client::ui::ClientView;
use echo_client::voice::{LiveVoice, WakeCell};
use echo_client::{selftest, start};
use echo_core::{ChatImageCache, ChatImageLoader};
use gpui_kit::{
    App, AppContext as _, Bounds, TaskExt as _, TitlebarOptions, WindowBounds, WindowOptions, px,
    size,
};
use tokio::sync::Notify;

#[derive(Debug, Parser)]
#[command(
    name = "echo-client",
    version,
    about = "Der Sprachchat-Client von echo"
)]
struct Args {
    /// Datenordner statt des Profils (%AppData%\echo bzw. ~/.config/echo).
    #[arg(long)]
    data: Option<PathBuf>,

    /// Mit erfundenen Daten als PNG zeichnen und beenden.
    #[arg(long)]
    shot: Option<PathBuf>,

    /// Was --shot zeigt: chat, getrennt, verbinden, hostschluessel, einstellungen oder bildschirm.
    #[arg(long, default_value = "chat", value_parser = parse_view)]
    view: View,

    /// Dunkel statt hell (nur --shot; das Fenster folgt Einstellung und System).
    #[arg(long)]
    dark: bool,

    /// Logische Groesse fuer --shot, etwa 1280x800.
    #[arg(long, default_value = "1280x800", value_parser = parse_size)]
    size: (f32, f32),

    /// Mikrofon, Lautsprecher und Bildschirmaufnahme pruefen und beenden.
    #[arg(long)]
    selftest: bool,
}

fn parse_view(value: &str) -> Result<View, String> {
    View::parse(value).ok_or_else(|| {
        let names: Vec<_> = View::ALL.iter().map(|v| v.name()).collect();
        format!("eins von {} erwartet", names.join(", "))
    })
}

/// „1280x800“; beide Kanten zwischen 200 und 8000.
fn parse_size(value: &str) -> Result<(f32, f32), String> {
    let edge = |v: &str| {
        v.trim()
            .parse::<f32>()
            .ok()
            .filter(|v| (200.0..=8000.0).contains(v))
    };
    value
        .split_once(['x', '×'])
        .and_then(|(w, h)| Some((edge(w)?, edge(h)?)))
        .ok_or_else(|| format!("BxH erwartet, nicht „{value}“"))
}

fn main() -> ExitCode {
    let args = Args::parse();
    match run(&args) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("echo-client: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &Args) -> anyhow::Result<ExitCode> {
    if args.selftest {
        let report = echo_devices::selftest::selftest();
        println!("{}", selftest::describe(&report));
        return Ok(if report.ok() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        });
    }
    if let Some(path) = &args.shot {
        shot::run(Shot {
            path: path.clone(),
            view: args.view,
            dark: args.dark,
            size: args.size,
        })
        .with_context(|| format!("{} nicht schreibbar", path.display()))?;
        return Ok(ExitCode::SUCCESS);
    }
    let paths = match &args.data {
        Some(root) => ClientPaths::in_folder(root),
        None => {
            ClientPaths::from_profile().ok_or_else(|| anyhow!("Profilordner nicht gefunden"))?
        }
    };
    let runtime = tokio::runtime::Runtime::new().context("tokio")?;
    // Session und Ton wecken die Ansicht ueber denselben Wecker.
    let notify = Arc::new(Notify::new());
    let wake = WakeCell::new();
    let to_notify = Arc::clone(&notify);
    wake.set(Box::new(move || to_notify.notify_one()));
    let started = start::open(&paths, runtime.handle().clone(), |session| {
        Box::new(LiveVoice::new(session.clone(), Arc::clone(&wake)))
    })?;
    let session_wake = Arc::clone(&wake);
    started.session.on_change(move || session_wake.wake());
    let screen = LiveScreen::new(
        started.session.clone(),
        runtime.handle().clone(),
        Arc::clone(&wake),
    );
    let images = ChatImageLoader::for_session(
        &started.session,
        ChatImageCache::new(paths.images()),
        runtime.handle().clone(),
    );
    let images_wake = Arc::clone(&wake);
    images.on_change(move || images_wake.wake());
    let client = started
        .client
        .with_screen(Box::new(screen))
        .with_images(images);
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx: &mut App| {
            gpui_kit::init(cx);
            let bounds = Bounds::centered(None, size(px(shot::SIZE.0), px(shot::SIZE.1)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("echo".into()),
                    ..TitlebarOptions::default()
                }),
                ..WindowOptions::default()
            };
            gpui_kit::open_window(options, cx, move |window, cx| {
                let view = cx.new(|cx| ClientView::new(client, window, cx));
                view.update(cx, |v, cx| v.watch(notify, window, cx));
                view
            })
            .detach_and_log_err(cx);
        });
    drop(runtime);
    Ok(ExitCode::SUCCESS)
}
