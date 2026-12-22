//! AP 4.K-a, K-V4 (F-K9, ADR-028): Frist und Mitschrift eines Zuges.
//!
//! **Frist** (`--frist-s`): Danach bricht der Zug an Goose ab, wie es der Koordinator bei einer
//! Planänderung tut (I-V12). Der laufende Modellaufruf endet sofort; ein Prüflauf endet nach dem
//! laufenden Auftrag der Kette, damit beim Broker keiner offen bleibt. Der Task bleibt `RUNNING`,
//! das Ende des Zuges steht als `abgebrochen` mit `frist` im Event Store. Wer das Programm
//! stattdessen von außen beendet, kann mitten in einen Prüflauf treffen (dann: `broker recover`).
//!
//! **Mitschrift** (`--mitschrift`): jede Nachricht des Zuges als eine JSON-Zeile, sobald Goose sie
//! meldet, in derselben Form wie `goose run --output-format stream-json`
//! (`{"type":"message","message":…}`), dazu die Sitzung. Nur zum Mitlesen; der Nachweis bleibt der
//! Event Store. Die Datei ist immer neu und liegt nie im Arbeitsordner: Dort könnte das Modell sie
//! lesen oder ändern.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use goose::conversation::message::Message;
use serde_json::json;

/// Steuerung eines Zuges von außen; ohne Angaben läuft er wie bisher.
#[derive(Debug, Clone, Default)]
pub struct Zugsteuerung {
    /// Zeitpunkt, ab dem der Zug endet.
    pub frist: Option<Instant>,
    /// Wohin die Nachrichten mitgeschrieben werden.
    pub mitschrift: Option<Mitschrift>,
}

/// Offene Mitschrift; mehrere Züge einer Runde teilen sie.
#[derive(Debug, Clone)]
pub struct Mitschrift {
    datei: Arc<Mutex<File>>,
}

impl Mitschrift {
    /// Legt die Datei neu an (nie eine vorhandene, auch kein Link) und nicht im `arbeitsordner`.
    pub fn anlegen(datei: &Path, arbeitsordner: &Path) -> Result<Mitschrift, String> {
        let fehler = |e: std::io::Error| format!("--mitschrift {}: {e}", datei.display());
        let ordner = match datei.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => Path::new("."),
        };
        let ordner = ordner.canonicalize().map_err(fehler)?;
        let arbeit = arbeitsordner
            .canonicalize()
            .map_err(|e| format!("working directory {}: {e}", arbeitsordner.display()))?;
        if ordner.starts_with(&arbeit) {
            return Err(format!(
                "--mitschrift {} must not be inside the working directory of the model",
                datei.display()
            ));
        }
        let datei = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(datei)
            .map_err(fehler)?;
        Ok(Mitschrift {
            datei: Arc::new(Mutex::new(datei)),
        })
    }

    /// Schreibt eine Nachricht als ganze Zeile.
    pub(crate) fn schreiben(&self, session_id: &str, m: &Message) -> Result<(), String> {
        let mut zeile = json!({ "type": "message", "session_id": session_id, "message": m })
            .to_string()
            .into_bytes();
        zeile.push(b'\n');
        let mut datei = self.datei.lock().unwrap_or_else(PoisonError::into_inner);
        datei
            .write_all(&zeile)
            .and_then(|()| datei.flush())
            .map_err(|e| format!("the transcript (--mitschrift) could not be written: {e}"))
    }
}

/// Wartet bis zur Frist; ohne Frist für immer.
pub(crate) async fn bis(frist: Option<Instant>) {
    match frist {
        Some(f) => tokio::time::sleep_until(f.into()).await,
        None => std::future::pending().await,
    }
}
