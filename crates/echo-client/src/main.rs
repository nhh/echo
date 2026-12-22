//! echo-client: der Sprachchat-Client fuer Windows, Linux und macOS.
//!
//! `echo-client [--data <ordner>] [--shot bild.png [--view chat|getrennt|verbinden|hostschluessel|einstellungen|verbindung|netz|bildschirm|kino|kino-auswahl|kino-leer|schmal|andocken|kanal|bannen|dateien|dateien-laden|dateien-leer|galerie|reagieren|emojis|timeline|thread|timeline-fotos|ziehen-kanal|ziehen-dateien|senden] [--dark] [--accent #rrggbb] [--size BxH]]`

// Ohne Konsolenfenster, ausser im Debug-Build (Meldungen beim Entwickeln).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
// --selftest berichtet auf der Konsole.
#![allow(clippy::print_stdout)]

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use anyhow::{Context as _, anyhow};
use clap::Parser;
use echo_client::accent::Accent;
use echo_client::cinema::{CinemaPictureClock, LiveCinema};
use echo_client::cli::{self, parse_accent, parse_lang, parse_size, parse_view};
use echo_client::clip::{LiveClips, PictureClocks};
use echo_client::paths::ClientPaths;
use echo_client::radio::LiveRadio;
use echo_client::screen::LiveScreen;
use echo_client::shot::{self, Shot, View};
use echo_client::ui::ClientView;
use echo_client::update::LiveUpdater;
use echo_client::voice::{LiveVoice, WakeCell};
use echo_client::vpn::{LiveVpn, helper};
use echo_client::{locale, selftest, start};
use echo_core::{ChatImageCache, ChatImageLoader};
use gpui_kit::component::TitleBar;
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

    /// Akzentfarbe fuer --shot, etwa #8b1a32; sichtbar nur mit --dark.
    #[arg(long, value_parser = parse_accent)]
    accent: Option<Accent>,

    /// Sprache statt der des Systems: de, en, es, fr, it, nl oder pt-BR.
    #[arg(long, value_parser = parse_lang)]
    lang: Option<&'static str>,

    /// Logische Groesse fuer --shot, etwa 1280x800.
    #[arg(long, default_value = "1280x800", value_parser = parse_size)]
    size: (f32, f32),

    /// Mikrofon, Lautsprecher und Bildschirmaufnahme pruefen und beenden.
    #[arg(long)]
    selftest: bool,

    /// Nach dem Start mit der letzten Adresse verbinden; so startet ein Update neu.
    #[arg(long)]
    reconnect: bool,

    /// Als Prozess mit dem Netzwerkadapter laufen; so startet echo sich selbst (echo-392).
    #[arg(long, hide = true)]
    vpn_helper: Option<String>,
}

fn main() -> ExitCode {
    // Vor dem Lesen der Kommandozeile, damit auch ihre Fehler in der
    // Sprache des Systems erscheinen.
    locale::set(locale::from_system());
    let args = Args::parse();
    if let Some(lang) = args.lang {
        locale::set(lang);
    }
    match run(&args) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("echo-client: {e:#}");
            ExitCode::FAILURE
        }
    }
}

/// Alles, was ohne das Hauptfenster auskommt; `None`, wenn es gebraucht wird.
fn run_without_window(args: &Args) -> anyhow::Result<Option<ExitCode>> {
    if let Some(pipe) = &args.vpn_helper {
        helper::run(pipe)?;
        return Ok(Some(ExitCode::SUCCESS));
    }
    if args.selftest {
        let report = echo_devices::selftest::selftest();
        println!("{}", selftest::describe(&report));
        return Ok(Some(if report.ok() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        }));
    }
    if let Some(path) = &args.shot {
        shot::run(Shot {
            path: path.clone(),
            view: args.view,
            dark: args.dark,
            accent: args.accent,
            size: args.size,
        })
        .with_context(|| cli::not_writable(path))?;
        return Ok(Some(ExitCode::SUCCESS));
    }
    Ok(None)
}

fn run(args: &Args) -> anyhow::Result<ExitCode> {
    if let Some(code) = run_without_window(args)? {
        return Ok(code);
    }
    let paths = match &args.data {
        Some(root) => ClientPaths::in_folder(root),
        None => ClientPaths::from_profile().ok_or_else(|| anyhow!(cli::no_profile()))?,
    };
    let runtime = tokio::runtime::Runtime::new().context("tokio")?;
    // Session und Ton wecken die Ansicht ueber denselben Wecker.
    let notify = Arc::new(Notify::new());
    let wake = WakeCell::new();
    let to_notify = Arc::clone(&notify);
    wake.set(Box::new(move || to_notify.notify_one()));
    let cinema_clock = CinemaPictureClock::new();
    let clip_clock = CinemaPictureClock::new();
    let cinema_audio: Arc<
        parking_lot::Mutex<Option<Arc<dyn echo_client::cinema::CinemaAudioOut>>>,
    > = Arc::new(parking_lot::Mutex::new(None));
    let started = start::open(&paths, runtime.handle().clone(), |session| {
        let clock: Arc<dyn echo_media::voice::PictureClock> = Arc::new(PictureClocks {
            film: Arc::clone(&cinema_clock),
            clip: Arc::clone(&clip_clock),
        });
        let voice = LiveVoice::new(session.clone(), Arc::clone(&wake)).with_picture_clock(clock);
        *cinema_audio.lock() = Some(voice.cinema_audio());
        Box::new(voice)
    })?;
    let session_wake = Arc::clone(&wake);
    started.session.on_change(move || session_wake.wake());
    let audio_out = cinema_audio
        .lock()
        .take()
        .unwrap_or_else(|| Arc::new(echo_client::cinema::NoCinemaAudio));
    let screen = LiveScreen::new(
        started.session.clone(),
        runtime.handle().clone(),
        Arc::clone(&audio_out),
        Arc::clone(&cinema_clock),
        Arc::clone(&wake),
    );
    let clips = LiveClips::new(
        started.session.clone(),
        Arc::clone(&audio_out),
        clip_clock,
        Arc::clone(&wake),
    );
    let cinema = LiveCinema::new(
        started.session.clone(),
        runtime.handle().clone(),
        cinema_clock,
        audio_out,
        Arc::clone(&wake),
    );
    let radio = LiveRadio::new(
        started.session.clone(),
        runtime.handle().clone(),
        Arc::clone(&wake),
    );
    let vpn = LiveVpn::new(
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
    let mut client = started
        .client
        .with_updater(Box::new(LiveUpdater::new(Arc::clone(&wake))))
        .with_screen(Box::new(screen))
        .with_cinema(Box::new(cinema))
        .with_clips(Box::new(clips))
        .with_radio(Box::new(radio))
        .with_vpn(Box::new(vpn))
        .with_images(images);
    if args.reconnect {
        client.reconnect_last();
    }
    show_window(client, notify);
    drop(runtime);
    Ok(ExitCode::SUCCESS)
}

/// Oeffnet das Hauptfenster und laeuft, bis es geschlossen wird.
fn show_window(client: echo_client::client::Client, notify: Arc<Notify>) {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx: &mut App| {
            gpui_kit::init(cx);
            let bounds = Bounds::centered(None, size(px(shot::SIZE.0), px(shot::SIZE.1)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                // Die Leiste zeichnet echo selbst (echo-356); der Titel bleibt
                // fuer Taskleiste und Fensterwechsler.
                titlebar: Some(TitlebarOptions {
                    title: Some("echo".into()),
                    ..TitleBar::title_bar_options()
                }),
                // Die Vorschau laeuft meist neben einem Spiel mit Fokus; GPUI
                // drosselte inaktive Fenster sonst auf ~30 fps (echo-359).
                inactive_frame_interval: None,
                ..TitleBar::window_options()
            };
            gpui_kit::open_window(options, cx, move |window, cx| {
                let view = cx.new(|cx| ClientView::new(client, window, cx));
                view.update(cx, |v, cx| v.watch(notify, window, cx));
                view
            })
            .detach_and_log_err(cx);
        });
}
