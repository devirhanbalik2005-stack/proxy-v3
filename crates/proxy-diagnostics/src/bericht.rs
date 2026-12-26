//! Schreibt die Auswertung einer Aufgabe in einen eigenen Ordner: `trace.json` (vollständig),
//! `ereignisse.csv`, `bericht.html` und, falls vorhanden, `ressourcen.csv`. Texte aus Auftrag, Code
//! und Meldungen stehen nur auf Wunsch und nur in `inhalte.html`.

use std::fmt::Write as _;
use std::fs::OpenOptions;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use crate::auswertung::{auswerten, Auswertung, Quellen};
use crate::eintrag::{sha256_hex, Kennzeichen, Wert};
use crate::inhalte::{lesen, ordner_anlegen};
use crate::ressourcen::prozessnamen;
use crate::seite;
use crate::zeit::iso;

/// Name des Ordners einer Aufgabe: nur unkritische Zeichen, sonst mit Hash eindeutig gemacht.
pub fn ordnername(task: &str) -> String {
    let ersetzt: String = task
        .chars()
        .take(80)
        .map(|c| {
            if c.is_ascii_alphanumeric() || "._-".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    if ersetzt == task && !task.is_empty() && !task.starts_with('.') && !task.ends_with('.') {
        return ersetzt;
    }
    let hash = sha256_hex(task.as_bytes());
    format!("{}-{}", ersetzt.trim_matches('.'), &hash[..8])
}

/// Ein Feld einer CSV-Datei: immer in Anführungszeichen. Was eine Tabellenkalkulation als Formel
/// lesen könnte, bekommt ein Hochkomma davor.
fn feld(text: &str) -> String {
    let formel = text.starts_with(['=', '+', '-', '@', '\t']) && text.parse::<f64>().is_err();
    format!(
        "\"{}{}\"",
        if formel { "'" } else { "" },
        text.replace('"', "\"\"")
    )
}

fn zeile(felder: &[String]) -> String {
    let mut z: Vec<String> = felder.iter().map(|f| feld(f)).collect();
    z.push(String::new());
    let mut t = z.join(";");
    t.pop();
    t.push('\n');
    t
}

/// Alle Vorgänge chronologisch. Mit Kennung für UTF-8, damit Excel die Umlaute erkennt.
pub fn ereignisse_csv(a: &Auswertung) -> String {
    let kopf = [
        "zeit_utc",
        "beginn_us",
        "dauer_us",
        "dauer_kennzeichen",
        "ereignis",
        "eltern",
        "zweig",
        "quelle",
        "modul",
        "funktion",
        "schritt",
        "task",
        "sitzung",
        "aufruf",
        "status",
        "werte",
        "daten_ein",
        "daten_aus",
        "nicht_verfuegbar",
        "trace",
    ];
    let mut aus = String::from("\u{feff}");
    aus.push_str(&zeile(&kopf.map(str::to_owned)));
    for v in &a.vorgaenge {
        let o = |t: &Option<String>| t.clone().unwrap_or_default();
        let werte = v
            .werte
            .iter()
            .map(|(k, w)| {
                let w = match w {
                    Wert::Ja(b) => b.to_string(),
                    Wert::Zahl(z) => z.to_string(),
                    Wert::Kommazahl(z) => z.to_string(),
                    Wert::Name(n) => n.clone(),
                };
                format!("{k}={w}")
            })
            .collect::<Vec<_>>()
            .join(" ");
        let daten = |l: &[crate::eintrag::Verweis]| {
            l.iter()
                .map(|x| format!("{}:{}:{}", x.art, x.sha256, x.zeichen))
                .collect::<Vec<_>>()
                .join(" ")
        };
        aus.push_str(&zeile(&[
            iso(v.beginn_us),
            v.beginn_us.to_string(),
            v.dauer_us.map(|d| d.to_string()).unwrap_or_default(),
            match v.dauer {
                Some(Kennzeichen::Gemessen) => "gemessen".into(),
                Some(Kennzeichen::Abgeleitet) => "abgeleitet".into(),
                None => String::new(),
            },
            v.id.clone(),
            o(&v.eltern),
            o(&v.zweig),
            match v.quelle {
                crate::vorgang::Quelle::Spur => "spur".into(),
                crate::vorgang::Quelle::EventStore => "event_store".into(),
            },
            v.modul.clone(),
            v.funktion.clone(),
            v.schritt.clone(),
            o(&v.task),
            o(&v.sitzung),
            o(&v.aufruf),
            v.status.als_str().into(),
            werte,
            daten(&v.ein),
            daten(&v.aus),
            v.nv.join(" "),
            a.trace.clone(),
        ]));
    }
    aus
}

/// Messreihen des Laufs; `None`, wenn es keine gibt. Leere Felder sind nicht verfügbar.
pub fn ressourcen_csv(a: &Auswertung) -> Option<String> {
    let r = a.ressourcen.first()?;
    let k = &r.reihe.kopf;
    let mut kopf: Vec<String> = [
        "zeit_utc",
        "utc_us",
        "cpu_prozent",
        "ram_belegt_bytes",
        "ram_frei_bytes",
    ]
    .map(str::to_owned)
    .into();
    kopf.extend((0..k.kerne).map(|n| format!("kern{n}_prozent")));
    for g in &k.gpus {
        for f in ["prozent", "vram_bytes", "temperatur_c", "leistung_w"] {
            kopf.push(format!("gpu{}_{f}", g.nr + 1));
        }
    }
    let namen = prozessnamen(&r.verlauf);
    for p in &namen {
        kopf.push(format!("prozess_{p}_ram_bytes"));
        kopf.push(format!("prozess_{p}_prozent_eines_kerns"));
    }
    let mut aus = String::from("\u{feff}");
    aus.push_str(&zeile(&kopf));
    let f = |w: Option<f64>| w.map(|w| w.to_string()).unwrap_or_default();
    let n = |w: Option<u64>| w.map(|w| w.to_string()).unwrap_or_default();
    for m in &r.verlauf {
        let t = r.reihe.zeit_us(m);
        let mut z = vec![
            iso(t),
            t.to_string(),
            f(m.cpu),
            n(m.ram_belegt_bytes),
            n(m.ram_frei_bytes),
        ];
        z.extend((0..k.kerne as usize).map(|i| f(m.kerne.get(i).copied().flatten())));
        for g in &k.gpus {
            let w = m.gpu.iter().find(|x| x.nr == g.nr);
            z.push(f(w.and_then(|w| w.last)));
            z.push(n(w.and_then(|w| w.vram_bytes)));
            z.push(f(w.and_then(|w| w.temperatur_c)));
            z.push(f(w.and_then(|w| w.leistung_w)));
        }
        for p in &namen {
            let (ram, cpu) = m.prozess(p);
            z.push(n(ram));
            z.push(f(cpu));
        }
        aus.push_str(&zeile(&z));
    }
    Some(aus)
}

/// Legt eine neue Datei an; eine vorhandene wird nie überschrieben.
fn schreiben(pfad: &Path, text: &str) -> Result<(), String> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(pfad)
        .and_then(|mut d| d.write_all(text.as_bytes()))
        .map_err(|e| format!("{}: {e}", pfad.display()))
}

/// Schreibt eine Auswertung ohne Inhalte nach `ziel/<Aufgabe>/` und gibt diesen Ordner zurück.
pub fn ablegen(a: &Auswertung, ziel: &Path) -> Result<PathBuf, String> {
    let ordner = daten_ablegen(a, ziel)?;
    schreiben(&ordner.join("bericht.html"), &seite::bericht(a, false))?;
    Ok(ordner)
}

/// Alles außer den Seiten für Menschen.
fn daten_ablegen(a: &Auswertung, ziel: &Path) -> Result<PathBuf, String> {
    let ordner = ziel.join(ordnername(&a.task));
    let fehler = |e: std::io::Error| format!("{}: {e}", ordner.display());
    ordner_anlegen(ziel).map_err(fehler)?;
    ordner_anlegen(&ordner).map_err(fehler)?;
    let mut json = String::new();
    let wert = serde_json::to_string(a).map_err(|e| e.to_string())?;
    let _ = writeln!(json, "{wert}");
    schreiben(&ordner.join("trace.json"), &json)?;
    schreiben(&ordner.join("ereignisse.csv"), &ereignisse_csv(a))?;
    if let Some(csv) = ressourcen_csv(a) {
        schreiben(&ordner.join("ressourcen.csv"), &csv)?;
    }
    Ok(ordner)
}

/// Wertet `task` aus und schreibt den Bericht nach `ziel/<Aufgabe>/`. `spurordner`: dort liegen die
/// abgelegten Inhalte; `mit_inhalten` schreibt zusätzlich `inhalte.html`.
pub fn erstellen(
    q: &Quellen<'_>,
    task: &str,
    ziel: &Path,
    spurordner: Option<&Path>,
    mit_inhalten: bool,
) -> Result<(PathBuf, Auswertung), String> {
    let a = auswerten(q, task)?;
    let ordner = daten_ablegen(&a, ziel)?;
    if mit_inhalten {
        let texte = q.bestand.inhalte(&a.task);
        let seite = seite::inhalte(&a, &texte, |sha| lesen(spurordner?, sha));
        schreiben(&ordner.join("inhalte.html"), &seite)?;
    }
    schreiben(
        &ordner.join("bericht.html"),
        &seite::bericht(&a, mit_inhalten),
    )?;
    Ok((ordner, a))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordnernamen() {
        assert_eq!(
            ordnername("k2-w3-F01-3.schritt-s1"),
            "k2-w3-F01-3.schritt-s1"
        );
        for boese in ["../x", "a/b", "..", "ä", "C:\\x", ""] {
            let n = ordnername(boese);
            assert!(
                n.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
                    && !n.starts_with('.')
                    && n.len() > 8,
                "{boese:?} {n:?}"
            );
        }
        assert_ne!(ordnername("a/b"), ordnername("a?b"));
    }

    #[test]
    fn csv_felder() {
        assert_eq!(feld("a;\"b\""), "\"a;\"\"b\"\"\"");
        assert_eq!(feld("=1+2"), "\"'=1+2\"");
        assert_eq!(feld("@x"), "\"'@x\"");
        assert_eq!(feld("-3"), "\"-3\"");
        assert_eq!(zeile(&["a".into(), "b".into()]), "\"a\";\"b\"\n");
    }
}
