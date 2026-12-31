//! Schritt 6: rechnet den Abschnitt „Einsicht“ eines Berichts aus `trace.json` des ausführlichen
//! Berichts nach, ohne eine Funktion des Proxy zu benutzen. Für `einsicht.rs` (Testbroker) und
//! `e2e_auftrag.rs` (echter Broker).

use std::path::{Path, PathBuf};

use serde_json::Value;

/// Die Arten aus `trace.json` je Zeile der Kurzfassung.
const GRUPPEN: [(&str, &[&str]); 4] = [
    ("Modell", &["modell", "warteschlange"]),
    ("Bauen und Testen", &["build_test"]),
    ("Werkzeuge", &["werkzeug"]),
    (
        "Proxy selbst",
        &["kontext", "goose", "proxy", "ohne_zuordnung"],
    ),
];

/// Text ab der Überschrift bis zum Ende des Berichts.
pub fn abschnitt(bericht: &str) -> &str {
    let (_, t) = bericht
        .split_once("\n## Einsicht\n")
        .unwrap_or_else(|| panic!("kein Abschnitt Einsicht in: {bericht}"));
    assert!(!t.contains("\n## "), "Einsicht steht am Ende: {bericht}");
    t
}

/// Rest der Zeile, die mit `anfang` beginnt.
pub fn zeile<'a>(t: &'a str, anfang: &str) -> &'a str {
    t.lines()
        .find_map(|z| z.strip_prefix(anfang))
        .unwrap_or_else(|| panic!("{anfang:?} fehlt in: {t}"))
}

/// `14 min 20 s`, `1 h 5 s` oder `12,3 s` in Zehntelsekunden.
fn zehntel(t: &str) -> u64 {
    let w: Vec<&str> = t.split(' ').collect();
    assert!(!w.is_empty() && w.len().is_multiple_of(2), "{t:?}");
    w.chunks(2)
        .map(|p| {
            let faktor = match p[1] {
                "h" => 36_000,
                "min" => 600,
                "s" => 10,
                e => panic!("Einheit {e:?} in {t:?}"),
            };
            match p[0].split_once(',') {
                Some((g, z)) => {
                    let (g, z): (u64, u64) = (g.parse().expect("Zahl"), z.parse().expect("Zahl"));
                    assert!(z < 10 && faktor == 10, "{t:?}");
                    g * 10 + z
                }
                None => p[0].parse::<u64>().expect("Zahl") * faktor,
            }
        })
        .sum()
}

/// Weicht der Text um weniger als `grenze_us` ab?
fn nah(text: &str, us: u64, grenze_us: u64) {
    let z = zehntel(text) * 100_000;
    assert!(z.abs_diff(us) <= grenze_us, "{text:?} statt {us} µs");
}

/// `trace.json` neben dem ausführlichen Bericht, den der Abschnitt nennt.
pub fn trace(einsicht: &str) -> (PathBuf, Value) {
    let html = Path::new(zeile(einsicht, "Ausführlicher Bericht: ")).to_path_buf();
    assert!(html.is_file(), "{}", html.display());
    let ordner = html.parent().expect("Ordner").to_path_buf();
    let json = std::fs::read(ordner.join("trace.json")).expect("trace.json");
    (ordner, serde_json::from_slice(&json).expect("JSON"))
}

/// Kennungen aller Vorgänge über `v`.
fn vorfahren<'a>(alle: &'a [Value], v: &'a Value) -> Vec<&'a Value> {
    let mut aus = Vec::new();
    let mut id = &v["eltern"];
    while let Some(e) = alle.iter().find(|e| id.is_string() && e["id"] == *id) {
        aus.push(&e["id"]);
        id = &e["eltern"];
    }
    aus
}

/// Prüft jede Zahl des Abschnitts gegen `trace.json` und gibt es zurück. Vorausgesetzt sind
/// vollständige Messdaten.
pub fn nachrechnen(bericht: &str) -> Value {
    let e = abschnitt(bericht);
    let (_, t) = trace(e);
    let z = &t["zeiten"];
    let us = |v: &Value| v.as_u64().unwrap_or_else(|| panic!("keine Zahl: {v}"));
    let aktiv = us(&z["aktiv_us"]);
    let einheit = if aktiv < 60_000_000 {
        100_000
    } else {
        1_000_000
    };

    // Laufzeit und Aufteilung: jede Zeile stimmt, und zusammen ergeben sie genau die Laufzeit. Eine
    // Laufzeit, die gerundet 0 s ist, wird nicht aufgeteilt (auf einem schnellen Rechner möglich)
    let laufzeit = zeile(e, "Laufzeit ");
    nah(laufzeit, aktiv, einheit / 2);
    assert!(aktiv > 0, "nichts gemessen");
    let aufgeteilt = zehntel(laufzeit) > 0;
    let (mut summe, mut prozente, mut summe_us) = (0, 0, 0);
    for (name, arten) in GRUPPEN {
        let soll: u64 = arten.iter().map(|a| us(&z["arten"][a]["wanduhr_us"])).sum();
        summe_us += soll;
        if !aufgeteilt {
            assert!(!e.contains(&format!("- {name}: ")), "{name} in: {e}");
            continue;
        }
        let zeile = zeile(e, &format!("- {name}: "));
        let (dauer, p) = zeile
            .strip_suffix(" %)")
            .and_then(|z| z.split_once(" ("))
            .unwrap_or_else(|| panic!("{zeile:?}"));
        // Die Teile ergeben genau die gerundete Laufzeit. Je Teil kommt deshalb zu höchstens einer Einheit
        // aus dem Auf- oder Abrunden noch der Rundungsfehler der Laufzeit, höchstens eine halbe.
        nah(dauer, soll, einheit + einheit / 2);
        let p: u64 = p.parse().expect("Prozent");
        let genau = soll as f64 * 100.0 / aktiv as f64;
        assert!((p as f64 - genau).abs() < 1.0, "{name}: {p} statt {genau}");
        summe += zehntel(dauer);
        prozente += p;
    }
    assert_eq!(us(&z["arten"]["nicht_getrennt"]["wanduhr_us"]), 0);
    assert!(
        !e.contains("Lücken") && !e.contains("nicht getrennt"),
        "{e}"
    );
    assert_eq!(summe_us, aktiv, "nichts doppelt, nichts vergessen");
    assert_eq!(summe, zehntel(laufzeit), "{e}");
    assert_eq!(prozente, if aufgeteilt { 100 } else { 0 }, "{e}");

    // Pausen
    let (warten, uebrig) = zeile(e, "Dazu Warten auf Ihre Antwort: ")
        .split_once(". Übrige Pausen: ")
        .expect("Pausen");
    let (pause, antwort) = (us(&z["pause_us"]), us(&z["antwort_us"]));
    assert!(antwort <= pause);
    assert_eq!(us(&z["gesamt_us"]), aktiv + pause);
    nah(warten, antwort, einheit / 2);
    nah(uebrig.trim_end_matches('.'), pause - antwort, einheit / 2);

    // Ablehnungen: dieselben Aufrufe wie in der Liste aller Vorgänge
    let vorgaenge = t["vorgaenge"].as_array().expect("vorgaenge");
    let abgelehnt = vorgaenge
        .iter()
        .filter(|v| {
            (v["schritt"] == "richtlinie.entscheidung"
                || v["schritt"] == "werkzeug.nicht_angeboten")
                && v["status"] == "abgelehnt"
                && v["aufruf"].is_string()
        })
        .count();
    let kopf = zeile(e, "Abgelehnt: ");
    let soll = match abgelehnt {
        0 => "kein Aufruf".to_owned(),
        1 => "1 Aufruf".to_owned(),
        n => format!("{n} Aufrufe"),
    };
    assert_eq!(kopf, soll);
    let gezaehlt: usize = e
        .lines()
        .filter_map(|z| z.split_once("-mal. Regel: ")?.0.rsplit_once(", "))
        .map(|(_, n)| n.parse::<usize>().expect("Anzahl"))
        .sum();
    let weitere = e
        .lines()
        .find_map(|z| {
            z.strip_prefix("- ")?
                .strip_suffix(" weitere stehen im ausführlichen Bericht.")
        })
        .map_or(0, |n| n.parse::<usize>().expect("Anzahl"));
    assert_eq!(gezaehlt + weitere, abgelehnt, "{e}");

    // Langsamster Schritt: das Größte aus Modellaufrufen, Prüfläufen und anderen Werkzeugen
    // Ohne `pruefung.lauf` darüber stammt eine Kette vom Stop-Gate
    let ist_lauf = |v: &Value| v["schritt"] == "pruefung.lauf" || v["schritt"] == "build.kette";
    let hat_pruefung = |id: &Value| {
        vorgaenge
            .iter()
            .filter(|v| ist_lauf(v))
            .any(|v| vorfahren(vorgaenge, v).contains(&id))
    };
    let laengster = vorgaenge
        .iter()
        .filter(|v| match v["schritt"].as_str() {
            Some("modell.aufruf" | "pruefung.lauf" | "build.kette") => true,
            Some("werkzeug.aufruf") => !hat_pruefung(&v["id"]),
            _ => false,
        })
        .filter_map(|v| {
            let warten = v["werte"]["slot_us"].as_u64().unwrap_or(0);
            Some(v["dauer_us"].as_u64()? - warten)
        })
        .max()
        .expect("ein Schritt");
    let (_, dauer) = zeile(e, "Langsamster Schritt: ")
        .rsplit_once(", ")
        .expect("Dauer");
    nah(dauer, laengster, 500_000);
    assert_eq!(us(&t["langsamster"]["dauer_us"]), laengster);
    t
}

/// Alle Dateien unter `ordner` als Text.
pub fn alle_texte(ordner: &Path) -> Vec<(PathBuf, String)> {
    let mut aus = Vec::new();
    for e in std::fs::read_dir(ordner).expect("Ordner") {
        let p = e.expect("Eintrag").path();
        if p.is_dir() {
            aus.extend(alle_texte(&p));
        } else {
            let b = std::fs::read(&p).expect("Datei");
            aus.push((p, String::from_utf8_lossy(&b).into_owned()));
        }
    }
    aus
}
