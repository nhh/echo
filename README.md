<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/brand/echo-wordmark-dark.svg">
    <img src="assets/brand/echo-wordmark.svg" alt="echo" width="320">
  </picture>
</p>

# echo

[![CI](https://github.com/nhh/echo/actions/workflows/ci.yml/badge.svg)](https://github.com/nhh/echo/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-Windows%20%C2%B7%20Linux%20%C2%B7%20macOS-orange.svg)](docs/techstack.md)

**Voice chat for your group, on your own server.**

echo brings everything a guild, a team or a circle of friends needs into one
place: voice channels and deep sub-community channels, multiline chat with
images and reactions, a timeline, file storage, 60 fps screen and game sharing
with sound, and watching movies together. The server runs on your machine, and
your data stays with you.

The client is a single file for **Windows, Linux and macOS**, built in Rust
with Zed's GPUI. It starts fast, uses little memory and runs comfortably next
to a game. The server is a lean console program for Windows and Linux.

![Voice channel with chat, reactions and images in the dark theme](docs/screenshots/chat-dark.png)

## Download

The latest version is on
[Releases](https://github.com/nhh/echo/releases/latest):

- **Windows client** as an installer (`.msi`) or as a single file (`.exe`).
- **Linux server** as a single file (`echo-server-…-linux-x64`) or as a
  container:

  ```
  docker run -d -p 9988:9988/udp -v echo-data:/data ghcr.io/nhh/echo-server
  ```

Every file comes with a `.sha256`. Windows releases are prepared for free code
signing via [SignPath.io](https://signpath.io/) with a certificate by
[SignPath Foundation](https://signpath.org/); see the
[Code Signing Policy](CODE_SIGNING_POLICY.md) for details and verification
steps. For now, you build the client for Linux and macOS yourself, see
[Building](#building).

echo speaks **German, English, Spanish, French, Italian, Dutch and
Portuguese (Brazil)** and follows the language of your system.

> **Status:** echo already existed as a .NET application; this repository is
> the Rust successor. Compatibility with the legacy .NET server is no longer
> a goal; the Rust server evolves its `.sqlar` schema with automatic forward
> migrations. Decisions live in [docs/techstack.md](docs/techstack.md).

## A tour

| | |
|---|---|
| ![WatchTogether cinema player with audio track selector and timeline](docs/screenshots/kino-dark.png) | ![Dedicated screen and game sharing stage with volume slider and pop-out](docs/screenshots/bildschirm-dark.png) |
| **Cinema.** Watch local MKV and MP4 movies together in sync, with H.264/H.265 video, selectable audio tracks (AC-3, E-AC-3, DTS, AAC), volume control and a pop-out window. | **Share your screen or game.** Stream windows or monitors up to 60 fps with live quality and frame-rate switching (480p to Source), companion game/desktop audio, per-viewer volume and pop-out playback. |
| ![Deep channel in the server tree with stacked member avatars](docs/screenshots/deep-dark.png) | ![Timeline with posts, images and comments](docs/screenshots/timeline.png) |
| **Deep Channels.** Group sub-communities into their own channel spaces: the main tree shows stacked member avatars at a glance, and entering switches the tree to that space's own root perspective. | **Timeline.** Announcements, screenshots from raid night and threaded comments on them, filtered by channel. Videos play right in posts and in chat. |
| ![Unified emoji picker with the server's own emojis](docs/screenshots/reagieren.png) | ![File storage of the server](docs/screenshots/dateien.png) |
| **React.** The same searchable emoji picker works in chat and timeline; next to standard emojis there are your server's own. | **Files.** One shared storage for the whole server with folders and quota display, handy for tactics, logs and videos. |
| ![Settings for sound, voice activation meter, appearance and tray behavior](docs/screenshots/einstellungen-dark.png) | ![Setting up the bar at the screen edge](docs/screenshots/andocken-dark.png) |
| **Good sound.** Voice activation with a live level meter and threshold marker, push-to-talk, noise suppression, light or dark theme, and optional close-to-tray. | **Dock to the edge.** A slim bar stays visible above the game, and clicks simply pass through it. |

<img src="docs/screenshots/schmal-dark.png" alt="echo as a narrow window" width="240" align="right">

**Fits next to anything.** From a width of 400 px, echo stays fully usable:
channels and all apps (timeline, chat, files and cinema) share a single compact
icon tab bar, and nothing gets cut off. Microphone, sound, away and settings
stay right below the server header.

<br clear="right">

## Under the hood

- **Fast on the network:** a protocol of its own over QUIC with BBR
  congestion control and 4 MB UDP socket buffers. Messages travel over a
  control stream, while 20 ms voice frames and companion stream audio travel as
  unreliable datagrams. Video frames stream over dedicated unidirectional
  streams with congestion-aware drop handling. The server only forwards; mixing
  happens in your client, keeping latency low and the server light.
- **Sign in without a password:** like SSH, every user has their own key
  (ECDSA), and its fingerprint is the user ID. echo remembers the server on
  the first connection and checks it every time after that.
- **A private network on top:** members can switch on a VPN between each
  other over the same port and reach one another at fixed addresses, for LAN
  games or their own services. Traffic is encrypted to the server, which
  forwards it; the rest of your internet traffic stays out of it. Windows
  only for now, and it asks for admin rights. It uses
  [Wintun](https://www.wintun.net/) by WireGuard LLC, embedded unmodified.
- **Your data in open formats:** every channel is an SQLite file in the
  standard [sqlar](https://sqlite.org/sqlar.html) format with chat and
  images, and so is the shared file storage. A backup means copying a file, and `sqlite3 -A` reads it.
- **All in Rust:** echo encodes and decodes H.264 (`rusty_h264`, up to 60 fps
  real-time encoding), decodes H.265 (`rusty_h265`), Opus, AAC, AC-3, E-AC-3,
  DTS, FLAC, Vorbis and MP3, suppresses noise with RNNoise and demuxes MKV/MP4
  itself — without ffmpeg, libopus or Media Foundation. Windows and GPU
  rendering come from GPUI, audio I/O through cpal.

echo is an independent project with no connection to TeamSpeak Systems.

## Building

You need Rust; the version is in `rust-toolchain.toml`, and `rustup` fetches
it on its own.

```
cargo build --workspace
cargo test --workspace
```

Before a commit, run the same checks as CI:

```
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo llvm-cov --workspace --fail-under-lines 60
cargo deny check
```

### Windows installer

The MSI installs the client per user to `%LOCALAPPDATA%\Programs\echo`,
without admin rights. It is built with WiX v5 as a local .NET tool; all you
need is the .NET SDK:

```
cargo build --release -p echo-client
pwsh installer/windows/build-msi.ps1
```

The result is in `target/msi/`.

### Release

A tag `v*` starts the `Release` workflow. It creates a draft release,
attaches the MSI, the exe and the Linux server with their SHA256, and pushes
the image `ghcr.io/nhh/echo-server` with the version and `latest`. When
SignPath is configured (`SIGNPATH_ORGANIZATION_ID` repository variable and
`SIGNPATH_API_TOKEN` secret), the Windows MSI and exe are signed via
SignPath before checksum generation and release upload (see
[CODE_SIGNING_POLICY.md](CODE_SIGNING_POLICY.md)). The server is built in
the `Dockerfile` on Debian 12; the file on the release is the same as in the
image and runs on any Linux with glibc 2.36 or newer. The draft is published
by hand.

### Translations

All UI texts live in `crates/echo-client/locales/`; `de.yml` is the
reference. A new language is one more file with the same keys and an entry
in `locale::SUPPORTED`; a test checks that no file has a key too many or too
few. Libraries return values instead of text, and only the client
translates. `--lang` forces a language, for example for `--shot`.

## Layout

| Crate | Contents | Status |
|---|---|---|
| `echo-storage` | SQLite via turso: sqlar archives with automatic forward schema migrations, channel archives and `client.sqlite` | done |
| `echo-quic` | QUIC with datagrams, BBR congestion control and 4 MB UDP socket buffers via quinn and socket2, a pure-Rust TLS provider, the server certificate | done |
| `echo-protocol` | Messages, framing, voice and stream-audio datagrams, Deep Channel metadata, identity, permissions. No IO | done |
| `echo-core` | Session to the server, server tree snapshot (including Deep Channels), chat with mirror and history, timeline, files and chat images over the data connection, announcing and watching streams and cinema, media connection for images, whiteboard (document, geometry, undo); errors, notices and times as values, not text | done |
| `echo-media` | Sound and picture without a device: Opus, jitter buffer, mixer for voice, music and companion stream audio, voice activation, RNNoise, capture and playback pipelines, pure-Rust H.264 encode/decode (`rusty_h264`) and H.265 decode (`rusty_h265`), AC-3/E-AC-3/DTS/AAC/FLAC/Vorbis/MP3 decoding, MKV/MP4 demuxing, and parallel BGRA↔I420 conversion | done |
| `echo-devices` | Devices, the only crate with `unsafe`: microphone and speakers via cpal on all platforms, device choice and switching; on Windows WASAPI process loopback for one program or system sound without echo, push-to-talk, screen and windows via Windows Graphics Capture as BGRA, window styles and tray for docking, device test for `--selftest`, the network adapter of the private network. Loopback, push-to-talk, screen and the adapter are `Unsupported` elsewhere | done |
| `echo-client` | The client on GPUI and gpui-kit: core without UI (`client`), views in `ui`, welcome screen with favorites, connecting, server key, far-left desktop app rail, server tree with Deep Channels, multiline chat with channel/private messages, videos played in place and unified reactions/emoji picker, timeline with threads, own bar, voice through microphone and speakers with speaking indicator, push-to-talk and sounds, settings with live voice activation meter, noise suppression, appearance and close-to-tray, unified Cinema & Streams view (WatchTogether movies and 15/30/60 fps screen/game sharing with loopback audio, per-viewer volume and pop-out window), edge-docked bar and narrow mobile view, file storage, seven languages following the system language; `--shot` with a made-up server, `--lang`, `--selftest` | done |
| `echo-server` | QUIC (BBR + 4 MB UDP buffers), server state, Deep Channels, chat with images and videos, timeline, file area, whiteboards, moderation, voice and stream-audio forwarding as datagrams (SFU), streams for radio, WatchTogether cinema and 60 fps screen/game sharing, the switch of the private network, self-migrating sqlar archives | done |

More:

- [docs/techstack.md](docs/techstack.md): decisions and crates
- [docs/storage.md](docs/storage.md): what turso can and cannot do with the archives
- [CLAUDE.md](CLAUDE.md): rules for code, tests and commits, for humans and
  agents

## Contributing

Contributions are welcome. Please read [CONTRIBUTING.md](CONTRIBUTING.md)
first; the [code of conduct](CODE_OF_CONDUCT.md) applies to everyone. Please
do not report security issues as an issue, follow [SECURITY.md](SECURITY.md)
instead.

## License

[MIT](LICENSE)
