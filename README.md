<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/brand/echo-wordmark-dark.svg">
    <img src="assets/brand/echo-wordmark.svg" alt="echo" width="320">
  </picture>
</p>

# echo

[![CI](https://github.com/nhh/echo/actions/workflows/ci.yml/badge.svg)](https://github.com/nhh/echo/actions/workflows/ci.yml)
[![Lizenz: MIT](https://img.shields.io/badge/Lizenz-MIT-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-Windows%20%C2%B7%20Linux%20%C2%B7%20macOS-orange.svg)](docs/techstack.md)

**Sprachchat für deine Gruppe, auf deinem eigenen Server.**

echo bringt alles an einen Ort, was eine Gilde, ein Team oder ein
Freundeskreis braucht: Sprachkanäle, Chat mit Bildern, eine Timeline,
Dateiablage, Bildschirm teilen und gemeinsam Filme schauen. Der Server läuft
bei dir, die Daten bleiben bei dir.

Der Client ist eine einzelne Datei für **Windows, Linux und macOS**, gebaut
in Rust mit Zeds GPUI. Er startet schnell, braucht wenig Speicher und läuft
bequem neben einem Spiel. Der Server ist ein schlankes Konsolenprogramm für
Windows und Linux.

![Sprachkanal mit Chat, Reaktionen und Bildern im dunklen Theme](docs/screenshots/chat-dark.png)

## Herunterladen

Die neueste Version liegt unter
[Releases](https://github.com/nhh/echo/releases/latest):

- **Windows-Client** als Installer (`.msi`) oder als einzelne Datei (`.exe`).
- **Server für Linux** als einzelne Datei (`echo-server-…-linux-x64`) oder
  als Container:

  ```
  docker run -d -p 9988:9988/udp -v echo-data:/data ghcr.io/nhh/echo-server
  ```

Zu jeder Datei gibt es eine `.sha256`. Den Client für Linux und macOS baust
du vorerst selbst, siehe [Bauen](#bauen).

echo spricht **Deutsch, Englisch, Spanisch, Französisch, Italienisch,
Niederländisch und Portugiesisch (Brasilien)** und richtet sich nach der
Sprache des Systems.

> **Stand:** Version 0.1. echo gibt es bereits als .NET-Anwendung; dieses
> Repository bringt sie nach Rust. Server, Protokoll, QUIC und Speicher
> stehen und bleiben mit den Archiven des .NET-Servers kompatibel; der
> Client wächst Ansicht für Ansicht. Was als Nächstes
> kommt, steht in [docs/techstack.md](docs/techstack.md).

## Ein Rundgang

| | |
|---|---|
| ![Bildschirmfreigabe über dem Kanal-Chat](docs/screenshots/bildschirm-dark.png) | ![Timeline mit Posts, Bildern und Kommentaren](docs/screenshots/timeline.png) |
| **Bildschirm teilen.** Der Stream erscheint direkt über dem Chat, so bleibst du beim Zuschauen im Gespräch. | **Timeline.** Ankündigungen, Fotos vom Raid-Abend und die Kommentare dazu, nach Kanal gefiltert. |
| ![Emoji-Auswahl mit eigenen Server-Emojis](docs/screenshots/reagieren.png) | ![Dateiablage des Kanals](docs/screenshots/dateien.png) |
| **Reagieren.** Ein Klick genügt; neben den Standard-Emojis gibt es die eigenen deines Servers. | **Dateien.** Jeder Kanal hat seine Ablage mit Ordnern, gut für Taktiken, Logs und Videos. |
| ![Einstellungen für Ton und Darstellung](docs/screenshots/einstellungen-dark.png) | ![Leiste am Bildschirmrand einrichten](docs/screenshots/andocken-dark.png) |
| **Guter Ton.** Sprachaktivierung oder Push-to-Talk, Rauschunterdrückung und Pegel, hell oder dunkel. | **Am Rand andocken.** Eine schmale Leiste bleibt über dem Spiel sichtbar, Klicks gehen einfach hindurch. |

<img src="docs/screenshots/schmal-dark.png" alt="echo als schmales Fenster" width="240" align="right">

**Passt neben alles.** Schon ab 400 px Breite bleibt echo voll bedienbar:
Kanäle und Chat rücken dann in Reiter, nichts wird abgeschnitten. Mikrofon,
Ton, Bildschirm und Einstellungen stehen immer direkt unter dem Server.

<br clear="right">

## Unter der Haube

- **Schnell im Netz:** ein eigenes Protokoll über QUIC. Nachrichten laufen
  über einen Steuerstream, Sprache in 20-ms-Frames als Datagramme. Der
  Server leitet nur weiter, gemischt wird bei dir im Client; das hält die
  Latenz klein und den Server leicht.
- **Anmelden ohne Passwort:** wie bei SSH hat jeder Nutzer einen eigenen
  Schlüssel (ECDSA), sein Fingerabdruck ist die Nutzer-ID. Den Server merkt
  sich echo beim ersten Verbinden und prüft ihn danach jedes Mal.
- **Deine Daten in offenen Formaten:** jeder Kanal ist eine SQLite-Datei im
  Standardformat [sqlar](https://sqlite.org/sqlar.html) mit Chat, Bildern
  und Dateien. Sicherung heißt Datei kopieren, lesen geht mit `sqlite3 -A`.
- **Alles in Rust:** Opus, AC-3 und DTS dekodiert echo selbst, ohne ffmpeg
  oder libopus. Fenster und GPU kommen von GPUI, Ton über cpal. Auch Video
  wird echo selbst kodieren, damit jeder jeden Stream sieht, egal was das
  System mitbringt; welcher Codec, ist noch offen.

echo ist ein unabhängiges Projekt ohne Verbindung zu TeamSpeak Systems.

## Bauen

Voraussetzung ist Rust; die Version steht in `rust-toolchain.toml` und wird
von `rustup` von selbst geholt.

```
cargo build --workspace
cargo test --workspace
```

Vor einem Commit laeuft dasselbe wie in CI:

```
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo llvm-cov --workspace --fail-under-lines 60
cargo deny check
```

### Windows-Installer

Die MSI installiert den Client pro Benutzer nach
`%LOCALAPPDATA%\Programs\echo`, ohne Adminrechte. Gebaut wird sie mit
WiX v5 als lokalem .NET-Tool; noetig ist nur das .NET SDK:

```
cargo build --release -p echo-client
pwsh installer/windows/build-msi.ps1
```

Das Ergebnis liegt in `target/msi/`.

### Release

Ein Tag `v*` startet den Workflow `Release`. Er legt einen Release-Entwurf an,
haengt MSI, exe und den Linux-Server samt SHA256 an und laedt das Image
`ghcr.io/nhh/echo-server` mit der Version und `latest` hoch. Der Server wird
dafuer im `Dockerfile` auf Debian 12 gebaut; die Datei am Release ist
dieselbe wie im Image und laeuft auf jedem Linux mit glibc ab 2.36.
Veroeffentlicht wird der Entwurf von Hand.

### Uebersetzungen

Alle Texte der Oberflaeche stehen in `crates/echo-client/locales/`; `de.yml`
ist die Referenz. Eine neue Sprache ist eine weitere Datei mit denselben
Schluesseln und ein Eintrag in `locale::SUPPORTED`; ein Test prueft, dass
keine Datei einen Schluessel zu viel oder zu wenig hat. Bibliotheken liefern
Werte statt Text, uebersetzt wird nur im Client. Mit `--lang` laesst sich
eine Sprache fuer `--shot` erzwingen.

## Aufbau

| Crate | Inhalt | Stand |
|---|---|---|
| `echo-storage` | SQLite ueber turso: sqlar-Archive und Kanalarchiv kompatibel zum .NET-Server, `client.sqlite` | steht |
| `echo-quic` | QUIC mit Datagrammen ueber quinn, TLS-Provider in reinem Rust, Zertifikat des Servers | steht |
| `echo-protocol` | Nachrichten, Framing, Sprachframe, Identitaet, Rechte. Keine IO | steht |
| `echo-core` | Session zum Server, Serverbaum als Schnappschuss, Chat mit Spiegel und Verlauf, Dateien und Chatbilder ueber die Datenverbindung, Streams anmelden und zuschauen, Medienverbindung fuer Bilder, Tafel (Dokument, Geometrie, Rueckgaengig); Fehler, Hinweise und Zeitangaben als Werte, nicht als Text | steht |
| `echo-media` | Ton und Bild ohne Geraet: Opus, Jitter-Puffer, Mixer fuer Sprache und Musik, Sprachaktivierung, RNNoise, Pipelines fuer Aufnahme und Wiedergabe, H.264 fuer den Bildschirm (rusty_h264); spaeter Filmton | Sprache und Bildschirm stehen; Filmton folgt |
| `echo-devices` | Geraete, das einzige Crate mit `unsafe`: Mikrofon und Lautsprecher ueber cpal auf allen Plattformen (echo-262), Geraetewahl und -wechsel; unter Windows Process Loopback fuer ein Programm oder den Systemton ohne echo, Push-to-Talk, Bildschirm und Fenster ueber Windows Graphics Capture als BGRA, Fensterstile und Tray fuers Andocken, Geraetetest fuer `--selftest`. Loopback, Push-to-Talk und Bildschirm anderswo `Unsupported` | steht |
| `echo-client` | Der Client auf GPUI und gpui-kit (echo-260): Kern ohne Oberflaeche (`client`), Ansichten in `ui`, Begruessung mit Favoriten, Verbinden, Serverschluessel, Serverbaum, Chat mit Kanal und Privatem, Timeline statt Serverchat (echo-287), Eigenleiste, Sprache ueber Mikrofon und Lautsprecher mit Sprechanzeige, Push-to-Talk und Toenen, Einstellungen mit Geraeten, Sendemodus, Pegeln und Darstellung, Bildschirm teilen und zuschauen (echo-264), Leiste am Bildschirmrand mit Panel, schmaler Ansicht und Tray (echo-267, nur Windows), Dateiablage, sieben Sprachen nach Systemsprache (echo-320); `--shot` mit erfundenem Server, `--lang`, `--selftest` | Fenster, Baum, Chat, Sprache, Bildschirm, Andocken und Einstellungen stehen; der Rest des Chats (echo-255) folgt |
| `echo-server` | QUIC, Serverzustand, Chat mit Bildern, Dateibereich, Tafeln, Moderation, Sprache als Datagramm (SFU), Streams für Radio, Kino und Bildschirm, Archive des .NET-Servers | steht |

Mehr dazu:

- [docs/techstack.md](docs/techstack.md): Entscheidungen und Crates
- [docs/storage.md](docs/storage.md): was turso mit den Archiven kann und was nicht
- [CLAUDE.md](CLAUDE.md): Regeln fuer Code, Tests und Commits, fuer Menschen
  und Agenten

## Mitmachen

Beitraege sind willkommen. Bitte vorher [CONTRIBUTING.md](CONTRIBUTING.md)
lesen; fuer alle gilt der [Verhaltenskodex](CODE_OF_CONDUCT.md).
Sicherheitsluecken bitte nicht als Issue melden, sondern wie in
[SECURITY.md](SECURITY.md) beschrieben.

## Lizenz

[MIT](LICENSE)
