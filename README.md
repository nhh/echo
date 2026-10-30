# echo

[![CI](https://github.com/nhh/echo/actions/workflows/ci.yml/badge.svg)](https://github.com/nhh/echo/actions/workflows/ci.yml)
[![Lizenz: MIT](https://img.shields.io/badge/Lizenz-MIT-blue.svg)](LICENSE)
[![Reines Rust](https://img.shields.io/badge/reines-Rust-orange.svg)](docs/techstack.md)

Sprachchat mit eigenem Server und Client, ganz in Rust: Serverbaum,
Kanaele, Chat mit Bildern, Dateien, Tafeln, Sprache, Bildschirm teilen und
gemeinsam Filme schauen. Der Client ist **eine einzelne Exe** fuer Windows,
gezeichnet mit wgpu in Fluent 2; der Server ist ein Konsolenprogramm fuer
Windows und Linux.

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
- **Reines Rust:** kein C, kein C++, kein Assembler, kein ffmpeg. Codecs
  (Opus, AC-3, DTS, bald Video) sind Rust; das Betriebssystem wird nur fuer
  Geraete gerufen (Audio, Bildschirm, Fenster, GPU).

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

## Aufbau

| Crate | Inhalt | Stand |
|---|---|---|
| `echo-storage` | SQLite ueber turso: sqlar-Archive und Kanalarchiv kompatibel zum .NET-Server, `client.sqlite` | steht |
| `echo-quic` | QUIC mit Datagrammen ueber quinn, TLS-Provider in reinem Rust, Zertifikat des Servers | steht |
| `echo-protocol` | Nachrichten, Framing, Sprachframe, Identitaet, Rechte. Keine IO | steht |
| `echo-core` | Session zum Server, Serverbaum als Schnappschuss, Chat mit Spiegel und Verlauf, Dateien und Chatbilder ueber die Datenverbindung, Streams anmelden und zuschauen, Tafel (Dokument, Geometrie, Rueckgaengig), Texte der Oberflaeche | Session, Chat, Dateien, Chatbilder, Tafel, Streams und Texte stehen; die Medienverbindung folgt |
| `echo-media` | Ton und Bild ohne Geraet: Opus, Jitter-Puffer, Mixer fuer Sprache und Musik, Sprachaktivierung, RNNoise, Pipelines fuer Aufnahme und Wiedergabe; spaeter Filmton und Video | Sprache steht; Filmton und Video folgen |
| `echo-devices` | Geraete unter Windows, das einzige Crate mit `unsafe`: Mikrofon und Lautsprecher ueber WASAPI (Shared Mode, ereignisgesteuert, MMCSS), Geraetewahl und -wechsel, Process Loopback fuer ein Programm oder den Systemton ohne echo, Push-to-Talk, Bildschirm und Fenster ueber Windows Graphics Capture als BGRA, Geraetetest fuer `--selftest`. Unter Linux `Unsupported` | steht |
| `echo-ui` | Zeichenliste mit vello (GPU) und vello_cpu (PNG), Text mit harfrust und skrifa, Fluent-2-Tokens hell und dunkel, Symbole als Pfade, Immediate-Mode-Widgets, Galerie (`cargo run -p echo-ui --example gallery`) | steht; Mehrzeilenfeld und IME folgen |
| `echo-client` | Die Exe: Fenster (winit, vello), Begruessung mit Favoriten, Verbinden, Serverschluessel, Serverbaum, Chat mit Kanal, Server und Privatem, Eigenleiste, Sprache ueber Mikrofon und Lautsprecher mit Sprechanzeige, Push-to-Talk und Toenen, Einstellungen mit Geraeten, Sendemodus, Pegeln und Darstellung; `--shot` mit erfundenem Server, `--selftest` | Fenster, Baum, Chat, Sprache und Einstellungen stehen; der Rest des Chats (echo-255) folgt |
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
