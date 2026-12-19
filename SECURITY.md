# Sicherheit

## Eine Luecke melden

Bitte **kein oeffentliches Issue**. Nutze stattdessen die private Meldung
von GitHub: im Repository unter **Security → Report a vulnerability**.

Hilfreich sind:

- was betroffen ist (Server, Client, Protokoll, Archive),
- wie es sich ausloesen laesst,
- was ein Angreifer damit erreicht.

Du bekommst innerhalb einer Woche eine Antwort. Wir beheben die Luecke,
bevor sie oeffentlich wird, und nennen dich auf Wunsch im Hinweis zur
Behebung.

## Was unterstuetzt wird

Gepflegt werden das jeweils aktuelle Release und der aktuelle Stand von `main`.

## Code Signing

Offizielle Windows-Releases (`.msi` und `.exe`) werden ueber GitHub Actions
gebaut und sind fuer kostenfreies Code Signing ueber SignPath.io (SignPath
Foundation) eingerichtet. Rollen, Datenschutz-Zusicherung und Pruefschritte
stehen in [CODE_SIGNING_POLICY.md](CODE_SIGNING_POLICY.md).

## Was echo selbst tut

- Abhaengigkeiten werden in CI mit `cargo deny check advisories` gegen die
  RustSec-Datenbank geprueft; Dependabot schlaegt Updates woechentlich vor.
- Keine Bibliotheken in C, C++ oder Assembler, auch nicht fuer
  Verschluesselung (`cargo deny check bans`).
