//! T-1b Schritt 2 (ADR-047): ein Rust-Rezept als **eine** Kette von `rustc`-Aufrufen über den Broker.
//!
//! Der Aufbau ist der der GCC-Kette ([`crate::gcc`]): eine Ziehung aus dem freigegebenen Prüfplan, eine
//! Kette, jeder Aufruf ein eigener Auftrag mit Anker und Journalzeile, dieselben Garantien, Fristen und
//! Grenzen. Anders ist nur, was ein Fehler im Quelltext bedeutet: `rustc` meldet ihn mit Exit 1, und die
//! Kette läuft mit den Paketen weiter, die ihn nicht brauchen. So sieht das Modell alle Fehler auf
//! einmal.
//!
//! - **Vor dem ersten Schritt:** Der Auftrag muss das Rezept des Plans sein, das Rust-Paket wird Datei
//!   für Datei gegen den Hash im Plan geprüft ([`crate::rustpaket::oeffnen`]), und der erste Aufruf
//!   (`rustc -vV`) muss genau den Compiler nennen, mit dem es gebaut wurde.
//! - **Es wird nur übersetzt** (`--emit=metadata`): Es entsteht kein Programm, und kein Test läuft. Das
//!   Ergebnis nennt je Paket [`Stand`] und jede Quelle, die kein Aufruf gelesen hat (`rustc` meldet
//!   selbst, was es liest). Mehr als „übersetzt“ belegt es nie.
//! - **Nicht prüfbar** ist ein Paket auch dann, wenn sein Code beim Übersetzen eine Datei oder einen Wert
//!   braucht, die es im Container nicht gibt (`include_str!`, `env!("CARGO_PKG_NAME")`).
//! - Stürzt `rustc` ab oder passen Compiler und Rust-Paket nicht zusammen, endet die Kette ohne
//!   Diagnose: Das Modell kann daran nichts ändern.

use std::collections::BTreeSet;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use proxy_tasks::{Principal, TaskManager, TaskState, TransitionInput};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::diagnose::{Diagnose, Schwere};
use crate::garantien::{Garantie, KETTE_ZUSAETZLICH, MINDESTGARANTIEN};
use crate::gcc::{freigabe_unbenutzt, Kette, Schrittwunsch};
use crate::harness::{lauf_vorpruefen, Ablauf, BrokerInfo, HarnessFehler, SandboxDienst};
use crate::protokoll::{
    Grenzen, JobId, Programmname, Sha256Hex, MAX_ARGV, MAX_ARG_BYTES, MAX_DATEI_BYTES,
    MAX_KETTE_BYTES, MAX_KETTE_DATEIEN,
};
use crate::rustmeldung::{Diagnostic, DiagnosticLevel};
use crate::rustpaket::{self, Paketliste, RustOrt};
use crate::rustprojekt::{Projekt, RustRezept, Zielart};
use crate::rustregeln::Regeln;

/// Name des Compilers in der Allowlist des Brokers (ADR-046).
pub const RUSTC: &str = "rustc";
/// Kleinste Broker-Version mit Rust-Kette.
const BROKER_AB: (u32, u32) = (0, 6);
/// Länge der Fehlertexte im Event Store, wie der Auszug einer GCC-Kette.
const MAX_AUSZUG: usize = 4096;

/// Ein Rust-Lauf. Alles, was `rustc` bekommt, leitet der Kern daraus ab ([`Projekt::lesen`]).
#[derive(Debug, Clone)]
pub struct RustAuftrag {
    pub rezept: RustRezept,
    /// Hinweise des Compilers ([`crate::rustprojekt::optionen_pruefen`]).
    pub optionen: Vec<String>,
    /// Dateien des Rezepts: Name im Arbeitsordner mit `/`, Inhalt; auch jede `Cargo.toml`.
    pub dateien: Vec<(String, Vec<u8>)>,
    pub ort: RustOrt,
    pub grenzen: Option<Grenzen>,
    pub max_dauer_schritt: Duration,
    pub max_dauer_kette: Option<Duration>,
}

/// Stand eines Pakets nach einem Lauf.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stand {
    /// Alle Aufrufe endeten ohne Fehler.
    Uebersetzt,
    /// Der Code des Pakets ist übersetzt, seine Tests sind nicht prüfbar (`grund`).
    OhneTests,
    Fehler,
    /// `grund` sagt, warum.
    NichtGeprueft,
}

/// Ein Paket im Ergebnis eines Laufs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Paketstand {
    pub name: String,
    /// Ordner im Arbeitsordner.
    pub ordner: String,
    pub stand: Stand,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grund: Option<String>,
}

/// Ergebnis einer Rust-Kette, wie es `sandbox.kette_beendet` festhält ([`stand_lesen`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RustStand {
    /// `release` aus `rustc -vV`.
    pub rustc_version: String,
    pub pakete: Vec<Paketstand>,
    /// Quellen (Name im Arbeitsordner) übersetzter Pakete, die kein Aufruf gelesen hat.
    pub nicht_uebersetzt: Vec<String>,
}

impl RustStand {
    /// Pakete, deren Code übersetzt ist.
    pub fn uebersetzt(&self) -> usize {
        self.pakete
            .iter()
            .filter(|p| matches!(p.stand, Stand::Uebersetzt | Stand::OhneTests))
            .count()
    }

    /// Hat der Lauf diese Datei (Name im Arbeitsordner) übersetzt? Dateien außerhalb der Pakete, etwa
    /// die `Cargo.toml` des Arbeitsordners, und gelöschte wirken über die Pakete.
    pub fn deckt(&self, datei: &str, gross_klein_egal: bool) -> bool {
        let form = |t: &str| {
            if gross_klein_egal {
                t.to_ascii_lowercase()
            } else {
                t.to_owned()
            }
        };
        let datei = form(datei);
        let unter = |ordner: &str| {
            ordner.is_empty()
                || datei
                    .strip_prefix(&form(ordner))
                    .is_some_and(|r| r.starts_with('/'))
        };
        let paket = self
            .pakete
            .iter()
            .filter(|p| unter(&p.ordner))
            .max_by_key(|p| p.ordner.len());
        let Some(p) = paket else {
            return true;
        };
        let rest = datei[p.ordner.len()..].trim_start_matches('/');
        let geprueft = match p.stand {
            Stand::Uebersetzt => true,
            Stand::OhneTests => !rest.starts_with("tests/"),
            Stand::Fehler | Stand::NichtGeprueft => false,
        };
        geprueft && !self.nicht_uebersetzt.iter().any(|n| form(n) == datei)
    }

    /// Je Paket, das nicht oder nicht ganz geprüft ist, ein Satzteil: `<name>: <grund>`.
    pub fn ungeprueft(&self) -> Vec<String> {
        self.pakete
            .iter()
            .filter_map(|p| {
                let grund = p.grund.as_deref()?;
                Some(match p.stand {
                    Stand::OhneTests => format!("{} (only its tests): {grund}", p.name),
                    _ => format!("{}: {grund}", p.name),
                })
            })
            .collect()
    }
}

/// Bericht einer bestandenen Kette (Aufgabe danach in `VALIDATING`).
#[derive(Debug, Clone)]
pub struct RustBericht {
    pub kette_id: JobId,
    pub stand: RustStand,
}

/// Der geprüfte Auftrag: Projekt und, wenn der Plan eins nennt, das Rust-Paket.
pub struct Geprueft {
    pub projekt: Projekt,
    pub liste: Option<Paketliste>,
}

/// Prüft den ganzen Auftrag ohne Broker. `programme` und `broker` aus `hello`.
pub fn auftrag_pruefen(
    a: &RustAuftrag,
    programme: &[Programmname],
    broker: &BrokerInfo,
) -> Result<Geprueft, String> {
    programm_pruefen(programme, &broker.version)?;
    a.rezept.pruefen()?;
    crate::rustprojekt::optionen_pruefen(&a.optionen)?;
    let paket = a
        .rezept
        .rust_paket
        .as_deref()
        .map(|h| rustpaket::oeffnen(&a.ort, h))
        .transpose()?;
    let liste = paket.map(|p| p.liste);
    let projekt = Projekt::lesen(&a.dateien, &a.rezept, &a.optionen, &a.ort, liste.as_ref())?;
    if projekt.dateien.is_empty() || projekt.dateien.len() > MAX_KETTE_DATEIEN {
        return Err(format!(
            "{} Rust files, the sandbox takes 1 to {MAX_KETTE_DATEIEN}",
            projekt.dateien.len()
        ));
    }
    let groessen = a.dateien.iter().map(|(_, d)| d.len() as u64);
    if groessen.clone().any(|n| n > MAX_DATEI_BYTES) || groessen.sum::<u64>() > MAX_KETTE_BYTES {
        return Err("Dateien des Rezepts sind zu gross".into());
    }
    for r in &projekt.aufrufe {
        if r.argv.len() > MAX_ARGV || r.argv.iter().any(|x| x.len() > MAX_ARG_BYTES) {
            return Err(format!("too many dependencies for {}", r.quelle));
        }
    }
    Ok(Geprueft { projekt, liste })
}

/// Der Broker hat `rustc` in der Allowlist und kennt die Rust-Kette.
pub fn programm_pruefen(programme: &[Programmname], broker_version: &str) -> Result<(), String> {
    let mut t = broker_version.split('.').map(|x| x.parse::<u32>().ok());
    let version = t.next().flatten().zip(t.next().flatten());
    if version.is_none_or(|v| v < BROKER_AB) {
        return Err(format!(
            "Broker {broker_version} kennt keine Rust-Kette (ab {}.{}.0)",
            BROKER_AB.0, BROKER_AB.1
        ));
    }
    if !programme.iter().any(|p| p.as_str() == RUSTC) {
        return Err(format!(
            "der Broker hat kein Programm {RUSTC} in der Allowlist; ein Pruefplan fuer Rust ist so \
             nicht ausfuehrbar"
        ));
    }
    Ok(())
}

/// Was `rustc -vV` über den Compiler sagt.
fn compiler_lesen(text: &str) -> Option<(String, String, String)> {
    let feld = |k: &str| {
        text.lines()
            .find_map(|z| z.trim_end().strip_prefix(k))
            .map(|w| w.trim().to_owned())
            .filter(|w| !w.is_empty())
    };
    Some((feld("release:")?, feld("commit-hash:")?, feld("host:")?))
}

/// Urteil über einen Aufruf, der mit Exit 1 endete.
#[derive(Debug, PartialEq, Eq)]
enum Urteil {
    /// Fehler im Quelltext, mit ihren Hinweisen.
    Fehler(Vec<Diagnose>),
    /// Der Code braucht beim Übersetzen etwas, das es im Container nicht gibt.
    NichtPruefbar(String),
    /// Compiler und Rust-Paket passen nicht zusammen, oder die Ausgabe ist nicht lesbar.
    Stoerung(String),
}

/// Datei, die der Code beim Übersetzen einliest und die keine Rust-Quelle ist.
fn gelesene_datei(m: &str) -> Option<&str> {
    let pfad = m.strip_prefix("couldn't read `")?.split('`').next()?;
    (!pfad.to_ascii_lowercase().ends_with(".rs")).then_some(pfad)
}

/// Wert, den nur `cargo` setzt.
fn cargo_wert(m: &str) -> Option<&str> {
    let name = m
        .strip_prefix("environment variable `")?
        .strip_suffix("` not defined at compile time")?;
    (name.starts_with("CARGO") || name == "OUT_DIR").then_some(name)
}

/// Meldungen, die der Quelltext nicht verursachen kann: ein fremdes Paket oder die Standardbibliothek ist
/// nicht lesbar.
fn paket_defekt(m: &Diagnostic) -> bool {
    let code = m.code.as_ref().map(|c| c.code.as_str());
    matches!(code, Some("E0460" | "E0461" | "E0514" | "E0786"))
        || (code == Some("E0463")
            && (m.message.contains(" which `")
                || ["std", "core", "alloc", "test", "proc_macro"]
                    .iter()
                    .any(|k| m.message.ends_with(&format!("`{k}`")))))
        || m.message.starts_with("extern location for ")
}

fn beurteilen(ausgabe: &str, projekt: &Projekt) -> Urteil {
    let mut fehler = Vec::new();
    let mut nicht_pruefbar = None;
    for z in ausgabe.lines().filter(|z| z.starts_with('{')) {
        // Eine abgeschnittene letzte Zeile ist kein JSON mehr und entfällt
        let Ok(m) = serde_json::from_str::<Diagnostic>(z) else {
            continue;
        };
        if m.level != DiagnosticLevel::Error || (m.spans.is_empty() && m.code.is_none()) {
            continue;
        }
        if paket_defekt(&m) {
            return Urteil::Stoerung(m.message);
        }
        let grund = gelesene_datei(&m.message)
            .map(|p| {
                format!(
                    "it reads the file {} while compiling, and the sandbox has only .rs files",
                    p.replace('\\', "/").rsplit('/').next().unwrap_or(p)
                )
            })
            .or_else(|| {
                cargo_wert(&m.message).map(|n| format!("it uses {n}, a value that only cargo sets"))
            });
        if let Some(g) = grund {
            nicht_pruefbar.get_or_insert(g);
            continue;
        }
        for mut d in crate::rustmeldung::zerlegen(z).unwrap_or_default() {
            d.datei = d.datei.map(|n| projekt.echter_name(&n));
            fehler.push(d);
        }
    }
    match (fehler.is_empty(), nicht_pruefbar) {
        (false, _) => Urteil::Fehler(fehler),
        (true, Some(g)) => Urteil::NichtPruefbar(g),
        (true, None) => Urteil::Stoerung(format!(
            "no error message ({})",
            ausgabe.chars().take(300).collect::<String>().trim()
        )),
    }
}

/// Quellen, die ein Aufruf gelesen hat (`x.rmeta: a/src/lib.rs a/src/b.rs`), mit `/`.
fn gelesene_quellen(ausgabe: &str) -> Vec<String> {
    ausgabe
        .lines()
        .filter(|z| !z.starts_with(['{', '#']))
        .filter_map(|z| z.split_once(".rmeta: "))
        .flat_map(|(_, namen)| namen.split_whitespace())
        .map(|n| n.replace('\\', "/"))
        .collect()
}

/// Fehlertext für Event Store und Modell: jede Meldung einmal, ganze Zeilen, höchstens
/// [`MAX_AUSZUG`] Bytes. Die Zeilen haben die Form der GCC-Meldungen, die [`crate::diagnose`] liest.
fn fehlertext(alle: &[Diagnose]) -> String {
    let mut gesehen = BTreeSet::new();
    let mut t = String::new();
    // Zu einem Fehler gehören die Hinweise dahinter; ein bekannter Fehler nimmt sie mit
    let mut weglassen = false;
    for d in alle {
        let z = d.zeile_fuer_modell();
        if d.schwere != Schwere::Hinweis {
            weglassen = !gesehen.insert(z.clone());
        }
        if weglassen {
            continue;
        }
        if t.len() + z.len() + 1 > MAX_AUSZUG {
            break;
        }
        t.push_str(&z);
        t.push('\n');
    }
    t
}

/// Zwischenstand während der Kette.
struct Verlauf<'a> {
    projekt: &'a Projekt,
    /// Je Paket: seine Bibliothek ist fertig.
    fertig: Vec<bool>,
    fehler: Vec<bool>,
    hindernis: Vec<Option<String>>,
    hindernis_tests: Vec<Option<String>>,
    gelesen: BTreeSet<String>,
    meldungen: Vec<Diagnose>,
    erster_fehler: Option<usize>,
}

impl<'a> Verlauf<'a> {
    fn neu(projekt: &'a Projekt) -> Self {
        let n = projekt.pakete.len();
        Verlauf {
            projekt,
            fertig: vec![false; n],
            fehler: vec![false; n],
            hindernis: projekt.pakete.iter().map(|p| p.hindernis.clone()).collect(),
            hindernis_tests: projekt
                .pakete
                .iter()
                .map(|p| p.hindernis_tests.clone())
                .collect(),
            gelesen: BTreeSet::new(),
            meldungen: Vec::new(),
            erster_fehler: None,
        }
    }

    /// Kann Aufruf `nr` laufen? Sonst wird festgehalten, warum nicht.
    fn bereit(&mut self, nr: usize) -> bool {
        let r = &self.projekt.aufrufe[nr];
        let i = r.paket;
        if self.hindernis[i].is_some() {
            return false;
        }
        let tests = matches!(r.art, Zielart::Tests | Zielart::EigenerTest);
        let Some(&j) = r.braucht.iter().find(|j| !self.fertig[**j]) else {
            return true;
        };
        if j != i {
            let name = &self.projekt.pakete[j].name;
            let grund = if self.hindernis[j].is_some() {
                format!("it depends on {name}, which is not checked")
            } else {
                format!("it depends on {name}, which has errors")
            };
            self.sperren(i, tests, grund);
        }
        false
    }

    fn sperren(&mut self, i: usize, tests: bool, grund: String) {
        let ziel = if tests {
            &mut self.hindernis_tests[i]
        } else {
            &mut self.hindernis[i]
        };
        ziel.get_or_insert(grund);
    }

    fn stand(&self, rustc_version: &str) -> RustStand {
        let pakete: Vec<Paketstand> = self
            .projekt
            .pakete
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let (stand, grund) = if self.fehler[i] {
                    (Stand::Fehler, None)
                } else if let Some(g) = &self.hindernis[i] {
                    (Stand::NichtGeprueft, Some(g.clone()))
                } else if let Some(g) = &self.hindernis_tests[i] {
                    (Stand::OhneTests, Some(g.clone()))
                } else {
                    (Stand::Uebersetzt, None)
                };
                Paketstand {
                    name: p.name.clone(),
                    ordner: p.ordner.clone(),
                    stand,
                    grund,
                }
            })
            .collect();
        let nicht_uebersetzt = self
            .projekt
            .dateien
            .iter()
            .filter(|d| match pakete[d.paket].stand {
                Stand::Uebersetzt => true,
                Stand::OhneTests => !d.name.contains("/tests/") && !d.name.starts_with("tests/"),
                // Das ganze Paket steht schon mit seinem Grund da
                Stand::Fehler | Stand::NichtGeprueft => false,
            })
            .filter(|d| !self.gelesen.contains(&d.name))
            .map(|d| d.echt.clone())
            .collect();
        RustStand {
            rustc_version: rustc_version.to_owned(),
            pakete,
            nicht_uebersetzt,
        }
    }
}

fn uebergang(reason: String) -> TransitionInput {
    TransitionInput {
        reason,
        ..Default::default()
    }
}

/// Führt einen Rust-Lauf als Kette aus (siehe Modul), für einen Prüf-Task in `READY`, dessen Freigabe
/// eine Ziehung aus einem Prüfplan ist. Ohne Ziehung gibt es keine Rust-Kette.
pub fn rust_kette_ausfuehren(
    tm: &mut TaskManager,
    task_id: &str,
    dienst: &mut dyn SandboxDienst,
    a: &RustAuftrag,
    programme: &[Programmname],
    broker: &BrokerInfo,
    abbruch: &AtomicBool,
) -> Result<RustBericht, HarnessFehler> {
    let nicht = HarnessFehler::NichtZulaessig;
    let g = auftrag_pruefen(a, programme, broker).map_err(nicht)?;
    let verlangt: Vec<Garantie> = MINDESTGARANTIEN
        .iter()
        .chain(KETTE_ZUSAETZLICH)
        .copied()
        .collect();
    let (approval, anker, garantien) = lauf_vorpruefen(tm, task_id, dienst, &verlangt)?;
    freigabe_unbenutzt(tm, task_id, approval)?;
    let z = tm
        .ready_draw(task_id)?
        .ok_or_else(|| nicht("eine Rust-Kette braucht eine Ziehung aus einem Pruefplan".into()))?;
    let (rezept, dateistand) =
        crate::pruefplan::ziehung_pruefen_rust(tm, &z, a, broker, garantien.tabelle_version)
            .map_err(|grund| nicht(format!("Pruefplan-Ziehung {}/{}: {grund}", z.k, z.max_runs)))?;
    let kette_id = JobId::zufaellig().map_err(|e| nicht(format!("kein Zufall: {e}")))?;
    let dateien: Vec<Value> = a
        .dateien
        .iter()
        .map(|(n, d)| {
            json!({ "name": n, "groesse": d.len(), "sha256": Sha256Hex::von_bytes(d).as_str() })
        })
        .collect();
    let begonnen = json!({
        "kette_id": kette_id.as_str(),
        "approval_id": approval.to_string(),
        "sprache": "rust",
        "optionen": a.optionen,
        "rust_paket": a.rezept.rust_paket,
        "dateien": dateien,
        "broker": broker.version,
        "konfig_sha256": broker.konfig_sha256,
        "pruefplan": { "approval_id": z.approval_id, "k": z.k, "max_laeufe": z.max_runs,
                       "sha256": z.plan_sha256, "rezept": rezept,
                       "dateistand": dateistand.as_str() },
    });
    tm.atomic(|t| {
        t.record(
            task_id,
            "sandbox.kette_begonnen",
            begonnen,
            &Principal::System,
        )?;
        t.transition(
            task_id,
            TaskState::Running,
            uebergang(format!("Rust-Kette {kette_id} gestartet")),
            &Principal::System,
        )?;
        Ok(())
    })?;
    let mut k = Kette {
        ab: Ablauf {
            tm,
            task: task_id,
            job: kette_id.clone(),
            anker,
        },
        art: "Rust-Kette",
        kette: kette_id.clone(),
        approval: approval.to_string(),
        grenzen: a.grenzen.clone(),
        max_dauer: a.max_dauer_schritt,
        frist: a.max_dauer_kette.map(|d| Instant::now() + d),
        abbruch,
        schritte: Vec::new(),
        garantien: garantien.nachweis(&verlangt),
    };

    if let Err(e) = dienst.kette_oeffnen_rust(&kette_id) {
        return Err(k.op_fehler(dienst, "kette_oeffnen", e));
    }
    for d in &g.projekt.dateien {
        let inhalt = a.dateien.iter().find(|(n, _)| *n == d.echt);
        // Der Broker nimmt keine leere Datei; für `rustc` ist eine leere Zeile dasselbe
        let inhalt = match inhalt.map(|(_, d)| d.as_slice()) {
            None | Some([]) => b"\n",
            Some(d) => d,
        };
        if let Err(e) = dienst.datei_schreiben_rust(&kette_id, &d.name, inhalt) {
            return Err(k.op_fehler(dienst, "datei_schreiben", e));
        }
    }
    k.ab.tm.record(
        task_id,
        "sandbox.kette_bereitgestellt",
        json!({ "kette_id": kette_id.as_str(), "dateien": g.projekt.dateien.len() }),
        &Principal::System,
    )?;

    // 1. Sonde: genau der Compiler, mit dem das Rust-Paket gebaut wurde
    let sonde = Schrittwunsch {
        rolle: "sonde",
        programm: RUSTC,
        argv: vec!["-vV".into()],
        umgebung: None,
        vollstaendig: true,
        exit_1_erlaubt: false,
    };
    let text = k.schritt_mit(dienst, sonde)?.daten;
    let Some((version, commit, ziel)) = compiler_lesen(&String::from_utf8_lossy(&text)) else {
        return Err(k.scheitern(dienst, TaskState::Failed, "rustc nennt seine Version nicht"));
    };
    if let Some(l) = &g.liste {
        if (&version, &commit, &ziel) != (&l.rustc, &l.commit, &l.ziel) {
            let grund = format!(
                "rustc {version} ({commit}, {ziel}) passt nicht zum Rust-Paket ({} {}, {})",
                l.rustc, l.commit, l.ziel
            );
            return Err(k.scheitern(dienst, TaskState::Failed, &grund));
        }
    }

    // 2. Pakete in Reihenfolge, danach ihre Tests (nur übersetzt)
    let mut v = Verlauf::neu(&g.projekt);
    for (nr, r) in g.projekt.aufrufe.iter().enumerate() {
        if !v.bereit(nr) {
            continue;
        }
        let w = Schrittwunsch {
            rolle: r.art.text(),
            programm: RUSTC,
            argv: r.argv.clone(),
            umgebung: Some(&r.umgebung),
            vollstaendig: false,
            exit_1_erlaubt: true,
        };
        let aus = k.schritt_mit(dienst, w)?;
        let text = String::from_utf8_lossy(&aus.daten);
        if aus.exit_code == 0 {
            v.fertig[r.paket] |= r.art == Zielart::Bibliothek;
            v.gelesen.extend(gelesene_quellen(&text));
            continue;
        }
        match beurteilen(&text, &g.projekt) {
            Urteil::Fehler(d) => {
                v.fehler[r.paket] = true;
                v.meldungen.extend(d);
                v.erster_fehler.get_or_insert(k.schritte.len());
            }
            Urteil::NichtPruefbar(grund) => {
                let tests = matches!(r.art, Zielart::Tests | Zielart::EigenerTest);
                v.sperren(r.paket, tests, grund);
            }
            Urteil::Stoerung(grund) => {
                let grund = format!("rustc ({}): {grund}", r.quelle);
                return Err(k.scheitern(dienst, TaskState::Failed, &grund));
            }
        }
    }

    // 3. Regeln des Projekts, die `rustc` nicht kennt. Zu einem Paket mit Baufehlern fehlt die Liste der
    // gelesenen Dateien; dort zählt jede
    let regeln = Regeln::neu(&a.dateien, &g.projekt);
    let mit_baufehler = v.fehler.clone();
    let paket_von = |n: &str| {
        g.projekt
            .dateien
            .iter()
            .find(|d| d.name == n)
            .map(|d| d.paket)
    };
    let mut verstoesse = regeln.lock();
    verstoesse.extend(regeln.verbotene_aufrufe(&a.optionen, |n| {
        v.gelesen.contains(n) || paket_von(n).is_some_and(|i| mit_baufehler[i])
    }));
    for (i, d) in verstoesse {
        v.fehler[i] = true;
        v.meldungen.push(d);
        v.erster_fehler.get_or_insert(k.schritte.len());
    }

    // 4. Ergebnis
    let stand = v.stand(&version);
    let schritte: Vec<Value> = k
        .schritte
        .iter()
        .map(|s| {
            json!({ "schritt": s.schritt, "rolle": s.rolle, "programm": s.programm,
                    "job_id": s.job_id.as_str(), "exit_code": s.exit_code })
        })
        .collect();
    let mit_fehlern = v.fehler.iter().filter(|f| **f).count();
    let scheitert = if mit_fehlern > 0 {
        Some(format!(
            "{mit_fehlern} von {} Rust-Paketen mit Fehlern",
            stand.pakete.len()
        ))
    } else if stand.uebersetzt() == 0 {
        Some(format!(
            "no Rust package could be checked ({})",
            stand.ungeprueft().join("; ")
        ))
    } else {
        None
    };
    let mut beendet = json!({ "kette_id": kette_id.as_str(), "erfolg": scheitert.is_none(),
                              "schritte": schritte, "rust": stand });
    let auszug = fehlertext(&v.meldungen);
    let erster = v.erster_fehler;
    k.schliessen(dienst)?;
    let anzahl = k.schritte.len();
    let ziel = if scheitert.is_some() {
        TaskState::Failed
    } else {
        TaskState::Validating
    };
    if let Some(grund) = &scheitert {
        beendet["grund"] = json!(grund);
    }
    k.ab.tm.atomic(|t| {
        if let Some(nr) = erster {
            t.record(
                task_id,
                "sandbox.kette_ausgabe",
                json!({ "kette_id": kette_id.as_str(), "schritt": nr, "ausgabe_auszug": auszug }),
                &Principal::System,
            )?;
        }
        t.record(
            task_id,
            "sandbox.kette_beendet",
            beendet,
            &Principal::System,
        )?;
        t.transition(
            task_id,
            ziel,
            uebergang(match &scheitert {
                None => format!("Rust-Kette {kette_id}: {anzahl} Schritte erfolgreich"),
                Some(g) => format!("Rust-Kette {kette_id}: {g}"),
            }),
            &Principal::System,
        )?;
        Ok(())
    })?;
    match scheitert {
        None => Ok(RustBericht { kette_id, stand }),
        Some(grund) => Err(HarnessFehler::Kette {
            grund,
            endzustand: TaskState::Failed,
        }),
    }
}

/// Ergebnis der Rust-Kette des Prüf-Task `kind`; `None`: Es war keine, oder sie endete vorher.
pub fn stand_lesen(tm: &TaskManager, kind: &str) -> Option<RustStand> {
    tm.store()
        .task_events(kind)
        .ok()?
        .into_iter()
        .rev()
        .find(|e| e.kind == "sandbox.kette_beendet")
        .and_then(|e| serde_json::from_str::<Value>(&e.payload).ok())
        .and_then(|mut p| serde_json::from_value(p["rust"].take()).ok())
}

#[cfg(test)]
#[path = "../tests/rust/modell.rs"]
pub(crate) mod modell;

#[cfg(test)]
#[path = "../tests/rust/faelle.rs"]
#[cfg_attr(windows, allow(dead_code))]
mod faelle;

#[cfg(test)]
#[path = "../tests/rust/kette.rs"]
mod tests;
