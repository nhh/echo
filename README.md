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

Sprachchat mit eigenem Server und Client, ganz in Rust: Serverbaum,
Kanaele, Chat mit Bildern, Dateien, Tafeln, Sprache, Bildschirm teilen und
gemeinsam Filme schauen. Der Client laeuft unter **Windows, Linux und
macOS**, gebaut mit Zeds GPUI und gpui-kit; der Server ist ein
Konsolenprogramm fuer Windows und Linux.

echo ist ein unabhaengiges Projekt ohne Verbindung zu TeamSpeak Systems.

> **Stand:** in Arbeit. echo gibt es bereits als .NET-Anwendung; dieses
> Repository portiert sie nach Rust. Fertig sind bisher QUIC mit eigenem
> TLS-Provider (`echo-quic`), das Protokoll (`echo-protocol`) und der Speicher
> (`echo-storage`). Was als Naechstes kommt, steht in
> [docs/techstack.md](docs/techstack.md).

## Was echo ausmacht

- **Eigenes Protokoll ueber QUIC:** ein Steuerstream fuer Nachrichten, ein
  QUIC-Datagramm je 20-ms-Sprachframe. Der Server leitet nur weiter (SFU),
  gemischt wird im Client.
- **Video kodiert und dekodiert echo selbst**, damit jeder jeden Stream
  sieht, egal was das System mitbringt. Welcher Codec, ist noch offen:
  AV1 in reinem Rust war im Test zu langsam (docs/techstack.md).
- **Identitaet wie bei SSH:** ein ECDSA-Schluessel je Nutzer, der
  Fingerabdruck ist die Nutzer-ID; der Server wird beim ersten Verbinden
  gemerkt und danach geprueft.
- **Daten in SQLite-Archiven** im Standardformat
  [sqlar](https://sqlite.org/sqlar.html): je Kanal eine Datei mit Chat,
  Bildern und Dateien, lesbar mit `sqlite3 -A`.
- **Codecs in Rust:** kein ffmpeg, kein libopus. Opus, AC-3, DTS und bald
  Video sind Rust; Fenster und GPU kommen von GPUI, Ton ueber cpal.

## So sieht es aus

![Sprachkanal mit Chat, Reaktionen und Bildern im dunklen Theme](docs/screenshots/chat-dark.png)

| | |
|---|---|
| ![Bildschirmfreigabe über dem Kanal-Chat](docs/screenshots/bildschirm-dark.png) | ![Timeline mit Posts, Bildern und Kommentaren](docs/screenshots/timeline.png) |
| **Bildschirm teilen:** der Stream steht über dem Chat, wer zusieht, bleibt im Gespräch. | **Timeline:** Posts mit Bildern, Kanal-Tags, Kommentaren und Reaktionen. |
| ![Emoji-Auswahl mit eigenen Server-Emojis](docs/screenshots/reagieren.png) | ![Dateiablage des Kanals](docs/screenshots/dateien.png) |
| **Reagieren:** Standard-Emojis und eigene des Servers, mit Suche. | **Dateien:** Ablage je Kanal mit Ordnern, Hochladen und Speicherplatz. |
| ![Einstellungen für Ton und Darstellung](docs/screenshots/einstellungen-dark.png) | ![Leiste am Bildschirmrand einrichten](docs/screenshots/andocken-dark.png) |
| **Einstellungen:** Sprachaktivierung oder Push-to-Talk, Pegel, Rauschunterdrückung, hell oder dunkel. | **Andocken:** eine schmale Leiste am Bildschirmrand, immer oben, Klicks gehen durch. |

<img src="docs/screenshots/schmal-dark.png" alt="echo als schmales Fenster" width="240" align="right">

Auch als schmales Fenster neben dem Spiel: ab 400 px Breite rücken Kanäle und
Chat in Reiter.

<br clear="right">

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

Das Ergebnis liegt in `target/msi/`. Bei einem Tag `v*` baut der Workflow
`Release` die MSI und haengt sie an das GitHub-Release.

## Aufbau

| Crate | Inhalt | Stand |
|---|---|---|
| `echo-storage` | SQLite ueber turso: sqlar-Archive und Kanalarchiv kompatibel zum .NET-Server, `client.sqlite` | steht |
| `echo-quic` | QUIC mit Datagrammen ueber quinn, TLS-Provider in reinem Rust, Zertifikat des Servers | steht |
| `echo-protocol` | Nachrichten, Framing, Sprachframe, Identitaet, Rechte. Keine IO | steht |
| `echo-core` | Session zum Server, Serverbaum als Schnappschuss, Chat mit Spiegel und Verlauf, Dateien und Chatbilder ueber die Datenverbindung, Streams anmelden und zuschauen, Medienverbindung fuer Bilder, Tafel (Dokument, Geometrie, Rueckgaengig), Texte der Oberflaeche | Session, Chat, Dateien, Chatbilder, Tafel, Streams, Bilder senden und empfangen und Texte stehen |
| `echo-media` | Ton und Bild ohne Geraet: Opus, Jitter-Puffer, Mixer fuer Sprache und Musik, Sprachaktivierung, RNNoise, Pipelines fuer Aufnahme und Wiedergabe, H.264 fuer den Bildschirm (rusty_h264); spaeter Filmton | Sprache und Bildschirm stehen; Filmton folgt |
| `echo-devices` | Geraete, das einzige Crate mit `unsafe`: Mikrofon und Lautsprecher ueber cpal auf allen Plattformen (echo-262), Geraetewahl und -wechsel; unter Windows Process Loopback fuer ein Programm oder den Systemton ohne echo, Push-to-Talk, Bildschirm und Fenster ueber Windows Graphics Capture als BGRA, Fensterstile und Tray fuers Andocken, Geraetetest fuer `--selftest`. Loopback, Push-to-Talk und Bildschirm anderswo `Unsupported` | steht |
| `echo-client` | Der Client auf GPUI und gpui-kit (echo-260): Kern ohne Oberflaeche (`client`), Ansichten in `ui`, Begruessung mit Favoriten, Verbinden, Serverschluessel, Serverbaum, Chat mit Kanal und Privatem, Timeline statt Serverchat (echo-287), Eigenleiste, Sprache ueber Mikrofon und Lautsprecher mit Sprechanzeige, Push-to-Talk und Toenen, Einstellungen mit Geraeten, Sendemodus, Pegeln und Darstellung, Bildschirm teilen und zuschauen (echo-264), Leiste am Bildschirmrand mit Panel, schmaler Ansicht und Tray (echo-267, nur Windows); `--shot` mit erfundenem Server, `--selftest` | Fenster, Baum, Chat, Sprache, Bildschirm, Andocken und Einstellungen stehen; der Rest des Chats (echo-255) folgt |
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
