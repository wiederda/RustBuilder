# RustBuilder

RustBuilder ist eine Windows-Desktop-Anwendung (Rust, egui/eframe) zur Verwaltung,
zum Release-Build, zur Archivierung und zur GitHub-Veröffentlichung mehrerer
lokaler Rust-Projekte.

Die Anwendung bündelt die typischen Schritte einer Windows-Veröffentlichung in
einer Oberfläche:

- Projekte über ihre `Cargo.toml` verwalten (auch Cargo-Workspaces)
- Cargo-Release-Build mit eingebetteten Windows-Dateieigenschaften und EXE-Icon
- Release-Dateien in einem gemeinsamen Release-Verzeichnis sammeln
- ZIP-Archiv und SHA-256-Prüfsummen (`SHA256SUMS.txt`) erzeugen
- GitHub-Release-Felder pflegen, Release-Dateien in einer Vorschau prüfen und
  als GitHub-Release veröffentlichen
- alle registrierten Projekte beim Start automatisch auf ihren Status prüfen
- alle Vorgänge in einem Protokoll festhalten

RustBuilder trifft keine unbeauftragten Änderungen: Es gibt keine automatischen
Git-Commits, Pushes oder Tags, keine Versionsänderungen an `Cargo.toml` oder
`CHANGELOG.md`, keine Uploads ohne ausdrückliche Bestätigung und kein
Überschreiben bestehender Release-Verzeichnisse ohne vorherige Bestätigung.

---

## 1. Voraussetzungen

- Windows 10 oder Windows 11 (64-Bit)
- Installierte Rust-Toolchain mit `cargo` und `rustc` im `PATH`
  (MSVC-Toolchain, z. B. `stable-x86_64-pc-windows-msvc`)
- Windows SDK mit dem Ressourcencompiler `rc.exe`
  (wird für die Windows-Dateieigenschaften und das EXE-Icon benötigt)
- Internetzugang für die GitHub-Prüfung und für Uploads (Build selbst läuft lokal)
- Für GitHub-Schreibzugriffe: ein GitHub-Token (siehe Abschnitt 4)

`rc.exe` wird in dieser Reihenfolge gesucht:

1. Umgebungsvariable `RC` (vollständiger Pfad zur `rc.exe`)
2. `rc.exe` im `PATH`
3. Installierte Windows Kits unter
   `C:\Program Files (x86)\Windows Kits\10\bin\<Version>\x64\rc.exe`

---

## 2. Installation und Start

RustBuilder wird aus dem Quellcode gebaut. Wechseln Sie in das Verzeichnis
`rustbuilder` (dort liegt die Workspace-`Cargo.toml`) und bauen Sie das Release:

```powershell
cargo build --release
```

Die ausführbare Datei heißt `RustBuilder.exe` und liegt im `release`-Verzeichnis
des Cargo-Zielverzeichnisses (Standard: `target\release\RustBuilder.exe`, bei
umgeleitetem `target-dir` entsprechend dort). Die Anwendung startet ohne
Konsolenfenster.

Starten Sie `RustBuilder.exe` per Doppelklick. Der Anwendungszustand wird im
Benutzerprofil gespeichert; es sind keine Administratorrechte erforderlich.

> Hinweis zur Entwicklung: Der Workspace bindet `rust-core` über Git auf dem
> Standard-Branch `main` ein (ohne `[patch]`). Die Version `0.2.0` stammt aus
> `[workspace.package] version` des rust-core-Repositories; `Cargo.lock` pinnt
> den Commit `c76fa89`. Den neuesten Stand auf `main` übernimmt
> `cargo update -p rust-core` (für alle rust-core-Crates). Tags oder
> Crates.io-Veröffentlichungen dieses Repositories gibt es nicht. Details stehen
> in `CHANGE.md`.

---

## 3. Überblick über die Oberfläche

Die Navigation befindet sich links:

| Seite | Aufgabe |
|------|---------|
| **Übersicht** | Statuskarten aller Projekte, automatische und manuelle Prüfung, Schnellaktionen |
| **Projekte** | Projekte hinzufügen/entfernen, `rustbuilder.toml` bearbeiten |
| **Build** | Release-Build starten, Fortschritt/Ausgabe verfolgen, Release-Übersicht |
| **Veröffentlichung** | GitHub-Release-Felder, Vorschau, Prüfung bestehender Releases, Upload |
| **Protokoll** | Protokollmeldungen filtern, kopieren, Log-Verzeichnis öffnen |
| **Einstellungen** | Release-Wurzelverzeichnis, Design (hell/dunkel), Prüfung beim Start, GitHub-Token |

Das Design kann in den Einstellungen auf **Hell**, **Dunkel** oder **System**
gestellt werden. Die Oberfläche passt sich an die Fenstergröße an.

---

## 4. Erste Einrichtung

1. **Einstellungen** öffnen.
2. **Release-Wurzelverzeichnis** wählen, z. B. `D:\RustBuild`. Alle Releases
   landen darunter unter `<Release-Wurzel>\<Projekt>\<Version>`.
3. Optional **Design** und **automatische Prüfung beim Programmstart** einstellen.
4. Optional **GitHub-Token** hinterlegen:
   - Geben Sie den Token in das Passwortfeld ein und klicken Sie auf
     **Token speichern**. Er wird in der Windows-Anmeldeinformationsverwaltung
     unter dem Dienst `RustBuilder` und dem Konto `github-token` gespeichert.
   - Alternativ kann der Token über eine Umgebungsvariable bereitgestellt werden.
     Der Variablenname ist in den Einstellungen konfigurierbar (Standard:
     `RUSTBUILDER_GITHUB_TOKEN`); zusätzlich wird `GITHUB_TOKEN` gelesen.
5. **Einstellungen speichern**.

Der Token wird niemals in Projektdateien, `Cargo.toml`, `rustbuilder.toml`,
Quellcode, Repository, Protokolldateien oder Release-Verzeichnissen abgelegt.
Tokens werden auch nicht im Protokoll angezeigt.

Für öffentliche Repositorys sind Lesezugriffe (Statusprüfung) auch ohne Token
möglich. Schreibende GitHub-Aufrufe und Uploads benötigen immer einen Token.

---

## 5. Projekte verwalten

### 5.1 Projekt hinzufügen

1. Seite **Projekte** öffnen.
2. Projektverzeichnis auswählen (Ordner mit `Cargo.toml`) und **Hinzufügen**.
3. RustBuilder erkennt das Cargo-Projekt über seine `Cargo.toml`:
   - **Normales Paket**: Paket und Binärziel werden automatisch erkannt. Hat das
     Paket mehrere Binaries (z. B. GUI und CLI), werden alle erkannt und in der
     Startkonfiguration unter `build.bins` aufgenommen.
   - **Workspace**: Paket und ausführbare Ziele werden aus den Metadaten
     gelesen. Die Build-Ziele aller Workspace-Pakete erscheinen im
     Konfigurationseditor als Mehrfachauswahl; Paket und Binaries lassen sich
     dort gemeinsam auswählen.
4. Existiert im Projekt noch keine `rustbuilder.toml`, legt RustBuilder eine
   Startkonfiguration an (Projektname, Paket/Bin, bereits vorhandene typische
   Dateien wie `README.md`, `LICENSE`, `CHANGELOG.md`, `assets/app.ico`).
   Optionale Windows-Angaben (z. B. Beschreibung, Firma, Copyright, Icon)
   können Sie anschließend im Editor ergänzen; sie sind für Build und Release
   nicht zwingend erforderlich.
5. Existiert im Projektverzeichnis bereits eine `.gitignore`, trägt RustBuilder
   `rustbuilder.toml` automatisch ein, sofern der Eintrag noch fehlt. Ohne
   vorhandene `.gitignore` wird keine neue Datei angelegt.

### 5.2 Projekt entfernen

Mit **Entfernen** wird das Projekt nur aus der RustBuilder-Liste gestrichen.
Dateien und Repository bleiben unangetastet.

### 5.3 Konfigurationseditor

Auf der Seite **Projekte** bearbeiten Sie für das ausgewählte Projekt:

- Projektname (`project.name`)
- Build-Paket, Binaries, Ziel-Triple (`build.package`, `build.bin`, `build.bins`, `build.targets`, `build.target`)
- Windows-Dateieigenschaften (`windows.*`)
- Release-Optionen und Dateiliste (`release.*`, `[[release.files]]`)
- GitHub-Release-Felder (`github.*`)

Die Felder werden vor dem Speichern geprüft. Blockierende Fehler (z. B.
ungültige Pfade, nicht vorhandene Quelldateien, fehlende Pflichtfelder oder
ungültige Repository-Angaben) werden als Fehler angezeigt und verhindern den
Release-Build. Fehlende oder ungültige **optionale** Windows-Angaben (z. B.
Icon, Beschreibung, Firma, Copyright) werden nur als Hinweis angezeigt und
blockieren weder Build noch Release.

### 5.4 Projektversion ändern

Oben in der Projektansicht steht die aktuelle **Projektversion** groß mit
Herkunft und maßgeblichem Manifest:

- Bei einem normalen Paket stammt sie aus `[package] version` der
  `Cargo.toml` des gewählten Pakets.
- Bei Workspaces mit `version.workspace = true` stammt sie aus
  `[workspace.package] version` der Workspace-Wurzel-`Cargo.toml`.

Über die eigenständige Aktion **Projektversion** können Sie die Version ändern:

- **Patch** (`1.2.0` → `1.2.1`), **Minor** (`1.2.0` → `1.3.0`), **Major**
  (`1.2.0` → `2.0.0`) oder eine **manuelle** gültige SemVer-Angabe.
- Die neue Version wird vor dem Schreiben als Vorschau `alte Version → neue
  Version` angezeigt. Erst mit **Versionsänderung bestätigen** werden Dateien
  geändert; **Abbrechen** lässt alle Dateien unverändert.
- Geschrieben wird ausschließlich die maßgebliche `Cargo.toml` (bei geerbten
  Workspace-Versionen die Workspace-Wurzel). Kommentare und Formatierung bleiben
  möglichst erhalten.
- Eine vorhandene `Cargo.lock` wird über `cargo update --workspace` konsistent
  aktualisiert. Schlägt das fehl, wird die Änderung an der `Cargo.toml`
  zurückgenommen und eine verständliche Fehlermeldung angezeigt.
- Ungültige Versionen (z. B. `1.2` oder `abc`) werden abgewiesen.

**Klare Trennung:** Die Versionsänderung ist ein eigener Vorgang und startet
weder Build noch Veröffentlichung. Ein Build und ein Release verwenden die
jeweils aktuelle Projektversion, verändern sie aber nie selbstständig.

---

## 6. Projektkonfiguration `rustbuilder.toml`

Jedes Projekt erhält im Repository eine eigene `rustbuilder.toml`. Die führende
Version wird **ausschließlich aus der maßgeblichen `Cargo.toml`** gelesen
(Paketmanifest oder Workspace-Wurzelmanifest bei `version.workspace = true`) und
nur über die eigenständige Aktion in der Projektansicht geändert. In
`rustbuilder.toml` gibt es bewusst kein Versionsfeld.

### 6.1 Vollständiges Beispiel

```toml
[project]
name = "DiskSize"

[build]
package = "disksize-gui"          # leer bei Einzelpaket-Projekten
bin = "disksize"                  # einzelnes Ziel; leer, wenn das Paket genau ein Binary hat
bins = ["DiskSize", "disksize-cli"] # optional: mehrere Ziele (hat Vorrang vor bin)
profile = "release"               # muss "release" sein
target = "x86_64-pc-windows-msvc" # leer = Host-Target

[windows]
product_name = "DiskSize"
file_description = "Verzeichnisgrößen ermitteln"
company_name = "Eigener Hersteller"
copyright = "Copyright 2026"
icon = "assets/app.ico"

[release]
zip = true
zip_name = "DiskSize-{version}-windows-x64.zip"
exe_mode = "both"                 # Standard: EXE einzeln und im ZIP

[[release.files]]
source = "README.md"
destination = "README.md"
mode = "zip"

[[release.files]]
source = "LICENSE"
destination = "LICENSE"
mode = "both"

[[release.files]]
source = "CHANGELOG.md"
destination = "CHANGELOG.md"
mode = "upload"

[github]
enabled = true
repository = "wiederda/DiskSize"
tag_name = "v{version}"
name = "DiskSize v{version}"
body = ""                         # optionaler Standardtext für Release Notes
draft = false
prerelease = false
make_latest = true
target_commitish = ""             # leer = Standard-Branch von GitHub
```

Mehrere Binaries desselben Pakets oder mehrerer Workspace-Pakete:

- `build.bins` listet die ausführbaren Ziele (Cargo-Target-Namen) eines
  einzelnen Pakets (`build.package`), die gebaut und veröffentlicht werden.
  Ist die Liste leer, gilt wie bisher `build.bin` bzw. die automatische
  Erkennung bei genau einem Binary.
- `build.targets` ist eine Liste aus Paket und Binary (`[[build.targets]]` mit
  `package` und `bin`) und wird für Ziele aus mehreren Workspace-Paketen
  verwendet. Ist `build.targets` nicht leer, hat es Vorrang vor `build.bins`
  und `build.bin`. Die EXE-Namen aller Ziele müssen eindeutig sein.
- Jede EXE wird einzeln mit ihren eigenen Windows-Dateiinformationen
  (`OriginalFilename`/`InternalName` = jeweiliges Ziel) gebaut und mit dem
  konfigurierten `release.exe_mode` ins Release-Verzeichnis übernommen
  (`<ziel>.exe`).
- Die GUI zeigt im Abschnitt **Build** eine projektweite Mehrfachauswahl aller
  erkannten Binaries; bei mehreren Workspace-Paketen stehen Paket und Binary
  zur Auswahl, und die Auswahl wird automatisch als `build.targets` (bzw. bei
  einem einzelnen Paket als `build.bins`) in `rustbuilder.toml` gespeichert.
  Die Startkonfiguration übernimmt alle Binaries des Standardpakets.

### 6.2 Platzhalter

In `release.zip_name`, in `release.files[].destination` sowie in
`github.tag_name` und `github.name` stehen folgende Platzhalter zur Verfügung:

| Platzhalter | Bedeutung |
|-------------|-----------|
| `{project}` | `project.name` |
| `{version}` | Cargo-Version, z. B. `1.2.0` |
| `{target}` | Ziel-Triple, z. B. `x86_64-pc-windows-msvc` |
| `{architecture}` | Architektur, z. B. `x64` oder `arm64` |

Leere `destination`-Angaben übernehmen den Dateinamen der Quelle.

### 6.3 Dateiauswahl (`mode`)

Jede Datei (auch die erzeugte EXE über `release.exe_mode`) kann einen Modus
haben:

| Modus | Bedeutung |
|-------|-----------|
| `none` | nicht veröffentlichen |
| `upload` | einzeln auf GitHub hochladen |
| `zip` | nur in das ZIP-Archiv aufnehmen |
| `both` | einzeln hochladen und in das ZIP-Archiv aufnehmen |

Dateien mit `mode = "none"` werden weder in das Release-Verzeichnis kopiert
noch hochgeladen. Die Auswahl wird in der GUI bearbeitet und in
`rustbuilder.toml` gespeichert.

Zusätzlich gilt immer:

- Wird `release.zip = true` gesetzt, muss mindestens eine Datei für das ZIP
  ausgewählt sein.
- Ist `release.zip = false` (Checkbox „ZIP-Archiv erstellen …“ nicht angehakt),
  wird kein ZIP-Archiv erzeugt. Dateien mit Modus `zip` („Nur im ZIP“) werden
  dann ignoriert (weder kopiert noch hochgeladen); `both` („Einzeln + ZIP“)
  wirkt wie `upload` (nur einzeln). Die Einstellung wird beim Start eines
  Release-Builds oder einer Veröffentlichung aus dem Projekt-Editor automatisch
  gespeichert, sofern sie noch nicht gespeichert wurde.
- Die erzeugte Datei `SHA256SUMS.txt` wird immer im Release-Verzeichnis erzeugt
  und als Asset zum Upload angeboten.
- Das ZIP-Archiv wird bei `release.zip = true` erzeugt und als eigenes Asset
  hochgeladen.
- Dateinamen im Release müssen eindeutig sein (Groß-/Kleinschreibung wird nicht
  unterschieden).

### 6.4 Dateipfade

`source`- und `windows.icon`-Pfade sind relativ zum Projektverzeichnis
anzugeben. Absolute Pfade und Pfade mit `..` werden abgelehnt. Quellen außerhalb
des Release-Verzeichnisses werden nie verändert; RustBuilder kopiert die
ausgewählten Dateien lediglich.

### 6.5 Windows-Dateiinformationen

Die Windows-Dateiinformationen beschreiben die erzeugte EXE und werden in der
Projektansicht vollständig angezeigt. Werte mit Kennzeichnung **Automatisch**
werden von RustBuilder abgeleitet und sind nicht direkt editierbar; Werte mit
Kennzeichnung **Konfigurierbar** werden in `[windows]` der `rustbuilder.toml`
gepflegt:

| Feld (EXE-Ressource) | Herkunft / Verhalten |
|----------------------|----------------------|
| Produktname (`ProductName`) | konfigurierbar: `windows.product_name` |
| Dateibeschreibung (`FileDescription`) | konfigurierbar: `windows.file_description` |
| Dateiversion (`FileVersion`) | automatisch: Cargo-Version `x.y.z` → `x.y.z.0` |
| Produktversion (`ProductVersion`) | automatisch: Cargo-Version `x.y.z` → `x.y.z.0` |
| Hersteller (`CompanyName`) | konfigurierbar: `windows.company_name` |
| Copyright (`LegalCopyright`) | konfigurierbar: `windows.copyright` |
| Originaldateiname (`OriginalFilename`) | automatisch: `<Build-Ziel>.exe` |
| Interner Name (`InternalName`) | automatisch: Name des Build-Ziels |
| Programmsymbol (Icon) | konfigurierbar: `windows.icon`, relatives `.ico` im Projekt |

Die Windows-Dateiversion wird deterministisch aus der Cargo-Version abgeleitet
(`1.2.3` → `1.2.3.0`) und kann nicht unabhängig von der Projektversion
abweichen. Dateiversion und Produktversion sind immer gleich der abgeleiteten
vierten Version.

Alle konfigurierbaren Windows-Angaben sind **optional**:

- Fehlende Felder werden beim Erzeugen der Windows-Ressourcen ausgelassen; es
  werden keine Ersatzwerte erfunden.
- Ein fehlendes, ungültiges oder nicht relatives Icon wird als Hinweis
  angezeigt; es wird dann keine `ICON`-Ressource eingebettet, Build und Release
  bleiben möglich.
- Die Projektansicht listet fehlende optionale Angaben als unverbindliche
  Hinweise. Sind alle Angaben vollständig, erscheint kein Hinweis.
- In der Release-Prüfung (Übersicht und Build-Seite) werden solche Hinweise
  getrennt von blockierenden Fehlern angezeigt. Echte technische oder
  fachliche Fehler (z. B. fehlende Release-Quelldatei, ungültiges Repository,
  falsches Profil) bleiben blockierend.

Änderungen an den konfigurierbaren Feldern werden mit **Konfiguration
speichern** in der `rustbuilder.toml` des Projekts gesichert. Es gibt keine
zweite, konkurrierende Quelle für diese Angaben.

---

## 7. Release-Build

Seite **Build** öffnen und das Projekt auf der Seite **Übersicht** oder
**Projekte** auswählen.

### 7.1 Ablauf

Der Release-Build führt folgende Schritte aus:

1. Projektkonfiguration lesen
2. Cargo-Version aus der `Cargo.toml` ermitteln
3. Konfiguration validieren (blockierende Fehler verhindern den Build;
   optionale Hinweise zu Windows-Metadaten werden nur protokolliert)
4. Windows-Ressourcen erzeugen und kompilieren:
   - Dateiversion und Produktversion: `x.y.z.0` (automatisch aus der
     Cargo-Version)
   - Originaldateiname und interner Name (automatisch aus dem Build-Ziel)
   - konfigurierte Angaben: Produktname, Dateibeschreibung, Firmenname,
     Copyright (leere Angaben werden ausgelassen)
   - EXE-Icon aus `windows.icon`, sofern vorhanden und gültig (sonst keine
     `ICON`-Ressource)
5. Cargo-Release-Build starten (`cargo build --release --target <target>
   --bin <bin> [--package <package>]`) mit eingebetteter `.res`-Datei
6. Build-Ausgabe protokollieren (Fortschritt und Ausgabelog in der GUI)
7. Ausgewählte Dateien in das Release-Verzeichnis übernehmen
8. Release-Verzeichnis `<Release-Wurzel>\<Projekt>\<Version>` erstellen
9. ZIP-Archiv erzeugen (falls `release.zip = true`)
10. SHA-256-Prüfsummen für alle Dateien im Release-Verzeichnis erzeugen
    (`SHA256SUMS.txt`)
11. Release-Übersicht anzeigen

Die Windows-Ressourcen werden über eine generierte `.rc`-Datei mit `rc.exe`
kompiliert und über `CARGO_ENCODED_RUSTFLAGS` als Link-Argument an den
Cargo-Build übergeben. Hilfsdateien liegen unter
`<target-dir>\rustbuilder\`.

### 7.2 Bestehende Release-Verzeichnisse

Enthält das Zielverzeichnis bereits Dateien, bricht der Build mit einer
Fehlermeldung ab. Nur wenn in der GUI ausdrücklich die Option
**„Bestehendes, nicht leeres Release-Verzeichnis überschreiben“** aktiviert
wurde, wird das Verzeichnis vorher gelöscht und neu erstellt. Ein vorhandenes,
leeres Verzeichnis wird wiederverwendet.

Ein fehlgeschlagener Build wird nie als erfolgreicher Release angezeigt.

### 7.3 Release-Übersicht

Nach erfolgreichem Build zeigt die Seite **Build**:

- Release-Verzeichnis, ZIP-Pfad und Pfad der `SHA256SUMS.txt`
- alle Dateien mit Herkunft, Größe, SHA-256 (vollständiger Wert per Mauszeiger),
  Aufnahme ins ZIP und Einzel-Upload-Status
- Schaltflächen **Zur Veröffentlichung** und **Release-Ordner öffnen**

---

## 8. GitHub-Veröffentlichung

Seite **Veröffentlichung** öffnen. Die Seite verwendet die zuletzt gebaute
Release-Übersicht dieser Sitzung; ist keine vorhanden, aber das
Release-Verzeichnis bereits mit Dateien gefüllt, wird dieses verwendet.

### 8.1 Felder

Alle GitHub-Release-Felder können vor dem Upload geprüft und angepasst werden:

- `repository` (`owner/repo`)
- `tag_name` (Standard `v{version}`)
- `name` (Standard `{project} v{version}`)
- `body` (Release Notes, Markdown)
- `draft`
- `prerelease`
- `make_latest`
- `target_commitish` (leer = Standard-Branch von GitHub)

### 8.2 Release Notes

Die Release Notes (`body`) können:

- aus einer Markdown-Datei geladen werden (**Aus Datei laden…**),
- aus dem Abschnitt der aktuellen Cargo-Version in einer CHANGELOG-Datei
  geladen werden (**Abschnitt aus CHANGELOG laden**; der Dateiname ist
  editierbar, Standard `CHANGELOG.md`),
- direkt im Textfeld bearbeitet werden.

RustBuilder verändert CHANGELOG-Dateien nicht.

### 8.3 Vorschau und Release-Status prüfen

Die Seite zeigt vor dem Upload:

- Repository, Tag, Release-Name, Release Notes und Release-Status
- alle ausgewählten Dateien mit Asset-Name, Art, Größe und Vorhandensein
- fehlende Dateien oder fehlende Auswahl als Warnung

Mit **GitHub-Release-Status prüfen** wird geprüft, ob für Repository und Tag
bereits ein Release existiert. Das Ergebnis wird an Repository und Tag gebunden:
Ändern Sie danach eines der beiden Felder, muss erneut geprüft werden. Vor dem
Upload muss die Prüfung erfolgreich gewesen sein.

### 8.4 Bestehende Releases

Existiert bereits ein Release mit dem Tag, zeigt RustBuilder es samt vorhandener
Assets an und bietet:

| Aktion | Wirkung |
|--------|---------|
| **Bestehendes Release aktualisieren** | Ändert Name, Text, `draft`, `prerelease`, `make_latest` und `target_commitish`; Assets bleiben unangetastet |
| **Neue Assets hinzufügen** | Lädt nur Dateien hoch, deren Asset-Name noch nicht vorhanden ist; vorhandene werden übersprungen |
| **Vorhandene Assets ersetzen** | Löscht gleichnamige vorhandene Assets und lädt sie neu hoch; erfordert zusätzlich eine ausdrückliche Bestätigungs-Checkbox |
| **Vorgang abbrechen** | Es wird nichts auf GitHub verändert |

Ohne ausdrückliche Bestätigung werden niemals Assets gelöscht oder überschrieben.

### 8.5 Upload

Der Upload wird nur über **Auf GitHub veröffentlichen** gestartet. Die Seite
listet vorher alle Voraussetzungen auf, die noch nicht erfüllt sind (z. B.
fehlender Token, fehlende Dateien, ungeprüfter Status, fehlende Bestätigung).

Während des Uploads werden Fortschritt und Ausgabe angezeigt; der Vorgang kann
abgebrochen werden. Nach Abschluss erscheint ein Bericht mit hochgeladenen,
übersprungenen und ersetzten Assets sowie einem Link zum Release. RustBuilder
erstellt keine Git-Tags und führt keine Commits oder Pushes aus; der Tag wird
ausschließlich über die GitHub-API beim Release angelegt/verwendet.

---

## 9. Automatische Projektprüfung und Statusangaben

Beim Start prüft RustBuilder alle registrierten Projekte asynchron im
Hintergrund. Die Prüfung ist rein lesend und verändert weder Repository noch
GitHub-Release (keine Git-Pulls, Builds, Commits, Tags oder Uploads).

Ermittelt werden:

- lokale Cargo-Version
- letzte veröffentlichte GitHub-Version (aus GitHub-Releases)
- aktueller Git-Branch und letzter Commit
- nicht eingecheckte Änderungen
- vorhandener Release-Tag
- Vollständigkeit der Projektkonfiguration
- vorhandene lokale Build-Artefakte
- vorhandene GitHub-Release-Assets

Mehrere Statusangaben können gleichzeitig gelten:

- **Aktuell**
- **Nicht veröffentlicht**
- **Release unvollständig**
- **Lokale Änderungen vorhanden**
- **Konfiguration unvollständig**
- **Noch kein Release vorhanden**
- **GitHub nicht erreichbar**
- **Authentifizierung fehlgeschlagen**

Auf der Seite **Übersicht** zeigt jede Projektkarte den Status als Badges, die
Versionsgegenüberstellung, Branch/Commit und Schnellaktionen. Mit **Jetzt
prüfen** bzw. **Alle Projekte erneut prüfen** starten Sie die Prüfung manuell.

---

## 10. Protokoll

Alle Meldungen laufen über das Logging des Rust-Core und werden zusätzlich in
der Seite **Protokoll** angezeigt (maximal 4000 Einträge im Speicher):

- Projektprüfungen
- Build-Vorgänge und Cargo-Ausgaben
- Kopiervorgänge
- Archivierung
- Prüfsummenerstellung
- GitHub-API-Aufrufe ohne Zugangsdaten
- Uploads
- Warnungen und Fehler

Auf der Seite **Protokoll** können Sie nach Stufe (INFO/WARN/ERROR) und Text
filtern, die Anzeige leeren, Meldungen kopieren, das Log-Verzeichnis öffnen und
die aktuelle Log-Datei öffnen.

Die Log-Dateien werden über den Dateilogger des Rust-Core mit stündlicher
Rotation geschrieben. Sie liegen unter:

```text
%APPDATA%\RustBuilder\logs\rustbuilder.log.<JJJJ-MM-TT-HH>
```

---

## 11. Einstellungen und Dateispeicherorte

| Was | Ort |
|-----|-----|
| Globale Einstellungen | `%APPDATA%\RustBuilder\settings.toml` |
| Protokolldateien | `%APPDATA%\RustBuilder\logs\` |
| Projektkonfiguration | `<Projektverzeichnis>\rustbuilder.toml` |
| Releases | `<Release-Wurzel>\<Projekt>\<Version>\` |
| GitHub-Token | Windows-Anmeldeinformationsverwaltung (Dienst `RustBuilder`, Konto `github-token`) oder Umgebungsvariable |

Globale Einstellungen (`settings.toml`) umfassen unter anderem:

- `release_root` – gemeinsames Release-Wurzelverzeichnis (Standard `D:\RustBuild`)
- `theme` – `system`, `light` oder `dark`
- `projects` – Liste der registrierten Projektverzeichnisse
- `check_on_startup` – automatische Prüfung beim Start
- `github_token_env` – Name der Umgebungsvariable für den Token (Standard
  `RUSTBUILDER_GITHUB_TOKEN`)

---

## 12. Typischer Arbeitsablauf

1. Projekt auf der Seite **Projekte** hinzufügen und `rustbuilder.toml`
   vervollständigen (Windows-Angaben, Dateien, GitHub-Repository).
2. Projektversion in der Projektansicht bei Bedarf gezielt ändern (Patch/Minor/
   Major oder manuell) und die Vorschau bestätigen – dies ist ein eigener
   Vorgang ohne Build oder Veröffentlichung.
3. Auf der Seite **Build** den Release-Build starten (er verwendet die aktuelle
   Version und verändert sie nicht).
4. Release-Übersicht prüfen (Dateien, ZIP, Prüfsummen).
5. Auf der Seite **Veröffentlichung** wechseln, Release Notes und GitHub-Felder
   prüfen, **GitHub-Release-Status prüfen**.
6. Bei bestehendem Release die gewünschte Aktion wählen (und bei „Assets
   ersetzen“ ausdrücklich bestätigen).
7. **Auf GitHub veröffentlichen** starten und den Bericht prüfen.

---

## 13. Fehlerbehebung

| Meldung / Problem | Ursache und Lösung |
|-------------------|--------------------|
| `rc.exe wurde nicht gefunden` | Windows SDK installieren oder `RC` auf den vollständigen Pfad zu `rc.exe` setzen |
| `Projektkonfiguration ... unvollständig` | Blockierende Pflichtangaben im Konfigurationseditor ergänzen bzw. korrigieren (z. B. Release-Quelldateien, GitHub-Repository, `build.profile`). Fehlende Windows-Metadaten oder Icon sind nur Hinweise und blockieren nicht. |
| `Ungültige Version ...` | Gültige SemVer-Angabe wie `1.2.3` eingeben; führende `v`-Präfixe oder unvollständige Versionen werden bei der manuellen Eingabe abgewiesen |
| `Cargo.lock konnte ... nicht aktualisiert werden` | Cargo-Installation und Schreibrechte prüfen; die Änderung an der `Cargo.toml` wurde automatisch zurückgenommen |
| `Release-Verzeichnis ... existiert bereits und enthält Dateien` | Zielverzeichnis leeren oder im Build bewusst „überschreiben“ aktivieren |
| `Kein GitHub-Token gespeichert` | Token in den Einstellungen speichern oder Umgebungsvariable setzen |
| `GitHub ... nicht erreichbar` / `Authentifizierung fehlgeschlagen` | Netzwerk prüfen bzw. Token auf Gültigkeit und Rechte (`repo`/Contents-Schreibrechte) prüfen |
| `Repository oder Tag wurden seit der letzten Prüfung geändert` | Release-Status erneut prüfen |
| `CVTRES : fatal error CVT1100: Doppelte Ressource. type:VERSION` | Das Projekt bettet eigene Versionsressourcen ein (z. B. `build.rs` mit `winresource`, eigene `.rc`-Datei). RustBuilder erzeugt die `VERSIONINFO`-Ressource selbst aus der Cargo-Version und `rustbuilder.toml`; die projektseitige Versionsressource entfernen und die Werte in `rustbuilder.toml` unter `[windows]` pflegen. Bei RustBuilder selbst erkennt `rustbuilder-gui/build.rs` ein von RustBuilder verlinktes `.res` in `CARGO_ENCODED_RUSTFLAGS` und überspringt dann `winresource`; Icon und Dateibeschreibung kommen für Release-Builds aus `rustbuilder.toml`. |
| Build schlägt fehl | Build-Ausgabe auf der Seite **Build** und die Log-Datei prüfen |

Nicht Bestandteil dieser Version: Linux-/macOS-Builds, Cross-Compilation,
Code-Signierung, MSI-Installer, parallele Builds, Selbstaktualisierung,
CLI-Anwendung sowie automatische Git-Commits/Pushes/Tags außerhalb der
Release-Verwaltung. Entwicklerinformationen stehen in `CHANGE.md`.
