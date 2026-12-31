//! Windows-Dateiinformationen: automatisch abgeleitete und konfigurierbare
//! Werte, Icon-Prüfung und optionale Hinweise.
//!
//! Die Windows-Dateiinformationen sind optional. Fehlende oder ungültige
//! Angaben werden als Hinweise gemeldet, blockieren aber weder Build noch
//! Release. Es werden keine Ersatzwerte erfunden.

use crate::config::{WindowsSection, is_safe_relative_path};
use crate::version::{parse_version, windows_version};
use rust_core_error::Result;
use std::io::Read;
use std::path::{Path, PathBuf};

/// Ergebnis der Icon-Prüfung.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IconInfo {
    /// Kein Icon konfiguriert.
    NotConfigured,
    /// Konfiguriertes Icon ist vorhanden und gültig.
    Valid { configured: String, path: PathBuf },
    /// Konfiguriertes Icon ist nicht verwendbar (Grund als Hinweis).
    Invalid { configured: String, reason: String },
}

impl IconInfo {
    pub fn configured(&self) -> &str {
        match self {
            IconInfo::NotConfigured => "",
            IconInfo::Valid { configured, .. } | IconInfo::Invalid { configured, .. } => configured,
        }
    }

    pub fn is_valid(&self) -> bool {
        matches!(self, IconInfo::Valid { .. })
    }
}

/// Vollständige Windows-Dateiinformationen der erzeugten EXE.
///
/// Automatisch abgeleitet: Datei-/Produktversion (aus der Cargo-Version),
/// Originaldateiname und interner Name (aus dem Build-Ziel).
/// Konfigurierbar: Produktname, Dateibeschreibung, Hersteller, Copyright, Icon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowsFileInfo {
    pub product_name: String,
    pub file_description: String,
    pub company_name: String,
    pub copyright: String,
    pub file_version: String,
    pub product_version: String,
    pub original_filename: String,
    pub internal_name: String,
    pub icon: IconInfo,
}

/// Prüft ein konfiguriertes Icon relativ zum Projektverzeichnis.
///
/// - Leerer Pfad: `Ok(None)` (kein Icon konfiguriert).
/// - Gültiges ICO: `Ok(Some(pfad))`.
/// - Nicht vorhandenes, ungültiges oder unsicheres Icon: `Err(hinweis)`.
pub fn resolve_icon(
    project_dir: &Path,
    icon: &str,
) -> std::result::Result<Option<PathBuf>, String> {
    let icon = icon.trim();
    if icon.is_empty() {
        return Ok(None);
    }
    if !is_safe_relative_path(icon) {
        return Err(format!(
            "windows.icon muss ein relativer Pfad im Projekt sein: '{icon}'"
        ));
    }
    let path = project_dir.join(icon);
    if !path.is_file() {
        return Err(format!("Icon-Datei nicht gefunden: {icon}"));
    }
    let extension_ok = path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("ico"));
    if !extension_ok {
        return Err(format!("Icon-Datei muss das Format .ico haben: {icon}"));
    }
    let mut file = std::fs::File::open(&path)
        .map_err(|error| format!("Icon-Datei '{icon}' kann nicht gelesen werden: {error}"))?;
    let mut header = [0u8; 6];
    let valid_header = file.read_exact(&mut header).is_ok()
        && header[0..4] == [0, 0, 1, 0]
        && u16::from_le_bytes([header[4], header[5]]) > 0;
    if !valid_header {
        return Err(format!("Icon-Datei ist keine gültige ICO-Datei: {icon}"));
    }
    Ok(Some(path))
}

/// Lehnt ein Icon ab, liefert aber nie einen Fehler: ungültige oder fehlende
/// Angaben werden als `IconInfo::Invalid` bzw. `NotConfigured` beschrieben.
pub fn inspect_icon(project_dir: &Path, icon: &str) -> IconInfo {
    let configured = icon.trim().to_owned();
    if configured.is_empty() {
        return IconInfo::NotConfigured;
    }
    match resolve_icon(project_dir, &configured) {
        Ok(Some(path)) => IconInfo::Valid { configured, path },
        Ok(None) => IconInfo::NotConfigured,
        Err(reason) => IconInfo::Invalid { configured, reason },
    }
}

/// Leitet alle Windows-Dateiinformationen aus Konfiguration, Version und
/// Build-Ziel ab.
pub fn windows_file_info(
    project_dir: &Path,
    windows: &WindowsSection,
    version: &str,
    bin_name: &str,
) -> Result<WindowsFileInfo> {
    let parsed = parse_version(version)?;
    let windows_version_text = windows_version(&parsed);
    let bin_name = bin_name.trim();
    Ok(WindowsFileInfo {
        product_name: windows.product_name.trim().to_owned(),
        file_description: windows.file_description.trim().to_owned(),
        company_name: windows.company_name.trim().to_owned(),
        copyright: windows.copyright.trim().to_owned(),
        file_version: windows_version_text.clone(),
        product_version: windows_version_text,
        original_filename: if bin_name.is_empty() {
            String::new()
        } else {
            format!("{bin_name}.exe")
        },
        internal_name: bin_name.to_owned(),
        icon: inspect_icon(project_dir, &windows.icon),
    })
}

/// Optionale Hinweise zu fehlenden oder ungültigen Windows-Angaben.
///
/// Diese Hinweise sind nicht blockierend: Build und Release bleiben möglich,
/// fehlende Werte werden nicht in die Windows-Ressourcen geschrieben.
pub fn windows_hints(project_dir: &Path, windows: &WindowsSection) -> Vec<String> {
    let mut hints = Vec::new();
    if windows.product_name.trim().is_empty() {
        hints.push(
            "windows.product_name fehlt (optional – wird nicht in die EXE geschrieben)".to_owned(),
        );
    }
    if windows.file_description.trim().is_empty() {
        hints.push(
            "windows.file_description fehlt (optional – wird nicht in die EXE geschrieben)"
                .to_owned(),
        );
    }
    if windows.company_name.trim().is_empty() {
        hints.push(
            "windows.company_name fehlt (optional – wird nicht in die EXE geschrieben)".to_owned(),
        );
    }
    if windows.copyright.trim().is_empty() {
        hints.push(
            "windows.copyright fehlt (optional – wird nicht in die EXE geschrieben)".to_owned(),
        );
    }
    match resolve_icon(project_dir, &windows.icon) {
        Ok(Some(_)) => {}
        Ok(None) => hints.push(
            "windows.icon fehlt (optional – es wird kein Icon in die EXE eingebettet)".to_owned(),
        ),
        Err(reason) => hints.push(format!(
            "windows.icon: {reason} (Hinweis – es wird kein Icon eingebettet, Build und Release bleiben möglich)"
        )),
    }
    hints
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID_ICO: [u8; 22] = [
        0, 0, 1, 0, 1, 0, // ICONDIR: reserviert, Typ 1 (ICO), 1 Bild
        1, 1, 0, 0, 1, 0, 32, 0, 4, 0, 0, 0, 22, 0, 0, 0, // Eintrag (1x1, 32 bpp)
    ];

    fn windows_with_icon(icon: &str) -> WindowsSection {
        WindowsSection {
            product_name: "Demo".to_owned(),
            file_description: "Beschreibung".to_owned(),
            company_name: "Firma".to_owned(),
            copyright: "Copyright 2026".to_owned(),
            icon: icon.to_owned(),
        }
    }

    #[test]
    fn derives_automatic_and_configured_fields() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("assets")).unwrap();
        std::fs::write(dir.path().join("assets/app.ico"), VALID_ICO).unwrap();
        let info = windows_file_info(
            dir.path(),
            &windows_with_icon("assets/app.ico"),
            "1.2.3",
            "disksize-gui",
        )
        .unwrap();
        assert_eq!(info.product_name, "Demo");
        assert_eq!(info.file_description, "Beschreibung");
        assert_eq!(info.company_name, "Firma");
        assert_eq!(info.copyright, "Copyright 2026");
        assert_eq!(info.file_version, "1.2.3.0");
        assert_eq!(info.product_version, "1.2.3.0");
        assert_eq!(info.original_filename, "disksize-gui.exe");
        assert_eq!(info.internal_name, "disksize-gui");
        assert!(info.icon.is_valid());
        assert_eq!(
            info.icon,
            IconInfo::Valid {
                configured: "assets/app.ico".to_owned(),
                path: dir.path().join("assets/app.ico"),
            }
        );
    }

    #[test]
    fn accepts_relative_icon_and_rejects_missing_or_invalid_icons() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("assets")).unwrap();
        std::fs::write(dir.path().join("assets/ok.ico"), VALID_ICO).unwrap();
        std::fs::write(dir.path().join("assets/broken.ico"), [1u8, 2, 3]).unwrap();
        std::fs::write(dir.path().join("assets/icon.png"), VALID_ICO).unwrap();

        assert!(resolve_icon(dir.path(), "").unwrap().is_none());
        assert_eq!(
            resolve_icon(dir.path(), "assets/ok.ico").unwrap(),
            Some(dir.path().join("assets/ok.ico"))
        );
        assert!(
            resolve_icon(dir.path(), "assets/missing.ico")
                .unwrap_err()
                .contains("nicht gefunden")
        );
        assert!(
            resolve_icon(dir.path(), "assets/broken.ico")
                .unwrap_err()
                .contains("keine gültige ICO")
        );
        assert!(
            resolve_icon(dir.path(), "assets/icon.png")
                .unwrap_err()
                .contains(".ico")
        );
        assert!(resolve_icon(dir.path(), r"C:\temp\app.ico").is_err());
        assert!(resolve_icon(dir.path(), "../app.ico").is_err());
    }

    #[test]
    fn missing_optional_metadata_produces_hints_only() {
        let dir = tempfile::tempdir().unwrap();
        let windows = WindowsSection::default();
        let hints = windows_hints(dir.path(), &windows);
        assert_eq!(hints.len(), 5);
        for field in [
            "windows.product_name",
            "windows.file_description",
            "windows.company_name",
            "windows.copyright",
            "windows.icon",
        ] {
            assert!(
                hints.iter().any(|hint| hint.contains(field)),
                "Hinweis für {field} fehlt: {hints:?}"
            );
        }
        let info = windows_file_info(dir.path(), &windows, "1.0.0", "demo").unwrap();
        assert_eq!(info.file_version, "1.0.0.0");
        assert_eq!(info.product_version, "1.0.0.0");
        assert_eq!(info.original_filename, "demo.exe");
        assert_eq!(info.internal_name, "demo");
        assert_eq!(info.product_name, "");
        assert_eq!(info.icon, IconInfo::NotConfigured);
    }

    #[test]
    fn complete_metadata_produces_no_hints() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("assets")).unwrap();
        std::fs::write(dir.path().join("assets/app.ico"), VALID_ICO).unwrap();
        let hints = windows_hints(dir.path(), &windows_with_icon("assets/app.ico"));
        assert!(hints.is_empty(), "{hints:?}");
    }

    #[test]
    fn invalid_icon_is_reported_as_hint() {
        let dir = tempfile::tempdir().unwrap();
        let hints = windows_hints(dir.path(), &windows_with_icon("fehlt.ico"));
        assert!(hints.iter().any(|hint| hint.contains("windows.icon")));
        assert!(hints.iter().any(|hint| hint.contains("nicht gefunden")));
    }
}
