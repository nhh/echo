# CLAUDE.md — Arbeitsregeln fuer echo (Rust)

Dieses Repository ist der Port von echo nach Rust: Sprachchat mit eigenem
Server und Client, der Client als **eine Datei je Plattform** fuer Windows,
Linux und macOS, der Server als Konsole fuer Windows und Linux. Das Vorbild ist das C#-Repository
`../wowts3` (github.com/nhh/wowts3, nicht oeffentlich; wie `../picasso.net`
nur fuer Maintainer mit Zugriff). Was dort steht, ist die Referenz fuer
Verhalten und Aussehen; hier wird es nicht 1:1 abgeschrieben, sondern in
idiomatischem Rust neu gebaut.

## 1. Vor jeder Aenderung

- Erst diese Datei, `README.md` und `docs/` lesen, dann den betroffenen Crate.
- Das Repository ist oeffentlich (MIT). Nichts Internes hinein: keine
  Zugangsdaten, keine Hostnamen von Servern, keine Kundendaten.
- Bei Fragen zum gewollten Verhalten im C#-Code nachsehen
  (`../wowts3/src/...`), nicht raten. `../wowts3` wird nicht veraendert.
- Die Oberflaeche des Clients ist **Zeds GPUI mit Longbridges gpui-kit**
  (echo-260), sonst nichts: kein Fork von GPUI, kein eigenes Widget-Crate,
  kein winit, kein vello daneben. Was gpui-kit nicht hat, wird als
  GPUI-Element im Client gebaut.
- Jede Aenderung endet mit:
  ```
  cargo fmt --all --check
  cargo clippy --workspace --all-targets -- -D warnings
  cargo llvm-cov --workspace --fail-under-lines 60
  cargo deny check
  ```
  UI-Aenderungen zusaetzlich mit `cargo run -p echo-client -- --shot out.png`
  und einem Blick auf das Bild.

## 2. Testabdeckung

- **Mindestens 60 % Zeilenabdeckung** ueber den ganzen Workspace, gemessen mit
  `cargo llvm-cov`. CI bricht darunter ab. Die Grenze wird nie gesenkt.
- Nichts wird pauschal aus der Messung genommen. Plattform-Code (WASAPI,
  Bildschirmaufnahme, Fenster) bleibt duenn: Logik gehoert in
  plattformfreie Funktionen hinter Traits, die sich ohne Geraet testen lassen.
- Getestet wird alles, was ohne Geraet geht: Protokoll-Roundtrips, Framing,
  Identitaet, Archive, Jitter-Puffer, Mixer, Pegel, Sprachaktivierung,
  Decoder (AC-3/E-AC-3/DTS gegen Referenz-PCM), Whiteboard-Dokument,
  Textumbruch, Server in-process mit zwei Clients ueber echtes QUIC auf
  localhost.
- Fuer Codecs und Parser `proptest`; fuer Ausgaben mit vielen Feldern
  `insta`-Snapshots. UI wird ueber `--shot` geprueft, nicht ueber
  Unit-Tests auf Zeichenaufrufe.
- Tests liegen als `#[cfg(test)] mod tests` neben dem Code; Tests ueber
  mehrere Crates (Server + Client) unter `tests/` des jeweiligen Crates.

## 3. Clean Code

- **Eine Verantwortung je Typ und je Crate.** `echo-core` kennt weder Skia
  noch Fenster; die Ansichten in `echo-client/src/ui` kennen kein QUIC; `echo-protocol` macht keine IO.
- **Kleine Funktionen mit sprechendem Namen.** Wenn ein Kommentar einen Block
  erklaert, wird der Block eine Funktion mit dem Kommentar als Namen.
- **Keine Magie.** Jede Zahl im Layout ist ein benanntes Token, jeder Timeout
  eine benannte `const` vom Typ `Duration`.
- **Fehler sind Werte.** Bibliotheken liefern `Result` mit eigenen
  `thiserror`-Typen; `anyhow` nur in den Binaries. Netzwerk- und
  Audiofehler erscheinen in der UI als Toast. Kein `unwrap()`/`expect()`
  ausserhalb von Tests, ausser mit Kommentar, warum es nicht scheitern kann.
  Kein `panic!` im Frame-Loop.
- **Ladezustaende stehen mindestens `MIN_LOADING` (500 ms, einstellbar)**
  (echo-290). Der Timer startet mit der Anfrage; kommt die Antwort frueher,
  wird das Ergebnis erst nach Ablauf gezeigt, damit der Spinner nicht
  flackert.
- **Immutable, wo moeglich.** Was die UI liest (Snapshot des Serverbaums,
  Nachrichten), ist ein unveraenderlicher Wert, geteilt ueber `Arc`.
  Veraenderlicher Zustand hat genau einen Eigentuemer.
- **`unsafe` nur in Plattform-Modulen** (Aufrufe ans Betriebssystem), je Block ein
  `// SAFETY:`-Kommentar. `#![forbid(unsafe_code)]` in allen anderen Crates.
- **Kein toter Code**, keine auskommentierten Bloecke, kein „fuer spaeter“.
- **Kommentare erklaeren warum, nicht was.** `///` am Typ sagt, wofuer er da
  ist und was er nicht tut; Inline-Kommentare markieren Entscheidungen und
  Fallstricke. Ticketnummern (`echo-<n>`) duerfen im Kommentar stehen, wenn
  sie eine Entscheidung begruenden.

## 4. Threads und Nebenlaeufigkeit

- Die UI laeuft auf **einem** Thread, dem Haupt-Thread von GPUI, und
  blockiert nie auf Netzwerk oder Audio.
- Netzwerk laeuft auf `tokio`. Ergebnisse kommen als Events ueber einen
  Kanal in die UI; eine GPUI-Entity leert ihn und ruft `cx.notify()`.
- Auf dem Server ist `ServerState` die einzige Stelle mit veraenderlichem
  Zustand, jede Methode eine atomare Aenderung unter einem Mutex. Sprachframes
  gehen daran vorbei ueber einen unveraenderlichen Snapshot (`ArcSwap`).
- Audio-Threads sind Echtzeit: keine Allokation, kein Lock mit
  Wartezeit, kein `await`. Sie reden mit dem Rest nur ueber lockfreie
  Ringpuffer und Atomics.

## 5. Stil

- Formatierung ist `rustfmt` (Standard), Lints sind `clippy` mit
  `-D warnings`; Abweichungen stehen in `[workspace.lints]` mit Begruendung.
- Edition 2024, die Toolchain steht in `rust-toolchain.toml`.
- Abhaengigkeiten nur ueber `[workspace.dependencies]`; jede neue Crate
  braucht einen Grund im Commit-Body.
- **Plattformen vor reinem Rust** (echo-260). Der Client laeuft unter
  Windows, Linux und macOS; was GPUI und cpal dafuer an `cc`, `bindgen` und
  `-sys`-Crates brauchen, ist erlaubt. Alles Uebrige bleibt Rust: Codecs
  immer in Rust, kein Media Foundation, kein ffmpeg, kein libopus, kein
  `ring`, kein `aws-lc-rs`, kein libsqlite3. `cargo deny check` (`[bans]` in
  `deny.toml`) haelt die Liste. Audio-Ein- und -Ausgabe laeuft auf allen
  Plattformen ueber `cpal`. Keine DLL wird mitgeliefert oder nachgeladen:
  der Client bleibt eine Datei. Einzige Ausnahme ist Wintun fuer das private
  Netz (echo-392): in die Exe eingebettet, aus dem Speicher geladen, nur im
  Prozess mit Administratorrechten.
- Code und Bezeichner Englisch, Kommentare und UI-Texte Deutsch
  (ae/oe/ue/ss in Kommentaren, echte Umlaute in UI-Texten).

## 6. Protokoll

- Jede Aenderung an den Nachrichtentypen in `echo-protocol` erhoeht
  `WIRE_VERSION`. Der Versionsvergleich passiert im Handshake, damit der
  Nutzer einen lesbaren Grund bekommt; die ALPN-Kennung bleibt versionslos.
- Server und Client werden zusammen ausgeliefert.
- **Kompatibilitaet zum C#-Vorgaenger ist kein Ziel mehr.** Der Rust-Server
  entwickelt sein `.sqlar`-Schema frei weiter; bestehende Archive des
  Rust-Servers werden beim Oeffnen automatisch vorwaerts migriert. Die
  vorhandenen C#-Fixtures unter `tests/fixtures/csharp` dienen weiterhin als
  Regressions- und Migrationsbasis.
- **Kein JSONL.** Der Client speichert Einstellungen, Favoriten und
  `known_hosts` in einer SQLite-Datei (`client.sqlite`, turso); die
  JSONL-Dateien des C#-Clients werden nicht gelesen.

## 7. Conventional Commits

Jede Commit-Nachricht folgt <https://www.conventionalcommits.org/> 1.0.0:

```
<typ>(<bereich>): <kurzbeschreibung>

<optionaler Body: was und warum, nicht wie>

Refs: echo-<n>
```

**Typen** (nur diese): `feat`, `fix`, `refactor`, `perf`, `test`, `docs`,
`build`, `ci`, `chore`, `style`.

**Bereiche** (optional): `protocol`, `quic`, `storage`, `core`, `audio`, `video`,
`session`, `server`, `ui`, `client`, `board`, `build`, `ci`, `deps`.

- **Jeder Commit nennt sein Ticket im Footer: `Refs: echo-<n>`**, auch
  Zwischenschritte und Tests. Ohne Ticket kein Commit. Beitraege von aussen
  nennen ihr GitHub-Issue (`Refs: #<n>`). `scripts/check-commits.sh` prueft
  das in CI.
- Kurzbeschreibung Englisch, Imperativ, klein, ohne Punkt, max. 72 Zeichen.
- Ein Commit = eine logische Aenderung. Refactoring und Feature nie mischen.
- `!` bzw. `BREAKING CHANGE:` bei inkompatiblen Aenderungen an
  Einstellungsdateien, CLI-Optionen oder Archivformat.
- Nach jedem Commit sind fmt, clippy und Tests inklusive Abdeckung gruen.

## 8. Tickets in YouTrack

Tickets liegen im YouTrack-Projekt **echo** (`echo-<n>`), dasselbe wie fuer
das C#-Repository.

- Summary beginnt mit `Bug:`, `Feature:` oder `Task:`, danach wie eine
  Commit-Kurzbeschreibung.
- Stage `Backlog` beim Anlegen, `Develop` waehrend der Arbeit, `Done` mit dem
  erledigenden Commit. Priority `Normal`, `Major` nur fuer Blocker.
- Was beim Arbeiten auffaellt und nicht sofort behoben wird, wird ein Ticket.
