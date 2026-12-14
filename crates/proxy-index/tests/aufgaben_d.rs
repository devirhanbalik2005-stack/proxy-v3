//! AP 4.F, F-V5 (D-F8): Auswertung der Fragen D01 bis D05 des Aufgabenpakets **ohne Modell**.
//!
//! Für jede Frage ruft dieser Test höchstens drei Werkzeuge auf, so wie ein Modell sie nach dem
//! Wortlaut der Frage rufen könnte (Suchwörter aus der Frage, Zeilen aus früheren Antworten), und
//! zeigt, welche Antwortschlüssel in den Antworten stehen. Die Folge der Aufrufe ist fest und
//! hier dokumentiert; sie benutzt die Antwortschlüssel nicht. Gemessen wird nur, was die Werkzeuge
//! liefern, nicht, ob ein Modell die Antwort daraus ableitet (das ist die Messung nach 4.G).
//!
//! Zusätzlich „abgeleitet“: Für Treffer in C-Dateien die umgebende Funktion, so wie sie aus den
//! Zeilen der `symbols`-Antwort folgt (Datei: Zeilenbereich; Ordner: letzte Funktion, die davor
//! beginnt). Das ist der eine Schluss, den das Modell selbst ziehen muss.
//!
//! Der Baum ist `proxy-v3` beim Stand des Aufgabenpakets (`e32301c`), etwa aus
//! `git archive e32301c`; Pfad in `PROXY_D_BAUM`. Ohne die Variable endet der Test sofort
//! (`#[ignore]`, im CI ein eigener Schritt). Die Antwortschlüssel liest er aus dem eingefrorenen
//! Paket (`bench/aufgabenpaket/pruefung/Dxx/pruefung.toml`), nur lesend.
//!
//! Antworten wie in der Bridge: Ausgabegrenze für 32k Kontext (12.288 Zeichen) abzüglich der
//! Reserve von 1.000 Zeichen.

use std::path::{Path, PathBuf};

use proxy_index::index::{symbole_der_datei, symbole_im_ordner, wo_definiert};
use proxy_index::{lesen, suchen_mit, Arbeitsordner, Grenzen, Index, Suchauftrag};

/// Zeichen je Antwort wie in der Bridge bei 32k Kontext (`ausgabegrenze` − `RESERVE`).
const MAX_ZEICHEN: usize = 12_288 - 1_000;

/// Ein Werkzeugaufruf, wie ihn das Modell stellt.
#[derive(Debug, Clone)]
enum Aufruf {
    Suchen {
        text: &'static str,
        pfad: &'static str,
        ohne_gross_klein: bool,
        endung: Option<&'static str>,
    },
    Symbole {
        pfad: &'static str,
    },
    SymbolName {
        name: &'static str,
    },
    /// `read` ab der Zeile eines Suchtreffers in `datei` aus einer früheren Antwort (erster oder
    /// letzter), minus `davor` Zeilen.
    LesenAmTreffer {
        datei: &'static str,
        letzter: bool,
        davor: usize,
        zeilen: usize,
    },
}

struct Lauf {
    ao: Arbeitsordner,
    index: Index,
    g: Grenzen,
    antworten: Vec<String>,
}

impl Lauf {
    fn rufen(&mut self, a: &Aufruf) -> String {
        let t = match a {
            Aufruf::Suchen {
                text,
                pfad,
                ohne_gross_klein,
                endung,
            } => {
                let mut auftrag = Suchauftrag::neu(text, *ohne_gross_klein, MAX_ZEICHEN);
                if let Some(e) = endung {
                    auftrag = auftrag.mit_endungen(e).expect("endung");
                }
                let b = self.ao.aufloesen(pfad).expect("pfad");
                suchen_mit(&self.ao, &b, &auftrag, &self.g, &mut |_| true)
                    .map(|e| e.text())
                    .unwrap_or_else(|e| format!("search failed: {e}"))
            }
            Aufruf::Symbole { pfad } => {
                let p = self.ao.aufloesen(pfad).expect("pfad");
                if p.absolut_ist_ordner() {
                    let s = self
                        .index
                        .stand(&self.ao, &p, &self.g, &mut |_| true)
                        .expect("stand");
                    symbole_im_ordner(&s, MAX_ZEICHEN)
                } else {
                    let d = self.index.datei(&self.ao, &p, &self.g).expect("datei");
                    symbole_der_datei(&p.relativ, &d, MAX_ZEICHEN)
                }
            }
            Aufruf::SymbolName { name } => {
                let p = self.ao.aufloesen("").expect("pfad");
                let s = self
                    .index
                    .stand(&self.ao, &p, &self.g, &mut |_| true)
                    .expect("stand");
                wo_definiert(&s, name, MAX_ZEICHEN)
            }
            Aufruf::LesenAmTreffer {
                datei,
                letzter,
                davor,
                zeilen,
            } => {
                let alle: Vec<usize> = self
                    .antworten
                    .iter()
                    .flat_map(|a| treffer(a))
                    .filter(|(d, _)| d == datei)
                    .map(|(_, z)| z)
                    .collect();
                let zeile = if *letzter { alle.last() } else { alle.first() }
                    .copied()
                    .expect("Treffer in einer früheren Antwort");
                let p = self.ao.aufloesen(datei).expect("pfad");
                lesen(
                    &self.ao,
                    &p,
                    zeile.saturating_sub(*davor).max(1),
                    *zeilen,
                    MAX_ZEICHEN,
                    &self.g,
                )
                .map(|s| s.text())
                .unwrap_or_else(|e| format!("read failed: {e}"))
            }
        };
        assert!(t.chars().count() <= 12_288, "{a:?}: zu lang");
        self.antworten.push(t.clone());
        t
    }
}

trait Ordner {
    fn absolut_ist_ordner(&self) -> bool;
}

impl Ordner for proxy_index::ModellPfad {
    fn absolut_ist_ordner(&self) -> bool {
        self.relativ.is_empty() || Path::new(&self.absolut).is_dir()
    }
}

/// Treffer `datei:zeile: …` einer `search`-Antwort.
fn treffer(antwort: &str) -> Vec<(String, usize)> {
    antwort
        .lines()
        .filter_map(|l| {
            let (vorne, _) = l.split_once(": ")?;
            let (datei, zeile) = vorne.rsplit_once(':')?;
            Some((datei.to_owned(), zeile.parse().ok()?))
        })
        .collect()
}

/// Funktionen mit Zeilen aus `symbols`-Antworten: Datei (`  name: lines a-b` unter „functions
/// (defined)“) und Ordner (`datei: f (zeile), g (zeile)`).
fn funktionen(antworten: &[String]) -> Vec<(String, String, usize, Option<usize>)> {
    let mut v = Vec::new();
    for a in antworten {
        if let Some(rest) = a.strip_prefix("Symbols of ") {
            let datei = rest.split(' ').next().unwrap_or_default().to_owned();
            let mut definiert = false;
            for l in a.lines() {
                if !l.starts_with("  ") {
                    definiert = l == "functions (defined):";
                    continue;
                }
                if !definiert {
                    continue;
                }
                let Some((name, zeilen)) = l.trim().split_once(": ") else {
                    continue;
                };
                let zeilen = zeilen
                    .trim_start_matches("lines ")
                    .trim_start_matches("line ");
                let (von, bis) = zeilen.split_once('-').unwrap_or((zeilen, zeilen));
                if let (Ok(von), Ok(bis)) = (von.parse(), bis.parse()) {
                    v.push((datei.clone(), name.to_owned(), von, Some(bis)));
                }
            }
        } else if a.starts_with("Functions defined in ") {
            for l in a.lines().skip(1) {
                let Some((datei, rest)) = l.split_once(": ") else {
                    continue;
                };
                for f in rest.split(", ") {
                    let Some((name, zeile)) = f.split_once(" (") else {
                        continue;
                    };
                    if let Ok(z) = zeile.trim_end_matches(')').parse() {
                        v.push((datei.to_owned(), name.to_owned(), z, None));
                    }
                }
            }
        }
    }
    v
}

/// Umgebende Funktion eines Treffers aus den `symbols`-Antworten.
fn umgebend(
    f: &[(String, String, usize, Option<usize>)],
    datei: &str,
    zeile: usize,
) -> Option<String> {
    f.iter()
        .filter(|(d, _, von, bis)| d == datei && *von <= zeile && bis.is_none_or(|b| zeile <= b))
        .max_by_key(|(_, _, von, _)| *von)
        .map(|(_, n, _, _)| n.clone())
}

fn paket() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench/aufgabenpaket")
}

/// `muss_enthalten` aus `pruefung.toml` (eine Zeile, Liste von Texten).
fn schluessel(id: &str) -> Vec<String> {
    let t = std::fs::read_to_string(paket().join("pruefung").join(id).join("pruefung.toml"))
        .expect("pruefung.toml");
    let zeile = t
        .lines()
        .find(|l| l.starts_with("muss_enthalten"))
        .expect("muss_enthalten");
    let liste = zeile.split_once('[').expect("[").1.trim_end_matches(']');
    liste
        .split(',')
        .map(|s| s.trim().trim_matches('"').to_owned())
        .filter(|s| !s.is_empty())
        .collect()
}

fn plan(id: &str) -> Vec<Aufruf> {
    use Aufruf::*;
    match id {
        // „Welche Funktionen im C-Broker (Ordner broker/src) lehnen eine Datei ab, die nicht
        // genau einen Namen hat (harter Link)?“
        "D01" => vec![
            Suchen {
                text: "harte",
                pfad: "broker/src",
                ohne_gross_klein: true,
                endung: None,
            },
            Symbole {
                pfad: "broker/src/psb_win.c",
            },
            Symbole {
                pfad: "broker/src/sb_konfig.c",
            },
        ],
        // „Welche Tests prüfen die Endungsregel P-1 …? C-Tests des Brokers, Rust-Tests, E2E mit
        // Kennung“
        "D02" => vec![
            Suchen {
                text: "P-1",
                pfad: "",
                ohne_gross_klein: false,
                endung: None,
            },
            Symbole {
                pfad: "broker/tests",
            },
            // der Treffer im Testmodul (die Frage fragt nach Tests)
            LesenAmTreffer {
                datei: "crates/proxy-sandbox/src/gcc.rs",
                letzter: true,
                davor: 0,
                zeilen: 8,
            },
        ],
        // „Welche einzige Quelldatei unter crates/*/src darf Prozesse starten
        // (std::process::Command), und welcher Test in welcher Datei erzwingt das?“
        "D03" => vec![
            Suchen {
                text: "process::Command",
                pfad: "crates",
                ohne_gross_klein: false,
                endung: Some("rs"),
            },
            // der Treffer im Code, nicht der im Dateikopf (mit dem ersten Treffer, Zeile 6, zeigt
            // read die Zeilen 1 bis 30 und den Namen des Tests nicht: 2 von 3 Schlüsseln)
            LesenAmTreffer {
                datei: "crates/proxy-sandbox/tests/architektur.rs",
                letzter: true,
                davor: 15,
                zeilen: 30,
            },
        ],
        // „Task in RUNNING, Harness stürzt ab: Zustand nach dem Abgleich? Was braucht der Übergang
        // nach READY, welche Funktion prüft, welche nimmt die Entscheidung, welcher Principal?“
        "D04" => vec![
            Suchen {
                text: "RECOVERY_REQUIRED",
                pfad: "crates",
                ohne_gross_klein: false,
                endung: Some("rs"),
            },
            Suchen {
                text: "approval",
                pfad: "crates/proxy-tasks/src",
                ohne_gross_klein: false,
                endung: Some("rs"),
            },
        ],
        // „Wie viele argv-Einträge erlaubt start in psb/2, wo festgelegt? Protokolldokument,
        // C-Konstante mit Header, Rust-Konstante mit Datei“
        "D05" => vec![
            Suchen {
                text: "MAX_ARGV",
                pfad: "",
                ohne_gross_klein: false,
                endung: None,
            },
            SymbolName {
                name: "PSB_MAX_ARGV",
            },
            Suchen {
                text: "argv",
                pfad: "broker",
                ohne_gross_klein: false,
                endung: Some("md"),
            },
        ],
        _ => Vec::new(),
    }
}

/// Ergebnis einer Frage: Schlüssel in den Antworten, abgeleitete Funktionen.
struct Ergebnis {
    id: &'static str,
    aufrufe: usize,
    gefunden: Vec<String>,
    fehlt: Vec<String>,
    abgeleitet: Vec<String>,
}

fn auswerten(baum: &Path, id: &'static str) -> Ergebnis {
    let ao = Arbeitsordner::neu(&baum.to_string_lossy()).expect("baum");
    let mut l = Lauf {
        ao,
        index: Index::neu(),
        g: Grenzen::default(),
        antworten: Vec::new(),
    };
    let plan = plan(id);
    assert!(!plan.is_empty() && plan.len() <= 3, "{id}: 1 bis 3 Aufrufe");
    for a in &plan {
        let t = l.rufen(a);
        println!("--- {id} {a:?}\n{t}\n");
    }
    let alles = l.antworten.join("\n");
    let (gefunden, fehlt): (Vec<String>, Vec<String>) =
        schluessel(id).into_iter().partition(|s| alles.contains(s));
    let f = funktionen(&l.antworten);
    let mut abgeleitet = Vec::new();
    for a in &l.antworten {
        if !a.contains(" files searched below ") {
            continue;
        }
        for (datei, zeile) in treffer(a) {
            if !(datei.ends_with(".c") || datei.ends_with(".h")) {
                continue;
            }
            if let Some(n) = umgebend(&f, &datei, zeile) {
                abgeleitet.push(format!("{datei}:{zeile} -> {n}"));
            }
        }
    }
    abgeleitet.sort();
    abgeleitet.dedup();
    Ergebnis {
        id,
        aufrufe: plan.len(),
        gefunden,
        fehlt,
        abgeleitet,
    }
}

#[test]
#[ignore = "braucht den Baum von e32301c in PROXY_D_BAUM (CI-Schritt der Auswertung 4.F)"]
fn d01_bis_d05_ohne_modell() {
    let Some(baum) = std::env::var_os("PROXY_D_BAUM") else {
        println!("PROXY_D_BAUM fehlt: nicht ausgeführt");
        return;
    };
    let baum = PathBuf::from(baum);
    let mut zeilen = Vec::new();
    let mut ergebnisse = Vec::new();
    for id in ["D01", "D02", "D03", "D04", "D05"] {
        let e = auswerten(&baum, id);
        zeilen.push(format!(
            "AUSWERTUNG-{}: {} Aufrufe; Schlüssel in den Antworten {}/{}: {}; fehlt: {}; \
             abgeleitet: {}",
            e.id,
            e.aufrufe,
            e.gefunden.len(),
            e.gefunden.len() + e.fehlt.len(),
            e.gefunden.join(", "),
            if e.fehlt.is_empty() {
                "nichts".to_owned()
            } else {
                e.fehlt.join(", ")
            },
            if e.abgeleitet.is_empty() {
                "-".to_owned()
            } else {
                e.abgeleitet.join("; ")
            }
        ));
        ergebnisse.push(e);
    }
    for z in &zeilen {
        println!("{z}");
    }
    let summe: usize = ergebnisse.iter().map(|e| e.gefunden.len()).sum();
    let gesamt: usize = ergebnisse
        .iter()
        .map(|e| e.gefunden.len() + e.fehlt.len())
        .sum();
    println!("AUSWERTUNG-ENDE: {summe} von {gesamt} Schlüsseln in höchstens 3 Aufrufen je Frage");
    // Stand vom 14.12.2026 (F-V5): alle Schlüssel in den Antworten. Ein Rückgang heißt, dass ein
    // Werkzeug weniger liefert als bei der Abnahme von 4.F.
    for e in &ergebnisse {
        assert!(e.fehlt.is_empty(), "{}: fehlt {:?}", e.id, e.fehlt);
    }
    let d01 = &ergebnisse[0].abgeleitet;
    for z in [
        "broker/src/psb_win.c:319 -> psb_win_journal_oeffnen",
        "broker/src/psb_win.c:700 -> EintragPruefen",
        "broker/src/sb_konfig.c:589 -> sb_konfig_aus_datei_inhalt",
    ] {
        assert!(d01.iter().any(|x| x == z), "D01: {z} fehlt in {d01:?}");
    }
}
