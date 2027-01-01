//! T-1b: die Rust-Fälle aus den Messungen (`rustprobe/faelle.py`), gemeinsam für den Lauf hinter dem
//! Modellbroker und den mit echtem Broker unter Windows.
//!
//! Soll ist das Urteil von `cargo check --workspace --all-targets` über denselben Stand
//! (`rustprobe/faelle/soll.json`): Ein Fall mit Baufehlern muss scheitern, und jeder Fehler von Cargo
//! muss mit Code, Datei und Zeile im Text für das Modell stehen, soweit der nicht voll ist. Ein Fall ohne
//! Baufehler muss bestehen, und jedes Paket muss übersetzt sein.

use std::collections::BTreeMap;
use std::path::Path;

/// Rezept der Fälle: alle Pakete des Projekts, mit derselben Regel gegen `unsafe` wie im Arbeitsbereich.
pub const PAKETE: &str = "crates/*";
pub const OPTION: &str = "-Dunsafe_code";

/// Programm, das `pfad` beim Übersetzen einliest. Ist die Datei lesbar, übersetzt es; sonst ist sein
/// Paket nicht geprüft.
pub fn liest(pfad: &Path) -> String {
    let pfad = pfad.to_str().expect("utf8");
    format!("const G: &str = include_str!({pfad:?});\nfn main() {{ let _ = G; }}\n")
}

pub struct Fall {
    pub name: String,
    /// `[Code] Datei:Zeile` je Fehler; leer: baut.
    pub fehler: Vec<String>,
    pub dateien: Vec<(String, Vec<u8>)>,
}

fn sammeln(wurzel: &Path, ordner: &Path, aus: &mut Vec<(String, Vec<u8>)>) {
    for e in std::fs::read_dir(ordner).expect("read_dir") {
        let p = e.expect("eintrag").path();
        if p.is_dir() {
            sammeln(wurzel, &p, aus);
        } else {
            let n = p.strip_prefix(wurzel).expect("darunter");
            let n = n.to_str().expect("utf8").replace('\\', "/");
            aus.push((n, std::fs::read(&p).expect("lesen")));
        }
    }
}

/// Die Fälle im Ordner, den `faelle.py` angelegt hat.
pub fn lesen(ordner: &Path) -> Vec<Fall> {
    let text = std::fs::read(ordner.join("soll.json")).expect("soll.json");
    let soll: BTreeMap<String, Vec<String>> = serde_json::from_slice(&text).expect("soll.json");
    assert!(soll.len() >= 60, "nur {} Faelle", soll.len());
    soll.into_iter()
        .map(|(name, fehler)| {
            let mut dateien = Vec::new();
            let o = ordner.join(&name);
            sammeln(&o, &o, &mut dateien);
            // Das Soll stammt von `cargo check` ohne `--locked`, und die Patches ändern Cargo.lock nicht
            dateien.retain(|(n, _)| n != "Cargo.lock");
            Fall {
                name,
                fehler,
                dateien,
            }
        })
        .collect()
}

/// Vergleicht das Ergebnis eines Laufs mit dem Soll. `ausgabe`: Text für das Modell, `None` bei PASS;
/// `ungeprueft`: Gründe nicht oder nicht ganz geprüfter Pakete.
pub fn vergleichen(f: &Fall, ausgabe: Option<&str>, ungeprueft: &[String]) -> Result<(), String> {
    match (ausgabe, f.fehler.is_empty()) {
        (None, true) if ungeprueft.is_empty() => Ok(()),
        (None, true) => Err(format!("nicht geprueft: {ungeprueft:?}")),
        (None, false) => Err(format!("Baufehler nicht gefunden: {:?}", f.fehler)),
        (Some(t), true) => Err(format!("Fehlalarm: {t}")),
        (Some(t), false) => {
            let mut fehlt = Vec::new();
            for x in &f.fehler {
                let (code, stelle) = x.split_once("] ").expect("Soll");
                let code = code.trim_start_matches('[');
                let da = t.lines().any(|z| {
                    z.starts_with(&format!("{stelle}:")) && (code.is_empty() || z.contains(code))
                });
                if !da {
                    fehlt.push(x.as_str());
                }
            }
            let voll = t.len() > 3500;
            if fehlt.is_empty() || (voll && fehlt.len() < f.fehler.len()) {
                Ok(())
            } else {
                Err(format!("fehlt im Text: {fehlt:?}\n{t}"))
            }
        }
    }
}
