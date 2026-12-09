//! Messbasis für AP 4 (Paket 4.D): Aufgabenpaket prüfen, einfrieren und Läufe auswerten.
//!
//! Die Bibliothek liest und schreibt nur Dateien. Sie startet keine Prozesse: Builds, Tests und
//! Agentenläufe gehören in den Ablauf der Wegwerf-Umgebung (E-B1), nicht in den Workspace
//! (`proxy-sandbox/tests/architektur.rs`).
//!
//! Aufbau eines Pakets:
//!
//! ```text
//! paket.toml                   Kopf, Standardgrenzen, Repositories mit festem Commit
//! aufgaben/<ID>/aufgabe.toml   sichtbarer Auftrag
//! pruefung/<ID>/pruefung.toml  versteckter Prüfsatz
//! MANIFEST.sha256              beim Einfrieren geschrieben
//! ```

pub mod ablauf;
pub mod auswertung;
pub mod lauf;
pub mod manifest;
pub mod paket;
pub mod protokoll;

/// Fehler beim Lesen oder Schreiben eines Pakets oder der Protokolle.
#[derive(Debug, thiserror::Error)]
pub enum Fehler {
    #[error("{pfad}: {quelle}")]
    Io {
        pfad: String,
        #[source]
        quelle: std::io::Error,
    },
    #[error("{0}")]
    Ungueltig(String),
}

impl Fehler {
    pub(crate) fn io(pfad: &std::path::Path, quelle: std::io::Error) -> Self {
        Self::Io {
            pfad: pfad.display().to_string(),
            quelle,
        }
    }
}

pub(crate) fn sha256_hex(daten: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(daten)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
