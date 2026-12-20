# Hardware-Video in echo

## TL;DR

- **Bildschirm- und Game-Streams laufen auf dem Video-ASIC der GPU**:
  Vulkan Video unter Windows und Linux, VideoToolbox unter macOS. Die CPU
  bleibt fuer das Spiel frei.
- **Encoder-Kette `gpu265 → gpu264 → cpu264`**: erst H.265 in Hardware,
  sonst H.264 in Hardware, sonst H.264 in Software (`rusty_h264`).
- **Decoder je Codec**: H.265 nur `gpu265`, H.264 `gpu264 → cpu264`.
- **Alles in Rust**, ohne FFmpeg, Media Foundation oder eine DLL. Die
  Hardware-Anbindung kommt aus `gpu-video` (smelter, MIT).
- **Gemessen** (RTX 4090, 1080p60, lokaler Server): rund 56 fps,
  Encode 1,7 ms, Decode 2,6 ms, 1,75 Mbit/s.
- **Stream-Infos** zeigen Codec, GPU/CPU, FPS, Bitrate, Jitter, Verlust
  und Zeiten: Info-Knopf in der Kopfleiste oder Taste `i`.

## Was wo laeuft

| Strecke | Pfad | Code |
|:--|:--|:--|
| Bildschirm/Game senden | `gpu265 → gpu264 → cpu264` | `crates/echo-devices/src/video/encode.rs` |
| Bildschirm/Game ansehen | H.265: `gpu265`; H.264: `gpu264 → cpu264` | `crates/echo-devices/src/video/decode.rs` |
| Eigene Vorschau | ueber den Server zurueck und regulaer dekodiert, ohne eigenen Ton | `crates/echo-client/src/screen/live.rs`, `crates/echo-server/src/streams.rs` |
| Kino senden (Host) | `cpu264` (`rusty_h264`, GOP-parallel) | `crates/echo-client/src/cinema/pool.rs` |
| Kino ansehen | wie Bildschirm ansehen | `crates/echo-client/src/cinema/viewer.rs` |
| Filmdateien lesen | `rusty_h264` bzw. `rusty_h265` (CPU) | `crates/echo-media` |

## Wie es funktioniert

- **Ein Geraet je Prozess.** Das `VideoDevice` wird einmal geoeffnet, die
  Faehigkeiten werden einmal abgefragt (`video/gpu.rs`). Qualitaets-, FPS-
  und Streamwechsel kosten keine neue Vulkan-Initialisierung.
- **Niedrige Latenz.** Der Decoder arbeitet 1-in-1-out ohne Submission in
  der Schwebe. Bei mehreren fertigen Bildern zeigt er das neueste.
- **Codec im Paket.** Jedes `VideoFrame` traegt seinen Codec (Byte 11,
  Bit 1). Der Zuschauer wechselt den Decoder ohne Neuverbindung.
  `WIRE_VERSION` ist dafuer auf 34 gestiegen.
- **Fallback zur Laufzeit.** Scheitert der Hardware-Encoder mitten im
  Stream, kodiert dasselbe Bild auf der naechsten Stufe weiter. Scheitert
  `gpu264` beim Dekodieren, uebernimmt `cpu264`.
- **Verlust.** Fehlen Pakete, verwirft der Decoder bis zum naechsten
  Keyframe (Strict-Modus) und fordert einen an, statt Artefakte zu zeigen.

## Warum ein Fork von gpu-video

`gpu-video` 0.5.0 kann H.265 kodieren, aber nicht dekodieren. Der
Hardware-Decode fuer H.265 (Parser, Referenzverwaltung, Vulkan Video und
VideoToolbox) liegt als Upstream-PR
[software-mansion/smelter#2395](https://github.com/software-mansion/smelter/pull/2395)
vor. Bis er gemerged ist, haengt echo am Fork `nhh/smelter`, festgelegt auf
einen Commit (`Cargo.toml`, freigegeben in `deny.toml`). Danach geht es
zurueck auf crates.io.

## Getestet

| Plattform | GPU | Stand |
|:--|:--|:--|
| Windows 11 | NVIDIA RTX 4090 (Vulkan Video) | gpu-video-Tests 27/27, echo Ende-zu-Ende mit drei Monitoren und lokalem Server |
| macOS 26 | Apple M5 (VideoToolbox) | gpu-video-Tests 27/27 im Fork; echo-Stream noch nicht |
| Linux | — | **noch nicht getestet** |

## Grenzen

- **Kein `cpu265`.** Es gibt keinen echtzeitfaehigen H.265-Encoder in Rust.
  Ein Zuschauer ohne Hardware-H.265-Decode kann einen H.265-Stream derzeit
  nicht ansehen; der Sender weicht dafuer noch nicht auf H.264 aus (echo-340).
- **Kino-Host kodiert auf der CPU.** Die Umstellung auf `gpu264` steht aus.
- **AMD und Intel** sind unter Vulkan Video noch nicht gegengetestet.
