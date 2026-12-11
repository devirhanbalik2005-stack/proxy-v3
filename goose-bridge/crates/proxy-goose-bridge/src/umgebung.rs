//! Umgebung von Goose in Proxy-Sitzungen (G-5, IK-1a).
//!
//! Goose liest seine Einstellungen zuerst aus Umgebungsvariablen
//! (`Config::get_param`, Stand `9cb35ed`), danach aus `config.yaml` im
//! Konfigurationsordner. Der Launcher setzt deshalb vor dem Start des
//! Laufzeitsystems (vor jedem weiteren Thread):
//!
//! - `GOOSE_PATH_ROOT`: eigener Goose-Ordner im Ordner des Event Store.
//!   Goose legt dort `config/`, `data/` (Sitzungen), `state/` und `.agents/`
//!   an; Konfiguration, Erweiterungen, Plugins und Sitzungen des Benutzers
//!   bleiben außen vor. Der Ordner liegt unter dem Ordner, den
//!   `proxy_sandbox::ablage::oeffnen` geprüft hat (R-2) und erbt dessen Rechte;
//!   unter Unix wird er mit `0700` angelegt.
//! - `GOOSE_MAX_TOOL_RESPONSE_SIZE` (IK-1a): größere Werkzeugausgaben legt
//!   Goose in eine Datei und gibt dem Modell nur einen Verweis
//!   (`agents/large_response_handler.rs`, Standard 200.000 Zeichen).
//! - `GOOSE_DISABLE_KEYRING`: kein Zugriff auf den Schlüsselbund des
//!   Betriebssystems.
//!
//! Alle anderen `GOOSE_*`-Variablen entfernt der Launcher, damit Einstellungen
//! aus der Shell des Benutzers keine Proxy-Sitzung verändern.

use std::path::{Path, PathBuf};

/// Kontextgröße, wenn kein Profil (4.G) eine andere angibt: wie in K1.
pub const STANDARD_KONTEXT: u32 = 32_768;
/// Untergrenze der Ausgabegrenze in Zeichen.
pub const AUSGABE_MIN: usize = 2_000;
/// Obergrenze: der Standard von Goose.
pub const AUSGABE_MAX: usize = 200_000;
/// Name des Goose-Ordners im Ordner des Event Store.
pub const GOOSE_ORDNER: &str = "goose";

/// IK-1a: höchstens ein Achtel des Kontexts für eine Werkzeugausgabe, bei
/// etwa drei Zeichen je Token (`kontext_tokens * 3 / 8` Zeichen).
/// 32.768 Token ergeben 12.288 Zeichen.
pub fn ausgabegrenze(kontext_tokens: u32) -> usize {
    (kontext_tokens as usize * 3 / 8).clamp(AUSGABE_MIN, AUSGABE_MAX)
}

/// Goose-Ordner zum Event Store `db`: `<Ordner von db>/goose`.
pub fn goose_wurzel(db: &Path) -> Result<PathBuf, String> {
    let ordner = db
        .parent()
        .filter(|o| o.is_absolute())
        .ok_or_else(|| format!("Event Store {db:?} braucht einen absoluten Pfad"))?;
    Ok(ordner.join(GOOSE_ORDNER))
}

/// Die Variablen für Goose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Umgebung {
    pub goose_wurzel: PathBuf,
    pub kontext_tokens: u32,
}

impl Umgebung {
    /// Name und Wert jeder Variablen, die der Launcher setzt.
    pub fn variablen(&self) -> Result<Vec<(&'static str, String)>, String> {
        if !self.goose_wurzel.is_absolute() {
            return Err(format!(
                "Goose-Ordner {:?} ist kein absoluter Pfad",
                self.goose_wurzel
            ));
        }
        let wurzel = self
            .goose_wurzel
            .to_str()
            .ok_or_else(|| "Goose-Ordner ist kein gültiges Unicode".to_owned())?;
        Ok(vec![
            ("GOOSE_PATH_ROOT", wurzel.to_owned()),
            (
                "GOOSE_MAX_TOOL_RESPONSE_SIZE",
                ausgabegrenze(self.kontext_tokens).to_string(),
            ),
            ("GOOSE_DISABLE_KEYRING", "1".to_owned()),
        ])
    }

    /// Namen der `GOOSE_*`-Variablen in `vorhanden`, die der Launcher entfernt.
    pub fn zu_entfernen<'a>(&self, vorhanden: impl Iterator<Item = &'a str>) -> Vec<String> {
        let eigene = [
            "GOOSE_PATH_ROOT",
            "GOOSE_MAX_TOOL_RESPONSE_SIZE",
            "GOOSE_DISABLE_KEYRING",
        ];
        let mut namen: Vec<String> = vorhanden
            .filter(|n| n.to_ascii_uppercase().starts_with("GOOSE_"))
            .filter(|n| !eigene.contains(n))
            .map(str::to_owned)
            .collect();
        namen.sort();
        namen.dedup();
        namen
    }

    /// Legt den Goose-Ordner an (unter Unix mit `0700`). Ein vorhandener Eintrag
    /// muss ein Ordner sein, kein Link.
    pub fn ordner_anlegen(&self) -> Result<(), String> {
        let w = &self.goose_wurzel;
        match std::fs::symlink_metadata(w) {
            Ok(m) if m.file_type().is_symlink() => Err(format!("Goose-Ordner {w:?} ist ein Link")),
            Ok(m) if m.is_dir() => Ok(()),
            Ok(_) => Err(format!("Goose-Ordner {w:?} ist kein Ordner")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let mut b = std::fs::DirBuilder::new();
                // Nur dieser Ordner: der Ordner des Event Store muss schon bestehen.
                b.recursive(false);
                #[cfg(unix)]
                std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
                b.create(w)
                    .map_err(|e| format!("Goose-Ordner {w:?} nicht angelegt: {e}"))
            }
            Err(e) => Err(format!("Goose-Ordner {w:?} nicht lesbar: {e}")),
        }
    }

    /// Setzt die Variablen im eigenen Prozess und entfernt fremde `GOOSE_*`.
    /// Nur am Anfang von `main` aufrufen, bevor weitere Threads laufen.
    /// Gibt die Namen der entfernten Variablen zurück (ohne Werte).
    pub fn anwenden(&self) -> Result<Vec<String>, String> {
        let variablen = self.variablen()?;
        let namen: Vec<String> = std::env::vars_os()
            .filter_map(|(k, _)| k.into_string().ok())
            .collect();
        let entfernt = self.zu_entfernen(namen.iter().map(String::as_str));
        for n in &entfernt {
            std::env::remove_var(n);
        }
        for (k, v) in variablen {
            std::env::set_var(k, v);
        }
        Ok(entfernt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ausgabegrenze_folgt_dem_kontext() {
        assert_eq!(ausgabegrenze(32_768), 12_288);
        assert_eq!(ausgabegrenze(8_192), 3_072);
        assert_eq!(ausgabegrenze(131_072), 49_152);
        assert_eq!(ausgabegrenze(0), AUSGABE_MIN);
        assert_eq!(ausgabegrenze(1_000), AUSGABE_MIN);
        assert_eq!(ausgabegrenze(u32::MAX), AUSGABE_MAX);
    }

    #[test]
    fn variablen_und_fremde_goose_variablen() {
        let wurzel = std::env::temp_dir().join("proxy-goose-test");
        let u = Umgebung {
            goose_wurzel: wurzel.clone(),
            kontext_tokens: STANDARD_KONTEXT,
        };
        let v = u.variablen().expect("variablen");
        assert_eq!(
            v,
            vec![
                ("GOOSE_PATH_ROOT", wurzel.to_string_lossy().into_owned()),
                ("GOOSE_MAX_TOOL_RESPONSE_SIZE", "12288".to_owned()),
                ("GOOSE_DISABLE_KEYRING", "1".to_owned()),
            ]
        );
        let fremd = u.zu_entfernen(
            [
                "PATH",
                "GOOSE_PROVIDER",
                "goose_model",
                "GOOSE_PATH_ROOT",
                "GOOSE_PROVIDER",
            ]
            .into_iter(),
        );
        assert_eq!(fremd, vec!["GOOSE_PROVIDER", "goose_model"]);

        let relativ = Umgebung {
            goose_wurzel: PathBuf::from("relativ/goose"),
            kontext_tokens: STANDARD_KONTEXT,
        };
        assert!(relativ.variablen().is_err());
    }

    #[test]
    fn goose_wurzel_liegt_neben_dem_event_store() {
        let ordner = std::env::temp_dir();
        assert_eq!(
            goose_wurzel(&ordner.join("events.db")).expect("wurzel"),
            ordner.join(GOOSE_ORDNER)
        );
        assert!(goose_wurzel(Path::new("events.db")).is_err());
    }
}
