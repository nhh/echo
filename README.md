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
place: voice channels, chat with images, a timeline, file storage, screen
sharing and watching movies together. The server runs on your machine, and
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
| ![Dedicated full-canvas screen sharing view](docs/screenshots/bildschirm-dark.png) | ![Timeline with posts, images and comments](docs/screenshots/timeline.png) |
| **Share your screen.** Streams open in their own Screen view from the app bar with a live indicator dot, leaving chat, timeline and files uncluttered. | **Timeline.** Announcements, photos from raid night and the comments on them, filtered by channel. |
| ![Emoji picker with the server's own emojis](docs/screenshots/reagieren.png) | ![File storage of a channel](docs/screenshots/dateien.png) |
| **React.** One click is enough; next to the standard emojis there are your server's own. | **Files.** Every channel has its own storage with folders, handy for tactics, logs and videos. |
| ![Settings for sound and appearance](docs/screenshots/einstellungen-dark.png) | ![Setting up the bar at the screen edge](docs/screenshots/andocken-dark.png) |
| **Good sound.** Voice activation or push-to-talk, noise suppression and levels, light or dark. | **Dock to the edge.** A slim bar stays visible above the game, and clicks simply pass through it. |

<img src="docs/screenshots/schmal-dark.png" alt="echo as a narrow window" width="240" align="right">

**Fits next to anything.** From a width of 400 px, echo stays fully usable:
channels and chat move into tabs, and nothing gets cut off. Microphone, sound,
screen and settings are always right below the server.

<br clear="right">

## Under the hood

- **Fast on the network:** a protocol of its own over QUIC. Messages travel
  over a control stream, voice in 20 ms frames as datagrams. The server only
  forwards; mixing happens in your client. That keeps latency low and the
  server light.
- **Sign in without a password:** like SSH, every user has their own key
  (ECDSA), and its fingerprint is the user ID. echo remembers the server on
  the first connection and checks it every time after that.
- **Your data in open formats:** every channel is an SQLite file in the
  standard [sqlar](https://sqlite.org/sqlar.html) format with chat, images
  and files. A backup means copying a file, and `sqlite3 -A` reads it.
- **All in Rust:** echo decodes Opus, AC-3 and DTS itself, without ffmpeg or
  libopus. Windows and GPU come from GPUI, sound through cpal. echo will also
  encode video itself, so everyone sees every stream no matter what their
  system ships with; which codec is still open.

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
| `echo-storage` | SQLite via turso: sqlar archives, channel archives and `client.sqlite` | done |
| `echo-quic` | QUIC with datagrams via quinn, a pure-Rust TLS provider, the server certificate | done |
| `echo-protocol` | Messages, framing, voice frame, identity, permissions. No IO | done |
| `echo-core` | Session to the server, server tree as a snapshot, chat with mirror and history, files and chat images over the data connection, announcing and watching streams, media connection for images, whiteboard (document, geometry, undo); errors, notices and times as values, not text | done |
| `echo-media` | Sound and picture without a device: Opus, jitter buffer, mixer for voice and music, voice activation, RNNoise, pipelines for capture and playback, H.264 for the screen (rusty_h264); movie sound later | voice and screen done; movie sound follows |
| `echo-devices` | Devices, the only crate with `unsafe`: microphone and speakers via cpal on all platforms (echo-262), device choice and switching; on Windows process loopback for one program or the system sound without echo, push-to-talk, screen and windows via Windows Graphics Capture as BGRA, window styles and tray for docking, device test for `--selftest`. Loopback, push-to-talk and screen are `Unsupported` elsewhere | done |
| `echo-client` | The client on GPUI and gpui-kit (echo-260): core without UI (`client`), views in `ui`, welcome screen with favorites, connecting, server key, server tree, chat with channel and private messages, timeline instead of server chat (echo-287), own bar, voice through microphone and speakers with speaking indicator, push-to-talk and sounds, settings with devices, transmit mode, levels and appearance, sharing and watching screens (echo-264), all movies and screens of a channel side by side in the cinema tab (echo-172), bar at the screen edge with panel, narrow view and tray (echo-267, Windows only), file storage, seven languages following the system language (echo-320); `--shot` with a made-up server, `--lang`, `--selftest` | window, tree, chat, voice, screen, docking and settings done; the rest of the chat (echo-255) follows |
| `echo-server` | QUIC, server state, chat with images, file area, whiteboards, moderation, voice as datagrams (SFU), streams for radio, cinema and screen, archives of the .NET server | done |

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
