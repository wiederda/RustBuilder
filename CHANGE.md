# CHANGE – RustBuilder (Entwicklungsdokumentation)

Dieses Dokument beschreibt Architektur, technische Entscheidungen,
Implementierungsfortschritt, bekannte Einschränkungen, offene Aufgaben und die
Änderungen an der gemeinsamen Rust-Core-Bibliothek. Anwenderdokumentation steht
in `README.md`.

---

## 1. Stand

- Version: `0.1.0` (Workspace `rustbuilder/`)
- Datum: 2026-12-30
- Zielplattform: Windows (x86_64), GUI mit egui/eframe 0.37 (glow)
- Abschlussprüfungen zuletzt erfolgreich:
  - `cargo fmt --check`
  - `cargo clippy --workspace --all-targets` (ohne Warnungen; Builds mit `--offline` ausgeführt)
  - `cargo test --workspace` (86 Tests in `rustbuilder-core`, 1 GUI-Test)
  - `cargo build --release`
- Zusätzlich manuell geprüft:
  - vollständige Release-Pipeline über `examples/release_smoke.rs` (echter
    Cargo-Build, `rc.exe`, Ressourcen in der EXE inkl. `FileVersion`/`ProductVersion`
    `1.2.3.0`, Release-Verzeichnis, ZIP, SHA-256, `SHA256SUMS.txt`, Cargo.toml
    bleibt unverändert)
  - Start von `RustBuilder.exe` (Release, ohne Konsole) und Logdatei-Ausgabe

---

## 2. Architektur

```text
rustbuilder/
├── Cargo.toml                 Workspace, Git-Abhängigkeiten, [patch]
├── Cargo.lock
├── README.md                  Anwenderdokumentation
├── CHANGE.md                  dieses Dokument
├── rustbuilder-core/
│   ├── src/
│   │   ├── lib.rs             Moduldeklarationen und Re-Exports
│   │   ├── version.rs         Cargo-Version, gezielte Versionsänderung (Patch/Minor/Major/Manuell, Bestätigung, toml_edit, Cargo.lock), Windows-Version, Platzhalter, Versionsvergleich, CHANGELOG-Abschnitt
│   │   ├── project.rs         Cargo-Metadaten, Paket-/Bin-Auswahl, maßgebliche Version samt Manifest (Paket/Workspace), Git-Info, Host-Target
│   │   ├── metadata.rs        Windows-Dateiinformationen (automatisch/konfigurierbar), Icon-Prüfung, optionale Hinweise
│   │   ├── config.rs          ProjectConfig, AppSettings, Validierung (blockierende Fehler), windows_hints, Einstellungen, Token-Helfer
│   │   ├── status.rs          StatusFlags, StatusInput, check_project_status, build_status, config_issues/config_hints
│   │   ├── build.rs           RC-Datei (optionale Werte/Icon), rc.exe-Suche, Ressourcenkompilierung, Cargo-Build mit Fortschritt/Abbruch
│   │   ├── release.rs         run_release, Release-Verzeichnis, Dateien kopieren, Prüfsummen, Vorschau
│   │   ├── archive.rs         ReleasePlan, Dateiauswahl, SHA-256, ZIP, SHA256SUMS.txt
│   │   └── github.rs          GitHubProvider-Trait, GitHubClient, Release-Request, publish_release
│   └── examples/
│       └── release_smoke.rs   manueller End-to-End-Smoke-Test (nicht Teil der Testsuite)
└── rustbuilder-gui/
    └── src/
        ├── main.rs            eframe-Start, Fenstergröße, windows_subsystem
        ├── app.rs             Zustand, Seiten, LogBuffer, Hintergrundjobs, Polling, Theme
        └── ui/
            ├── mod.rs         Sidebar, Karten, Banner, Buttons, Helfer, Seitendispatch
            ├── theme.rs       Farbschemata hell/dunkel, Style
            ├── dashboard.rs   Übersicht, Statuskarten, Neuprüfung, Schnellaktionen
            ├── projects.rs    Projektliste, Hinzufügen/Entfernen, Konfigurationseditor
            ├── build.rs       Build-Seite, Fortschritt, Ausgabe, Release-Übersicht
            ├── publish.rs     GitHub-Felder, Notes, Vorschau, Release-Prüfung, Upload
            ├── log.rs         Protokollanzeige, Filter, Log-Dateien öffnen
            └── settings.rs    Globale Einstellungen und Token-Verwaltung
```

### 2.1 Schichttrennung

- `rustbuilder-core` enthält die gesamte Fachlogik und kennt keine GUI.
  Fortschritt und Protokoll werden über das Trait `ReleaseObserver` nach außen
  gemeldet; Abbruch über `Arc<AtomicBool>`.
- `rustbuilder-gui` enthält ausschließlich Zustand, Darstellung und
  Thread-Steuerung. Build-, Archiv-, Validierungs- und GitHub-Logik werden nur
  über `rustbuilder-core`-APIs verwendet.
- Netzwerkzugriffe sind hinter `GitHubProvider` abstrahiert. `GitHubClient`
  ist die produktive Implementierung; Tests nutzen eine Fake-Implementierung.

### 2.2 Hintergrundaufgaben in der GUI

- Jede lang laufende Aufgabe (`StatusJob`, `BuildJob`, `PublishJob`,
  `ExistingCheckJob`) läuft in einem eigenen `std::thread` und meldet
  Ergebnisse über `std::sync::mpsc`.
- `BuildJob`/`PublishJob` teilen Fortschritt (`Arc<Mutex<SharedProgress>>`) und
  Abbruch-Flag (`Arc<AtomicBool>`) mit dem Thread; `JobObserver` schreibt
  Fortschritt, Ausgabezeilen und Meldungen in den `LogBuffer`.
- `RustBuilderApp::ui` pollt die Receiver nicht blockierend und fordert bei
  laufenden Aufgaben alle 120 ms ein Repaint an.
- Die Statusprüfung läuft beim Start (wenn `check_on_startup` aktiv ist und
  Projekte registriert sind) und nach Builds/Veröffentlichungen automatisch.
- Es läuft immer höchstens ein Build/Upload gleichzeitig; die Build-Seite
  deaktiviert den Start, solange eine andere Aufgabe läuft.

### 2.3 Build- und Ressourcenprozess

- `build.rs` erzeugt eine `.rc`-Datei (UTF-8, `#pragma code_page(65001)`) mit
  `VERSIONINFO` (Datei-/Produktversion `x,y,z,0`, interne/originale Namen
  automatisch aus dem Build-Ziel; konfigurierte Felder Produktname,
  Dateibeschreibung, Firma, Copyright) und optional `ICON`. Leere optionale
  Felder werden ausgelassen (keine Ersatzwerte); ohne gültiges Icon wird keine
  `ICON`-Ressource geschrieben. Die alte API `generate_rc` bleibt erhalten,
  `generate_rc_with_icon` erlaubt `icon_path = None`.
- Kompilierung mit `rc.exe` zu `.res`; Ablage unter
  `<target-dir>/rustbuilder/resources-<bin>.{rc,res}`.
- Der `.res`-Pfad wird als Rustc-Link-Argument `-C link-arg=<res>` über
  `CARGO_ENCODED_RUSTFLAGS` (zeichengetrennt mit `\x1f`) an Cargo übergeben;
  bestehende Flags aus `CARGO_ENCODED_RUSTFLAGS` bzw. `RUSTFLAGS` werden
  übernommen, `RUSTFLAGS` wird für den Kindprozess entfernt.
- Cargo wird immer mit `--manifest-path`, `--target <target>` (auch Host-Target
  explizit), `--bin <bin>` und optional `--package` aufgerufen. Das explizite
  `--target` stellt sicher, dass die EXE unter
  `<target-dir>/<target>/release/<bin>.exe` liegt und die Link-Argumente für
  den Ziel-Triple greifen.
- Die Cargo-Ausgabe wird zeilenweise gelesen, protokolliert und bei Abbruch
  wird der Kindprozess beendet.

### 2.4 Release-Ablauf (`run_release`)

1. `rustbuilder.toml` laden
2. Cargo-Metadaten und Version (nur aus `Cargo.toml`) ermitteln
3. Konfiguration validieren (`ProjectConfig::validate`; optionale
   Windows-Hinweise aus `windows_hints` werden nur protokolliert)
4. Windows-Ressourcen vorbereiten (auf Windows-Hosts; fehlendes/ungültiges Icon
   wird als Warnung protokolliert und ausgelassen)
5. Cargo-Release-Build
6. Release-Dateien planen (`plan_release`) und Release-Verzeichnis vorbereiten
   (`prepare_release_directory`; nicht leeres Verzeichnis nur mit
   `ReleaseOptions::overwrite_existing_dir`)
7. Dateien kopieren, SHA-256 je Datei bilden
8. ZIP erzeugen (`create_release_zip`, falls `release.zip = true`)
9. `SHA256SUMS.txt` schreiben (sortiert, immer)
10. `ReleaseResult` mit Dateiliste, Upload-Namen und Zeitstempeln liefern

Fehler werden als `CoreError` mit verständlichem Text zurückgegeben; ein
fehlgeschlagener Build erzeugt kein `ReleaseResult`.

### 2.5 GitHub-Veröffentlichung

- `ReleaseRequest` bildet `tag_name`, `name`, `body`, `draft`, `prerelease`,
  `make_latest`, `target_commitish` ab.
- `GitHubProvider` umfasst u. a. `release_by_tag`, `create_release`,
  `update_release`, `delete_asset`, `upload_asset` sowie die Auflistung von
  Assets/Releases.
- `publish_release` unterscheidet:
  - kein bestehendes Release: neues Release anlegen und alle Assets hochladen
  - bestehendes Release + `UpdateRelease`: nur Release-Felder ändern
  - bestehendes Release + `AddAssets`: nur fehlende Assets hochladen,
    vorhandene gleichen Namens werden übersprungen
  - bestehendes Release + `ReplaceAssets`: nur mit `replace_confirmed = true`;
    gleichnamige Assets werden gelöscht und neu hochgeladen
  - bestehendes Release + `Cancel`: keine Änderung (Fehler `Cancelled`)
- `ReplaceAssets` ohne Bestätigung liefert `ConfirmationRequired`.
- Die GUI prüft den Release-Status vorab (`release_by_tag`) und bindet das
  Ergebnis an Repository und Tag (`check_matches_current_form`). Ohne
  passende Prüfung ist der Upload deaktiviert.
- `load_release_notes` liest einen Markdown-Abschnitt für die aktuelle Version
  aus einer CHANGELOG-Datei, ohne die Datei zu verändern.
- `SHA256SUMS.txt` wird immer als Asset angeboten; das ZIP wird als Asset
  angeboten, wenn `release.zip = true`.

### 2.6 Statusermittlung (`status.rs`)

- `StatusFlag` ist eine Aufzählung kombinierbarer Statusangaben (als `Vec`
  mehrfach gleichzeitig möglich): `UpToDate`, `NotPublished`,
  `IncompleteRelease`, `LocalChanges`, `ConfigIncomplete`, `NoReleaseYet`,
  `GitHubUnreachable`, `AuthFailed`.
- `collect_status_input` sammelt lokale Cargo-Version, Windows-Version,
  Git-Branch/Commit, uncommittete Änderungen, Konfigurationsprobleme, lokale
  Build-Artefakte und (über `GitHubProvider`) das letzte Release inklusive
  Assets. Netzwerk-/Authentifizierungsfehler werden als Flags abgebildet und
  nicht als Absturz behandelt.
- `build_status` vergleicht Cargo-Version mit der letzten GitHub-Version
  (`compare_versions`, `version_from_tag`), prüft Vollständigkeit der Assets
  gegen `ReleasePlan::expected_asset_names` und kombiniert alle Flags.
- `ProjectStatus::config_issues` enthält nur blockierende Konfigurationsfehler;
  `ProjectStatus::config_hints` enthält unverbindliche Hinweise zu fehlenden oder
  ungültigen optionalen Windows-Angaben. Nur `config_issues` setzt
  `ConfigIncomplete`.

### 2.7 Protokollierung

- Die GUI nutzt den Dateilogger des Rust-Core
  (`rust_core_logging::file::init_file_logger`, stündliche Rotation) sowie
  `rust_core_logging::levels::{info,warn,error}`. Die Log-Dateien liegen unter
  `%APPDATA%\RustBuilder\logs\rustbuilder.log.<JJJJ-MM-TT-HH>`.
- Zusätzlich hält ein `LogBuffer` die letzten 4000 Meldungen für die
  Protokollseite; Build-/Upload-Ausgaben werden zusätzlich in
  `SharedProgress` (max. 400 Zeilen) angezeigt.
- Die Kernlogik meldet Build-, Kopier-, ZIP-, Prüfsummen- und GitHub-Schritte
  über `ReleaseObserver`; die GUI leitet sie an Dateilogger und Puffer weiter.
- Tokens werden nie protokolliert; GitHub-Meldungen enthalten nur Repository,
  Tag, Asset-Namen und Fehlertexte der API.

---

## 3. Technische Entscheidungen

| Thema | Entscheidung |
|-------|--------------|
| Rust-Core-Einbindung | Git-Abhängigkeiten ohne `rev`/`tag`/`branch` auf dem Standard-Branch `main`; `Cargo.lock` pinnt Commit `c76fa890120eda5ecc507a2cd5232ac21ceb57b5` (Paketversion `0.2.0` aus `[workspace.package] version`); kein `[patch]`; neuester Stand per `cargo update -p rust-core` |
| Lokale Core-Erweiterungen | Neues Crate `rust-core-archive`, Credential-Modul in `rust-core-security`, blockierende HTTP-Helfer in `rust-core-network`; additive Ergänzungen, keine Breaking Changes |
| Version | Ausschließlich aus der maßgeblichen `Cargo.toml` (`resolve_project_version`: Paketmanifest oder Workspace-Wurzel bei `version.workspace = true`); keine Version in `rustbuilder.toml` |
| Versionsänderung | Eigene Aktion `change_project_version` mit `VersionChangeRequest` (Patch/Minor/Major/Set) und Bestätigungsparameter `confirmed`; schreibt nur die maßgebliche `Cargo.toml` per `toml_edit` (Kommentare/Dekoration bleiben erhalten), aktualisiert vorhandene `Cargo.lock` per `cargo update --workspace --offline` (Fallback ohne `--offline`) und nimmt die Manifeständerung bei Lock-Fehler zurück; keine automatische Auslösung durch Build/Release |
| TOML-Bearbeitung | Neue direkte Core-Abhängigkeit `toml_edit = "0.22"` (bereits über `toml` im Lockfile vorhanden, Version 0.22.27; offline verfügbar) |
| Windows-Dateiinformationen | `metadata.rs`: `WindowsFileInfo` mit automatischen Feldern (`FileVersion`/`ProductVersion` = `x.y.z.0`, `OriginalFilename` = `<bin>.exe`, `InternalName` = `<bin>`) und konfigurierbaren Feldern; `IconInfo`/`resolve_icon` prüft relativen `.ico`-Pfad und ICO-Header; `windows_hints` meldet fehlende/ungültige optionale Angaben |
| Optionale Metadaten | Fehlende/ungültige `windows.*`-Angaben sind Hinweise, keine blockierenden Fehler: `validate` prüft Windows-Felder nicht mehr; RC lässt leere Werte und fehlendes Icon aus; `generate_rc_with_icon(..., None)` schreibt keine `ICON`-Ressource |
| Windows-Version | `x.y.z.0` über `windows_version`; `rc.exe` erhält `x,y,z,0` in `FILEVERSION`/`PRODUCTVERSION` |
| ZIP-Erstellung | Bevorzugt Rust-Core (`rust_core_archive::create_zip`); deterministische, sichere Eintragsnamen, atomare Datei |
| ZIP-Prüfung in Tests | `rust_core_archive::list_zip_names` |
| SHA-256 | `sha2` + `hex`, Kleinbuchstaben-Hex; `SHA256SUMS.txt` im Format `<hex>  <relativer/pfad>` (zwei Leerzeichen), sortiert |
| Release-Verzeichnis | `<release_root>/<Projekt>/<Version>`; bestehende nicht leere Verzeichnisse nur nach ausdrücklicher Bestätigung |
| Exe-Schutz | Release-Pfade werden relativ validiert; `..` und absolute Pfade werden abgelehnt |
| Cargo-Metadaten | `cargo metadata --no-deps --format-version 1` (über Rust-Core-Prozessausführung, ohne Konsolenfenster) |
| Git-Status | Nur lesende Git-Befehle (`rev-parse`, `branch`, `status --porcelain`); keine schreibenden Git-Aktionen |
| GitHub-API | GitHub REST API v3 über `rust_core_network::blocking::{request_bytes, upload_file}`; GET ohne Token erlaubt, Schreibzugriffe/Uploads nur mit Token |
| Token-Speicherung | Bevorzugt Windows-Anmeldeinformationsverwaltung (`RustBuilder` / `github-token`); Fallback Umgebungsvariable (`github_token_env`, Standard `RUSTBUILDER_GITHUB_TOKEN`, zusätzlich `GITHUB_TOKEN`) |
| GUI-Theme | Eigene helle/dunkle Palette, `ThemePreference::System/Light/Dark`, sofortige Anwendung |
| Anwendungssymbol | `rustbuilder-gui/assets/rustbuilder.ico` (7 Größen, 16–256 px), per `rustbuilder-gui/build.rs` mit `winresource` in die EXE eingebettet; zusätzlich `rustbuilder-64.rgba` über `ViewportBuilder::with_icon` als Fenster-/Taskleisten-Icon zur Laufzeit |
| Schriften | eframe-Feature `system_fonts` für vollständige Zeichenabdeckung unter Windows |
| Zwischenablage / Links | eframe mit `default-features = false` benötigt explizit die Features `clipboard` (Einfügen/Kopieren in Textfeldern und Kopieren-Buttons) und `links` (Öffnen von Hyperlinks); beide sind zusammen mit `default_fonts`, `glow` und `system_fonts` aktiviert |
| Tests | Fake-`GitHubProvider`, `tempfile`-Projekte; keine echten GitHub-Aufrufe in der Testsuite |

### 3.1 Abweichungen / Ergänzungen zur Spezifikation

- `rustbuilder.toml` enthält zusätzlich `build.bin` (Bin-Auswahl für
  Workspaces/Mehrfach-Binaries) und `release.exe_mode` (Modus der erzeugten
  EXE mit denselben vier Werten wie bei `release.files[].mode`, Standard
  `both`). Beides ist in der GUI editierbar.
- `build.bins` (mehrere ausführbare Ziele desselben Pakets) hat Vorrang vor
  `build.bin`. `build.targets` (Liste aus `package` und `bin`, `[[build.targets]]`)
  hat Vorrang vor `build.bins` und ermöglicht mehrere Ziele über verschiedene
  Workspace-Pakete hinweg. Alle Ziele werden einzeln mit ihren eigenen
  Windows-Ressourcen gebaut (gemeinsamer `.res`-Pfad, damit Cargo-Abhängigkeiten
  nur einmal übersetzt werden) und als `<ziel>.exe` ins Release übernommen. Die
  GUI bietet dafür eine projektweite Mehrfachauswahl aller erkannten Binaries
  (auch paketübergreifend) und speichert sie in `build.targets` bzw.
  `build.bins`; die Startkonfiguration übernimmt alle Binaries des
  Standardpakets. Status, Veröffentlichungsvorschau und Release-Plan
  berücksichtigen alle EXEs.
- Beim Hinzufügen eines Projekts trägt RustBuilder `rustbuilder.toml`
  automatisch in eine vorhandene `.gitignore` im Projektverzeichnis ein
  (`ensure_project_config_ignored`, erkennt auch `/rustbuilder.toml`, beachtet
  CRLF und legt ohne vorhandene `.gitignore` keine Datei an). Die Meldung und
  das Protokoll weisen auf die Änderung hin.
- `github.body` ist als optionaler Standardtext vorgesehen; die eigentlichen
  Release Notes werden in der GUI je Veröffentlichung gepflegt.
- `SHA256SUMS.txt` wird immer erzeugt und als Asset angeboten, auch wenn
  `release.zip = false`.
- Das ZIP-Archiv wird nur erzeugt, wenn `release.zip = true`, und dann als
  eigenes Asset hochgeladen. Bei `release.zip = false` werden Dateien mit
  Modus `zip` ("Nur im ZIP") ignoriert und `both` ("Einzeln + ZIP") wirkt wie
  `upload` (nur einzeln); es wird weder ein ZIP erzeugt noch kopiert.
- Ungespeicherte Änderungen im Projekt-Editor werden beim Start eines
  Release-Builds bzw. einer Veröffentlichung automatisch gespeichert, damit
  die Aktion den aktuellen GUI-Zustand (z. B. die ZIP-Checkbox) verwendet.

---

## 4. Änderungen am Rust-Core

Alle Änderungen sind **additiv** und wurden am 31.12.2026 mit Commit
`c76fa890120eda5ecc507a2cd5232ac21ceb57b5` auf `main` im Repository
`C:\_Lokale_Daten_ungesichert\source\GitHub\rust\rust-core` committet und
gepusht (vorher Basis-HEAD `188ee4ce12c3dbb650cf51e9a00454ce53b35a5f`).
Bereits vorher vorhandene Änderungen in `config`, `gui`, `network`, `process`
wurden nicht zurückgenommen.

| Crate / Datei | Änderung |
|---------------|----------|
| Workspace `Cargo.toml`, `CHANGELOG.md` | Version auf `0.2.0` erhöht, Changelog-Eintrag ergänzt |
| `crates/archive` (neu: `rust-core-archive`) | `ZipEntry`, `is_safe_archive_name`, `create_zip` (DEFLATE, atomar über temporäre Datei), `list_zip_names` |
| `crates/security` (`credentials`) | `store_secret`, `load_secret`, `delete_secret` (Windows-Anmeldeinformationsverwaltung), `load_secret_from_env`; `windows-sys`-Feature ergänzt |
| `crates/network` (`blocking`) | `HttpResponse`, `request_bytes`, `upload_file`, `get_limited_with_headers` für authentifizierte JSON-/Upload-Anfragen an die GitHub-API |
| `crates/config` | `load_toml`, `save_toml` (bereits vorhandene Ergänzung, von RustBuilder genutzt) |
| `crates/process` | `execution::configure_hidden_console`, `output::execute_and_capture_hidden` (bereits vorhandene Ergänzung, genutzt für Cargo/Git/rc.exe ohne Konsolenfenster) |
| `crates/gui` | `file_select`-Helfer mit `PathBuf`-Rückgabe, `pick_files_filtered` (bereits vorhandene Ergänzung, genutzt für Ordner-/Dateiauswahl) |
| `crates/platform` | `directories::config_dir` (bereits vorhanden, genutzt für `%APPDATA%\RustBuilder`) |

**Version und Aktualisierung:** Die Version `0.2.0` ist die Paketversion aus
`[workspace.package] version` in `rust-core/Cargo.toml`; sie wird beim
Git-Auflösen in `Cargo.lock` übernommen. Da das Repository keine Tags und keine
Crates.io-Veröffentlichung hat, ist der letzte Commit auf `main` die letzte
verfügbare Version. `Cargo.lock` pinnt diesen Commit für reproduzierbare
Builds; `cargo update -p rust-core` (aktualisiert alle Crates derselben
Git-Quelle) holt den aktuellen Stand von `main`. `RustBuilder` und
`AudioExtractor` binden `rust-core` ohne `[patch]` direkt per Git ein.

---

## 5. Implementierungsfortschritt

### Umgesetzt

- [x] Workspace-Struktur, Git-Abhängigkeiten auf `main` (ohne `[patch]`)
- [x] `rustbuilder-core`: Version, Projekt, Konfiguration, Status, Build,
      Release, Archiv, GitHub
- [x] Windows-Ressourcen inkl. EXE-Icon und Versionseigenschaften (End-to-End
      verifiziert: `FileVersion`/`ProductVersion` `1.2.3.0`, Produktname,
      Beschreibung, Firma, Copyright in der gebauten EXE)
- [x] Release-Pipeline inkl. ZIP, SHA-256 und `SHA256SUMS.txt`
- [x] GitHub-API über `GitHubProvider`-Abstraktion, bestehende Releases mit
      vier Aktionen, ausdrückliche Bestätigung für `ReplaceAssets`
- [x] Token-Verwaltung über Windows-Anmeldeinformationsverwaltung mit
      Umgebungsvariablen-Fallback
- [x] Automatische/manuelle Projektprüfung mit kombinierbaren Statusangaben
- [x] GUI: Übersicht, Projekte (inkl. vollständigem Editor), Build,
      Veröffentlichung, Protokoll, Einstellungen; hell/dunkel; Hintergrundjobs
      mit Fortschritt und Abbruch
- [x] Zwischenablage (Einfügen mit Strg+V, Ausschneiden/Kopieren, Kopieren-
      Buttons) und externe Links über eframe-Features `clipboard`/`links`
- [x] Protokollierung über Rust-Core-Dateilogger und In-Memory-Anzeige
- [x] Erweiterung „Versionsverwaltung und Windows-Dateiinformationen“:
      maßgebliche Version samt Manifest in Projektansicht, eigenständige
      Versionsänderung (Patch/Minor/Major/Manuell) mit Vorschau und
      Bestätigung, `Cargo.lock`-Aktualisierung, GUI-Bereich für alle
      Windows-Dateiinformationen mit Kennzeichnung „Automatisch“/
      „Konfigurierbar“, Live-Hinweise für fehlende/ungültige optionale Angaben,
      optionale Windows-Metadaten/Icon ohne Blockade für Build und Release
- [x] 86 automatisierte Tests in `rustbuilder-core` und 1 GUI-Test
- [x] `README.md` und `CHANGE.md` um Versionsänderung, Trennung
      Version/Build/Release, Windows-Dateiinformationen, Pflege in
      `rustbuilder.toml` und optionale Metadaten in der Release-Prüfung ergänzt
- [x] End-to-End-Smoke-Test `examples/release_smoke.rs`
- [x] `cargo fmt --check`, `cargo clippy --workspace --all-targets`,
      `cargo test --workspace`, `cargo build --release` erfolgreich

### Automatisierte Tests (Auswahl)

- `version`: Version mit optionalem `v`-Präfix, Windows-Version `x.y.z.0`,
  Platzhalter, Versionsvergleich, CHANGELOG-Abschnitt; Patch/Minor/Major/
  manuelle gültige Version, Zurückweisung ungültiger Versionen, Abbruch ohne
  Bestätigung ohne Dateiänderung, Kommentar-/Formatierungserhalt, Änderung des
  maßgeblichen Workspace-Manifests bei `version.workspace = true`, konsistente
  `Cargo.lock`-Aktualisierung
- `metadata`: Ableitung Datei-/Produktversion `x.y.z.0` und Build-Ziel-Felder,
  Übernahme konfigurierbarer Felder, relative/ungültige/fehlende Icon-Pfade,
  ICO-Header-Prüfung, fehlende optionale Metadaten → nur Hinweise, vollständige
  Metadaten → keine Hinweise
- `config`: Beispielkonfiguration aus der Spezifikation, Speichern/Laden,
  Einstellungen/Projektliste, ungültige Werte/Pfade/fehlende Dateien,
  Token-Helfer nicht in Dateien; fehlende optionale Windows-Metadaten blockieren
  die Validierung nicht, vollständige Metadaten erzeugen keine Hinweise
- `project`: Cargo-Version (Paket und Workspace-inherited), Paket-/Bin-Auswahl
  inkl. Fehler bei Mehrdeutigkeit
- `build`: RC-Inhalt mit Version/Metadaten, Platzhalter-Ersetzung nur aus
  Cargo, RC ohne leere optionale Werte/ohne ICON-Ressource, Cargo-Argumente,
  `CARGO_ENCODED_RUSTFLAGS`; echte EXE-Ressourcentests (Build eines
  Testprojekts und Prüfung der `VersionInfo` der erzeugten EXE mit und ohne
  konfigurierte optionale Metadaten/Icon; Build verändert `Cargo.toml` nicht)
- `archive`: SHA-256 bekannter Inhalte, `SHA256SUMS.txt` sortiert, ZIP-Erstellung,
  Platzhalter im Ziel, Dateiauswahl-Modi, fehlende Dateien, doppelte Ziele,
  leeres ZIP
- `release`: Release-Verzeichnis-Layout, kein stilles Überschreiben, Vorschau
  der Upload-Dateien, Kopieren + Prüfsummen, Abbruch vor Build bei ungültiger
  Konfiguration/fehlender Datei, Release verändert `Cargo.toml` nicht, fehlende
  optionale Windows-Metadaten blockieren den Release-Plan nicht, echte
  technische Fehler (fehlende Datei, falsches Profil) bleiben blockierend
- `status`: unvollständige Konfiguration ohne GitHub-Aufruf, fehlende optionale
  Windows-Angaben erscheinen als `config_hints` statt `config_issues`
- `github`: neues Release + Uploads, bestehendes Release aktualisieren, Assets
  hinzufügen, bestätigtes Ersetzen (löschen + neu hochladen), Abbruch,
  Bestätigungspflicht, Serialisierung der Release-Felder, Prozentkodierung,
  Fehlerbehandlung bei nicht erreichbarem GitHub, Release-Info-Parsing
- `status`: kombinierte Flags (z. B. aktuell + lokale Änderungen), unvollständige
  Konfiguration ohne GitHub-Aufruf, fehlende Assets, kein Release, neuere lokale
  Version, GitHub nicht erreichbar/Authentifizierung fehlgeschlagen,
  Tag-Versionen, lokale Artefakte, Sammeln der Status-Eingaben

### Manuelle Prüfungen

- `cargo run -p rustbuilder-core --offline --example release_smoke`:
  vollständiger Build eines Testprojekts mit `rc.exe`, Ressourcenprüfung über
  `(Get-Item exe).VersionInfo`, ZIP-Einträge und `SHA256SUMS.txt`
- Start von `RustBuilder.exe` (Release): Prozess läuft stabil, Logdatei wird
  unter `%APPDATA%\RustBuilder\logs\` geschrieben

---

## 6. Bekannte Einschränkungen

- **Rust-Core-Aktualisierung:** Die Git-Abhängigkeit nutzt `main`, wird aber
  durch `Cargo.lock` auf einen Commit gepinnt. Ein normaler Build lädt nicht
  automatisch neuere Commits; dafür ist `cargo update -p rust-core` nötig.
  Tags/Releases gibt es im rust-core-Repository nicht. Siehe Abschnitt 4.
- **Windows-only:** Nur Windows-Ziele werden unterstützt
  (`build.target` muss `windows` enthalten); Linux/macOS-Builds und
  Cross-Compilation sind nicht Bestandteil der ersten Version.
- **Windows SDK erforderlich:** Ohne `rc.exe` schlägt der Release-Build mit
  klarer Meldung fehl. Das Icon ist optional; wenn angegeben, muss es eine
  gültige `.ico`-Datei relativ zum Projektverzeichnis sein (sonst Hinweis und
  Build ohne `ICON`-Ressource).
- **Versionsänderung mit bestehender `Cargo.lock`:** Die Aktualisierung ruft
  `cargo update --workspace` auf (zuerst `--offline`, bei Bedarf mit
  Netzwerkzugriff). Schlägt das fehl, wird die Änderung an der `Cargo.toml`
  zurückgenommen und ein Fehler angezeigt.
- **Keine manuellen Overrides für Windows-Datei-/Produktversion:** Beide werden
  immer aus der Cargo-Version abgeleitet (`x.y.z.0`); ein von der
  Projektversion abweichender Wert ist nicht vorgesehen.
- **Nur ein Build/Upload gleichzeitig:** Parallele Builds mehrerer Projekte sind
  nicht vorgesehen.
- **Kein Sitzungs-Persistenz-Reset:** `last_release` (Release-Übersicht) lebt
  nur in der laufenden Sitzung. Nach einem Neustart kann die Veröffentlichung
  auf das vorhandene Release-Verzeichnis zurückgreifen, sofern die Dateien dort
  liegen.
- **Veröffentlichung benötigt Statusprüfung:** Vor jedem Upload muss der
  GitHub-Release-Status für Repository und Tag in der Sitzung geprüft worden
  sein; Änderungen an Repository/Tag setzen die Prüfung zurück.
- **Release Notes aus CHANGELOG:** Die Erkennung erwartet eine
  Markdown-Überschrift mit der Version (z. B. `## [1.2.0]` oder `## 1.2.0`);
  andere Formate müssen über „Aus Datei laden“ oder direkt im Textfeld gepflegt
  werden.
- **Protokollanzeige:** Der In-Memory-Puffer ist auf 4000 Zeilen, die
  Build-/Upload-Ausgabe auf 400 Zeilen begrenzt; vollständige Protokolle stehen
  in den rotierenden Log-Dateien.
- **Keine Code-Signierung, kein MSI, keine Selbstaktualisierung, keine CLI.**
- **Einstellungsdatei:** Unbekannte/future Felder werden über `serde`-Defaults
  tolerant gelesen; ein manuelles Zurücksetzen erfolgt durch Löschen von
  `%APPDATA%\RustBuilder\settings.toml`.
- **Netzwerkfehler:** Die Statusprüfung zeigt Netzwerk-/Auth-Fehler als Flags;
  Uploads brechen mit verständlicher Meldung ab.

---

## 7. Offene Aufgaben / mögliche Erweiterungen

1. Rust-Core-`CHANGELOG.md`-Encoding prüfen (Umlaute erscheinen im lokalen
   Diff teilweise als Ersatzzeichen).
2. Optional: Persistenz der letzten Release-Übersicht über Sitzungen hinweg.
3. Optional: mehrere Projekte gleichzeitig bauen (Warteschlange).
4. Optional: weitere GitHub-Aktionen (Release löschen, Assets einzeln
   entfernen) mit denselben Bestätigungspflichten.

---

## Nachtrag 31.12.2026: Release-Build von RustBuilder selbst

- Fehlerbild im Log (`rustbuilder.log.2026-12-31-08`) beim Release von RustBuilder über RustBuilder: `CVTRES : fatal error CVT1100: Doppelte Ressource. type:VERSION, name:1, language:0x0409`, danach `LNK1123` und Cargo-Exit 101.
- Ursache: Die Linker-Kommandozeile enthielt sowohl die von RustBuilder erzeugte `resources-rustbuilder-gui.res` als auch die von `rustbuilder-gui/build.rs` per `winresource` erzeugte `main_res.res` – beide mit `VERSIONINFO` name 1, Sprache `0x0409`.
- Lösung: `rustbuilder-gui/build.rs` prüft `CARGO_ENCODED_RUSTFLAGS` auf ein bereits von RustBuilder verlinktes `.res` (`link-arg=...res`) und überspringt in diesem Fall `winresource` (`cargo:rerun-if-env-changed=CARGO_ENCODED_RUSTFLAGS`). Bei direktem `cargo build` bleibt `winresource` aktiv. In `rustbuilder.toml` unter `[windows]` wurden `icon = "rustbuilder-gui/assets/rustbuilder.ico"` und `file_description` gesetzt, damit der verwaltete Release-Build Icon und Beschreibung aus der RustBuilder-Ressource erhält.
- Verifiziert: Release-Build von `rustbuilder-gui` mit `CARGO_ENCODED_RUSTFLAGS` (`-C\x1flink-arg=<.res>`) erfolgreich; die erzeugte `RustBuilder.exe` hat `FileVersion`/`ProductVersion` `0.1.0.0`, `ProductName=RustBuilder`, `OriginalFilename=RustBuilder.exe`, `InternalName=RustBuilder`, Beschreibung und das orangefarbene RustBuilder-Icon (Zentrum RGB 222,105,35). Direkter `cargo build --release` weiterhin erfolgreich.
- Dokumentiert in `README.md` Abschnitt 13 (Fehlerbehebung).