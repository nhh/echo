# Techstack und Entscheidungen

Was der Rust-Port von echo benutzt und warum (echo-224).

## Entscheidungen

- **Server und Client sind beide Rust.** Das Netzformat muss nicht zum
  C#-Server passen; es wird neu und mit serde/postcard beschrieben. Ein
  Rust-Client spricht nur mit einem Rust-Server.
- **C#-Kompatibilitaet ist kein Ziel mehr.** Der Rust-Server nutzt weiterhin
  das `.sqlar`-Format auf SQLite (`turso_core`), entwickelt sein Schema aber
  frei weiter und migriert aeltere Archive beim Oeffnen automatisch vorwaerts.
- **Kein JSONL.** Der Client legt Einstellungen, Favoriten und `known_hosts`
  in `%AppData%\echo\client.sqlite` ab, ueber turso wie der Server. Die
  JSONL-Dateien des C#-Clients werden nicht eingelesen; Favoriten und
  gemerkte Server legt man einmal neu an.
- **Opus in reinem Rust** hinter dem Trait `VoiceCodec`, damit das Crate
  tauschbar bleibt; libopus nur als Rueckfall.
- **Oberflaeche mit GPUI und gpui-kit** (echo-260, 2026-12-12): ein
  UI-Framework fuer Windows, Linux und macOS mit fertigen Komponenten.
  `--shot` zeichnet ueber `Window::render_to_image`. Das fruehere eigene
  `echo-ui` (vello, harfrust) entfaellt.
- **Plattformen vor reinem Rust** (echo-260): GPUI und cpal duerfen `cc`,
  `bindgen` und `-sys`-Crates mitbringen. Alle Codecs (Opus, H.264, AC-3,
  DTS, mp3/aac/flac) bleiben Rust. Kein Media Foundation, kein ring, kein
  aws-lc-rs, kein libsqlite3, kein libopus, kein ffmpeg.
- **Audio ueber cpal** auf allen Plattformen (WASAPI, CoreAudio, ALSA).
- **Eine Datei:** nichts wird zur Laufzeit ausgepackt oder nachgeladen.
  Einzige Ausnahme ist Wintun (echo-392), siehe Privates Netz.
- **Video kodiert und dekodiert echo selbst** und zeichnet es ueber GPUI:
  der Empfaenger braucht keinen Codec vom System. Der Bildschirm geht als
  H.264 mit rusty_h264 (echo-264, Messung echo-234); AV1 in reinem Rust
  reicht nicht, siehe unten.

## Techstack

| Bereich | Crate | Anmerkung |
|---|---|---|
| Async | `tokio` | |
| QUIC, Datagramme | `quinn` ohne rustls-Features, `rustls` ohne Provider, dazu `echo-quic` | Datagramme nach RFC 9221. `echo-quic` bringt den TLS-Provider aus RustCrypto und die quinn-Anbindung selbst mit (echo-225); `rustls-rustcrypto` war unbrauchbar (QUIC nur `todo!()`, Luecken in Abhaengigkeiten) |
| Nachrichten | `serde`, `postcard`, `tokio-util` (LengthDelimitedCodec) | `WIRE_VERSION` im Handshake |
| Identitaet, Zertifikat | `p256`, `sha2`, `x509-cert` | ECDSA P-256 als PEM wie bisher, gleicher Fingerabdruck; kein `rcgen`, das `ring` zieht |
| TLS-Bausteine | `aes-gcm`, `aes`, `hmac`, `hkdf`, `x25519-dalek` | nur TLS 1.3 mit `TLS13_AES_128_GCM_SHA256`, X25519 und ECDSA P-256; geprueft gegen RFC 9001, Anhang A |
| Opus | `rusty-opus` 1.0 | geprueft (echo-239): reines Rust ohne Abhaengigkeiten, BSD-3, `cargo deny` gruen; in-band FEC, PLC, bit-genau auf den RFC-Vektoren. Der Decoder allokiert nach dem Anlaufen nicht mehr (angelaufen wird beim Anlegen); Grenze (echo-248): FEC (`decode_fec`) und die Schaetzung im Hybrid-Modus legen je Luecke kleine `Vec`s an, mit der API nicht zu vermeiden; `crates/echo-media/tests/realtime.rs` haelt fest, dass alles andere auf den Audio-Threads ohne Allokation laeuft |
| Rauschunterdrueckung | `nnnoiseless` ohne Default-Features | RNNoise in Rust, Modell des ersten RNNoise: Grundrauschen (-35 dBFS) senkt es um ueber 10 dB, lautes weisses Rauschen (-15 dBFS) nur um etwa 5 dB, und die ersten 200 ms davon haelt es fuer Sprache |
| Audio zwischen Threads | `rtrb` | lockfreier SPSC-Ringpuffer: Netz -> Render-Thread fuer Pakete, neue und fertige Quellen hin und zurueck, damit der Render-Thread nie allokiert oder freigibt |
| Audio-Ein-/Ausgabe | `cpal` (Umstellung: echo-260); bisher `wasapi` 0.26, dazu `windows` | in `echo-devices` (echo-246): Shared Mode, ereignisgesteuert, je Strom ein Thread mit MMCSS ("Pro Audio"); Mixformat, sonst Float 48 kHz stereo mit AUTOCONVERTPCM. Process Loopback fuer ein Programm mit Kindprozessen oder den ganzen Systemton ohne echo (echo-218, echo-221), Programmliste aus den Audio-Sitzungen. `wasapi` ist reines Rust ueber `windows`, `cargo deny` gruen; MMCSS, Prozessnamen und Tastenzustand ruft `echo-devices` selbst |
| Resampling | `rubato` | |
| Musik dekodieren | `symphonia` | mp3, aac, flac, ogg, wav, mp4, mkv |
| AC-3, E-AC-3, DTS | eigener Port | aus `WowTs3.Core/Audio/Dolby` und `Dts` |
| Video im Netz | `gpu-video` (Fork `nhh/smelter`, Vulkan Video / VideoToolbox), Rueckfall `rusty_h264` (Constrained Baseline, ohne Lookahead) | echo-28: Kette `gpu265 → gpu264 → cpu264`, Decode H.265 nur in Hardware, H.264 mit CPU-Rueckfall; siehe [hardware-video.md](hardware-video.md). Ein Paket je Bild ohne Verzoegerung, Keyframe alle 2 s und auf Anfrage (echo-264, Messung echo-234). AV1 bleibt verworfen; einen echtzeitfaehigen H.265-Encoder gibt es in Rust nicht, daher kein `cpu265` |
| H.264 aus Dateien | `rusty_h264` (nur Decoder, `default-features = false`) | bit-genau zu ffmpeg, bis 180 fps bei 1080p. Ohne `global-alloc`, das bremst rav1e um 30–45 %. Film geht als 720p24 ins Netz; 1080p schafft rav1e nicht in Echtzeit |
| Videodateien | `mp4`, `matroska-demuxer` | Bildrate aus Timescale und Sample-Dauern rechnen, `frame_rate()` rundet falsch; Ton ueber symphonia und die eigenen Decoder |
| YUV, Skalieren | `yuvutils-rs` | reines Rust, BGRA → I420 bei 1080p in 1 ms |
| Bildschirmaufnahme | `windows-capture` 2.0 | Windows Graphics Capture in reinem Rust: Bildschirm, einzelne Fenster, Mauszeiger, BGRA an einen `FrameSink` (echo-246). Das Crate enthaelt auch einen Kodierer ueber Media Foundation; echo ruft ihn nie. Jedes Bild geht ueber eine Staging-Textur in den Speicher. Falle: windows-core legt WinRT-Fabriken prozessweit in einen Cache; endet das MTA mit dem letzten Aufnahme-Thread, stuerzt der naechste Aufruf ab. `echo-devices` haelt das MTA darum mit `CoIncrementMTAUsage` am Leben. Linux/macOS offen (echo-230) |
| SQLite, sqlar | `turso_core` ohne Default-Features (`fs`, `json`, `time`, `uuid`, `pure-rust-crypto`), `flate2` mit `miniz_oxide` | SQLite neu in Rust, gleiches Dateiformat, siehe unten |
| JSON | `serde_json` | Einstellungen des Servers und Formen der Tafeln liegen als JSON in den Archiven |
| Oberflaeche | `gpui-kit` 0.13 (Longbridge) aus Git, festgelegt auf einen Commit; darin Zeds `gpui` 0.3.0, `gpui-base`, `gpui-component` | echo-260. Auf crates.io haengt `gpui-kit` noch an `gpui-pre`, Longbridges Schnappschuss von GPUI; erst `main` nutzt Zeds `gpui` 0.3.0 (nur die Makros kommen noch aus `gpui-pre-macros`). Sobald das veroeffentlicht ist, kommt es von crates.io. Braucht Rust 1.100 (`str::trim_prefix`). Fenster, Text, Widgets und GPU kommen alle von dort; `--shot` ueber `Window::render_to_image` |
| Bilder | `image` | PNG, JPEG, GIF/WebP animiert, BMP |
| Tray, Dialog, Zwischenablage | `tray-icon`, `rfd`, `arboard` (ohne Default-Features, nur Text) | Push-to-Talk ueber `GetAsyncKeyState` in `echo-devices` |
| Serverzustand | `parking_lot`, `arc-swap` | |
| Privates Netz | `tun-rs` mit eingebettetem Wintun, `getifaddrs` | nur Windows, siehe unten (echo-388) |
| CLI, Logs, Fehler | `clap`, `tracing`, `thiserror`, `anyhow` | |
| Tests | `cargo-llvm-cov`, `proptest`, `insta`, `tempfile`, `assert_no_alloc` | Zeilenabdeckung mindestens 60 % |

## Privates Netz (echo-388)

Mitglieder eines Servers erreichen sich unter festen Adressen, als haengen
sie am selben Switch: fuer Spiele mit LAN-Modus, Freigaben, eigene Dienste.

- **Der Server ist nur der Verteiler.** Er reicht IPv4-Pakete nach
  Zieladresse weiter und hat selbst weder Adapter noch Adresse, braucht also
  kein root. Er verwirft Pakete mit fremdem Absender und begrenzt Rundrufe.
  Verschluesselt ist je Strecke (QUIC), nicht von Ende zu Ende.
- **Eigene Verbindung je Tunnel** ueber denselben Port, angemeldet mit einer
  einmaligen Eintrittskarte wie Medien; so bremst das Netz die Sprache nicht.
  Ein Paket je Datagramm, MTU 1280; was am Anfang nicht hineinpasst, geht
  ueber einen eigenen Stream. Keine Standardroute, kein DNS.
- **Feste Adressen:** gespeichert ist die Hostnummer je Schluessel, das Netz
  (`10.x.0.0/16`, je Server ausgelost) steht in den Einstellungen.
- **Adapter ueber `tun-rs` und Wintun**, nur Windows (Linux und macOS:
  echo-394). Wintun ist ein signierter Treiber von WireGuard LLC und nicht
  quelloffen; seine Lizenz erlaubt die unveraenderte Weitergabe mit Software,
  die nur seine Schnittstelle nutzt. Er steckt in der Exe und wird aus dem
  Speicher geladen. Schicht 3 statt eines TAP-Adapters: kein eigener Treiber
  zu installieren, und Rundrufe reicht der Server weiter.
- **Zweiter Prozess mit Administratorrechten.** echo startet sich dafuer
  selbst, Windows fragt einmal je Sitzung. Der Prozess bekommt ueber eine
  Pipe nur Eintrittskarten, nie den Schluessel, und endet mit echo; der
  Adapter verschwindet mit ihm, auch nach einem Absturz.
- **Metrik 1**, damit die Suche der Spiele per Rundruf ins private Netz
  geht. Rundrufe anderer Programme gehen dann auch dorthin.
- Gemessen auf einem Rechner (echo-389): Umlauf im Median 88 µs, 500 Mbit/s
  ohne Verlust.

## Video-Codec: Messung und Entscheidung (echo-227)

AV1 in reinem Rust, ohne Assembler, auf einem i9-14900KF (24 Kerne), rav1e
0.8.1 mit speed 10 und `low_latency`, rav1d 1.1.0:

| Fall | Ergebnis |
|---|---|
| Bildschirm 720p30 | haelt mit Reserve |
| Bildschirm 1080p30 | haelt knapp, einzelne Frames zu spaet, ~10 Kerne belegt |
| Bildschirm 1440p | ~20 fps |
| Film 1080p24 (H.264 → AV1) | 15–23 fps, **nicht in Echtzeit** |
| Film 720p24 | 33 fps, mit Reserve |
| Dekodieren (rav1d) | unkritisch, 1080p 400+ fps |
| Latenz | ~160 ms bei 30 fps, davon ~133 ms feste Verzoegerung in rav1e (echo-233) |

Fallen: rav1d 1.x hat nur die C-ABI (`dav1d_*`), aus Rust aufrufbar, aber
ohne safe API; `rav1d-safe` ist AGPL. rusty_h264 setzt mit seinem
Default-Feature `global-alloc` einen globalen Allocator, der rav1e um
30–45 % bremst.

**Entscheidung (2026-10-18): AV1 ist zurueckgestellt.** Video kommt erst,
wenn ein Codec in reinem Rust die Faelle oben schafft oder die Regel fuer
Video anders entschieden wird. H.265 ist keine Abkuerzung: in Rust gibt es
reife Decoder (`rusty_h265`, `rust_h265`), aber keinen brauchbaren Encoder.


## H.264 und Kacheln: Messung (echo-234)

Gleiche Maschine, `--release` mit fat LTO. rusty_h264 0.16.1 mit
`default-features=false` und `std` + `asm` (Rust-SIMD, kein C, kein
Assembler), Konfiguration ab `EncoderConfig::baseline()`, ABR. Der Encoder
liefert jedes Paket sofort: Latenz = Encodezeit.

| Fall (ein Kern) | fps | Encode je Frame | Bitrate |
|---|---|---|---|
| Bildschirm 720p, Baseline Fast | 107 | 9 ms | 1,3–2,3 Mbit/s |
| Bildschirm 1080p, Baseline Fast | 47 | 21 ms | 1,9–2,9 Mbit/s |
| Bildschirm 1080p, Main (CABAC) Fast | 31–37 | 27–32 ms | 0,9–2,1 Mbit/s, an der Grenze |
| Bildschirm 1440p, Baseline Fast | 28 | 35 ms | **nicht in Echtzeit** |
| Film 1080p24, Main Fast, 5 Mbit/s | 30 | 28 ms | haelt |
| Film 720p24, Main Fast, 3 Mbit/s | 52 | 14 ms | mit Reserve |
| Dekodieren (rusty_h264) | 230–940 | 1–4 ms | |

Verlustfreie Kacheln (64 px, QOI + lz4_flex, Scroll-Erkennung ueber
Zeilen-Hashes), 1080p, ein Thread:

| Inhalt | Encode | Decode | Bitrate bei 30 fps |
|---|---|---|---|
| statisch | 1,4 ms | 0,05 ms | 0 |
| Tippen | 1,4 ms | 0,07 ms | 0,3 Mbit/s |
| Scrollen | 1,8 ms | 1,6 ms | 3,6 Mbit/s (ohne Scroll-Erkennung 27) |
| Video 640x360 im Fenster | 3,2 ms | 1,2 ms | 74 Mbit/s |

Der Testtext hatte kein ClearType und scrollte pixelgenau; echte
Bildschirme brauchen geschaetzt das Zwei- bis Dreifache.

Fallen: der Streaming-Encoder ist einstraengig (ein Kern je Strom, 1440p30
geht nicht); `EncoderConfig::new()` puffert (Lookahead, mb-tree) und liest
Umgebungsvariablen; IDR-Frames sind bei 1080p 235–260 KB; `global-alloc`
muss aus sein. `ruzstd` kann nur die schwaechste Stufe und taugt nicht.

**Empfehlung:** Bildschirm als Hybrid — verlustfreie Kacheln als Basis,
dauernd wechselnde Bereiche (Video, Animation) als Rechteck mit rusty_h264
Main Fast. Film mit rusty_h264 Main Fast, 1080p24 bei 5 Mbit/s. Beides in
reinem Rust und ohne die Verzoegerung von rav1e.
