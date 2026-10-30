//! echo-client: der Sprachchat-Client als eine Exe.
//!
//! `echo-client [--data <ordner>] [--shot bild.png [--view chat|getrennt|verbinden|hostschluessel]]`

// Ohne Konsolenfenster, ausser im Debug-Build (Meldungen beim Entwickeln).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
// --selftest berichtet auf der Konsole.
#![allow(clippy::print_stdout)]

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use anyhow::{Context, anyhow};
use clap::Parser;
use echo_client::paths::ClientPaths;
use echo_client::shot::{self, View};
use echo_client::voice::{LiveVoice, WakeCell};
use echo_client::{host, selftest, start};
use echo_ui::tokens::Theme;
use kurbo::Size;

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

    /// Ohne Fenster mit erfundenen Daten als PNG zeichnen und beenden.
    #[arg(long)]
    shot: Option<PathBuf>,

    /// Was --shot zeigt: chat, getrennt, verbinden oder hostschluessel.
    #[arg(long, default_value = "chat", value_parser = parse_view)]
    view: View,

    /// Dunkel statt hell (nur --shot; das Fenster folgt Einstellung und System).
    #[arg(long)]
    dark: bool,

    /// Logische Groesse fuer --shot, etwa 1280x800.
    #[arg(long, default_value = "1280x800", value_parser = parse_size)]
    size: Size,

    /// Skalierung fuer --shot.
    #[arg(long, default_value_t = 1.0)]
    scale: f64,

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
fn parse_size(value: &str) -> Result<Size, String> {
    let edge = |v: &str| {
        v.trim()
            .parse::<f64>()
            .ok()
            .filter(|v| (200.0..=8000.0).contains(v))
    };
    value
        .split_once(['x', '×'])
        .and_then(|(w, h)| Some(Size::new(edge(w)?, edge(h)?)))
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
        let theme = Theme::pick(args.dark);
        shot::write(path, args.view, theme, args.size, args.scale, None)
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
    // Session und Ton wecken das Fenster; den Wecker gibt es erst mit ihm.
    let wake = WakeCell::new();
    let mut started = start::open(&paths, runtime.handle().clone(), Theme::LIGHT, |session| {
        Box::new(LiveVoice::new(session.clone(), Arc::clone(&wake)))
    })?;
    let session_wake = Arc::clone(&wake);
    started.session.on_change(move || session_wake.wake());
    host::run(&mut started.app, |waker| wake.set(waker))?;
    Ok(ExitCode::SUCCESS)
}
