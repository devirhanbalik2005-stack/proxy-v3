//! Hilfen der Strang-Tests (AP 4.I-b, I-V11 bis I-V13): Dateien im Haupt- oder Kopieordner.

use std::path::{Path, PathBuf};

use proxy_sandbox::pruefplan::dateistand;
use serde_json::json;

use super::skriptserver::Chat;

/// `write` mit einem Pfad relativ zum Arbeitsverzeichnis der Sitzung (im Strang: die Kopie).
pub fn relativ(rel: &str, inhalt: &str) -> Chat {
    Chat {
        werkzeug: Some((
            "write".to_owned(),
            json!({ "path": rel, "content": inhalt }),
        )),
        ..Chat::default()
    }
}

/// Pfad `rel` (mit `/`) unter `wurzel`, mit den Trennzeichen des Betriebssystems.
pub fn unter(wurzel: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(wurzel.to_path_buf(), |p, t| p.join(t))
}

pub fn lies(wurzel: &Path, rel: &str) -> Option<String> {
    std::fs::read_to_string(unter(wurzel, rel)).ok()
}

/// Verknüpft `link` mit dem Ordner `ziel`.
#[cfg(unix)]
pub fn ordner_link(ziel: &Path, link: &Path) {
    std::os::unix::fs::symlink(ziel, link).expect("symlink");
}

/// Abzweigung (Junction): ohne Administratorrechte anlegbar.
#[cfg(windows)]
pub fn ordner_link(ziel: &Path, link: &Path) {
    let st = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(ziel)
        .status()
        .expect("mklink");
    assert!(st.success(), "mklink /J");
}

/// Dateistand des Rezepts `lib` (`src/*.c`, `include/*.h`) unabhängig von der Bridge berechnet.
pub fn stand_von(wurzel: &Path) -> String {
    let mut d = Vec::new();
    for (ordner, endung) in [("include", ".h"), ("src", ".c")] {
        let mut namen: Vec<String> = std::fs::read_dir(wurzel.join(ordner))
            .expect("ordner")
            .map(|e| {
                e.expect("eintrag")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .filter(|n| n.ends_with(endung) && !n.starts_with('.'))
            .collect();
        namen.sort();
        for n in namen {
            let rel = format!("{ordner}/{n}");
            let b = std::fs::read(unter(wurzel, &rel)).expect("lesen");
            d.push((rel, b));
        }
    }
    d.sort();
    dateistand(&d).as_str().to_owned()
}
