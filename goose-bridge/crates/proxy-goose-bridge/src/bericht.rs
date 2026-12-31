//! AP 4, Schritt 5 (Plan `ap4/AP4_SCHRITT5_PLAN.md`, ADR-036): lesbarer Bericht zu einem Auftrag.
//!
//! [`erstellen`] liest nur, und nur den Event Store: Was dort nicht steht, behauptet der Bericht
//! nicht. Das Ergebnis ist genau eines von vieren ([`Ergebnis`]). „Fertig und geprüft“ gibt es nur,
//! wenn der Kern den Auftrag mit Nachweis abgeschlossen hat **und** jede vom Modell geänderte Datei
//! in einem Rezept des Prüfplans übersetzt wurde; auch Änderungen aus verworfenen Plänen zählen.
//! Endete ein Schritt mit einem Schreibaufruf, der nur als Text dastand, ist der Auftrag ebenfalls
//! nicht geprüft: Was dieser Aufruf tun sollte, ist nicht geschehen (MA-07).
//!
//! Der Bericht nennt immer, was nicht geprüft ist, zum Beispiel Tests, die das Modell selbst
//! geschrieben hat. Texte des Modells (Ziel und Schritte des Arbeitsplans, Ausgaben gebauter
//! Programme) stehen gekennzeichnet und gesäubert da ([`saeubern`]): Sie können weder das Terminal
//! steuern noch wie eine Zeile des Berichts aussehen.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use proxy_sandbox::prueflauf::{self, Kettenlauf};
use proxy_sandbox::pruefplan::Abdeckung;
use proxy_sandbox::rustkette::stand_lesen;
use proxy_tasks::write_access::WRITE_ACCESS_REQUESTED;
use proxy_tasks::{
    ApprovalStatus, CheckStatus, Principal, Task, TaskManager, TaskState, CHECK_PLAN_EVIDENCE,
    CHECK_PLAN_SUBJECT_PREFIX, MAX_WRITE_ACCESS_REQUESTS, WORK_PLAN_PRESENTED,
    WORK_PLAN_SUBJECT_PREFIX, WRITE_ACCESS_SUBJECT_PREFIX,
};
use serde_json::Value;

use crate::projekt::{self, zeige, Bauart, ORDNER, REZEPT_KOMMANDO, REZEPT_PROGRAMM, REZEPT_TESTS};
use crate::shellkopie;

/// Höchstens so viele Zeilen aus der Ausgabe eines gescheiterten Laufs.
const MAX_AUSGABE_ZEILEN: usize = 8;
/// Höchstens so viele Zeichen je Zeile fremden Textes.
const MAX_ZEILE: usize = 200;
/// Höchstens so viele Orte außerhalb des Projekts nennt der Bericht einzeln.
const MAX_ORTE: usize = 20;
/// Höchstens so viele Programmstarts nennt der Bericht, die letzten.
const MAX_STARTS: usize = 10;
/// Vor jeder Zeile fremden Textes.
pub const FREMD: &str = "  | ";

/// Wie der Auftrag steht.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ergebnis {
    FertigUndGeprueft,
    /// ADR-049: Das freigegebene Prüfkommando ist in der Projekt-Shell bestanden. Baudateien und Tests kann
    /// das Modell selbst geändert haben; das ist weniger als „fertig und geprüft“.
    PruefkommandoBestanden,
    /// T-1b: Der Prüfplan enthält ein Rezept für Rust. Der Code ist übersetzt, Tests und Clippy liefen
    /// nicht; das ist nie „fertig“.
    NurUebersetzt,
    NichtGeprueft,
    Gescheitert,
    Unterbrochen,
}

impl Ergebnis {
    pub fn als_str(self) -> &'static str {
        match self {
            Ergebnis::FertigUndGeprueft => "fertig und geprüft",
            Ergebnis::PruefkommandoBestanden => "Prüfkommando bestanden, im Profil shell",
            Ergebnis::NurUebersetzt => "übersetzt, Tests nicht ausgeführt",
            Ergebnis::NichtGeprueft => "nicht geprüft",
            Ergebnis::Gescheitert => "gescheitert",
            Ergebnis::Unterbrochen => "unterbrochen",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bericht {
    pub task_id: String,
    pub titel: String,
    /// Projektordner, wenn der Auftrag zu einem Projekt gehört.
    pub ordner: Option<String>,
    pub von: String,
    pub beginn_ms: i64,
    pub ergebnis: Ergebnis,
    /// Warum dieses Ergebnis (ganze Sätze).
    pub warum: Vec<String>,
    /// Ausgabe des gescheiterten Laufs, Zeilen fremden Textes.
    pub ausgabe: Vec<String>,
    /// Vom Modell geänderte Dateien; `true`: Es gab sie vorher nicht.
    pub geaendert: Vec<(String, bool)>,
    /// Dateien, die das Modell angelegt und wieder gelöscht hat, mit dem Ort der Kopie im Ordner des
    /// Event Store (ADR-041).
    pub geloescht: Vec<String>,
    /// Wie das Modell das Programm in der Sandbox gestartet hat und womit es endete (ADR-041).
    pub starts: Vec<String>,
    /// Was der Auftrag außerhalb seines Projekts tat (Schritt 6b, ADR-038); `None`: Er durfte es nicht
    /// verlassen.
    pub aussen: Option<Vec<String>>,
    /// Was mit der Arbeitskopie eines Auftrags mit Projekt-Shell geschah (ADR-049); `None`: Es gab keine.
    pub shell: Option<Vec<String>>,
    pub geprueft: Vec<String>,
    pub nicht_geprueft: Vec<String>,
    /// Entscheidungen des Menschen, älteste zuerst.
    pub entscheidungen: Vec<(i64, String)>,
    pub aufwand: String,
    pub befehl: Option<String>,
    /// Ziel und Schritte des Arbeitsplans; `true`: Das Modell hat ihn geschrieben.
    pub arbeitsplan: Option<(bool, Vec<String>)>,
}

fn fehler(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Zeichen, die die Anzeige steuern oder täuschen, werden zu `?`, Umbrüche und Tabulatoren zu
/// Leerzeichen.
fn sichtbar(c: char) -> char {
    match c {
        '\n' | '\t' => ' ',
        c if proxy_plan::verbotenes_zeichen(c) => '?',
        c => c,
    }
}

/// Fremder Text für eine Zeile: Steuerzeichen ersetzt, nach [`MAX_ZEILE`] Zeichen gekürzt.
pub fn saeubern(t: &str) -> String {
    let mut zeichen = t.trim_end().chars();
    let mut aus: String = zeichen.by_ref().take(MAX_ZEILE).map(sichtbar).collect();
    if zeichen.next().is_some() {
        aus.push_str(" …");
    }
    aus
}

/// Fremder Text vollständig: Steuerzeichen ersetzt, lange Zeilen umgebrochen, nie gekürzt (was ein
/// Mensch freigibt, muss er ganz sehen).
pub fn fremde_zeilen(t: &str) -> Vec<String> {
    let mut aus = Vec::new();
    for z in t.lines() {
        let zeichen: Vec<char> = z.trim_end().chars().map(sichtbar).collect();
        if zeichen.is_empty() {
            aus.push(String::new());
        }
        aus.extend(zeichen.chunks(MAX_ZEILE).map(String::from_iter));
    }
    aus
}

/// Datum und Uhrzeit des Rechners zu einem Zeitpunkt (`26.12.2026`, `14:32`).
pub fn ortszeit(ms: i64) -> Result<(String, String), String> {
    // SQLite kennt die Zeitzone des Rechners; die Standardbibliothek nicht
    rusqlite::Connection::open_in_memory()
        .and_then(|c| {
            c.query_row(
                "SELECT strftime('%d.%m.%Y', ?1, 'unixepoch', 'localtime'),
                        strftime('%H:%M', ?1, 'unixepoch', 'localtime')",
                [ms.div_euclid(1000)],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
        })
        .map_err(fehler)
}

/// Uhrzeit, mit Datum, wenn es ein anderer Tag ist als `heute_ms`.
fn uhr(ms: i64, heute_ms: i64) -> Result<String, String> {
    let (tag, zeit) = ortszeit(ms)?;
    Ok(if tag == ortszeit(heute_ms)?.0 {
        format!("{zeit} Uhr")
    } else {
        format!("{tag}, {zeit} Uhr")
    })
}

fn mehrzahl(n: u64, eins: &str, viele: &str) -> String {
    if n == 1 {
        format!("1 {eins}")
    } else {
        format!("{n} {viele}")
    }
}

fn minuten_text(n: u64) -> String {
    if n == 0 {
        "weniger als 1 Minute".to_owned()
    } else {
        mehrzahl(n, "Minute", "Minuten")
    }
}

/// Letztes Ereignis `kind` von `task` mit Payload.
fn letztes(
    tm: &TaskManager,
    task: &str,
    kind: &str,
    passt: impl Fn(&Value) -> bool,
) -> Result<Option<(i64, Value)>, String> {
    for e in tm.store().task_events(task).map_err(fehler)?.iter().rev() {
        if e.kind == kind {
            let p = e.payload_value().map_err(fehler)?;
            if passt(&p) {
                return Ok(Some((e.ts_ms, p)));
            }
        }
    }
    Ok(None)
}

/// Ende eines Prüflaufs (letztes Ereignis seines Task).
fn ende(tm: &TaskManager, task: &str) -> Result<i64, String> {
    tm.store()
        .task_events(task)
        .map_err(fehler)?
        .last()
        .map(|e| e.ts_ms)
        .ok_or_else(|| format!("{task}: no events"))
}

/// Zahl der Testprogramme aus der Ausgabe von `alle.c` (letzte passende Zeile).
fn testprogramme(ausgabe: &str) -> Option<u64> {
    ausgabe.lines().rev().find_map(|z| {
        z.strip_prefix("test programs passed: ")?
            .trim()
            .parse()
            .ok()
    })
}

/// Ein Prüflauf in einem Satz.
fn lauf_satz(tm: &TaskManager, l: &Kettenlauf, heute_ms: i64) -> Result<String, String> {
    let zeit = uhr(ende(tm, &l.task.id)?, heute_ms)?;
    let bestanden = l.task.state == TaskState::Completed;
    let gescheitert = l.task.state == TaskState::Failed;
    let test = prueflauf::letzter_testlauf(tm, &l.task.id);
    if let Some(st) = stand_lesen(tm, &l.task.id) {
        let was = format!("{} von {} Rust-Paketen", st.uebersetzt(), st.pakete.len());
        return Ok(if bestanden {
            format!(
                "{was} übersetzt mit rustc {}, ohne Fehler; Tests und Clippy nicht ausgeführt ({zeit})",
                saeubern(&st.rustc_version)
            )
        } else {
            format!("Rezept {}: Übersetzen gescheitert ({zeit})", l.rezept)
        });
    }
    Ok(match (l.rezept.as_str(), bestanden) {
        (REZEPT_KOMMANDO, true) => {
            format!("Prüfkommando bestanden, im Profil shell, in einer frischen Kopie ({zeit})")
        }
        (REZEPT_KOMMANDO, false) if gescheitert => {
            format!("Prüfkommando gescheitert ({zeit})")
        }
        (REZEPT_PROGRAMM, true) => {
            format!("Programm gebaut, ohne Fehler und Warnungen des Compilers ({zeit})")
        }
        (REZEPT_TESTS, true) => {
            let n = test.and_then(|t| testprogramme(&t.ausgabe));
            match n {
                Some(1) => format!("Ein Testprogramm gebaut und ausgeführt, bestanden ({zeit})"),
                Some(n) => {
                    format!("{n} Testprogramme gebaut und ausgeführt, alle bestanden ({zeit})")
                }
                None => format!("Testprogramme gebaut und ausgeführt, alle bestanden ({zeit})"),
            }
        }
        (r, true) => format!("Rezept {r} bestanden ({zeit})"),
        (r, false) if gescheitert && test.is_some() => {
            format!("Rezept {r}: gebaut, aber ein Test ist gescheitert ({zeit})")
        }
        (r, false) if gescheitert => format!("Rezept {r}: Bau gescheitert ({zeit})"),
        (r, false) => format!("Rezept {r}: Lauf nicht beendet ({zeit})"),
    })
}

/// Ausgabe eines gescheiterten Laufs: die Meldungen des Tests, sonst die Fehler des Compilers.
fn fehlerausgabe(tm: &TaskManager, l: &Kettenlauf) -> Vec<String> {
    let test = prueflauf::letzter_testlauf(tm, &l.task.id);
    let zeilen: Vec<String> = match &test {
        Some(t) => fremde_zeilen(&t.ausgabe),
        None => {
            let alle = fremde_zeilen(&prueflauf::letzte_ausgabe(tm, &l.task.id));
            let fehler: Vec<String> = alle
                .iter()
                .filter(|z| z.contains("error") || z.contains("undefined reference"))
                .cloned()
                .collect();
            if fehler.is_empty() {
                alle
            } else {
                fehler
            }
        }
    };
    let zeilen: Vec<String> = zeilen.into_iter().filter(|z| !z.is_empty()).collect();
    if test.is_some() {
        // bei einem Test steht das Ende der Ausgabe für den Fehler
        let ab = zeilen.len().saturating_sub(MAX_AUSGABE_ZEILEN);
        zeilen[ab..].to_vec()
    } else {
        zeilen.into_iter().take(MAX_AUSGABE_ZEILEN).collect()
    }
}

/// Womit das Modell einen Schritt zuletzt beendete, ohne dass es zählt (MA-07).
#[derive(Debug, Default)]
pub(crate) struct OffenesEnde {
    /// Ganze Sätze, in eigenen Worten.
    pub(crate) saetze: Vec<String>,
    /// Ein Aufruf, der etwas geschrieben hätte (oder dessen Werkzeug nicht lesbar ist), stand am
    /// Schluss nur als Text da.
    pub(crate) schreiben_fehlt: bool,
}

/// Was nach dem letzten Modellaufruf des Schritts `task` im Protokoll steht.
pub(crate) fn offenes_ende(tm: &TaskManager, task: &str) -> Result<OffenesEnde, String> {
    let mut aus = OffenesEnde::default();
    for e in tm.store().task_events(task).map_err(fehler)?.iter().rev() {
        match e.kind.as_str() {
            crate::modell::EREIGNIS_AUFRUF => break,
            crate::textaufruf::EREIGNIS_TEXTAUFRUF => {
                let p = e.payload_value().map_err(fehler)?;
                if p["zugende"] != true || p["bitte"] != 0 {
                    continue;
                }
                let namen: Vec<String> = p["werkzeuge"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(saeubern)
                    .collect();
                aus.schreiben_fehlt |= p["am_ende"] == true
                    && namen
                        .iter()
                        .any(|n| n == "?" || crate::abbildung::schreibt(n));
                aus.saetze.push(format!(
                    "Das Modell schrieb zuletzt einen Werkzeugaufruf nur als Text ({}). Er wurde \
                     nicht ausgeführt.",
                    namen.join(", ")
                ));
            }
            crate::bereiche::EREIGNIS_GRENZE => {
                let satz = format!(
                    "Das Modell wollte eine weitere Datei ändern, die Ihre Zustimmung braucht. In \
                     diesem Auftrag hat der Proxy aber schon {MAX_WRITE_ACCESS_REQUESTS}-mal gefragt. \
                     Deshalb hielt er den Schritt an."
                );
                if !aus.saetze.contains(&satz) {
                    aus.saetze.push(satz);
                }
            }
            crate::wiederholung::EREIGNIS_WIEDERHOLT => {
                let p = e.payload_value().map_err(fehler)?;
                if p["ende"] == true {
                    aus.saetze.push(format!(
                        "Das Modell machte denselben Aufruf ({}) {}-mal und bekam jedes Mal \
                         denselben Fehler. Deshalb hielt der Proxy den Schritt an.",
                        saeubern(p["werkzeug"].as_str().unwrap_or("?")),
                        p["zahl"].as_u64().unwrap_or_default()
                    ));
                }
            }
            _ => {}
        }
    }
    aus.saetze.reverse();
    Ok(aus)
}

/// `pfad` relativ zum Projektordner, mit `/`; sonst unverändert.
fn im_projekt(ordner: Option<&Path>, pfad: &str) -> String {
    ordner
        .and_then(|o| Path::new(pfad).strip_prefix(zeige(o)).ok())
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|| pfad.to_owned())
}

/// Was der Auftrag `wf` außerhalb seines Projekts las und wie oft er fragte. Gelesene Orte sind Dateien
/// oder Ordner, wie das Modell sie nannte; was darunter liegt, steht nicht einzeln da.
fn aussen(
    tm: &TaskManager,
    wf: &str,
    tasks: &[&str],
    ordner: &Path,
) -> Result<Vec<String>, String> {
    let mut gelesen: BTreeSet<PathBuf> = BTreeSet::new();
    for t in tasks {
        for e in tm.store().task_events(t).map_err(fehler)? {
            if e.kind != "policy.decision" {
                continue;
            }
            let p = e.payload_value().map_err(fehler)?;
            let a = &p["action"];
            if a["category"] != "read" || p["decision"]["effect"] != "allow" {
                continue;
            }
            if let Some(pfad) = a["path"].as_str().map(PathBuf::from) {
                if !pfad.starts_with(ordner) {
                    gelesen.insert(pfad);
                }
            }
        }
    }
    let orte: Vec<String> = gelesen
        .iter()
        .filter(|p| !p.ancestors().skip(1).any(|o| gelesen.contains(o)))
        .map(|p| saeubern(&zeige(p)))
        .collect();
    let mut aus = vec![match orte.len() {
        0 => "Gelesen: nichts.".to_owned(),
        n if n <= MAX_ORTE => format!("Gelesen: {}.", orte.join(", ")),
        n => format!(
            "Gelesen: {} und {} weitere Orte.",
            orte[..MAX_ORTE].join(", "),
            n - MAX_ORTE
        ),
    }];
    let anfragen = tm.write_access(wf).map_err(fehler)?;
    let offen = anfragen
        .iter()
        .filter(|r| r.status == ApprovalStatus::Pending)
        .count();
    let mut fragen = format!(
        "Rückfragen: {} von höchstens {MAX_WRITE_ACCESS_REQUESTS}",
        anfragen.len()
    );
    if offen > 0 {
        fragen.push_str(&format!(", davon {offen} ohne Antwort"));
    }
    aus.push(format!("{fragen}."));
    Ok(aus)
}

/// Was der Auftrag `wf` in seiner Arbeitskopie tat und was davon ins Projekt kam (ADR-049).
fn shell(tm: &TaskManager, wf: &str) -> Result<Option<Vec<String>>, String> {
    let Some(st) = shellkopie::stand(tm, wf)? else {
        return Ok(None);
    };
    let (mut kommandos, mut reste) = (0u64, Vec::new());
    for e in tm.store().events().map_err(fehler)? {
        match e.kind.as_str() {
            proxy_tasks::shell_access::SHELL_DRAWN => {
                kommandos +=
                    u64::from(e.payload_value().map_err(fehler)?["parent_id"].as_str() == Some(wf));
            }
            shellkopie::EREIGNIS_KOPIE | "sandbox.kopie_uebrig"
                if e.task_id.as_deref() == Some(wf) =>
            {
                let p = e.payload_value().map_err(fehler)?;
                reste.extend(
                    ["rest", "grund"]
                        .iter()
                        .filter_map(|n| p[*n].as_str())
                        .map(saeubern_befehl),
                );
            }
            _ => {}
        }
    }
    let mut aus = vec![format!(
        "{} des Modells in der Projekt-Shell. Keines davon zählt als Prüfung.",
        mehrzahl(kommandos, "Kommando", "Kommandos")
    )];
    let liste = |v: &Value| v["dateien"].as_array().cloned().unwrap_or_default();
    match (&st.beginn, &st.ende) {
        (Some(b), Some(_)) => {
            aus.push(format!(
                "Geprüft und ins Projekt übernommen: {}.",
                mehrzahl(liste(b).len() as u64, "Änderung", "Änderungen")
            ));
            for d in liste(b).iter().filter(|d| d["nachher"].is_null()) {
                let pfad = d["pfad"].as_str().unwrap_or("?");
                aus.push(match b["kopien"][pfad].as_str() {
                    Some(k) => format!(
                        "Im Projekt gelöscht: {} (Kopie: {}/{k})",
                        saeubern(pfad),
                        crate::artefakte::ORDNER
                    ),
                    None => format!("Im Projekt gelöscht: {} (ohne Kopie)", saeubern(pfad)),
                });
            }
            let nicht: Vec<String> = b["ausgelassen"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(n, _)| saeubern(n))
                .collect();
            if !nicht.is_empty() {
                aus.push(format!(
                    "Nicht ins Projekt übernommen (Programme, Bauergebnisse, Versionsverwaltung): {}.",
                    nicht.join(", ")
                ));
            }
        }
        (Some(b), None) => aus.push(format!(
            "Die Übernahme ins Projekt ist NICHT vollständig. Betroffen sein können: {}.",
            liste(b)
                .iter()
                .filter_map(|d| d["pfad"].as_str())
                .map(saeubern)
                .collect::<Vec<_>>()
                .join(", ")
        )),
        _ if st.entfernt => aus.push(
            "Die Arbeitskopie ist gelöscht. Im Projekt hat der Auftrag nichts geändert.".to_owned(),
        ),
        _ => aus.push(format!(
            "Die Änderungen stehen nur in der Arbeitskopie {}. Im Projekt ist noch nichts geändert.",
            saeubern(&zeige(&st.kopie.ordner))
        )),
    }
    if let Some(g) = shellkopie::letzter_konflikt(tm, wf)? {
        aus.push(format!(
            "Der letzte Versuch der Übernahme hielt an: {}.",
            saeubern(&g)
        ));
    }
    for r in reste {
        aus.push(format!(
            "Ein Ordner ließ sich nicht löschen, bitte selbst entfernen: {r}"
        ));
    }
    Ok(Some(aus))
}

/// Eine Anfrage zum Schreiben in Worten.
fn anfrage_name(pfad: &str, ordner: bool) -> String {
    format!(
        "Schreiben in {} {}",
        if ordner { "Ordner" } else { "Datei" },
        saeubern(pfad)
    )
}

/// Die Programmstarts des Modells ([`crate::start`]) in `tasks`: womit und wie sie endeten.
fn programmstarts(tm: &TaskManager, tasks: &[&str]) -> Result<Vec<String>, String> {
    let mut alle: Vec<(i64, String)> = Vec::new();
    for t in tasks {
        for e in tm.store().task_events(t).map_err(fehler)? {
            if e.kind != crate::start::EREIGNIS_START {
                continue;
            }
            let p = e.payload_value().map_err(fehler)?;
            let argumente: Vec<String> = p["argumente"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(|a| format!("„{}“", saeubern(a)))
                .collect();
            let womit = if argumente.is_empty() {
                "ohne Argumente".to_owned()
            } else {
                format!("mit {}", argumente.join(" "))
            };
            let eingabe = match p["eingabe_bytes"].as_u64() {
                None | Some(0) => String::new(),
                Some(n) => format!(", Eingabe {}", mehrzahl(n, "Byte", "Bytes")),
            };
            let exit_code = p["exit_code"].as_u64().and_then(|c| u32::try_from(c).ok());
            let ende = match (p["ende"].as_str(), exit_code) {
                (Some("normal"), Some(c)) if proxy_sandbox::diagnose::abgestuerzt(c) => {
                    format!("abgestürzt ({c:#010X})")
                }
                (Some("normal"), Some(c)) => format!("Exit-Code {}", c.cast_signed()),
                (Some("wandzeit" | "cpuzeit"), _) => "nach der Zeitgrenze angehalten".to_owned(),
                (Some(_), _) => "angehalten".to_owned(),
                (None, _) => "nicht gestartet, der Bau scheiterte".to_owned(),
            };
            alle.push((e.seq, format!("{womit}{eingabe}: {ende}")));
        }
    }
    alle.sort_unstable();
    let mehr = alle.len().saturating_sub(MAX_STARTS);
    let mut aus: Vec<String> = alle.drain(mehr..).map(|(_, z)| z).collect();
    if mehr > 0 {
        aus.insert(
            0,
            format!("{} davor", mehrzahl(mehr as u64, "Start", "Starts")),
        );
    }
    Ok(aus)
}

/// Der Schritt, an dem die Aufgabe ohne Nachweis stehen blieb: sein Task, und ob ein Lauf
/// gescheitert ist.
fn blockade(tm: &TaskManager, schritte: &[Task]) -> Result<Option<(Task, bool, String)>, String> {
    let mut letzte: Option<(i64, Task, bool, String)> = None;
    for t in schritte
        .iter()
        .filter(|t| matches!(t.state, TaskState::NotVerified | TaskState::Failed))
    {
        let Some((ts, p)) = letztes(tm, &t.id, "task.transition", |p| {
            p["to"].as_str() == Some(t.state.as_str())
        })?
        else {
            continue;
        };
        let gescheitert = t.state == TaskState::Failed
            || p["input"]["evidence"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|b| b["status"] == serde_json::json!(CheckStatus::Failed));
        if letzte.as_ref().is_none_or(|(l, ..)| ts >= *l) {
            let grund = p["input"]["reason"].as_str().unwrap_or_default();
            letzte = Some((ts, t.clone(), gescheitert, saeubern(grund)));
        }
    }
    Ok(letzte.map(|(_, t, g, grund)| (t, g, grund)))
}

/// Entscheidungen von Menschen über Pläne dieser Aufgabe.
fn entscheidungen(tm: &TaskManager, wf: &str) -> Result<Vec<(i64, String)>, String> {
    let mut gegenstand: BTreeMap<i64, String> = BTreeMap::new();
    let mut versionen: BTreeMap<String, u64> = BTreeMap::new();
    let mut zugriffe: BTreeMap<String, String> = BTreeMap::new();
    let mut aus = Vec::new();
    for e in tm.store().task_events(wf).map_err(fehler)? {
        let kind = e.kind.as_str();
        if !(kind.starts_with("approval.")
            || kind == WORK_PLAN_PRESENTED
            || kind == WRITE_ACCESS_REQUESTED)
        {
            continue;
        }
        let p = e.payload_value().map_err(fehler)?;
        if kind == WRITE_ACCESS_REQUESTED {
            if let (Some(sha), Some(pfad)) = (p["sha256"].as_str(), p["path"].as_str()) {
                zugriffe.insert(sha.to_owned(), anfrage_name(pfad, p["folder"] == true));
            }
            continue;
        }
        if kind == WORK_PLAN_PRESENTED {
            if let Some(sha) = p["sha256"].as_str() {
                versionen.insert(sha.to_owned(), p["plan"]["version"].as_u64().unwrap_or(1));
            }
            continue;
        }
        let Some(id) = p["approval_id"].as_i64() else {
            continue;
        };
        let was = match kind {
            "approval.requested" => {
                let s = p["subject"].as_str().unwrap_or_default();
                let name = if let Some(sha) = s.strip_prefix(WORK_PLAN_SUBJECT_PREFIX) {
                    format!(
                        "Arbeitsplan, Version {}",
                        versionen.get(sha).copied().unwrap_or(1)
                    )
                } else if s.starts_with(CHECK_PLAN_SUBJECT_PREFIX) {
                    "Prüfplan".to_owned()
                } else if s.starts_with(proxy_tasks::shell_access::SHELL_SUBJECT_PREFIX) {
                    "Projekt-Shell".to_owned()
                } else if s.starts_with(proxy_tasks::shell_access::TAKEOVER_SUBJECT_PREFIX) {
                    "Übernahme mit Baudateien, Skripten oder Löschungen".to_owned()
                } else if let Some(z) = s
                    .strip_prefix(WRITE_ACCESS_SUBJECT_PREFIX)
                    .and_then(|sha| zugriffe.get(sha))
                {
                    z.clone()
                } else {
                    saeubern(s)
                };
                gegenstand.insert(id, name);
                continue;
            }
            "approval.decided" if p["granted"] == true => "zugestimmt",
            "approval.decided" => "abgelehnt",
            "approval.cancelled" => "zurückgezogen",
            _ => continue,
        };
        // Rücknahmen des Systems (etwa nach einer Planänderung) sind keine Entscheidung
        let Ok(Principal::User(wer)) = serde_json::from_value::<Principal>(p["by"].clone()) else {
            continue;
        };
        let name = gegenstand.get(&id).map_or("Freigabe", String::as_str);
        aus.push((e.ts_ms, format!("{name}: {was} von {}", saeubern(&wer))));
    }
    Ok(aus)
}

/// Ist `datei` ein Text für Menschen? Nach der Endung; Baudateien mit `.txt` sind keine.
fn ist_text(datei: &str) -> bool {
    let name = datei.rsplit('/').next().unwrap_or(datei).to_lowercase();
    let baudatei = name == "cmakelists.txt" || name.starts_with("requirements");
    !baudatei
        && name.rsplit_once('.').is_some_and(|(stamm, endung)| {
            !stamm.is_empty() && ["md", "markdown", "txt", "rst", "adoc"].contains(&endung)
        })
}

/// Bericht zur Aufgabe `wf` (ohne Eltern-Task), nur lesen.
pub fn erstellen(tm: &TaskManager, wf: &str) -> Result<Bericht, String> {
    let task = tm.get(wf).map_err(fehler)?;
    if task.parent_id.is_some() {
        return Err(format!(
            "{wf} ist ein Teil eines anderen Auftrags; einen Bericht gibt es nur für den ganzen \
             Auftrag."
        ));
    }
    let k = crate::kennzahlen::kennzahlen(tm, wf)?;
    let beginn_ms = k["erstes_ereignis_ms"].as_i64().unwrap_or_default();
    let ende_ms = k["letztes_ereignis_ms"].as_i64().unwrap_or(beginn_ms);
    let lage = projekt::ausgangslage(tm, wf)?;
    let auftrag = crate::arbeitsplan::auftrag(tm, wf)?;
    let wp = tm.work_plan(wf).map_err(fehler)?;
    let schritt_tasks = crate::arbeitsplan::schritt_tasks(tm, wf)?;
    let schritte: Vec<Task> = schritt_tasks.values().cloned().collect();
    let (erledigt, gesamt) = wp.as_ref().map_or((0, 0), |w| {
        let fertig = w
            .plan
            .schritte
            .iter()
            .filter(|s| {
                schritt_tasks
                    .get(&s.id)
                    .is_some_and(|t| t.state.is_successful())
            })
            .count();
        (fertig, w.plan.schritte.len())
    });

    // Geändert: über alle Schritte, auch die verworfener Pläne (die Dateien liegen noch da)
    let alle_tasks: Vec<&str> = std::iter::once(wf)
        .chain(schritte.iter().map(|t| t.id.as_str()))
        .collect();
    let herkunft = crate::aenderungen::geaenderte_mit_herkunft(tm, &alle_tasks)?;
    // Beim Anlegen festgehalten sind nur Dateien in app, src und tests; sonst sagt es der Aufruf
    let vorher = lage.as_ref().and_then(|l| l.dateien.as_ref());
    let bekannt = |d: &str| {
        d.split_once('/')
            .is_some_and(|(oben, _)| ORDNER.contains(&oben))
    };
    let neu = |d: &str, laut_aufruf: Option<bool>| match vorher.filter(|_| bekannt(d)) {
        Some(v) => !v.contains(d),
        None => laut_aufruf == Some(true),
    };
    // ADR-049: Nach der Übernahme zählt, was wirklich ins Projekt kam
    let uebernommen = shellkopie::uebernommen(tm, wf)?;
    let herkunft = match &uebernommen {
        None => herkunft,
        Some(b) => b["dateien"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|d| !d["nachher"].is_null())
            .filter_map(|d| Some((d["pfad"].as_str()?.to_owned(), Some(d["vorher"].is_null()))))
            .collect(),
    };
    let geaendert: Vec<(String, bool)> = herkunft
        .iter()
        .map(|(d, n)| match uebernommen {
            Some(_) => (saeubern(d), *n == Some(true)),
            None => (saeubern(d), neu(d, *n)),
        })
        .collect();
    let dateien: BTreeSet<String> = herkunft.into_keys().collect();
    let geloescht: Vec<String> = crate::aenderungen::wieder_geloeschte(tm, &alle_tasks)?
        .iter()
        .map(|(d, kopie)| {
            format!(
                "{} (Kopie: {}/{kopie})",
                saeubern(d),
                crate::artefakte::ORDNER
            )
        })
        .collect();

    let starts = programmstarts(tm, &alle_tasks)?;

    // Was kein Rezept des letzten Prüfplans übersetzt
    let plan = match tm.check_plan(wf).map_err(fehler)? {
        Some(_) => Some(prueflauf::vorgelegter_plan(tm, wf)?.0),
        None => None,
    };
    // T-1b: Ein Rezept für Rust übersetzt nur; dann heißt nichts in diesem Bericht „fertig“
    let rust = plan.as_ref().is_some_and(crate::uebersetzt::im_plan);
    let kommando = plan.as_ref().is_some_and(crate::shell::im_plan);
    let (abgeschlossen, belegt) = if kommando {
        ("fertig", "Das Prüfkommando ist bestanden")
    } else if rust {
        (
            "abgeschlossen",
            "Der Code ist übersetzt (Tests nicht ausgeführt)",
        )
    } else {
        ("fertig", "Bau und Tests sind bestanden")
    };
    let (ungedeckt, gedeckt): (Vec<&String>, Vec<&String>) = dateien.iter().partition(|d| {
        plan.as_ref()
            .is_none_or(|p| crate::pruefung::abdeckung(p, d) != Abdeckung::Uebersetzt)
    });
    // ADR-043: Ein Text lässt sich nicht übersetzen. Er hält das Ergebnis nicht auf, wenn der Prüflauf
    // daneben etwas belegt, was das Modell geändert hat
    let (texte, ungedeckt): (Vec<&String>, Vec<&String>) = ungedeckt
        .into_iter()
        .partition(|d| plan.is_some() && !gedeckt.is_empty() && ist_text(d));
    let namen = |l: &[&String]| l.iter().map(|d| saeubern(d)).collect::<Vec<_>>().join(", ");

    // Womit die Schritte des geltenden Plans endeten
    let mut offene_enden = Vec::new();
    for s in wp.iter().flat_map(|w| &w.plan.schritte) {
        if let Some(t) = schritt_tasks.get(&s.id) {
            offene_enden.push(offenes_ende(tm, &t.id)?);
        }
    }
    let schreiben_fehlt = offene_enden.iter().any(|o| o.schreiben_fehlt);

    // Prüfläufe: beim Abschluss die Nachweise, sonst je Rezept der letzte ganze Lauf
    let laeufe: Vec<Kettenlauf> = prueflauf::kettenlaeufe(tm, wf)?
        .into_iter()
        .filter(|l| !l.einzeln())
        .collect();
    let fertig = task.state.is_successful();
    let gezeigt: Vec<&Kettenlauf> = if fertig {
        let belege = crate::ablauf::abschluss(tm, wf)?
            .map(|a| a.belege)
            .unwrap_or_default();
        belege
            .iter()
            .filter(|b| b.check == CHECK_PLAN_EVIDENCE && b.status == CheckStatus::Passed)
            .filter_map(|b| {
                let id = b.reference.split_once(':').map_or("", |(id, _)| id);
                laeufe.iter().find(|l| l.task.id == id)
            })
            .collect()
    } else {
        let mut namen = BTreeSet::new();
        let mut letzte: Vec<&Kettenlauf> = laeufe
            .iter()
            .rev()
            .filter(|l| namen.insert(l.rezept.as_str()))
            .collect();
        letzte.reverse();
        letzte
    };
    let mut geprueft = Vec::new();
    for l in &gezeigt {
        geprueft.push(lauf_satz(tm, l, beginn_ms)?);
    }

    // T-1b: Was die Rust-Läufe nicht geprüft haben
    let mut rust_luecken = Vec::new();
    let mut nicht_uebersetzt = false;
    for l in gezeigt
        .iter()
        .filter(|l| l.task.state == TaskState::Completed)
    {
        let Some(st) = stand_lesen(tm, &l.task.id) else {
            continue;
        };
        let pakete = st.ungeprueft();
        if !pakete.is_empty() {
            rust_luecken.push(format!(
                "Diese Rust-Pakete konnte der Prüflauf nicht prüfen: {}.",
                saeubern_befehl(&pakete.join("; "))
            ));
        }
        let offen = crate::uebersetzt::ungedeckt(&st, &dateien);
        let offen: Vec<&String> = offen.into_iter().filter(|d| gedeckt.contains(d)).collect();
        if !offen.is_empty() {
            nicht_uebersetzt = true;
            rust_luecken.push(format!(
                "Diese geänderten Dateien hat der Prüflauf nicht übersetzt: {}.",
                namen(&offen)
            ));
        }
    }

    // Ergebnis
    let blockade = blockade(tm, &schritte)?;
    let mut warum = Vec::new();
    let mut ausgabe = Vec::new();
    let ergebnis = match task.state {
        s if s.is_successful() && ungedeckt.is_empty() && !nicht_uebersetzt && !schreiben_fehlt => {
            if rust {
                warum.push(
                    "Der Rust-Code lässt sich übersetzen. Ob die Tests bestehen, ist nicht geprüft: Sie \
                     liefen nicht, und Clippy auch nicht."
                        .to_owned(),
                );
                Ergebnis::NurUebersetzt
            } else if kommando {
                warum.push(
                    "Das Prüfkommando, dem Sie zugestimmt haben, endete mit Exit-Code 0. Was es prüft, legen \
                     Baudateien und Tests fest, und die kann das Modell geändert haben."
                        .to_owned(),
                );
                Ergebnis::PruefkommandoBestanden
            } else {
                Ergebnis::FertigUndGeprueft
            }
        }
        s if s.is_successful() => {
            if !ungedeckt.is_empty() || nicht_uebersetzt {
                warum.push(if rust {
                    format!("{belegt}, aber nicht alle geänderten Dateien sind dabei.")
                } else {
                    format!("{belegt}, aber sie decken nicht alle geänderten Dateien ab.")
                });
            }
            if schreiben_fehlt {
                warum.push(format!(
                    "{belegt}, aber ein Schritt endete mit einem Schreibaufruf, der nicht ausgeführt \
                     wurde."
                ));
            }
            Ergebnis::NichtGeprueft
        }
        TaskState::NeedsReview => {
            warum.push(
                "Das Modell hat mehrmals einen ungültigen Arbeitsplan eingereicht. Es gibt noch \
                 keinen Arbeitsplan, dem Sie zugestimmt haben."
                    .to_owned(),
            );
            Ergebnis::Unterbrochen
        }
        TaskState::Blocked | TaskState::NotVerified | TaskState::Failed => {
            let (gescheitert, grund) = match &blockade {
                Some((_, g, grund)) => (*g, grund.clone()),
                None => (task.state == TaskState::Failed, String::new()),
            };
            // Ein Schritt kann ohne Nachweis enden, weil das Modell nach einem gescheiterten Lauf
            // nichts mehr tut: Auch das ist gescheitert, nicht bloß ungeprüft
            let gescheitert =
                gescheitert || gezeigt.iter().any(|l| l.task.state == TaskState::Failed);
            if gescheitert {
                warum.push(format!(
                    "{} zuletzt gescheitert, und das Modell hat es nicht behoben.",
                    if rust || kommando {
                        "Der letzte Prüflauf ist"
                    } else {
                        "Bau oder Tests sind"
                    }
                ));
                if let Some(l) = laeufe
                    .iter()
                    .rev()
                    .find(|l| l.task.state == TaskState::Failed)
                {
                    ausgabe = fehlerausgabe(tm, l);
                }
            } else if let Some(g) = shellkopie::letzter_konflikt(tm, wf)?
                .filter(|_| blockade.is_none() && task.state == TaskState::Blocked)
            {
                warum.push(format!(
                    "Aus der Arbeitskopie kam nichts ins Projekt. Eintrag im Protokoll: {}",
                    saeubern(&g)
                ));
            } else {
                warum.push("Ein Schritt endete ohne bestandenen Prüflauf.".to_owned());
            }
            if !grund.is_empty() {
                warum.push(format!("Eintrag im Protokoll: {grund}"));
            }
            if gescheitert {
                Ergebnis::Gescheitert
            } else {
                Ergebnis::NichtGeprueft
            }
        }
        TaskState::Cancelled => {
            let grund = letztes(tm, wf, "task.transition", |p| p["to"] == "CANCELLED")?
                .and_then(|(_, p)| p["input"]["reason"].as_str().map(saeubern))
                .unwrap_or_default();
            warum.push(format!("Der Auftrag wurde abgebrochen. Grund: {grund}"));
            Ergebnis::Unterbrochen
        }
        s => {
            warum.push(match s {
                TaskState::AwaitingApproval => {
                    "Der Auftrag wartet auf Ihre Entscheidung.".to_owned()
                }
                TaskState::Ready | TaskState::Running | TaskState::Validating => {
                    format!("Von {gesamt} Schritten sind {erledigt} {abgeschlossen}.")
                }
                TaskState::RecoveryRequired => {
                    "Ein Prüflauf in der Sandbox wurde nicht beendet.".to_owned()
                }
                _ => "Es gibt noch keinen Arbeitsplan, dem Sie zugestimmt haben.".to_owned(),
            });
            for r in tm.write_access(wf).map_err(fehler)? {
                if r.status == ApprovalStatus::Pending {
                    warum.push(format!(
                        "Der Auftrag wartet auf Ihre Antwort: {}.",
                        anfrage_name(&r.access.path, r.access.folder)
                    ));
                }
            }
            Ergebnis::Unterbrochen
        }
    };

    // Nicht geprüft
    let mut nicht_geprueft = Vec::new();
    if !ungedeckt.is_empty() {
        nicht_geprueft.push(if plan.is_some() {
            format!(
                "Kein Rezept des Prüfplans übersetzt diese geänderten Dateien: {}.",
                namen(&ungedeckt)
            )
        } else {
            format!(
                "Es gibt keinen Prüfplan. Nicht gebaut und nicht getestet: {}.",
                namen(&ungedeckt)
            )
        });
    }
    nicht_geprueft.append(&mut rust_luecken);
    if !texte.is_empty() {
        nicht_geprueft.push(format!(
            "Diese Textdateien prüft kein Prüflauf, bitte ansehen: {}.",
            namen(&texte)
        ));
    }
    if !fertig && !dateien.is_empty() {
        let namen: Vec<String> = dateien.iter().map(|d| saeubern(d)).collect();
        nicht_geprueft.push(format!(
            "Der jetzige Stand der Dateien {}: {}",
            namen.join(", "),
            if laeufe.is_empty() {
                "Es gab noch keinen Prüflauf."
            } else {
                "Nach dem letzten Prüflauf kann das Modell weiter geändert haben."
            }
        ));
    }
    let ordner = lage.as_ref().map(|l| l.projekt.ordner.as_path());
    let mut vielleicht = BTreeSet::new();
    for t in &alle_tasks {
        for p in crate::aenderungen::ungewiss(tm, t)? {
            vielleicht.insert(saeubern(&im_projekt(ordner, &p)));
        }
    }
    if !vielleicht.is_empty() {
        let namen: Vec<String> = vielleicht.into_iter().collect();
        nicht_geprueft.push(format!(
            "Ein Schritt brach mitten in der Arbeit ab. Vielleicht noch geändert, ohne dass es im \
             Protokoll steht: {}.",
            namen.join(", ")
        ));
    }
    // Solange der Auftrag läuft, erklärt es den Halt; danach sagt es, was fehlt
    let ziel = if fertig {
        &mut nicht_geprueft
    } else {
        &mut warum
    };
    let mut gesehen = BTreeSet::new();
    for s in offene_enden.iter().flat_map(|o| &o.saetze) {
        if gesehen.insert(s) {
            ziel.push(s.clone());
        }
    }
    let test_vom_modell: Vec<String> = dateien
        .iter()
        .filter(|d| {
            d.starts_with("tests/")
                || (rust && d.contains("/tests/"))
                || (kommando && crate::shell::prueft_mit(d))
        })
        .map(|d| saeubern(d))
        .collect();
    if !test_vom_modell.is_empty() {
        nicht_geprueft.push(format!(
            "Diese {} hat das Modell selbst geschrieben oder geändert, bitte ansehen: {}.",
            if kommando {
                "Tests und Baudateien"
            } else {
                "Testdateien"
            },
            test_vom_modell.join(", ")
        ));
    } else if !dateien.is_empty() {
        nicht_geprueft.push(
            "Das Modell hat keinen Test ergänzt. Die vorhandenen Tests kennen neue Funktionen \
             nicht."
                .to_owned(),
        );
    }
    nicht_geprueft.push(
        if rust {
            "Ob der Auftrag inhaltlich erfüllt ist: Der Prüflauf hat nur übersetzt. Bitte die Tests selbst \
             ausführen."
        } else {
            "Ob der Auftrag inhaltlich erfüllt ist: Der Prüflauf sagt nur, was ein Test abfragt."
        }
        .to_owned(),
    );
    for t in &schritte {
        for e in tm.store().task_events(&t.id).map_err(fehler)? {
            if e.kind != crate::ablauf::EREIGNIS_ABWEICHUNG {
                continue;
            }
            let p = e.payload_value().map_err(fehler)?;
            let namen: Vec<String> = p["dateien"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(saeubern)
                .collect();
            nicht_geprueft.push(format!(
                "Schritt {} hat auch Dateien geändert, die im Arbeitsplan nicht bei ihm stehen: {}.",
                saeubern(p["schritt"].as_str().unwrap_or("?")),
                namen.join(", ")
            ));
        }
    }

    let aufrufe = k["modellaufrufe"]["gesamt"].as_u64().unwrap_or_default();
    let modell_min = k["modellaufrufe"]["modellzeit_ms"]
        .as_u64()
        .unwrap_or_default()
        / 60_000;
    let ziehungen = k["prueflaeufe"]["gezogen"].as_u64().unwrap_or_default();
    // ADR-043: Programmstarts mit eigener Zählung
    let eigene_starts = match k["prueflaeufe"]["starts"].as_u64().unwrap_or_default() {
        0 => String::new(),
        n => format!(", {}", mehrzahl(n, "Programmstart", "Programmstarts")),
    };
    let minuten = u64::try_from((ende_ms - beginn_ms) / 60_000).unwrap_or_default();
    let aufwand = format!(
        "{erledigt} von {} {abgeschlossen}, {}, {}{eigene_starts}, {} vom Auftrag bis zum letzten Eintrag, davon {} \
         Rechenzeit des Modells",
        mehrzahl(gesamt as u64, "Schritt", "Schritten"),
        mehrzahl(aufrufe, "Modellaufruf", "Modellaufrufe"),
        mehrzahl(ziehungen, "Prüflauf", "Prüfläufe"),
        minuten_text(minuten),
        minuten_text(modell_min),
    );

    let arbeitsplan = match &wp {
        None => None,
        Some(w) => {
            let vom_menschen = letztes(tm, wf, crate::planung::EREIGNIS_EINREICHUNG, |p| {
                p["sha256"].as_str() == Some(w.sha256.as_str())
            })?
            .is_some_and(|(_, p)| p["quelle"] == "mensch");
            let mut z = vec![format!("Ziel: {}", saeubern(&w.plan.ziel))];
            for (i, s) in w.plan.schritte.iter().enumerate() {
                let stand = match schritt_tasks.get(&s.id).map(|t| t.state) {
                    Some(s) if s.is_successful() => abgeschlossen,
                    Some(TaskState::NotVerified | TaskState::Failed) => "ohne Nachweis beendet",
                    Some(TaskState::Cancelled) => "abgebrochen",
                    Some(_) => "begonnen",
                    None => "offen",
                };
                z.push(format!("{}. {} ({stand})", i + 1, saeubern(&s.titel)));
            }
            Some((!vom_menschen, z))
        }
    };

    let befehl = lage.as_ref().and_then(|l| {
        if kommando {
            return Bauart::von(&l.projekt.ordner).selbst().map(str::to_owned);
        }
        let mut alle = l.dateien.clone()?;
        alle.extend(dateien.iter().cloned());
        projekt::gcc_befehl(&l.projekt.name, &alle)
    });

    let aussen = match &lage {
        Some(l) if l.projekt.laufwerk => Some(aussen(tm, wf, &alle_tasks, &l.projekt.ordner)?),
        _ => None,
    };

    Ok(Bericht {
        task_id: wf.to_owned(),
        titel: saeubern(&task.title),
        ordner: lage.map(|l| zeige(&l.projekt.ordner)),
        von: saeubern(&auftrag.map(|a| a.von).unwrap_or_default()),
        beginn_ms,
        ergebnis,
        warum,
        ausgabe,
        geaendert,
        geloescht,
        starts,
        aussen,
        shell: shell(tm, wf)?,
        geprueft,
        nicht_geprueft,
        entscheidungen: entscheidungen(tm, wf)?,
        aufwand,
        befehl: befehl.map(|b| saeubern_befehl(&b)),
        arbeitsplan,
    })
}

/// Der Befehl darf länger sein als eine Zeile fremden Textes, aber keine Steuerzeichen enthalten.
fn saeubern_befehl(b: &str) -> String {
    b.chars()
        .map(|c| {
            if proxy_plan::verbotenes_zeichen(c) {
                '?'
            } else {
                c
            }
        })
        .collect()
}

impl Bericht {
    /// Text für Fenster und Datei (Markdown, auch ohne Darstellung lesbar).
    pub fn text(&self) -> Result<String, String> {
        let (tag, zeit) = ortszeit(self.beginn_ms)?;
        let mut t = format!(
            "# Bericht: {}\n\nErgebnis: {}\n",
            self.titel,
            self.ergebnis.als_str()
        );
        for w in &self.warum {
            t.push_str(&format!("{w}\n"));
        }
        if !self.ausgabe.is_empty() {
            t.push_str("\nAusgabe von Compiler oder Test:\n");
            for z in &self.ausgabe {
                t.push_str(&format!("{FREMD}{z}\n"));
            }
        }
        let mut liste = |titel: &str, zeilen: Vec<String>, leer: &str| {
            t.push_str(&format!("\n## {titel}\n\n"));
            if zeilen.is_empty() {
                t.push_str(&format!("{leer}\n"));
            }
            for z in zeilen {
                t.push_str(&format!("- {z}\n"));
            }
        };
        liste(
            "Geändert",
            self.geaendert
                .iter()
                .map(|(d, neu)| format!("{d}{}", if *neu { " (neu)" } else { "" }))
                .collect(),
            "Das Modell hat keine Datei geändert.",
        );
        if !self.geloescht.is_empty() {
            liste(
                "Vom Modell angelegt und wieder gelöscht",
                self.geloescht.clone(),
                "",
            );
        }
        if let Some(a) = &self.aussen {
            liste("Außerhalb des Projekts", a.clone(), "");
        }
        if let Some(z) = &self.shell {
            liste("Arbeitskopie und Projekt-Shell", z.clone(), "");
        }
        liste("Geprüft", self.geprueft.clone(), "Es gab keinen Prüflauf.");
        if !self.starts.is_empty() {
            liste("Vom Modell gestartet", self.starts.clone(), "");
        }
        liste("Nicht geprüft", self.nicht_geprueft.clone(), "");
        let mut frei = Vec::new();
        for (ms, was) in &self.entscheidungen {
            frei.push(format!("{}: {was}", uhr(*ms, self.beginn_ms)?));
        }
        liste("Ihre Entscheidungen", frei, "Keine.");
        t.push_str(&format!("\n## Aufwand\n\n{}\n", self.aufwand));
        if let Some(b) = &self.befehl {
            t.push_str(&format!(
                "\n## Selbst bauen\n\nIm Projektordner{}:\n\n    {b}\n",
                self.ordner
                    .as_ref()
                    .map(|o| format!(" {o}"))
                    .unwrap_or_default()
            ));
        }
        if let Some((modell, zeilen)) = &self.arbeitsplan {
            t.push_str(if *modell {
                "\n## Arbeitsplan\n\nDiesen Text hat das Modell geschrieben, er ist nicht geprüft:\n\n"
            } else {
                "\n## Arbeitsplan\n\nDieser Plan kommt vom Proxy oder von Ihnen, nicht vom Modell:\n\n"
            });
            for z in zeilen {
                t.push_str(&format!("{FREMD}{z}\n"));
            }
        }
        t.push_str(&format!(
            "\nAuftrag {} vom {tag}, {zeit} Uhr, erteilt von {}. Grundlage ist allein das Protokoll \
             des Proxy.\n",
            self.task_id, self.von
        ));
        Ok(t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fremder_text_steuert_nichts() {
        assert_eq!(
            saeubern("a\u{1b}[2Jb\u{202e}c\r\n"),
            "a?[2Jb?c",
            "Escape-Folge und Schreibrichtung"
        );
        assert_eq!(saeubern("a\tb\nc"), "a b c");
        let lang = saeubern(&"ä".repeat(MAX_ZEILE + 5));
        assert_eq!(lang.chars().count(), MAX_ZEILE + 2);
        assert_eq!(fremde_zeilen("x\r\ny"), ["x", "y"]);
        // was ein Mensch freigibt, wird umgebrochen und nie gekürzt
        let lang = "ä".repeat(2 * MAX_ZEILE + 5) + "\u{1b}Z";
        let z = fremde_zeilen(&format!("{lang}\n\nx"));
        assert_eq!(z.len(), 5);
        assert_eq!(z[..3].concat(), lang.replace('\u{1b}', "?"));
    }

    #[test]
    fn ortszeit_ist_lesbar() {
        let (tag, zeit) = ortszeit(1_798_290_000_000).expect("zeit");
        assert_eq!((tag.len(), zeit.len()), (10, 5));
        assert!(tag.ends_with(".12.2026"), "{tag}");
        assert_eq!(uhr(0, 0).expect("uhr").len(), "00:00 Uhr".len());
        assert!(uhr(0, 1_798_290_000_000).expect("uhr").contains(".1970,"));
    }

    #[test]
    fn zahl_der_testprogramme() {
        assert_eq!(
            testprogramme("test programs passed: 9\nx\ntest programs passed: 3\n"),
            Some(3)
        );
        assert_eq!(testprogramme("alles gut\n"), None);
    }
}
