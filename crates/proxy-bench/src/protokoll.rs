//! Protokollsätze der Läufe (JSON Lines, ein Satz je Aufgabe, Konfiguration und Wiederholung).

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::Fehler;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Ergebnis {
    /// Versteckter Prüfsatz grün.
    Pass,
    /// Prüfsatz rot.
    Fail,
    /// Lauf vor dem Ende abgebrochen (Grenze, Absturz); zählt als Misserfolg.
    Abgebrochen,
    /// Lauf hat nicht stattgefunden; zählt nicht in die Quote.
    NotExecuted,
}

/// Ein Protokollsatz. Messwerte sind optional: fehlende Werte werden nicht geschätzt.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Satz {
    pub paket_hash: String,
    pub konfiguration: String,
    pub aufgabe: String,
    pub wiederholung: u32,
    pub ergebnis: Ergebnis,
    pub regression: Option<bool>,
    pub review_hoch: Option<bool>,
    pub korrekturschleifen: Option<u32>,
    pub wanduhr_s: Option<f64>,
    pub modellzeit_s: Option<f64>,
    pub tokens_ein: Option<u64>,
    pub tokens_aus: Option<u64>,
    pub ram_spitze_mb: Option<f64>,
    #[serde(default)]
    pub vram_spitze_mb: Vec<f64>,
    pub modellaufrufe: Option<u64>,
    pub doppelte_schritte: Option<u32>,
    pub bemerkung: Option<String>,
}

/// Liest alle `*.jsonl` eines Ordners (sortiert nach Dateiname); leere Zeilen werden übergangen.
pub fn lesen(ordner: &Path) -> Result<Vec<Satz>, Fehler> {
    let mut namen = Vec::new();
    for e in fs::read_dir(ordner).map_err(|e| Fehler::io(ordner, e))? {
        let p = e.map_err(|e| Fehler::io(ordner, e))?.path();
        if p.is_file() && p.extension().is_some_and(|x| x == "jsonl") {
            namen.push(p);
        }
    }
    namen.sort();
    let mut saetze = Vec::new();
    for p in namen {
        let text = fs::read_to_string(&p).map_err(|e| Fehler::io(&p, e))?;
        for (nr, zeile) in text.lines().enumerate() {
            if zeile.trim().is_empty() {
                continue;
            }
            let s: Satz = serde_json::from_str(zeile)
                .map_err(|e| Fehler::Ungueltig(format!("{}:{}: {e}", p.display(), nr + 1)))?;
            saetze.push(s);
        }
    }
    Ok(saetze)
}
