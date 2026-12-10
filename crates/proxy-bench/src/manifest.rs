//! Einfrieren: `MANIFEST.sha256` mit SHA-256 je Datei, Paket-Hash = SHA-256 des Manifests.
//!
//! Zeilenformat wie `sha256sum`: `<hex>  <pfad>` mit `/` als Trenner, sortiert nach Pfad.
//! Gehasht werden die Bytes der Dateien; das Repository hält den Paketordner deshalb ohne
//! Zeilenende-Umbau (`.gitattributes`).

use std::fs;
use std::path::Path;

use serde::Serialize;

use crate::{sha256_hex, Fehler};

pub const DATEI: &str = "MANIFEST.sha256";

/// Zustand des Manifests eines Pakets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "stand", rename_all = "lowercase")]
pub enum ManifestStand {
    /// Paket ist nicht eingefroren.
    Fehlt,
    /// Manifest stimmt mit den Dateien überein.
    Gueltig { paket_hash: String },
    /// Dateien weichen vom Manifest ab.
    Abweichend { unterschiede: Vec<String> },
}

fn dateien(wurzel: &Path, ordner: &Path, aus: &mut Vec<String>) -> Result<(), Fehler> {
    for e in fs::read_dir(ordner).map_err(|e| Fehler::io(ordner, e))? {
        let e = e.map_err(|e| Fehler::io(ordner, e))?;
        let p = e.path();
        let art = fs::symlink_metadata(&p)
            .map_err(|x| Fehler::io(&p, x))?
            .file_type();
        if art.is_symlink() {
            return Err(Fehler::Ungueltig(format!(
                "{}: Links sind im Paket nicht erlaubt",
                p.display()
            )));
        }
        if art.is_dir() {
            dateien(wurzel, &p, aus)?;
        } else {
            let rel = p
                .strip_prefix(wurzel)
                .map_err(|_| Fehler::Ungueltig(format!("{}: außerhalb des Pakets", p.display())))?
                .to_string_lossy()
                .replace('\\', "/");
            if rel != DATEI {
                aus.push(rel);
            }
        }
    }
    Ok(())
}

/// Manifest-Text für den aktuellen Inhalt des Pakets.
pub fn berechnen(wurzel: &Path) -> Result<String, Fehler> {
    let mut v = Vec::new();
    dateien(wurzel, wurzel, &mut v)?;
    v.sort();
    let mut text = String::new();
    for rel in v {
        let p = wurzel.join(&rel);
        let daten = fs::read(&p).map_err(|e| Fehler::io(&p, e))?;
        text.push_str(&sha256_hex(&daten));
        text.push_str("  ");
        text.push_str(&rel);
        text.push('\n');
    }
    Ok(text)
}

/// Paket-Hash zu einem Manifest-Text.
pub fn paket_hash(manifest: &str) -> String {
    sha256_hex(manifest.as_bytes())
}

/// Vergleicht ein vorhandenes Manifest mit dem Inhalt.
pub fn stand(wurzel: &Path) -> Result<ManifestStand, Fehler> {
    let p = wurzel.join(DATEI);
    if !p.exists() {
        return Ok(ManifestStand::Fehlt);
    }
    let gespeichert = fs::read_to_string(&p).map_err(|e| Fehler::io(&p, e))?;
    let aktuell = berechnen(wurzel)?;
    if gespeichert == aktuell {
        return Ok(ManifestStand::Gueltig {
            paket_hash: paket_hash(&gespeichert),
        });
    }
    let alt: std::collections::BTreeSet<&str> = gespeichert.lines().collect();
    let neu: std::collections::BTreeSet<&str> = aktuell.lines().collect();
    let mut unterschiede: Vec<String> = alt
        .difference(&neu)
        .map(|z| format!("- {z}"))
        .chain(neu.difference(&alt).map(|z| format!("+ {z}")))
        .collect();
    if unterschiede.is_empty() {
        unterschiede.push("Format des Manifests weicht ab".into());
    }
    Ok(ManifestStand::Abweichend { unterschiede })
}

/// Schreibt das Manifest. Ein vorhandenes Manifest wird nie überschrieben.
pub fn schreiben(wurzel: &Path) -> Result<String, Fehler> {
    let p = wurzel.join(DATEI);
    if p.exists() {
        return Err(Fehler::Ungueltig(format!(
            "{}: Paket ist bereits eingefroren",
            p.display()
        )));
    }
    let text = berechnen(wurzel)?;
    fs::write(&p, &text).map_err(|e| Fehler::io(&p, e))?;
    Ok(paket_hash(&text))
}
