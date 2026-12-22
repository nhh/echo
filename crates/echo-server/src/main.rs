//! echo-server: der Sprachserver zum echo-Client.
//!
//! Beim ersten Start entstehen Host-Schluessel, Zertifikat und ein Kanal
//! "Lobby". Der erste Client, der sich verbindet, wird Besitzer.

// Die Konsole ist die Ausgabe des Servers.
#![allow(clippy::print_stdout)]

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Context;
use clap::Parser;
use echo_server::{EchoServer, ServerOptions, ServerPaths, VpnSubnet};

#[derive(Debug, Parser)]
#[command(
    name = "echo-server",
    version,
    about = "Der Sprachserver zum echo-Client"
)]
struct Args {
    /// Datenordner; Standard ist das Profil (%AppData%\echo-server bzw. ~/.config/echo-server).
    #[arg(long)]
    data: Option<PathBuf>,

    /// Port fuer diesen Lauf.
    #[arg(long)]
    port: Option<u16>,

    /// Servername (wird gespeichert).
    #[arg(long)]
    name: Option<String>,

    /// Serverpasswort (wird gespeichert; "" entfernt es).
    #[arg(long)]
    password: Option<String>,

    /// Freigabe fuer unbekannte Schluessel verlangen (true/false, wird gespeichert).
    #[arg(long)]
    require_approval: Option<bool>,

    /// Privates Netz zwischen den Mitgliedern anbieten (true/false, wird gespeichert).
    #[arg(long)]
    vpn: Option<bool>,

    /// Netz dafuer, etwa 10.77.0.0/16 (wird gespeichert); sonst lost der Server eines aus.
    #[arg(long)]
    vpn_subnet: Option<VpnSubnet>,
}

impl Args {
    fn changes_settings(&self) -> bool {
        self.name.is_some()
            || self.password.is_some()
            || self.require_approval.is_some()
            || self.vpn.is_some()
            || self.vpn_subnet.is_some()
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let changes_settings = args.changes_settings();
    let paths = ServerPaths::new(args.data).context("Datenordner nicht anlegbar")?;
    if changes_settings {
        EchoServer::update_settings(&paths, |settings| {
            if let Some(name) = args.name {
                settings.name = name;
            }
            if let Some(password) = args.password {
                settings.password = (!password.is_empty()).then_some(password);
            }
            if let Some(require_approval) = args.require_approval {
                settings.require_approval = require_approval;
            }
            if let Some(vpn) = args.vpn {
                settings.vpn = vpn;
            }
            if args.vpn_subnet.is_some() {
                settings.vpn_subnet = args.vpn_subnet;
            }
        })
        .context("Einstellungen nicht gespeichert")?;
    }

    let log: echo_server::Log = Arc::new(|line| {
        let now = time::OffsetDateTime::now_utc();
        println!(
            "[{:02}:{:02}:{:02}] {line}",
            now.hour(),
            now.minute(),
            now.second()
        );
    });
    let mut options = ServerOptions::default();
    if let Some(port) = args.port {
        options.bind = Some(std::net::SocketAddr::from((
            std::net::Ipv6Addr::UNSPECIFIED,
            port,
        )));
    }

    let server = EchoServer::start(&paths, None, &options, log).context("Server startet nicht")?;
    tokio::signal::ctrl_c()
        .await
        .context("Strg+C nicht abfangbar")?;
    println!("Beende …");
    server.stop().await;
    Ok(())
}
