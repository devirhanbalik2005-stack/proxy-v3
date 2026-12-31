//! Prüflauf (AP 4.E-a, V-4; Spezifikation 4.E-1, ADR-019): ein Lauf eines Rezepts aus dem
//! freigegebenen Prüfplan eines Haupt-Task. Gemeinsamer Kern für das Werkzeug `build` der
//! Goose-Bridge und das Stop-Gate (V-5).
//!
//! Ablauf von [`ausfuehren`]:
//! 1. Rezept wählen, Bauauftrag aus den übergebenen Dateien bilden ([`Rezept::auftrag`]) und wie
//!    jede Kette prüfen ([`auftrag_pruefen`]); Broker und Garantietabelle wie im Plan (W-8). Bis
//!    hier wird **nichts** gezogen: ein ungültiger Auftrag kostet keinen Lauf.
//! 2. Prüf-Task als Kind des Haupt-Task anlegen (nur `Principal::System`), über `ANALYZING` und
//!    `PLANNING` nach `AWAITING_APPROVAL` und mit der Prüfplan-Freigabe ziehen (W-1 bis W-7 in
//!    `proxy-tasks`). Scheitert die Ziehung, wird der Prüf-Task mit Grund `CANCELLED`.
//! 3. GCC-Kette für den Prüf-Task ([`gcc_kette_ausfuehren`], dort W-8 und A-8 noch einmal).
//! 4. PASS: Prüf-Task `VALIDATING` -> `COMPLETED` mit den Nachweisen `build` (Kette), `dateistand`
//!    und `rezept`; der Haupt-Task kann damit abschließen (F-E4, Nachweis `pruefplan` mit
//!    [`PruefErgebnis::Bestanden::nachweis`]). FAIL: der Prüf-Task steht, wie die Kette ihn
//!    hinterlässt (`FAILED` oder `CANCELLED`), dazu der Auszug der Compiler-Ausgabe für
//!    [`crate::diagnose::bericht`].
//!
//! 5. AP 4.E-b, Rezept mit Testschritt (Plan Version 2): nach PASS der Kette legt der Harness das
//!    gelinkte Programm in der [`PrueflingAblage`] ab (`sandbox.pruefling_abgelegt` mit SHA-256),
//!    legt den Test-Task `<prüf-task>.test` an, zieht ihn über die Ziehung des Prüf-Task
//!    (`draw_test_run`, WT-1 bis WT-6), prüft den Hash der abgelegten Datei noch einmal (WT-5) und
//!    startet den Prüfling (WT-7). PASS nur bei Ende `NORMAL` und Exit 0 (F-B3): Test-Task und
//!    Prüf-Task `COMPLETED`, der Prüf-Task zusätzlich mit dem Nachweis `test`. Sonst beide `FAILED`,
//!    die Ausgabe des Tests steht in `sandbox.test_ausgabe` des Prüf-Task.
//!
//! 6. T-1b (ADR-047), Rezept für Rust (Plan Version 6): Statt der GCC-Kette läuft eine Rust-Kette
//!    ([`crate::rustkette`]), nur über [`ausfuehren_mit`]. PASS heißt dort „übersetzt“; Tests und
//!    Clippy laufen nicht.
//!
//! Das Einlesen der Dateien gehört nicht hierher (siehe [`crate::pruefplan`]): der Aufrufer prüft
//! Links und Grenzen beim Lesen und übergibt Namen relativ zum Arbeitsordner.

use std::sync::atomic::AtomicBool;
use std::time::Duration;

use proxy_tasks::{
    ApprovalStatus, CheckStatus, Evidence, Principal, Task, TaskManager, TaskState,
    TransitionInput, FILE_STATE_EVIDENCE, PROGRAM_STORED_EVENT, RECIPE_EVIDENCE, TEST_EVIDENCE,
};
use serde_json::{json, Value};

use crate::garantien::{pruefen, MINDESTGARANTIEN_SHELL};
use crate::gcc::{auftrag_pruefen, gcc_kette_ausfuehren, GccAuftrag, GccBericht};
use crate::harness::{pruefling_starten, BrokerInfo, HarnessFehler, Lauf, SandboxDienst};
use crate::projektkopie::{skript, Projektkopie};
use crate::protokoll::{Ende, Grenzen, JobId, Programmname, Sha256Hex, Warten};
use crate::pruefling::PrueflingAblage;
use crate::pruefplan::{
    dateistand, ziehung_pruefen_kommando, Kommandorezept, PlanZiel, Pruefplan, Rezept, Testschritt,
    PRUEFLING,
};
use crate::rustkette::{rust_kette_ausfuehren, RustAuftrag, RustBericht};
use crate::rustpaket::RustOrt;
use crate::shelllauf::{self, Kommando, ShellOrt};

/// Name des Nachweises für die gebaute Kette (Referenz: Kettenkennung).
pub const BUILD_NACHWEIS: &str = "build";
/// Frist je Schritt, wenn der Aufrufer nichts anderes angibt [Annahme: reicht für eine Quelle].
pub const STANDARD_SCHRITT: Duration = Duration::from_secs(300);
/// Gesamtfrist je Kette, wenn der Aufrufer nichts anderes angibt.
pub const STANDARD_KETTE: Duration = Duration::from_secs(20 * 60);
/// ADR-049: Ereignis am Prüf-Task vor dem Start eines Prüfkommandos.
pub const PRUEFKOMMANDO_BEGONNEN: &str = "sandbox.pruefkommando_begonnen";
/// Präfix der Prüf-Tasks: `<haupt>.pruef-<n>`.
pub const KIND_PRAEFIX: &str = ".pruef-";
/// AP 4.E-b: Endung des Test-Task eines Prüf-Task: `<prüf-task>.test`.
pub const TEST_ENDUNG: &str = ".test";
/// Länge des Auszugs der Testausgabe im Event Store (Bytes, das Ende der Ausgabe).
pub const TEST_AUSZUG: usize = 4096;
/// Frist des Harness über der Wandzeit des Testschritts.
pub const TEST_ZUSCHLAG: Duration = Duration::from_secs(30);

/// Der zuletzt vorgelegte Prüfplan eines Haupt-Task mit seiner erteilten Freigabe.
#[derive(Debug, Clone)]
pub struct Freigegeben {
    pub plan: Pruefplan,
    pub approval_id: i64,
    /// AP 4.K-d, V5: Schritt-Task, für den gezogen wird (höchstens `MAX_CHECK_RUNS` je Schritt);
    /// `None` ohne Arbeitsplan.
    pub schritt: Option<String>,
    /// ADR-043: Der nächste Lauf ist ein Programmstart mit eigener Zählung
    /// ([`Pruefplan::max_starts`]). Nur für einen Lauf mit einem Testprogramm.
    pub start: bool,
}

/// Fristen eines Prüflaufs.
#[derive(Debug, Clone, Copy)]
pub struct Fristen {
    pub schritt: Duration,
    pub kette: Duration,
}

impl Default for Fristen {
    fn default() -> Self {
        Fristen {
            schritt: STANDARD_SCHRITT,
            kette: STANDARD_KETTE,
        }
    }
}

/// Ziehung eines Prüflaufs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ziehung {
    /// Prüf-Task.
    pub kind: String,
    /// Nummer der Ziehung (1 = erste).
    pub k: u32,
    pub max_laeufe: u32,
    /// Läufe, die danach noch bleiben: aus der Freigabe und, bei einem Schritt eines Arbeitsplans,
    /// für den Schritt (AP 4.K-d, V5).
    pub rest: u32,
}

/// Ergebnis einer Kette eines Prüflaufs.
#[derive(Debug, Clone)]
pub enum PruefErgebnis {
    /// PASS: Prüf-Task `COMPLETED` mit Nachweis.
    Bestanden {
        kette_id: JobId,
        gcc_version: String,
        /// Referenz für den Nachweis `pruefplan` des Haupt-Task: `<prüf-task>:<dateistand>`.
        nachweis: String,
        /// AP 4.E-b: der bestandene Test-Task, wenn das Rezept einen Testschritt hat.
        test: Option<String>,
    },
    /// FAIL: die Kette oder (AP 4.E-b) der Testlauf ist gescheitert; der Prüf-Task steht in
    /// `endzustand`.
    Gescheitert {
        grund: String,
        endzustand: TaskState,
        /// Auszug der Ausgabe des gescheiterten Schritts oder des Tests (leer, wenn es keinen
        /// gibt).
        ausgabe: String,
        /// AP 4.E-b: gesetzt, wenn der Testlauf scheiterte (nicht die Kette).
        test: Option<TestFehlschlag>,
    },
}

/// AP 4.E-b: ein gescheiterter Testlauf.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestFehlschlag {
    pub test_task: String,
    /// `normal`, `wandzeit`, `cpuzeit`, `abbruch`, `fehler` oder `platte`.
    pub ende: String,
    pub exit_code: u32,
}

/// Ein durchgeführter Prüflauf.
#[derive(Debug, Clone)]
pub struct Prueflauf {
    pub ziehung: Ziehung,
    /// Name des Laufs ([`Rezept::laufname`]).
    pub rezept: String,
    /// MA-03: nur dieses Testprogramm lief (Name im Arbeitsordner); dann belegt der Lauf das Rezept
    /// nicht.
    pub testprogramm: Option<String>,
    pub dateistand: Sha256Hex,
    /// Anzahl der Dateien und Quellen des Auftrags.
    pub dateien: usize,
    pub quellen: usize,
    pub ergebnis: PruefErgebnis,
}

/// Kein Prüflauf (oder kein Ergebnis). `ziehung` ist gesetzt, wenn schon gezogen wurde, der Lauf
/// also das Kontingent belastet.
#[derive(Debug, Clone)]
pub struct PruefFehler {
    pub grund: String,
    pub ziehung: Option<Ziehung>,
}

impl PruefFehler {
    fn vorher(grund: impl Into<String>) -> Self {
        PruefFehler {
            grund: grund.into(),
            ziehung: None,
        }
    }
}

impl std::fmt::Display for PruefFehler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.grund)
    }
}

fn uebergang(reason: impl Into<String>) -> TransitionInput {
    TransitionInput {
        reason: reason.into(),
        ..Default::default()
    }
}

/// MA-01: Warum kein Prüflauf möglich ist, als feste Art. Wer die Meldung für das Modell schreibt,
/// richtet sich nach ihr und nicht nach dem Wortlaut von [`PlanFehler::text`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fehlerart {
    /// Für den Task ist kein Prüfplan vorgelegt.
    KeinPlan,
    /// Die Freigabe wartet auf einen Menschen.
    Wartet,
    /// Ein Mensch hat den Plan abgelehnt.
    Abgelehnt,
    /// Die Freigabe wurde zurückgezogen.
    Zurueckgezogen,
    /// Alle freigegebenen Läufe sind gezogen.
    Verbraucht,
    /// Die Gültigkeit des Plans ist vorbei.
    Abgelaufen,
    /// Das verlangte Rezept steht nicht im Plan.
    RezeptUnbekannt,
    /// Der Plan hat mehrere Rezepte, und keines wurde genannt.
    RezeptOffen,
    /// Das verlangte Testprogramm gibt es nicht, oder der Name ist nicht eindeutig (MA-03).
    TestUnbekannt,
    /// Das Rezept hat keine eigenen Testprogramme (MA-03).
    OhneTestprogramme,
    /// Plan oder Event Store nicht lesbar oder nicht stimmig.
    Stoerung,
}

impl Fehlerart {
    pub const ALLE: [Fehlerart; 11] = [
        Fehlerart::KeinPlan,
        Fehlerart::Wartet,
        Fehlerart::Abgelehnt,
        Fehlerart::Zurueckgezogen,
        Fehlerart::Verbraucht,
        Fehlerart::Abgelaufen,
        Fehlerart::RezeptUnbekannt,
        Fehlerart::RezeptOffen,
        Fehlerart::TestUnbekannt,
        Fehlerart::OhneTestprogramme,
        Fehlerart::Stoerung,
    ];
}

/// MA-01: [`Fehlerart`] und der Text für Protokoll und Menschen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanFehler {
    pub art: Fehlerart,
    pub text: String,
}

impl PlanFehler {
    fn neu(art: Fehlerart, text: impl Into<String>) -> Self {
        PlanFehler {
            art,
            text: text.into(),
        }
    }

    fn stoerung(e: impl std::fmt::Display) -> Self {
        Self::neu(Fehlerart::Stoerung, e.to_string())
    }
}

impl std::fmt::Display for PlanFehler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

/// Liest den zuletzt vorgelegten Prüfplan von `haupt` und die Freigabe seines Gegenstands. Fehler,
/// wenn es keinen Plan gibt, die Freigabe nicht erteilt (oder verbraucht, abgelehnt, zurückgezogen)
/// oder der Plan abgelaufen ist.
pub fn freigegebener_plan(tm: &TaskManager, haupt: &str) -> Result<Freigegeben, String> {
    freigabe_lesen(tm, haupt).map_err(|e| e.text)
}

/// Wie [`freigegebener_plan`], mit der Art des Fehlers (MA-01).
pub fn freigabe_lesen(tm: &TaskManager, haupt: &str) -> Result<Freigegeben, PlanFehler> {
    let (plan, approval_id) = vorlage_lesen(tm, haupt)?;
    let a = tm.approval(approval_id).map_err(PlanFehler::stoerung)?;
    let art = match a.status {
        ApprovalStatus::Granted => None,
        ApprovalStatus::Pending => Some(Fehlerart::Wartet),
        ApprovalStatus::Consumed => Some(Fehlerart::Verbraucht),
        ApprovalStatus::Denied => Some(Fehlerart::Abgelehnt),
        ApprovalStatus::Cancelled => Some(Fehlerart::Zurueckgezogen),
    };
    if let Some(art) = art {
        return Err(PlanFehler::neu(
            art,
            match art {
                Fehlerart::Wartet => {
                    format!("Pruefplan-Freigabe {approval_id} wartet auf einen Menschen")
                }
                Fehlerart::Verbraucht => format!(
                    "alle {} Laeufe der Pruefplan-Freigabe {approval_id} sind verbraucht",
                    plan.max_laeufe
                ),
                _ => format!("Pruefplan-Freigabe {approval_id} ist {}", a.status.as_str()),
            },
        ));
    }
    if tm.store().now_ms() >= plan.gueltig_bis_ms {
        return Err(PlanFehler::neu(
            Fehlerart::Abgelaufen,
            format!("Pruefplan {} ist abgelaufen", plan.sha256()),
        ));
    }
    Ok(Freigegeben {
        plan,
        approval_id,
        schritt: None,
        start: false,
    })
}

/// Der zuletzt vorgelegte Prüfplan von `haupt` (Hash nachgerechnet) und die Nummer der zuletzt
/// angeforderten Freigabe seines Gegenstands, in jedem Zustand. Für die Entscheidung eines
/// Menschen (`proxy-goose plan freigeben`, AP 4.G) und für [`freigegebener_plan`].
pub fn vorgelegter_plan(tm: &TaskManager, haupt: &str) -> Result<(Pruefplan, i64), String> {
    vorlage_lesen(tm, haupt).map_err(|e| e.text)
}

/// Wie [`vorgelegter_plan`], mit der Art des Fehlers (MA-01).
fn vorlage_lesen(tm: &TaskManager, haupt: &str) -> Result<(Pruefplan, i64), PlanFehler> {
    let vorgelegt = tm
        .check_plan(haupt)
        .map_err(PlanFehler::stoerung)?
        .ok_or_else(|| {
            PlanFehler::neu(
                Fehlerart::KeinPlan,
                format!("fuer {haupt} ist kein Pruefplan vorgelegt"),
            )
        })?;
    let plan: Pruefplan = serde_json::from_value(vorgelegt.plan)
        .map_err(|e| PlanFehler::stoerung(format!("vorgelegter Pruefplan ungueltig: {e}")))?;
    if plan.sha256().as_str() != vorgelegt.sha256 {
        return Err(PlanFehler::stoerung(
            "vorgelegter Pruefplan passt nicht zu seinem Hash",
        ));
    }
    let gegenstand = plan.gegenstand();
    let approval_id = tm
        .store()
        .task_events(haupt)
        .map_err(PlanFehler::stoerung)?
        .into_iter()
        .filter(|e| e.kind == "approval.requested")
        .filter_map(|e| serde_json::from_str::<Value>(&e.payload).ok())
        .filter(|p| p["subject"].as_str() == Some(gegenstand.as_str()))
        .filter_map(|p| p["approval_id"].as_i64())
        .next_back()
        .ok_or_else(|| {
            PlanFehler::stoerung(format!("keine Freigabe fuer {gegenstand} angefordert"))
        })?;
    Ok((plan, approval_id))
}

/// Rezept nach Namen; ohne Namen das einzige Rezept des Plans.
pub fn rezept_waehlen<'a>(plan: &'a Pruefplan, name: Option<&str>) -> Result<&'a Rezept, String> {
    rezept_lesen(plan, name).map_err(|e| e.text)
}

/// Wie [`rezept_waehlen`], mit der Art des Fehlers (MA-01).
pub fn rezept_lesen<'a>(plan: &'a Pruefplan, name: Option<&str>) -> Result<&'a Rezept, PlanFehler> {
    let namen = || {
        plan.rezepte
            .iter()
            .map(|r| r.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    match name {
        Some(n) => plan.rezept(n).ok_or_else(|| {
            PlanFehler::neu(
                Fehlerart::RezeptUnbekannt,
                format!("Rezept {n:?} steht nicht im Pruefplan ({})", namen()),
            )
        }),
        None if plan.rezepte.len() == 1 => Ok(&plan.rezepte[0]),
        None => Err(PlanFehler::neu(
            Fehlerart::RezeptOffen,
            format!(
                "der Pruefplan hat mehrere Rezepte, eines waehlen: {}",
                namen()
            ),
        )),
    }
}

/// Was ein Prüflauf bauen soll: ein Rezept des Plans (`None`: das einzige), davon alles oder nur ein
/// Testprogramm (MA-03, Name in der Kette nach [`testprogramm_lesen`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Laufwahl<'a> {
    pub rezept: Option<&'a str>,
    pub testprogramm: Option<&'a str>,
}

impl<'a> From<Option<&'a str>> for Laufwahl<'a> {
    fn from(rezept: Option<&'a str>) -> Self {
        Laufwahl {
            rezept,
            testprogramm: None,
        }
    }
}

/// Das Testprogramm von `rezept` unter `vorhanden`, das `wunsch` meint, als Name in der Kette
/// ([`Rezept::testprogramm_finden`]).
pub fn testprogramm_lesen(
    rezept: &Rezept,
    vorhanden: &[(String, Vec<u8>)],
    wunsch: &str,
) -> Result<String, PlanFehler> {
    if rezept.testprogramme.is_none() {
        return Err(PlanFehler::neu(
            Fehlerart::OhneTestprogramme,
            format!("Rezept {} hat keine Testprogramme", rezept.name),
        ));
    }
    rezept
        .testprogramm_finden(vorhanden, wunsch)
        .map_err(|namen| {
            PlanFehler::neu(
                Fehlerart::TestUnbekannt,
                format!(
                    "Rezept {}: Testprogramm {wunsch:?} nicht (eindeutig) gefunden; vorhanden: {}",
                    rezept.name,
                    namen.join(", ")
                ),
            )
        })
}

/// Nächste freie Kennung `<haupt>.pruef-<n>` (Test-Tasks `<haupt>.pruef-<n>.test` zählen nicht).
fn kind_kennung(tm: &TaskManager, haupt: &str) -> Result<String, String> {
    let alle = tm.list().map_err(|e| e.to_string())?;
    let praefix = format!("{haupt}{KIND_PRAEFIX}");
    let mut n = alle
        .iter()
        .filter(|t| kind_nummer(haupt, &t.id).is_some())
        .count()
        + 1;
    loop {
        let id = format!("{praefix}{n}");
        if id.len() > 128 {
            return Err(format!("Task-Kennung {haupt} zu lang fuer Pruef-Tasks"));
        }
        if !alle.iter().any(|t| t.id == id) {
            return Ok(id);
        }
        n += 1;
    }
}

/// Auszug der Ausgabe des gescheiterten Schritts (letztes `sandbox.kette_ausgabe` des Prüf-Task).
pub fn letzte_ausgabe(tm: &TaskManager, kind: &str) -> String {
    tm.store()
        .task_events(kind)
        .ok()
        .and_then(|ev| {
            ev.into_iter()
                .rev()
                .find(|e| e.kind == "sandbox.kette_ausgabe")
        })
        .and_then(|e| serde_json::from_str::<Value>(&e.payload).ok())
        .and_then(|p| p["ausgabe_auszug"].as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// Bricht einen Prüf-Task ab, der noch vor der Kette steht (`READY` oder `AWAITING_APPROVAL`).
fn abbrechen(tm: &mut TaskManager, kind: &str, grund: &str) {
    if let Ok(t) = tm.get(kind) {
        if matches!(t.state, TaskState::Ready | TaskState::AwaitingApproval) {
            let _ = tm.transition(
                kind,
                TaskState::Cancelled,
                uebergang(format!("Prueflauf ohne Kette: {grund}")),
                &Principal::System,
            );
        }
    }
}

/// Nummer eines Prüf-Task von `haupt` (`<haupt>.pruef-<n>`).
fn kind_nummer(haupt: &str, id: &str) -> Option<u32> {
    id.strip_prefix(haupt)?
        .strip_prefix(KIND_PRAEFIX)?
        .parse()
        .ok()
}

/// Die Prüf-Tasks von `haupt` (Kinder mit `<haupt>.pruef-<n>`), nach `n` geordnet.
pub fn pruef_tasks(tm: &TaskManager, haupt: &str) -> Result<Vec<Task>, String> {
    let mut v: Vec<(u32, Task)> = tm
        .list()
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|t| t.parent_id.as_deref() == Some(haupt))
        .filter_map(|t| kind_nummer(haupt, &t.id).map(|n| (n, t)))
        .collect();
    v.sort_by_key(|(n, _)| *n);
    Ok(v.into_iter().map(|(_, t)| t).collect())
}

/// Ein bestandener Prüflauf von `rezept` aus dem freigegebenen Plan zum Dateistand `stand`, als
/// Referenz für den Nachweis `pruefplan` (`<prüf-task>:<dateistand>`); der neueste, falls mehrere.
/// Die Regel ist die des Abschlusswächters (F-E4).
pub fn bestandener_lauf(
    tm: &TaskManager,
    haupt: &str,
    frei: &Freigegeben,
    rezept: &str,
    stand: &Sha256Hex,
) -> Result<Option<String>, String> {
    let sha = frei.plan.sha256();
    for t in pruef_tasks(tm, haupt)?.into_iter().rev() {
        if t.state != TaskState::Completed {
            continue;
        }
        let referenz = format!("{}:{}", t.id, stand.as_str());
        if tm
            .check_run_passed(haupt, sha.as_str(), rezept, &referenz)
            .map_err(|e| e.to_string())?
        {
            return Ok(Some(referenz));
        }
    }
    Ok(None)
}

/// Ein Prüflauf mit Kette (`sandbox.kette_begonnen` mit Ziehung aus einem Prüfplan).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kettenlauf {
    /// Der Prüf-Task (Zustand, wie die Kette ihn hinterließ).
    pub task: Task,
    pub rezept: String,
    pub dateistand: String,
    /// Hash des Prüfplans, aus dem gezogen wurde.
    pub plan_sha256: String,
    /// Ziehung `k` von `max_laeufe`.
    pub k: u32,
    pub max_laeufe: u32,
}

impl Kettenlauf {
    /// Lief nur ein Testprogramm ([`Rezept::laufname`])?
    pub fn einzeln(&self) -> bool {
        self.rezept.contains(':')
    }
}

/// Die Prüfläufe von `haupt` mit Kette, ältester zuerst. Prüf-Tasks ohne Kette (Ziehung
/// gescheitert, vor der Kette abgebrochen) fehlen.
pub fn kettenlaeufe(tm: &TaskManager, haupt: &str) -> Result<Vec<Kettenlauf>, String> {
    let mut aus = Vec::new();
    for t in pruef_tasks(tm, haupt)? {
        let begonnen = tm
            .store()
            .task_events(&t.id)
            .map_err(|e| e.to_string())?
            .into_iter()
            .find(|e| e.kind == "sandbox.kette_begonnen" || e.kind == PRUEFKOMMANDO_BEGONNEN);
        let Some(e) = begonnen else { continue };
        let p: Value = serde_json::from_str(&e.payload).map_err(|e| e.to_string())?;
        let z = &p["pruefplan"];
        let text = |k: &str| z[k].as_str().map(str::to_owned);
        let zahl = |k: &str| z[k].as_u64().and_then(|n| u32::try_from(n).ok());
        let (Some(rezept), Some(dateistand), Some(plan_sha256), Some(k), Some(max_laeufe)) = (
            text("rezept"),
            text("dateistand"),
            text("sha256"),
            zahl("k"),
            zahl("max_laeufe"),
        ) else {
            return Err(format!("{}: Kette ohne Angaben zum Prüfplan", t.id));
        };
        aus.push(Kettenlauf {
            task: t,
            rezept,
            dateistand,
            plan_sha256,
            k,
            max_laeufe,
        });
    }
    Ok(aus)
}

/// Folge gleicher Fehler am Ende der Prüfläufe (IK-2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fehlerfolge {
    /// Fingerabdruck der Fehler ([`crate::diagnose::fingerabdruck`]).
    pub fingerabdruck: Sha256Hex,
    /// Prüf-Tasks der Folge, ältester zuerst: gescheitert mit gleichem Fingerabdruck, ohne einen
    /// anderen Lauf mit Kette dazwischen.
    pub kinder: Vec<String>,
}

/// Die Folge gleicher Fehler am Ende der Prüfläufe von `haupt` aus dem Prüfplan `plan_sha256`,
/// wenn der letzte Lauf mit Kette mit Compiler-Fehlern oder mit einem gescheiterten Test (AP 4.E-b)
/// endete ([`fehler_fingerabdruck`]). Läufe ohne Kette zählen nicht; ein bestandener, anders
/// gescheiterter oder aus einem anderen Plan gezogener Lauf beendet die Folge. Ein bestandener Lauf
/// mit nur einem Testprogramm (MA-03) beendet sie nicht: Er sagt nichts über den Fehler.
pub fn fehlerfolge(
    tm: &TaskManager,
    haupt: &str,
    plan_sha256: &Sha256Hex,
) -> Result<Option<Fehlerfolge>, String> {
    let mut folge: Option<Fehlerfolge> = None;
    for l in kettenlaeufe(tm, haupt)?.into_iter().rev() {
        if l.einzeln() && l.task.state == TaskState::Completed {
            continue;
        }
        let fp = if l.task.state == TaskState::Failed && l.plan_sha256 == plan_sha256.as_str() {
            fehler_fingerabdruck(tm, &l.task.id)
        } else {
            None
        };
        match (fp, &mut folge) {
            (Some(fp), None) => {
                folge = Some(Fehlerfolge {
                    fingerabdruck: fp,
                    kinder: vec![l.task.id],
                })
            }
            (Some(fp), Some(f)) if fp == f.fingerabdruck => f.kinder.insert(0, l.task.id),
            _ => break,
        }
    }
    Ok(folge)
}

/// Führt einen Prüflauf für den Haupt-Task `haupt` aus (siehe Modul). `vorhanden`: Dateien aus dem
/// Arbeitsordner (Name relativ mit `/`, Inhalt); `programme` und `broker` aus `hello` des
/// abgeglichenen Brokers; `ablage`: Ablageort des Prüflings (nur für Rezepte mit Testschritt
/// nötig, AP 4.E-b). Ein Lauf mit nur einem Testprogramm ([`Laufwahl`], MA-03) heißt überall
/// [`Rezept::laufname`]; sein Nachweis nennt diesen Namen statt des Rezepts und genügt dem
/// Abschlusswächter darum nicht.
#[allow(clippy::too_many_arguments)]
pub fn ausfuehren<'a>(
    tm: &mut TaskManager,
    haupt: &str,
    frei: &Freigegeben,
    wahl: impl Into<Laufwahl<'a>>,
    vorhanden: &[(String, Vec<u8>)],
    dienst: &mut dyn SandboxDienst,
    programme: &[Programmname],
    broker: &BrokerInfo,
    fristen: Fristen,
    abbruch: &AtomicBool,
    ablage: Option<&mut dyn PrueflingAblage>,
) -> Result<Prueflauf, PruefFehler> {
    ausfuehren_mit(
        tm,
        haupt,
        frei,
        wahl,
        vorhanden,
        dienst,
        programme,
        broker,
        fristen,
        abbruch,
        ablage,
        Werkzeugorte::default(),
    )
}

/// Der Auftrag eines Prüflaufs: eine GCC-Kette oder (T-1b) eine Rust-Kette.
enum Kettenauftrag {
    Gcc(GccAuftrag),
    Rust(RustAuftrag),
}

/// Ergebnis der Kette.
enum Kettenbericht {
    Gcc(GccBericht),
    Rust(RustBericht),
}

impl Kettenauftrag {
    /// Alle Dateien, die das Rezept liest; ihr Stand ist der des Laufs.
    fn dateien(&self) -> &[(String, Vec<u8>)] {
        match self {
            Kettenauftrag::Gcc(a) => &a.dateien,
            Kettenauftrag::Rust(a) => &a.dateien,
        }
    }

    fn quellen(&self) -> usize {
        match self {
            Kettenauftrag::Gcc(a) => a.quellen.len(),
            Kettenauftrag::Rust(a) => {
                let quelle = |n: &str| n.ends_with(".rs");
                a.dateien.iter().filter(|(n, _)| quelle(n)).count()
            }
        }
    }
}

/// Ordner aus der Broker-Konfiguration, die nur einzelne Rezepte brauchen.
#[derive(Debug, Clone, Copy, Default)]
pub struct Werkzeugorte<'a> {
    /// Rust-Werkzeuge, für ein Rezept für Rust (T-1b, ADR-047).
    pub rust: Option<&'a RustOrt>,
    /// Arbeitskopien der Shell, für ein Prüfkommando (ADR-049).
    pub shell: Option<&'a ShellOrt>,
}

/// Wie [`ausfuehren`], mit den Ordnern, die ein Rezept für Rust oder ein Prüfkommando braucht. Was der Lauf je Paket ergab, steht danach unter
/// [`crate::rustkette::stand_lesen`]; `gcc_version` nennt bei ihm die Version von `rustc`.
#[allow(clippy::too_many_arguments)]
pub fn ausfuehren_mit<'a>(
    tm: &mut TaskManager,
    haupt: &str,
    frei: &Freigegeben,
    wahl: impl Into<Laufwahl<'a>>,
    vorhanden: &[(String, Vec<u8>)],
    dienst: &mut dyn SandboxDienst,
    programme: &[Programmname],
    broker: &BrokerInfo,
    fristen: Fristen,
    abbruch: &AtomicBool,
    ablage: Option<&mut dyn PrueflingAblage>,
    orte: Werkzeugorte<'_>,
) -> Result<Prueflauf, PruefFehler> {
    // 1. ohne Ziehung: Rezept, Auftrag, Broker (W-8); bei Testschritt Ablage und Allowlist
    let wahl = wahl.into();
    let r = rezept_waehlen(&frei.plan, wahl.rezept).map_err(PruefFehler::vorher)?;
    let name = r.laufname(wahl.testprogramm);
    let testprogramm = wahl.testprogramm.map(|p| r.echter_name(p));
    if r.test.is_some() {
        if ablage.is_none() {
            return Err(PruefFehler::vorher(
                "fuer den Testschritt ist kein Ablageort des Prueflings eingerichtet",
            ));
        }
        frei.plan
            .programme_pruefen(programme)
            .map_err(PruefFehler::vorher)?;
    }
    if frei.start && wahl.testprogramm.is_none() {
        return Err(PruefFehler::vorher(
            "ein Programmstart braucht ein Testprogramm",
        ));
    }
    if let Some(k) = r.sprache.kommando() {
        let lage = Kommandolage {
            haupt,
            frei,
            rezept: r,
            kommando: k,
        };
        return pruefkommando(
            tm, &lage, &wahl, vorhanden, dienst, broker, abbruch, orte.shell,
        );
    }
    let a = if r.sprache.rust().is_some() {
        if wahl.testprogramm.is_some() {
            return Err(PruefFehler::vorher(format!(
                "Rezept {} hat keine Testprogramme",
                r.name
            )));
        }
        let ort = orte.rust.ok_or_else(|| {
            PruefFehler::vorher("die Broker-Konfiguration nennt keinen Ordner fuer rustc")
        })?;
        let a = r
            .rust_auftrag(vorhanden, ort, fristen.schritt, Some(fristen.kette))
            .map_err(PruefFehler::vorher)?;
        crate::rustkette::auftrag_pruefen(&a, programme, broker).map_err(PruefFehler::vorher)?;
        Kettenauftrag::Rust(a)
    } else {
        let a = r
            .auftrag_einzeln(
                vorhanden,
                wahl.testprogramm,
                fristen.schritt,
                Some(fristen.kette),
            )
            .map_err(PruefFehler::vorher)?;
        auftrag_pruefen(&a, programme).map_err(PruefFehler::vorher)?;
        Kettenauftrag::Gcc(a)
    };
    frei.plan
        .broker_pruefen(broker, dienst.garantien().tabelle_version)
        .map_err(PruefFehler::vorher)?;
    let stand = dateistand(a.dateien());

    // 2. Prüf-Task anlegen und ziehen
    let ziehung = ziehen(tm, haupt, frei, &name)?;
    let kind = ziehung.kind.clone();

    // 3. Kette
    let kette = match &a {
        Kettenauftrag::Gcc(a) => {
            gcc_kette_ausfuehren(tm, &kind, dienst, a, programme, broker, abbruch)
                .map(Kettenbericht::Gcc)
        }
        Kettenauftrag::Rust(a) => {
            rust_kette_ausfuehren(tm, &kind, dienst, a, programme, broker, abbruch)
                .map(Kettenbericht::Rust)
        }
    };
    match kette {
        Ok(Kettenbericht::Gcc(bericht)) if r.test.is_some() => {
            // 5. AP 4.E-b: Testlauf aus derselben Ziehung
            let (Some(t), Some(ablage)) = (r.test.as_ref(), ablage) else {
                // vor der Ziehung geprüft; hier nur, damit kein Pfad ohne Ablage weiterläuft
                let grund = "kein Ablageort des Prueflings eingerichtet".to_owned();
                scheitern(tm, &kind, &grund);
                return Err(PruefFehler {
                    grund,
                    ziehung: Some(ziehung),
                });
            };
            let lage = TestLage {
                kind: &kind,
                rezept: r,
                name: &name,
                dateien: a.dateien(),
                test: t,
                plan_sha256: frei.plan.sha256(),
                stand: &stand,
                ziehung: &ziehung,
            };
            testlauf(tm, &lage, &bericht, dienst, broker, abbruch, ablage).map(|ergebnis| {
                Prueflauf {
                    ziehung: ziehung.clone(),
                    rezept: name.clone(),
                    testprogramm: testprogramm.clone(),
                    dateistand: stand.clone(),
                    dateien: a.dateien().len(),
                    quellen: a.quellen(),
                    ergebnis,
                }
            })
        }
        Ok(bericht) => {
            // 4. PASS mit Nachweis
            let (kette_id, version, was) = match bericht {
                Kettenbericht::Gcc(b) => {
                    let was = format!("gebaut (GCC {})", b.gcc_version);
                    (b.kette_id, b.gcc_version, was)
                }
                Kettenbericht::Rust(b) => {
                    let version = format!("rustc {}", b.stand.rustc_version);
                    let was = format!(
                        "uebersetzt, Tests nicht ausgefuehrt ({version}, {} von {} Paketen)",
                        b.stand.uebersetzt(),
                        b.stand.pakete.len()
                    );
                    (b.kette_id, version, was)
                }
            };
            let nachweis = |check: &str, reference: &str| Evidence {
                check: check.to_owned(),
                status: CheckStatus::Passed,
                reference: reference.to_owned(),
            };
            tm.transition(
                &kind,
                TaskState::Completed,
                TransitionInput {
                    reason: format!(
                        "Prueflauf {}/{}: Rezept {name} {was}",
                        ziehung.k, ziehung.max_laeufe
                    ),
                    evidence: vec![
                        nachweis(BUILD_NACHWEIS, kette_id.as_str()),
                        nachweis(FILE_STATE_EVIDENCE, stand.as_str()),
                        nachweis(RECIPE_EVIDENCE, &name),
                    ],
                    ..Default::default()
                },
                &Principal::System,
            )
            .map_err(|e| PruefFehler {
                grund: format!("Pruef-Task {kind} nicht abgeschlossen: {e}"),
                ziehung: Some(ziehung.clone()),
            })?;
            Ok(Prueflauf {
                ziehung,
                rezept: name.clone(),
                testprogramm,
                dateistand: stand.clone(),
                dateien: a.dateien().len(),
                quellen: a.quellen(),
                ergebnis: PruefErgebnis::Bestanden {
                    kette_id,
                    gcc_version: version,
                    nachweis: format!("{kind}:{}", stand.as_str()),
                    test: None,
                },
            })
        }
        Err(HarnessFehler::Kette { grund, endzustand }) => Ok(Prueflauf {
            rezept: name.clone(),
            testprogramm,
            dateistand: stand,
            dateien: a.dateien().len(),
            quellen: a.quellen(),
            ergebnis: PruefErgebnis::Gescheitert {
                // Version 3: Pfade wie im Arbeitsordner; der Event Store behaelt die Ausgabe
                ausgabe: r.echte_pfade(&letzte_ausgabe(tm, &kind), a.dateien()),
                grund,
                endzustand,
                test: None,
            },
            ziehung,
        }),
        Err(e) => {
            let grund = e.to_string();
            abbrechen(tm, &kind, &grund);
            Err(PruefFehler {
                grund,
                ziehung: Some(ziehung),
            })
        }
    }
}

/// Legt den Prüf-Task `<haupt>.pruef-<n>` an und zieht ihn aus der Freigabe des Prüfplans.
fn ziehen(
    tm: &mut TaskManager,
    haupt: &str,
    frei: &Freigegeben,
    name: &str,
) -> Result<Ziehung, PruefFehler> {
    let sys = Principal::System;
    let kind = kind_kennung(tm, haupt).map_err(PruefFehler::vorher)?;
    tm.create(&kind, &format!("Prueflauf {name}"), Some(haupt), &[], &sys)
        .map_err(|e| PruefFehler::vorher(format!("Pruef-Task nicht angelegt: {e}")))?;
    for z in [
        TaskState::Analyzing,
        TaskState::Planning,
        TaskState::AwaitingApproval,
    ] {
        if let Err(e) = tm.transition(&kind, z, uebergang(format!("Prueflauf {name}")), &sys) {
            let grund = format!("Pruef-Task {kind}: {e}");
            abbrechen(tm, &kind, &grund);
            return Err(PruefFehler::vorher(grund));
        }
    }
    let grund = format!("Prueflauf {name} (Pruefplan {})", frei.plan.sha256());
    let (aid, schritt) = (frei.approval_id, frei.schritt.as_deref());
    let gezogen = if frei.start {
        tm.draw_program_start(&kind, aid, schritt, &grund, &sys)
    } else {
        tm.draw_check_run_for(&kind, aid, schritt, &grund, &sys)
    };
    let draw = match gezogen {
        Ok((_, d)) => d,
        Err(e) => {
            let grund = format!("keine Ziehung: {e}");
            let ziehung_fehlt = grund.clone();
            tm.transition(&kind, TaskState::Cancelled, uebergang(ziehung_fehlt), &sys)
                .map_err(|e2| PruefFehler::vorher(format!("{grund}; Abbruch: {e2}")))?;
            return Err(PruefFehler::vorher(grund));
        }
    };
    Ok(Ziehung {
        kind: kind.clone(),
        k: draw.k,
        max_laeufe: draw.max_runs,
        rest: draw.remaining(),
    })
}

/// Angaben zu einem Prüfkommando (ADR-049).
struct Kommandolage<'a> {
    haupt: &'a str,
    frei: &'a Freigegeben,
    rezept: &'a Rezept,
    kommando: &'a Kommandorezept,
}

/// ADR-049: ein Lauf eines Prüfkommandos in einer frischen Arbeitskopie, die danach verschwindet. Er steht wie
/// ein Testlauf im Event Store (`sandbox.test_ausgabe` am Prüf-Task selbst).
#[allow(clippy::too_many_arguments)]
fn pruefkommando(
    tm: &mut TaskManager,
    l: &Kommandolage<'_>,
    wahl: &Laufwahl<'_>,
    vorhanden: &[(String, Vec<u8>)],
    dienst: &mut dyn SandboxDienst,
    broker: &BrokerInfo,
    abbruch: &AtomicBool,
    ort: Option<&ShellOrt>,
) -> Result<Prueflauf, PruefFehler> {
    let frei = l.frei;
    let (dateien, _) = l
        .rezept
        .auswahl_fuer(vorhanden, wahl.testprogramm)
        .map_err(PruefFehler::vorher)?;
    let ort = ort.ok_or_else(|| {
        PruefFehler::vorher("die Broker-Konfiguration nennt keinen Ordner fuer Arbeitskopien")
    })?;
    frei.plan
        .broker_pruefen(broker, dienst.garantien().tabelle_version)
        .map_err(PruefFehler::vorher)?;
    pruefen(&dienst.garantien_shell(), MINDESTGARANTIEN_SHELL).map_err(PruefFehler::vorher)?;
    let skript = skript(&l.kommando.text).map_err(PruefFehler::vorher)?;
    let kopie = Projektkopie::mit(&ort.kopie_basis, &dateien).map_err(PruefFehler::vorher)?;
    let ergebnis = pruefkommando_in(tm, l, &dateien, &kopie, skript, dienst, broker, abbruch);
    if let Err(g) = kopie.entfernen() {
        let _ = tm.record(
            l.haupt,
            "sandbox.kopie_uebrig",
            json!({ "grund": g }),
            &Principal::System,
        );
    }
    ergebnis
}

#[allow(clippy::too_many_arguments)]
fn pruefkommando_in(
    tm: &mut TaskManager,
    l: &Kommandolage<'_>,
    dateien: &[(String, Vec<u8>)],
    kopie: &Projektkopie,
    skript: Vec<u8>,
    dienst: &mut dyn SandboxDienst,
    broker: &BrokerInfo,
    abbruch: &AtomicBool,
) -> Result<Prueflauf, PruefFehler> {
    let sys = Principal::System;
    let name = l.rezept.name.as_str();
    let stand = dateistand(dateien);
    let ziehung = ziehen(tm, l.haupt, l.frei, name)?;
    let kind = ziehung.kind.clone();
    let fehler = |grund: String| PruefFehler {
        grund,
        ziehung: Some(ziehung.clone()),
    };
    // Die Ziehung gehoert zu genau diesem Plan und Kommando (wie bei einer Kette)
    let gebunden = tm
        .ready_draw(&kind)
        .map_err(|e| e.to_string())
        .and_then(|z| z.ok_or_else(|| "keine Ziehung".to_owned()))
        .and_then(|z| {
            let tabelle = dienst.garantien().tabelle_version;
            ziehung_pruefen_kommando(tm, &z, name, broker, tabelle)
        })
        .and_then(|k| {
            (k == *l.kommando)
                .then_some(())
                .ok_or_else(|| "das Kommando steht so nicht im Pruefplan".to_owned())
        })
        .and_then(|()| {
            tm.record(
                &kind,
                PRUEFKOMMANDO_BEGONNEN,
                json!({
                    "kommando": l.kommando.text,
                    "kopie_id": kopie.id.as_str(),
                    "dateien": dateien.len(),
                    "pruefplan": {
                        "sha256": l.frei.plan.sha256().as_str(),
                        "k": ziehung.k,
                        "max_laeufe": ziehung.max_laeufe,
                        "rezept": name,
                        "dateistand": stand.as_str(),
                    },
                }),
                &sys,
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
        });
    if let Err(g) = gebunden {
        abbrechen(tm, &kind, &g);
        return Err(fehler(g));
    }
    let k = Kommando {
        text: &l.kommando.text,
        skript,
        kopie_id: kopie.id.clone(),
        wandzeit: Duration::from_secs(u64::from(l.kommando.wandzeit_s)),
    };
    let b = match shelllauf::lauf(tm, &kind, &k, dienst, broker, abbruch) {
        Ok(b) => b,
        Err(e) => {
            let g = e.to_string();
            abbrechen(tm, &kind, &g);
            return Err(fehler(g));
        }
    };
    if b.endzustand != TaskState::Validating {
        return Err(fehler("der Lauf wurde abgebrochen".into()));
    }
    let e = &b.ergebnis;
    let ausgabe = String::from_utf8_lossy(&b.ausgabe.daten).into_owned();
    let bestanden = shelllauf::gelungen(e);
    let grund = format!(
        "Prueflauf {}/{}: Rezept {name}, Kommando endete {} mit Exit {}",
        ziehung.k,
        ziehung.max_laeufe,
        ende_wort(e.ende),
        e.exit_code
    );
    let belege = if bestanden {
        [
            (BUILD_NACHWEIS, b.job_id.as_str()),
            (FILE_STATE_EVIDENCE, stand.as_str()),
            (RECIPE_EVIDENCE, name),
        ]
        .map(|(check, reference)| Evidence {
            check: check.to_owned(),
            status: CheckStatus::Passed,
            reference: reference.to_owned(),
        })
        .to_vec()
    } else {
        Vec::new()
    };
    tm.atomic(|t| {
        t.record(
            &kind,
            "sandbox.test_ausgabe",
            json!({
                "test_task": kind,
                "ende": ende_wort(e.ende),
                "exit_code": e.exit_code,
                "ausgabe_auszug": auszug(&b.ausgabe.daten),
            }),
            &sys,
        )?;
        t.transition(
            &kind,
            if bestanden {
                TaskState::Completed
            } else {
                TaskState::Failed
            },
            TransitionInput {
                reason: grund.clone(),
                evidence: belege,
                ..Default::default()
            },
            &sys,
        )?;
        Ok(())
    })
    .map_err(|x| fehler(format!("Pruef-Task {kind} nicht abgeschlossen: {x}")))?;
    Ok(Prueflauf {
        rezept: name.to_owned(),
        testprogramm: None,
        dateistand: stand.clone(),
        dateien: dateien.len(),
        quellen: 0,
        ergebnis: if bestanden {
            PruefErgebnis::Bestanden {
                kette_id: b.job_id.clone(),
                gcc_version: String::new(),
                nachweis: format!("{kind}:{}", stand.as_str()),
                test: None,
            }
        } else {
            PruefErgebnis::Gescheitert {
                grund,
                endzustand: TaskState::Failed,
                ausgabe,
                test: Some(TestFehlschlag {
                    test_task: kind.clone(),
                    ende: ende_wort(e.ende).to_owned(),
                    exit_code: e.exit_code,
                }),
            }
        },
        ziehung: ziehung.clone(),
    })
}

/// AP 4.E-b: Angaben eines Prüflaufs für den Testlauf.
struct TestLage<'a> {
    kind: &'a str,
    rezept: &'a Rezept,
    /// Name des Laufs ([`Rezept::laufname`]), für den Nachweis und die Meldungen.
    name: &'a str,
    /// Dateien der Kette (fuer die Pfade in der Ausgabe an das Modell).
    dateien: &'a [(String, Vec<u8>)],
    test: &'a Testschritt,
    plan_sha256: Sha256Hex,
    stand: &'a Sha256Hex,
    ziehung: &'a Ziehung,
}

fn ende_wort(e: Ende) -> &'static str {
    match e {
        Ende::Normal => "normal",
        Ende::Wandzeit => "wandzeit",
        Ende::Cpuzeit => "cpuzeit",
        Ende::Abbruch => "abbruch",
        Ende::Fehler => "fehler",
        Ende::Platte => "platte",
    }
}

/// Auszug vom Ende der Ausgabe, höchstens [`TEST_AUSZUG`] Bytes, an einer Zeichengrenze.
fn auszug(daten: &[u8]) -> String {
    let text = String::from_utf8_lossy(daten);
    if text.len() <= TEST_AUSZUG {
        return text.into_owned();
    }
    let mut i = text.len() - TEST_AUSZUG;
    while !text.is_char_boundary(i) {
        i += 1;
    }
    text[i..].to_owned()
}

/// Ausgabe des letzten Testlaufs eines Prüf-Task (`sandbox.test_ausgabe`), leer ohne Testlauf.
pub fn letzte_testausgabe(tm: &TaskManager, kind: &str) -> String {
    letzter_testlauf(tm, kind)
        .map(|t| t.ausgabe)
        .unwrap_or_default()
}

/// Ergebnis eines Testlaufs, wie es `sandbox.test_ausgabe` festhält.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Testausgabe {
    pub test_task: String,
    /// `normal`, `wandzeit`, `cpuzeit`, `abbruch`, `fehler`, `platte`.
    pub ende: String,
    pub exit_code: u32,
    /// Auszug vom Ende der Ausgabe (höchstens 4 KiB).
    pub ausgabe: String,
}

impl Testausgabe {
    /// Bestanden (F-B3): Ende `normal` und Exit 0.
    pub fn bestanden(&self) -> bool {
        self.ende == "normal" && self.exit_code == 0
    }
}

/// Der letzte Testlauf eines Prüf-Task (`sandbox.test_ausgabe`), `None` ohne Testlauf.
pub fn letzter_testlauf(tm: &TaskManager, kind: &str) -> Option<Testausgabe> {
    let p = tm
        .store()
        .task_events(kind)
        .ok()?
        .into_iter()
        .rev()
        .find(|e| e.kind == "sandbox.test_ausgabe")
        .and_then(|e| serde_json::from_str::<Value>(&e.payload).ok())?;
    Some(Testausgabe {
        test_task: p["test_task"].as_str()?.to_owned(),
        ende: p["ende"].as_str()?.to_owned(),
        exit_code: u32::try_from(p["exit_code"].as_u64()?).ok()?,
        ausgabe: p["ausgabe_auszug"].as_str()?.to_owned(),
    })
}

/// Fingerabdruck der Fehler eines gescheiterten Prüf-Task (IK-2): nach einem Testlauf der des
/// Tests ([`crate::diagnose::test_fingerabdruck`], AP 4.E-b), sonst der der Compiler-Diagnosen;
/// `None`, wenn keiner zu erkennen ist (etwa ein Absturz von GCC ohne Diagnose).
pub fn fehler_fingerabdruck(tm: &TaskManager, kind: &str) -> Option<Sha256Hex> {
    match letzter_testlauf(tm, kind) {
        Some(t) if !t.bestanden() => Some(crate::diagnose::test_fingerabdruck(
            &t.ende,
            t.exit_code,
            &t.ausgabe,
        )),
        Some(_) => None,
        None => {
            crate::diagnose::fingerabdruck(&crate::diagnose::zerlegen(&letzte_ausgabe(tm, kind)))
        }
    }
}

/// Bringt einen Task nach einem Fehler in einen Endzustand, ohne einen Fehler zu melden.
fn scheitern(tm: &mut TaskManager, task: &str, grund: &str) {
    if let Ok(t) = tm.get(task) {
        let ziel = match t.state {
            TaskState::Ready | TaskState::AwaitingApproval => TaskState::Cancelled,
            TaskState::Running | TaskState::Validating => TaskState::Failed,
            _ => return,
        };
        let _ = tm.transition(task, ziel, uebergang(grund), &Principal::System);
    }
}

/// AP 4.E-b, Schritt 5 (siehe Modul): Ablage, Test-Task, Testziehung, WT-5, Lauf, Ergebnis.
fn testlauf(
    tm: &mut TaskManager,
    l: &TestLage<'_>,
    bericht: &GccBericht,
    dienst: &mut dyn SandboxDienst,
    broker: &BrokerInfo,
    abbruch: &AtomicBool,
    ablage: &mut dyn PrueflingAblage,
) -> Result<PruefErgebnis, PruefFehler> {
    let sys = Principal::System;
    let kind = l.kind;
    let test_id = format!("{kind}{TEST_ENDUNG}");
    let fehler = |tm: &mut TaskManager, grund: String| {
        scheitern(tm, &test_id, &grund);
        scheitern(tm, kind, &format!("Testlauf nicht moeglich: {grund}"));
        PruefFehler {
            grund,
            ziehung: Some(l.ziehung.clone()),
        }
    };
    // gelinktes Programm der Kette
    let PlanZiel::Programm(name) = &l.rezept.ziel else {
        return Err(fehler(tm, "Testschritt ohne Programm".into()));
    };
    let Some((_, daten, sha)) = bericht.ergebnisse.iter().find(|(n, _, _)| n == name) else {
        return Err(fehler(tm, format!("die Kette hat {name} nicht geliefert")));
    };
    // ablegen, zurückgelesen und gebunden
    let abgelegt = match ablage.ablegen(daten) {
        Ok(h) => h,
        Err(e) => return Err(fehler(tm, format!("Pruefling nicht abgelegt: {e}"))),
    };
    if abgelegt != *sha {
        return Err(fehler(
            tm,
            format!("abgelegter Pruefling hat SHA-256 {abgelegt} statt {sha}"),
        ));
    }
    if let Err(e) = tm.record(
        kind,
        PROGRAM_STORED_EVENT,
        json!({ "pruefplan_sha256": l.plan_sha256.as_str(), "k": l.ziehung.k,
                "rezept": l.rezept.name, "programm": name, "sha256": sha.as_str(),
                "groesse": daten.len() }),
        &sys,
    ) {
        return Err(fehler(tm, format!("Ablage nicht festgehalten: {e}")));
    }
    // Test-Task anlegen und über die Ziehung des Prüf-Task ziehen (WT-1 bis WT-6)
    if let Err(e) = tm.create(
        &test_id,
        &format!("Testlauf {}", l.rezept.name),
        Some(kind),
        &[],
        &sys,
    ) {
        return Err(fehler(tm, format!("Test-Task nicht angelegt: {e}")));
    }
    for z in [
        TaskState::Analyzing,
        TaskState::Planning,
        TaskState::AwaitingApproval,
    ] {
        if let Err(e) = tm.transition(&test_id, z, uebergang("Testlauf"), &sys) {
            return Err(fehler(tm, format!("Test-Task {test_id}: {e}")));
        }
    }
    let gezogen = match tm.draw_test_run(
        &test_id,
        &l.rezept.name,
        &format!("Testlauf {} (Ziehung {})", l.rezept.name, l.ziehung.k),
        &sys,
    ) {
        Ok((_, d)) => d,
        Err(e) => return Err(fehler(tm, format!("keine Testziehung: {e}"))),
    };
    // WT-5: in der Ziehung festgehaltene Ablage und Datei passen unmittelbar vor dem Start zum
    // Programm der Kette
    let jetzt = ablage.hash();
    if gezogen.program_sha256 != sha.as_str() || jetzt.as_ref().ok() != Some(sha) {
        let grund = match jetzt {
            Ok(h) if h != *sha => format!("Pruefling seit der Ablage geaendert ({h})"),
            Err(e) => format!("Pruefling nicht pruefbar: {e}"),
            _ => "Ablage des Prueflings nicht festgehalten".into(),
        };
        return Err(fehler(tm, grund));
    }
    // Lauf (WT-7 im Harness)
    let job_id = match JobId::zufaellig() {
        Ok(j) => j,
        Err(e) => return Err(fehler(tm, format!("keine Auftragskennung: {e}"))),
    };
    let lauf = Lauf {
        job_id: job_id.clone(),
        programm: Programmname::neu(PRUEFLING).expect("gueltiger Name"),
        argv: l.test.argumente.clone(),
        grenzen: Some(Grenzen {
            wandzeit_ms: Some(l.test.wandzeit_s.saturating_mul(1000)),
            ..Default::default()
        }),
        warten: Warten::Job,
        max_dauer: Duration::from_secs(u64::from(l.test.wandzeit_s)) + TEST_ZUSCHLAG,
    };
    let b = match pruefling_starten(tm, &test_id, dienst, &lauf, broker, abbruch) {
        Ok(b) => b,
        Err(e) => return Err(fehler(tm, format!("Testlauf: {e}"))),
    };
    if b.endzustand != TaskState::Validating {
        return Err(fehler(
            tm,
            format!("Testlauf {job_id} abgebrochen ({})", b.endzustand),
        ));
    }
    let ende = ende_wort(b.ergebnis.ende);
    let exit_code = b.ergebnis.exit_code;
    let text = auszug(&b.ausgabe.daten);
    if let Err(e) = tm.record(
        kind,
        "sandbox.test_ausgabe",
        json!({ "test_task": test_id, "job_id": job_id.as_str(), "ende": ende,
                "exit_code": exit_code, "ausgabe_auszug": text,
                "ausgabe_sha256": b.ausgabe.sha256.as_str(), "gekuerzt": b.ausgabe.gekuerzt }),
        &sys,
    ) {
        return Err(fehler(tm, format!("Testausgabe nicht festgehalten: {e}")));
    }
    let nachweis = |check: &str, status: CheckStatus, reference: &str| Evidence {
        check: check.to_owned(),
        status,
        reference: reference.to_owned(),
    };
    // F-B3: bestanden nur bei Ende NORMAL und Exit 0
    if b.ergebnis.ende == Ende::Normal && exit_code == 0 {
        let fertig = tm
            .transition(
                &test_id,
                TaskState::Completed,
                TransitionInput {
                    reason: format!("Testlauf {job_id}: Exit 0"),
                    evidence: vec![nachweis(
                        TEST_EVIDENCE,
                        CheckStatus::Passed,
                        job_id.as_str(),
                    )],
                    ..Default::default()
                },
                &sys,
            )
            .and_then(|_| {
                tm.transition(
                    kind,
                    TaskState::Completed,
                    TransitionInput {
                        reason: format!(
                            "Prueflauf {}/{}: Rezept {} gebaut (GCC {}) und getestet",
                            l.ziehung.k, l.ziehung.max_laeufe, l.name, bericht.gcc_version
                        ),
                        evidence: vec![
                            nachweis(
                                crate::prueflauf::BUILD_NACHWEIS,
                                CheckStatus::Passed,
                                bericht.kette_id.as_str(),
                            ),
                            nachweis(FILE_STATE_EVIDENCE, CheckStatus::Passed, l.stand.as_str()),
                            nachweis(RECIPE_EVIDENCE, CheckStatus::Passed, l.name),
                            nachweis(TEST_EVIDENCE, CheckStatus::Passed, &test_id),
                        ],
                        ..Default::default()
                    },
                    &sys,
                )
            });
        if let Err(e) = fertig {
            return Err(fehler(
                tm,
                format!("Pruef-Task {kind} nicht abgeschlossen: {e}"),
            ));
        }
        return Ok(PruefErgebnis::Bestanden {
            kette_id: bericht.kette_id.clone(),
            gcc_version: bericht.gcc_version.clone(),
            nachweis: format!("{kind}:{}", l.stand.as_str()),
            test: Some(test_id),
        });
    }
    let grund = format!(
        "Test von Rezept {} gescheitert (Ende {ende}, Exit {exit_code})",
        l.name
    );
    scheitern(tm, &test_id, &grund);
    scheitern(tm, kind, &grund);
    Ok(PruefErgebnis::Gescheitert {
        endzustand: tm.get(kind).map(|t| t.state).unwrap_or(TaskState::Failed),
        ausgabe: l.rezept.echte_pfade(&text, l.dateien),
        test: Some(TestFehlschlag {
            test_task: test_id,
            ende: ende.to_owned(),
            exit_code,
        }),
        grund,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gcc::tests::broker_mit_gcc;
    use crate::harness::tests::{bis_ready, info, manager, mensch};
    use crate::pruefling::SpeicherAblage;
    use crate::pruefplan::{BrokerBindung, PlanSprache};
    use crate::testbroker::TestBroker;
    use proxy_tasks::{CHECK_PLAN_EVIDENCE, MAX_CHECK_RUNS};

    fn s(x: &str) -> String {
        x.to_owned()
    }

    fn rezept(name: &str, quellen: &[&str]) -> Rezept {
        Rezept {
            name: s(name),
            sprache: PlanSprache::C,
            dateien: vec![s("src/*.c"), s("include/*.h")],
            quellen: quellen.iter().map(|q| s(q)).collect(),
            optionen: vec![s("-std=c11"), s("-Wall"), s("-Iinclude")],
            link_optionen: Vec::new(),
            ziel: PlanZiel::Objekte(true),
            abbildung: Vec::new(),
            einzeldateien: Vec::new(),
            testprogramme: None,
            beigaben: Vec::new(),
            test: None,
        }
    }

    fn plan(tm: &TaskManager, b: &TestBroker, max: u32, rezepte: Vec<Rezept>) -> Pruefplan {
        plan_in_version(tm, b, max, rezepte, 1)
    }

    fn plan_in_version(
        tm: &TaskManager,
        b: &TestBroker,
        max: u32,
        rezepte: Vec<Rezept>,
        version: u32,
    ) -> Pruefplan {
        let jetzt = tm.store().now_ms();
        let p = Pruefplan {
            version,
            projekt: s("clib"),
            arbeitsordner: s("/w/clib"),
            rezepte,
            max_laeufe: max,
            max_starts: None,
            gueltig_bis_ms: jetzt + 3_600_000,
            broker: BrokerBindung::from(&info()),
            tabelle_version: b.garantien().tabelle_version,
        };
        p.pruefen(jetzt).expect("Plan gueltig");
        p
    }

    /// Haupt-Task `h` RUNNING, Plan vorgelegt; `frei`: von einem Menschen freigegeben.
    fn vorlegen(tm: &mut TaskManager, p: &Pruefplan, frei: bool) -> i64 {
        if tm.get("h").is_err() {
            bis_ready(tm, "h");
            tm.transition(
                "h",
                TaskState::Running,
                uebergang("arbeit"),
                &Principal::System,
            )
            .expect("running");
        }
        let wert = serde_json::to_value(p).expect("json");
        let a = tm
            .present_check_plan("h", p.sha256().as_str(), &wert, &Principal::System)
            .expect("vorlegen");
        if frei {
            tm.decide(a.id, true, &mensch()).expect("freigeben");
        }
        a.id
    }

    fn dateien(fehler: bool) -> Vec<(String, Vec<u8>)> {
        vec![
            (
                s("src/a.c"),
                b"#include \"a.h\"\nint a(void){return 1;}".to_vec(),
            ),
            (
                s("src/b.c"),
                if fehler {
                    b"int b(void){ FEHLER }".to_vec()
                } else {
                    b"int b(void){return 2;}".to_vec()
                },
            ),
            (s("include/a.h"), b"int a(void);".to_vec()),
            (s("README.md"), b"nicht im Rezept".to_vec()),
        ]
    }

    fn lauf(
        tm: &mut TaskManager,
        b: &mut TestBroker,
        rezept: Option<&str>,
        vorhanden: &[(String, Vec<u8>)],
    ) -> Result<Prueflauf, PruefFehler> {
        let frei = freigegebener_plan(tm, "h").map_err(PruefFehler::vorher)?;
        let p = b.programmnamen();
        ausfuehren(
            tm,
            "h",
            &frei,
            rezept,
            vorhanden,
            b,
            &p,
            &info(),
            Fristen::default(),
            &AtomicBool::new(false),
            None,
        )
    }

    fn abschluss(tm: &mut TaskManager, nachweise: &[&str]) -> Result<(), proxy_tasks::TaskError> {
        tm.transition(
            "h",
            TaskState::Validating,
            uebergang("pruefen"),
            &Principal::System,
        )
        .ok();
        tm.transition(
            "h",
            TaskState::Completed,
            TransitionInput {
                reason: s("fertig"),
                evidence: nachweise
                    .iter()
                    .map(|r| Evidence {
                        check: s(CHECK_PLAN_EVIDENCE),
                        status: CheckStatus::Passed,
                        reference: s(r),
                    })
                    .collect(),
                ..Default::default()
            },
            &Principal::System,
        )
        .map(|_| ())
    }

    #[test]
    fn pass_schliesst_den_pruef_task_mit_nachweis_ab() {
        let (_d, mut tm) = manager();
        let mut b = broker_mit_gcc(&mut tm);
        let p = plan(&tm, &b, 8, vec![rezept("lib", &["src/*.c"])]);
        vorlegen(&mut tm, &p, true);
        let l = lauf(&mut tm, &mut b, None, &dateien(false)).expect("lauf");
        assert_eq!(
            l.ziehung,
            Ziehung {
                kind: s("h.pruef-1"),
                k: 1,
                max_laeufe: 8,
                rest: 7
            }
        );
        assert_eq!((l.rezept.as_str(), l.dateien, l.quellen), ("lib", 3, 2));
        let PruefErgebnis::Bestanden { nachweis, .. } = &l.ergebnis else {
            panic!("PASS erwartet: {:?}", l.ergebnis);
        };
        assert_eq!(nachweis, &format!("h.pruef-1:{}", l.dateistand.as_str()));
        let kind = tm.get("h.pruef-1").expect("kind");
        assert_eq!(kind.state, TaskState::Completed);
        assert_eq!(kind.parent_id.as_deref(), Some("h"));
        // F-E4: der Haupt-Task schliesst mit diesem Nachweis ab, nicht mit einem erfundenen
        let falsch = format!("h.pruef-1:{}", "0".repeat(64));
        assert!(abschluss(&mut tm, &[&falsch]).is_err());
        abschluss(&mut tm, &[nachweis]).expect("abschluss");
        assert!(tm.projection_matches_events().expect("proj"));
    }

    #[test]
    fn fail_liefert_die_ausgabe_des_compilers() {
        let (_d, mut tm) = manager();
        let mut b = broker_mit_gcc(&mut tm);
        let p = plan(&tm, &b, 8, vec![rezept("lib", &["src/*.c"])]);
        vorlegen(&mut tm, &p, true);
        let l = lauf(&mut tm, &mut b, Some("lib"), &dateien(true)).expect("lauf");
        let PruefErgebnis::Gescheitert {
            endzustand,
            ausgabe,
            ..
        } = &l.ergebnis
        else {
            panic!("FAIL erwartet: {:?}", l.ergebnis);
        };
        assert_eq!(*endzustand, TaskState::Failed);
        assert!(ausgabe.contains("src/b.c:1:1: error: FEHLER"), "{ausgabe}");
        let bericht = crate::diagnose::bericht(ausgabe, 20);
        assert!(bericht.contains("1 error"), "{bericht}");
        assert_eq!(tm.get(&l.ziehung.kind).expect("k").state, TaskState::Failed);
        // ohne PASS kein Abschluss des Haupt-Task
        assert!(abschluss(&mut tm, &[&format!("{}:{}", l.ziehung.kind, l.dateistand)]).is_err());
        // der naechste Lauf ist die zweite Ziehung
        let l2 = lauf(&mut tm, &mut b, None, &dateien(false)).expect("lauf 2");
        assert_eq!((l2.ziehung.kind.as_str(), l2.ziehung.k), ("h.pruef-2", 2));
        assert!(matches!(l2.ergebnis, PruefErgebnis::Bestanden { .. }));
    }

    #[test]
    fn ungueltiger_auftrag_kostet_keinen_lauf() {
        let (_d, mut tm) = manager();
        let mut b = broker_mit_gcc(&mut tm);
        let p = plan(
            &tm,
            &b,
            2,
            vec![rezept("lib", &["src/*.c"]), rezept("nur_a", &["src/a.c"])],
        );
        vorlegen(&mut tm, &p, true);
        let starts = b.starts;
        for (rezept, vorhanden, teil) in [
            (None, dateien(false), "mehrere Rezepte"),
            (Some("fehlt"), dateien(false), "steht nicht im Pruefplan"),
            (Some("lib"), Vec::new(), "keine Quelle"),
            (
                Some("lib"),
                vec![(s("src/a.c"), Vec::new())],
                "leer oder zu gross",
            ),
        ] {
            let e = lauf(&mut tm, &mut b, rezept, &vorhanden).expect_err(teil);
            assert!(e.grund.contains(teil), "{teil}: {}", e.grund);
            assert_eq!(e.ziehung, None);
        }
        assert_eq!(b.starts, starts);
        assert!(tm
            .list()
            .expect("list")
            .iter()
            .all(|t| t.parent_id.is_none()));
        // beide Laeufe sind noch da
        for k in 1..=2 {
            let l = lauf(&mut tm, &mut b, Some("nur_a"), &dateien(false)).expect("lauf");
            assert_eq!(l.ziehung.k, k);
        }
        let e = lauf(&mut tm, &mut b, Some("nur_a"), &dateien(false)).expect_err("verbraucht");
        assert!(e.grund.contains("verbraucht"), "{}", e.grund);
    }

    #[test]
    fn broker_anders_als_im_plan_kostet_keinen_lauf() {
        let (_d, mut tm) = manager();
        let mut b = broker_mit_gcc(&mut tm);
        let mut p = plan(&tm, &b, 8, vec![rezept("lib", &["src/*.c"])]);
        p.broker.konfig_sha256 = "f".repeat(64);
        vorlegen(&mut tm, &p, true);
        let e = lauf(&mut tm, &mut b, None, &dateien(false)).expect_err("W-8");
        assert!(e.grund.contains("Konfiguration"), "{}", e.grund);
        assert_eq!(e.ziehung, None);
        assert_eq!(b.starts, 0);
        assert!(tm.get("h.pruef-1").is_err());
    }

    #[test]
    fn ohne_erteilte_freigabe_kein_lauf() {
        let (_d, mut tm) = manager();
        let mut b = broker_mit_gcc(&mut tm);
        // kein Plan
        bis_ready(&mut tm, "h");
        tm.transition(
            "h",
            TaskState::Running,
            uebergang("arbeit"),
            &Principal::System,
        )
        .expect("running");
        let e = lauf(&mut tm, &mut b, None, &dateien(false)).expect_err("kein plan");
        assert!(e.grund.contains("kein Pruefplan"), "{}", e.grund);
        // vorgelegt, nicht entschieden
        let p = plan(&tm, &b, 8, vec![rezept("lib", &["src/*.c"])]);
        let aid = vorlegen(&mut tm, &p, false);
        let e = lauf(&mut tm, &mut b, None, &dateien(false)).expect_err("offen");
        assert!(e.grund.contains("wartet auf einen Menschen"), "{}", e.grund);
        // erteilt, dann zurueckgezogen (A-6)
        tm.decide(aid, true, &mensch()).expect("grant");
        tm.cancel_approval(aid, &mensch()).expect("cancel");
        let e = lauf(&mut tm, &mut b, None, &dateien(false)).expect_err("zurueck");
        assert!(e.grund.contains("CANCELLED"), "{}", e.grund);
        // neuer Plan (anderer Hash) ersetzt den alten, braucht eine eigene Freigabe (A-3)
        let p2 = plan(&tm, &b, 3, vec![rezept("lib", &["src/*.c"])]);
        assert_ne!(p2.sha256(), p.sha256());
        vorlegen(&mut tm, &p2, true);
        let l = lauf(&mut tm, &mut b, None, &dateien(false)).expect("lauf");
        assert_eq!((l.ziehung.k, l.ziehung.max_laeufe), (1, 3));
        assert!(b.starts > 0);
        assert!(tm.projection_matches_events().expect("proj"));
    }

    #[test]
    fn gescheiterte_ziehung_bricht_den_pruef_task_ab() {
        let (_d, mut tm) = manager();
        let mut b = broker_mit_gcc(&mut tm);
        let p = plan(&tm, &b, MAX_CHECK_RUNS, vec![rezept("lib", &["src/*.c"])]);
        vorlegen(&mut tm, &p, true);
        let frei = freigegebener_plan(&tm, "h").expect("frei");
        // W-6: Haupt-Task nicht mehr RUNNING, nachdem der Plan gelesen wurde
        tm.transition(
            "h",
            TaskState::Blocked,
            uebergang("warten"),
            &Principal::System,
        )
        .expect("blocked");
        let pr = b.programmnamen();
        let e = ausfuehren(
            &mut tm,
            "h",
            &frei,
            None,
            &dateien(false),
            &mut b,
            &pr,
            &info(),
            Fristen::default(),
            &AtomicBool::new(false),
            None,
        )
        .expect_err("W-6");
        assert!(e.grund.contains("keine Ziehung"), "{}", e.grund);
        assert_eq!(e.ziehung, None);
        assert_eq!(tm.get("h.pruef-1").expect("k").state, TaskState::Cancelled);
        assert_eq!(b.starts, 0);
        assert!(tm.projection_matches_events().expect("proj"));
    }

    #[test]
    fn broker_verloren_nach_der_ziehung() {
        let (_d, mut tm) = manager();
        let mut b = broker_mit_gcc(&mut tm);
        let p = plan(&tm, &b, 8, vec![rezept("lib", &["src/*.c"])]);
        vorlegen(&mut tm, &p, true);
        b.verloren_bei_start = Some(1);
        let e = lauf(&mut tm, &mut b, None, &dateien(false)).expect_err("verloren");
        assert!(e.grund.contains("Broker verloren"), "{}", e.grund);
        // der Lauf ist gezogen; den Pruef-Task klaert die Wiederherstellung, kein Abbruch hier
        let z = e.ziehung.expect("gezogen");
        assert_eq!((z.kind.as_str(), z.k), ("h.pruef-1", 1));
        assert_eq!(
            tm.get("h.pruef-1").expect("k").state,
            TaskState::RecoveryRequired
        );
    }

    /// Uhr des Event Store, von Hand gestellt.
    struct Uhr(std::sync::Arc<std::sync::atomic::AtomicI64>);

    impl proxy_store::Clock for Uhr {
        fn now_ms(&self) -> i64 {
            self.0.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    #[test]
    fn abgelaufener_plan() {
        let zeit = std::sync::Arc::new(std::sync::atomic::AtomicI64::new(1_765_400_000_000));
        let d = tempfile::tempdir().expect("tempdir");
        let store = proxy_store::Store::open_with_clock(
            &d.path().join("t.db"),
            Box::new(Uhr(std::sync::Arc::clone(&zeit))),
        )
        .expect("store");
        let mut tm = TaskManager::new(store).expect("tm");
        let b = broker_mit_gcc(&mut tm);
        let mut p = plan(&tm, &b, 8, vec![rezept("lib", &["src/*.c"])]);
        p.gueltig_bis_ms = tm.store().now_ms() + 1_000;
        vorlegen(&mut tm, &p, true);
        assert!(freigegebener_plan(&tm, "h").is_ok());
        zeit.fetch_add(1_000, std::sync::atomic::Ordering::SeqCst);
        let e = freigegebener_plan(&tm, "h").expect_err("abgelaufen");
        assert!(e.contains("abgelaufen"), "{e}");
    }

    /// Derselbe Plan erneut vorgelegt (gleicher Hash): es gilt die neueste Freigabe.
    #[test]
    fn erneut_vorgelegter_plan_nutzt_die_neueste_freigabe() {
        let (_d, mut tm) = manager();
        let mut b = broker_mit_gcc(&mut tm);
        let p = plan(&tm, &b, 8, vec![rezept("lib", &["src/*.c"])]);
        let alt = vorlegen(&mut tm, &p, true);
        tm.cancel_approval(alt, &mensch()).expect("cancel");
        let neu = vorlegen(&mut tm, &p, true);
        assert_ne!(alt, neu);
        assert_eq!(freigegebener_plan(&tm, "h").expect("frei").approval_id, neu);
        lauf(&mut tm, &mut b, None, &dateien(false)).expect("lauf");
    }

    #[test]
    fn bestandener_lauf_nur_zum_selben_dateistand() {
        let (_d, mut tm) = manager();
        let mut b = broker_mit_gcc(&mut tm);
        let p = plan(&tm, &b, 8, vec![rezept("lib", &["src/*.c"])]);
        vorlegen(&mut tm, &p, true);
        let frei = freigegebener_plan(&tm, "h").expect("frei");
        let l = lauf(&mut tm, &mut b, None, &dateien(false)).expect("lauf");
        assert_eq!(
            bestandener_lauf(&tm, "h", &frei, "lib", &l.dateistand).expect("q"),
            Some(format!("h.pruef-1:{}", l.dateistand.as_str()))
        );
        let anders = dateistand(&dateien(true));
        assert_eq!(
            bestandener_lauf(&tm, "h", &frei, "lib", &anders).expect("q"),
            None
        );
        assert_eq!(
            bestandener_lauf(&tm, "h", &frei, "x", &l.dateistand).expect("q"),
            None
        );
        // ein neuer Plan: alte Laeufe gelten nicht mehr
        let p2 = plan(&tm, &b, 3, vec![rezept("lib", &["src/*.c"])]);
        vorlegen(&mut tm, &p2, true);
        let frei2 = freigegebener_plan(&tm, "h").expect("frei");
        assert_eq!(
            bestandener_lauf(&tm, "h", &frei2, "lib", &l.dateistand).expect("q"),
            None
        );
    }

    #[test]
    fn fehlerfolge_zaehlt_gleiche_fehler_am_ende() {
        let (_d, mut tm) = manager();
        let mut b = broker_mit_gcc(&mut tm);
        let p = plan(&tm, &b, 8, vec![rezept("lib", &["src/*.c"])]);
        vorlegen(&mut tm, &p, true);
        let sha = p.sha256();
        assert_eq!(fehlerfolge(&tm, "h", &sha).expect("f"), None);
        let mut a_fehler = dateien(false);
        a_fehler[0].1 = b"int a(void){ FEHLER }".to_vec();
        let folge = |tm: &TaskManager| {
            fehlerfolge(tm, "h", &p.sha256())
                .expect("f")
                .map(|f| f.kinder)
                .unwrap_or_default()
        };
        lauf(&mut tm, &mut b, None, &dateien(true)).expect("1");
        assert_eq!(folge(&tm), vec![s("h.pruef-1")]);
        // gleicher Fehler: die Folge waechst
        lauf(&mut tm, &mut b, None, &dateien(true)).expect("2");
        assert_eq!(folge(&tm), vec![s("h.pruef-1"), s("h.pruef-2")]);
        // anderer Fehler (andere Datei) beginnt eine neue Folge
        lauf(&mut tm, &mut b, None, &a_fehler).expect("3");
        assert_eq!(folge(&tm), vec![s("h.pruef-3")]);
        lauf(&mut tm, &mut b, None, &a_fehler).expect("4");
        // ein Pruef-Task ohne Kette (etwa nach gescheiterter Ziehung) zaehlt nicht
        tm.create(
            "h.pruef-5",
            "ohne Kette",
            Some("h"),
            &[],
            &Principal::System,
        )
        .expect("ohne Kette");
        let l6 = lauf(&mut tm, &mut b, None, &a_fehler).expect("6");
        let l = kettenlaeufe(&tm, "h").expect("l");
        assert_eq!(l.len(), 5, "{l:?}");
        assert_eq!(
            (
                l[4].task.id.as_str(),
                l[4].k,
                l[4].max_laeufe,
                l[4].rezept.as_str()
            ),
            ("h.pruef-6", 5, 8, "lib")
        );
        assert_eq!(l[4].dateistand, l6.dateistand.as_str());
        assert_eq!(l[4].plan_sha256, sha.as_str());
        assert_eq!(
            folge(&tm),
            vec![s("h.pruef-3"), s("h.pruef-4"), s("h.pruef-6")]
        );
        // Folgen gelten je Plan
        let anderer = plan(&tm, &b, 3, vec![rezept("lib", &["src/*.c"])]);
        assert_eq!(fehlerfolge(&tm, "h", &anderer.sha256()).expect("f"), None);
        // PASS beendet jede Folge
        lauf(&mut tm, &mut b, None, &dateien(false)).expect("7");
        assert_eq!(fehlerfolge(&tm, "h", &sha).expect("f"), None);
    }

    // --- AP 4.E-b: Testschritt -------------------------------------------------------------

    fn rezept_mit_test(argumente: &[&str]) -> Rezept {
        Rezept {
            name: s("tests"),
            sprache: PlanSprache::C,
            dateien: vec![s("src/*.c"), s("include/*.h")],
            quellen: vec![s("src/*.c")],
            optionen: vec![s("-std=c11"), s("-Wall"), s("-Iinclude")],
            link_optionen: Vec::new(),
            ziel: PlanZiel::Programm(s("tests.exe")),
            abbildung: Vec::new(),
            einzeldateien: Vec::new(),
            testprogramme: None,
            beigaben: Vec::new(),
            test: Some(Testschritt {
                argumente: argumente.iter().map(|a| s(a)).collect(),
                wandzeit_s: 60,
            }),
        }
    }

    fn plan_v2(tm: &TaskManager, b: &TestBroker, max: u32) -> Pruefplan {
        plan_in_version(
            tm,
            b,
            max,
            vec![rezept_mit_test(&["--alle"])],
            crate::pruefplan::PLAN_VERSION_TEST,
        )
    }

    /// Aufzeichnung der Läufe des Prüflings im Testbroker.
    #[derive(Default)]
    struct Starts {
        argv: Vec<Vec<String>>,
    }

    /// Broker mit GCC und `pruefling`. Der Prüfling „läuft“ mit dem, was in der Ablage liegt:
    /// enthält es `TEST_ROT`, endet er mit Exit 1 und einer Assert-Meldung (die auch `PASS`
    /// enthält, B-8), sonst mit Exit 0.
    fn broker_mit_pruefling(
        tm: &mut TaskManager,
        ablage: &SpeicherAblage,
    ) -> (TestBroker, std::sync::Arc<std::sync::Mutex<Starts>>) {
        let mut b = broker_mit_gcc(tm);
        b.programme.push(s(PRUEFLING));
        let inhalt = ablage.inhalt();
        let starts = std::sync::Arc::new(std::sync::Mutex::new(Starts::default()));
        let st = starts.clone();
        b.einzellauf = Some(Box::new(move |a| {
            assert_eq!(a.programm.as_str(), PRUEFLING);
            st.lock().expect("starts").argv.push(a.argv.clone());
            let prog = inhalt.lock().expect("ablage").clone().unwrap_or_default();
            if String::from_utf8_lossy(&prog).contains("TEST_ROT") {
                (
                    1,
                    b"PASS: test_a\nsrc/b.c:3: test_b: Assertion `b() == 3' failed.\n".to_vec(),
                )
            } else {
                (0, b"2 Tests bestanden\n".to_vec())
            }
        }));
        (b, starts)
    }

    fn dateien_test(fehler: bool) -> Vec<(String, Vec<u8>)> {
        let mut d = dateien(false);
        if fehler {
            d[1].1 = b"int b(void){return 2;} /* TEST_ROT */".to_vec();
        }
        d
    }

    fn lauf_mit(
        tm: &mut TaskManager,
        b: &mut TestBroker,
        ablage: Option<&mut dyn PrueflingAblage>,
        vorhanden: &[(String, Vec<u8>)],
    ) -> Result<Prueflauf, PruefFehler> {
        let frei = freigegebener_plan(tm, "h").map_err(PruefFehler::vorher)?;
        let p = b.programmnamen();
        ausfuehren(
            tm,
            "h",
            &frei,
            None,
            vorhanden,
            b,
            &p,
            &info(),
            Fristen::default(),
            &AtomicBool::new(false),
            ablage,
        )
    }

    fn ereignis(tm: &TaskManager, task: &str, art: &str) -> Option<Value> {
        tm.store()
            .task_events(task)
            .expect("ev")
            .into_iter()
            .rev()
            .find(|e| e.kind == art)
            .map(|e| serde_json::from_str(&e.payload).expect("json"))
    }

    #[test]
    fn testschritt_pass_legt_ab_testet_und_schliesst_ab() {
        let (_d, mut tm) = manager();
        let mut ablage = SpeicherAblage::default();
        let (mut b, starts) = broker_mit_pruefling(&mut tm, &ablage);
        let p = plan_v2(&tm, &b, 8);
        vorlegen(&mut tm, &p, true);
        let l = lauf_mit(&mut tm, &mut b, Some(&mut ablage), &dateien_test(false)).expect("lauf");
        let PruefErgebnis::Bestanden { nachweis, test, .. } = &l.ergebnis else {
            panic!("PASS erwartet: {:?}", l.ergebnis);
        };
        assert_eq!(test.as_deref(), Some("h.pruef-1.test"));
        // Ablage: das gelinkte Programm, festgehalten mit Hash
        let prog = ablage
            .inhalt()
            .lock()
            .expect("a")
            .clone()
            .expect("abgelegt");
        assert!(prog.starts_with(b"MZ"));
        let abgelegt = ereignis(&tm, "h.pruef-1", PROGRAM_STORED_EVENT).expect("ev");
        assert_eq!(abgelegt["sha256"], Sha256Hex::von_bytes(&prog).as_str());
        assert_eq!(abgelegt["programm"], "tests.exe");
        assert_eq!(abgelegt["k"], 1);
        // genau ein Lauf des Prüflings mit den Argumenten des Plans
        assert_eq!(starts.lock().expect("s").argv, vec![vec![s("--alle")]]);
        // Test-Task und Prüf-Task abgeschlossen, Haupt-Task schließt mit dem Nachweis ab
        assert_eq!(
            tm.get("h.pruef-1.test").expect("t").state,
            TaskState::Completed
        );
        assert_eq!(tm.get("h.pruef-1").expect("p").state, TaskState::Completed);
        let start = ereignis(&tm, "h.pruef-1.test", "sandbox.angefordert").expect("start");
        assert_eq!(start["programm"], PRUEFLING);
        assert!(
            start["garantien"].to_string().contains("LaeufeGetrennt"),
            "{start}"
        );
        let ausgabe = ereignis(&tm, "h.pruef-1", "sandbox.test_ausgabe").expect("ausgabe");
        assert_eq!(
            (ausgabe["exit_code"].as_u64(), ausgabe["ende"].as_str()),
            (Some(0), Some("normal"))
        );
        abschluss(&mut tm, &[nachweis]).expect("abschluss");
        assert!(tm.projection_matches_events().expect("proj"));
    }

    /// B-8, B-14: Exit ≠ 0 ist FAIL, auch wenn die Ausgabe `PASS` enthält; ohne Test-PASS kein
    /// Abschluss. Der nächste Lauf ist `h.pruef-2` (Test-Tasks zählen nicht mit).
    #[test]
    fn testschritt_fail_liefert_die_testausgabe_und_keinen_abschluss() {
        let (_d, mut tm) = manager();
        let mut ablage = SpeicherAblage::default();
        let (mut b, _) = broker_mit_pruefling(&mut tm, &ablage);
        let p = plan_v2(&tm, &b, 8);
        vorlegen(&mut tm, &p, true);
        let l = lauf_mit(&mut tm, &mut b, Some(&mut ablage), &dateien_test(true)).expect("lauf");
        let PruefErgebnis::Gescheitert {
            endzustand,
            ausgabe,
            test,
            grund,
        } = &l.ergebnis
        else {
            panic!("FAIL erwartet: {:?}", l.ergebnis);
        };
        assert_eq!(*endzustand, TaskState::Failed);
        assert!(ausgabe.contains("Assertion `b() == 3' failed"), "{ausgabe}");
        assert!(grund.contains("Exit 1"), "{grund}");
        assert_eq!(
            test.as_ref(),
            Some(&TestFehlschlag {
                test_task: s("h.pruef-1.test"),
                ende: s("normal"),
                exit_code: 1
            })
        );
        assert_eq!(
            tm.get("h.pruef-1.test").expect("t").state,
            TaskState::Failed
        );
        assert_eq!(letzte_testausgabe(&tm, "h.pruef-1"), *ausgabe);
        assert!(abschluss(&mut tm, &[&format!("h.pruef-1:{}", l.dateistand)]).is_err());
        // korrigiert: zweite Ziehung, PASS
        let l2 = lauf_mit(&mut tm, &mut b, Some(&mut ablage), &dateien_test(false)).expect("2");
        assert_eq!((l2.ziehung.kind.as_str(), l2.ziehung.k), ("h.pruef-2", 2));
        let PruefErgebnis::Bestanden { nachweis, .. } = &l2.ergebnis else {
            panic!("PASS erwartet: {:?}", l2.ergebnis);
        };
        abschluss(&mut tm, &[nachweis]).expect("abschluss");
    }

    /// Plan Version 3 (AP 4.K-a): `libs/core/src` heißt im Bau `src`, `fest/f.h` kommt aus dem Plan.
    fn rezept_v3() -> Rezept {
        Rezept {
            dateien: vec![s("src/*.c"), s("fest/f.h"), s("fest/t.c")],
            quellen: vec![s("src/*.c"), s("fest/t.c")],
            abbildung: vec![crate::pruefplan::Abbildung {
                von: s("libs/core/src"),
                nach: s("src"),
            }],
            einzeldateien: Vec::new(),
            testprogramme: None,
            beigaben: vec![
                crate::pruefplan::Beigabe {
                    name: s("fest/f.h"),
                    inhalt: s("#define F 1\n"),
                },
                crate::pruefplan::Beigabe {
                    name: s("fest/t.c"),
                    inhalt: s("int t(void){return 0;}\n"),
                },
            ],
            ..rezept_mit_test(&["--alle"])
        }
    }

    /// KK-2.3 (AP 4.K-a): Compiler- und Testausgabe gehen mit den Pfaden des Arbeitsordners an das
    /// Modell; der Event Store behält die Ausgabe, wie sie kam. Beigaben kommen aus dem Plan.
    #[test]
    fn kk_2_3_ausgabe_mit_echten_pfaden_event_store_roh() {
        let (_d, mut tm) = manager();
        let mut ablage = SpeicherAblage::default();
        let (mut b, _) = broker_mit_pruefling(&mut tm, &ablage);
        let p = plan_in_version(
            &tm,
            &b,
            8,
            vec![rezept_v3()],
            crate::pruefplan::PLAN_VERSION_ABBILDUNG,
        );
        vorlegen(&mut tm, &p, true);
        // Übersetzungsfehler
        let l = lauf_mit(&mut tm, &mut b, Some(&mut ablage), &dateien(true)).expect("lauf");
        assert_eq!((l.dateien, l.quellen), (4, 3));
        let PruefErgebnis::Gescheitert { ausgabe, .. } = &l.ergebnis else {
            panic!("FAIL erwartet: {:?}", l.ergebnis);
        };
        assert!(
            ausgabe.contains("libs/core/src/b.c:1:1: error: FEHLER"),
            "{ausgabe}"
        );
        let roh = letzte_ausgabe(&tm, "h.pruef-1");
        assert!(roh.contains("src/b.c:1:1"), "{roh}");
        assert!(!roh.contains("libs/core"), "{roh}");
        // Testfehler
        let l = lauf_mit(&mut tm, &mut b, Some(&mut ablage), &dateien_test(true)).expect("lauf");
        let PruefErgebnis::Gescheitert { ausgabe, .. } = &l.ergebnis else {
            panic!("FAIL erwartet: {:?}", l.ergebnis);
        };
        assert!(
            ausgabe.contains("libs/core/src/b.c:3: test_b: Assertion"),
            "{ausgabe}"
        );
        let roh = letzte_testausgabe(&tm, "h.pruef-2");
        assert!(
            roh.contains("\nsrc/b.c:3: test_b") || roh.starts_with("src/b.c:3"),
            "{roh}"
        );
        // PASS mit Nachweis zum Dateistand der Kette, Beigaben eingeschlossen
        let l = lauf_mit(&mut tm, &mut b, Some(&mut ablage), &dateien_test(false)).expect("lauf");
        let PruefErgebnis::Bestanden { nachweis, .. } = &l.ergebnis else {
            panic!("PASS erwartet: {:?}", l.ergebnis);
        };
        let mut kette: Vec<_> = dateien(false).into_iter().take(2).collect();
        kette.push((s("fest/f.h"), b"#define F 1\n".to_vec()));
        kette.push((s("fest/t.c"), b"int t(void){return 0;}\n".to_vec()));
        assert_eq!(l.dateistand, crate::pruefplan::dateistand(&kette));
        abschluss(&mut tm, &[nachweis]).expect("abschluss");
    }

    /// B-12 zur Laufzeit und fehlende Ablage: kein Lauf, keine Ziehung.
    #[test]
    fn testschritt_ohne_ablage_oder_pruefling_zieht_nicht() {
        let (_d, mut tm) = manager();
        let mut ablage = SpeicherAblage::default();
        let (mut b, starts) = broker_mit_pruefling(&mut tm, &ablage);
        let p = plan_v2(&tm, &b, 8);
        vorlegen(&mut tm, &p, true);
        let e = lauf_mit(&mut tm, &mut b, None, &dateien_test(false)).expect_err("ohne Ablage");
        assert!(e.grund.contains("Ablageort"), "{}", e.grund);
        assert_eq!(e.ziehung, None);
        b.programme.retain(|p| p != PRUEFLING);
        let e = lauf_mit(&mut tm, &mut b, Some(&mut ablage), &dateien_test(false))
            .expect_err("ohne pruefling");
        assert!(e.grund.contains("kein Programm pruefling"), "{}", e.grund);
        assert_eq!(e.ziehung, None);
        assert!(tm.get("h.pruef-1").is_err(), "kein Pruef-Task angelegt");
        assert!(starts.lock().expect("s").argv.is_empty());
    }

    /// B-1, B-5: Passt die abgelegte Datei nicht zum Programm der Kette, startet kein Test.
    #[test]
    fn b5_abgelegt_ist_nicht_gelinkt_startet_keinen_test() {
        let (_d, mut tm) = manager();
        let mut ablage = SpeicherAblage::default();
        ablage.verfaelschen = true;
        let (mut b, starts) = broker_mit_pruefling(&mut tm, &ablage);
        let p = plan_v2(&tm, &b, 8);
        vorlegen(&mut tm, &p, true);
        let e =
            lauf_mit(&mut tm, &mut b, Some(&mut ablage), &dateien_test(false)).expect_err("Hash");
        assert!(e.grund.contains("SHA-256"), "{}", e.grund);
        assert_eq!(
            e.ziehung.map(|z| z.k),
            Some(1),
            "die Ziehung ist verbraucht"
        );
        assert_eq!(tm.get("h.pruef-1").expect("p").state, TaskState::Failed);
        assert!(tm.get("h.pruef-1.test").is_err(), "kein Test-Task");
        assert!(starts.lock().expect("s").argv.is_empty());
        assert!(tm.projection_matches_events().expect("proj"));
    }

    /// B-1, WT-5: Wird die Datei nach der Ablage ausgetauscht, startet der Test nicht; der
    /// Test-Task wird abgebrochen, ohne dass der Prüfling lief, der Prüf-Task scheitert.
    #[test]
    fn wt5_ausgetauschter_pruefling_startet_nicht() {
        let (_d, mut tm) = manager();
        let mut ablage = SpeicherAblage::default();
        ablage.danach_austauschen = true;
        let (mut b, starts) = broker_mit_pruefling(&mut tm, &ablage);
        let p = plan_v2(&tm, &b, 8);
        vorlegen(&mut tm, &p, true);
        let e = lauf_mit(&mut tm, &mut b, Some(&mut ablage), &dateien_test(false))
            .expect_err("ausgetauscht");
        assert!(e.grund.contains("seit der Ablage geaendert"), "{}", e.grund);
        assert_eq!(e.ziehung.map(|z| z.k), Some(1));
        // nie gelaufen: abgebrochen, nicht gescheitert
        assert_eq!(
            tm.get("h.pruef-1.test").expect("t").state,
            TaskState::Cancelled
        );
        assert_eq!(tm.get("h.pruef-1").expect("p").state, TaskState::Failed);
        assert!(starts.lock().expect("s").argv.is_empty(), "kein Start");
        assert!(tm.projection_matches_events().expect("proj"));
    }

    /// F-B3: Exit 0 reicht nicht, das Ende muss `normal` sein (z. B. nicht `wandzeit`).
    #[test]
    fn fb3_exit_0_ohne_normales_ende_ist_fail() {
        let (_d, mut tm) = manager();
        let mut ablage = SpeicherAblage::default();
        let (mut b, _) = broker_mit_pruefling(&mut tm, &ablage);
        b.ende_statt_normal = Some(Ende::Wandzeit);
        let p = plan_v2(&tm, &b, 8);
        vorlegen(&mut tm, &p, true);
        let l = lauf_mit(&mut tm, &mut b, Some(&mut ablage), &dateien_test(false)).expect("lauf");
        let PruefErgebnis::Gescheitert { test, grund, .. } = &l.ergebnis else {
            panic!("PASS trotz Ende wandzeit: {:?}", l.ergebnis);
        };
        let t = test
            .as_ref()
            .expect("Testlauf gescheitert, nicht die Kette");
        assert_eq!((t.ende.as_str(), t.exit_code), ("wandzeit", 0));
        assert!(grund.contains("Ende wandzeit, Exit 0"), "{grund}");
        assert_eq!(tm.get("h.pruef-1").expect("p").state, TaskState::Failed);
        // zählt für IK-2 als Testfehler
        assert!(!letzter_testlauf(&tm, "h.pruef-1").expect("t").bestanden());
        assert!(fehler_fingerabdruck(&tm, "h.pruef-1").is_some());
    }

    /// IK-2 mit Testläufen: gleiche Testfehler bilden eine Folge, ein Übersetzungsfehler dazwischen
    /// beendet sie (eigener Fingerabdruck).
    #[test]
    fn fehlerfolge_mit_testlaeufen() {
        let (_d, mut tm) = manager();
        let mut ablage = SpeicherAblage::default();
        let (mut b, _) = broker_mit_pruefling(&mut tm, &ablage);
        let p = plan_v2(&tm, &b, 8);
        vorlegen(&mut tm, &p, true);
        let sha = p.sha256();
        let mut lauf = |tm: &mut TaskManager, d: &[(String, Vec<u8>)]| {
            let l = lauf_mit(tm, &mut b, Some(&mut ablage), d).expect("lauf");
            assert!(matches!(l.ergebnis, PruefErgebnis::Gescheitert { .. }));
        };
        let folge = |tm: &TaskManager| {
            fehlerfolge(tm, "h", &sha)
                .expect("f")
                .map(|f| f.kinder)
                .unwrap_or_default()
        };
        lauf(&mut tm, &dateien_test(true));
        lauf(&mut tm, &dateien_test(true));
        assert_eq!(folge(&tm), ["h.pruef-1", "h.pruef-2"]);
        let t = letzter_testlauf(&tm, "h.pruef-2").expect("Testlauf");
        assert_eq!((t.ende.as_str(), t.exit_code), ("normal", 1));
        assert!(!t.bestanden());
        assert_eq!(
            fehler_fingerabdruck(&tm, "h.pruef-2"),
            Some(crate::diagnose::test_fingerabdruck("normal", 1, &t.ausgabe))
        );
        lauf(&mut tm, &dateien(true));
        assert_eq!(
            folge(&tm),
            ["h.pruef-3"],
            "Übersetzungsfehler beendet die Folge"
        );
        assert_eq!(letzter_testlauf(&tm, "h.pruef-3"), None);
        lauf(&mut tm, &dateien_test(true));
        assert_eq!(folge(&tm), ["h.pruef-4"]);
    }

    /// Ein Test-Task aus einer Testziehung läuft nur als Prüfling; ein normaler Einzellauf
    /// startet keinen Prüfling über eine Testziehung (B-1, B-3).
    #[test]
    fn testziehung_nur_fuer_den_pruefling() {
        use crate::harness::tests::lauf_mit as einzel;
        use crate::harness::{im_sandbox_ausfuehren, pruefling_starten};
        let (_d, mut tm) = manager();
        let ablage = SpeicherAblage::default();
        let (mut b, _) = broker_mit_pruefling(&mut tm, &ablage);
        let p = plan_v2(&tm, &b, 8);
        let aid = vorlegen(&mut tm, &p, true);
        // Prüf-Task mit bestandener Kette, Test-Task über die Testziehung READY
        let sys = Principal::System;
        tm.create("h.pruef-1", "p", Some("h"), &[], &sys)
            .expect("c");
        for z in [
            TaskState::Analyzing,
            TaskState::Planning,
            TaskState::AwaitingApproval,
        ] {
            tm.transition("h.pruef-1", z, uebergang("x"), &sys)
                .expect("z");
        }
        tm.draw_check_run("h.pruef-1", aid, "x", &sys)
            .expect("Ziehung");
        tm.transition("h.pruef-1", TaskState::Running, uebergang("k"), &sys)
            .expect("r");
        tm.transition("h.pruef-1", TaskState::Validating, uebergang("k"), &sys)
            .expect("v");
        tm.create("h.pruef-1.test", "t", Some("h.pruef-1"), &[], &sys)
            .expect("c");
        for z in [
            TaskState::Analyzing,
            TaskState::Planning,
            TaskState::AwaitingApproval,
        ] {
            tm.transition("h.pruef-1.test", z, uebergang("x"), &sys)
                .expect("z");
        }
        tm.record(
            "h.pruef-1",
            PROGRAM_STORED_EVENT,
            json!({ "pruefplan_sha256": p.sha256().as_str(), "k": 1, "rezept": "tests",
                    "programm": "t.exe", "sha256": "a".repeat(64), "groesse": 1 }),
            &sys,
        )
        .expect("abgelegt");
        tm.draw_test_run("h.pruef-1.test", "tests", "x", &sys)
            .expect("Testziehung");
        let ab = AtomicBool::new(false);
        // normaler Einzellauf mit der Testziehung: abgelehnt
        let e = im_sandbox_ausfuehren(
            &mut tm,
            "h.pruef-1.test",
            &mut b,
            &einzel(crate::harness::tests::JOB),
            &info(),
            &ab,
        )
        .expect_err("kein Einzellauf");
        assert!(e.to_string().contains("Testlaeufe"), "{e}");
        // anderes Programm als der Prüfling: abgelehnt
        let e = pruefling_starten(
            &mut tm,
            "h.pruef-1.test",
            &mut b,
            &einzel(crate::harness::tests::JOB),
            &info(),
            &ab,
        )
        .expect_err("nur pruefling");
        assert!(e.to_string().contains("nur pruefling"), "{e}");
        // ein normaler READY-Task ist keine Testziehung
        bis_ready(&mut tm, "n");
        let mut l = einzel(crate::harness::tests::JOB);
        l.programm = Programmname::neu(PRUEFLING).expect("name");
        let e = pruefling_starten(&mut tm, "n", &mut b, &l, &info(), &ab)
            .expect_err("keine Testziehung");
        assert!(e.to_string().contains("Testziehung"), "{e}");
        assert_eq!(b.starts, 0);
    }

    /// Rezept der Version 5: `unit/test_*.c` sind eigene Testprogramme.
    fn rezept_v5() -> Rezept {
        let beigabe = |name: &str, inhalt: &str| crate::pruefplan::Beigabe {
            name: s(name),
            inhalt: s(inhalt),
        };
        let mut r = rezept_mit_test(&[]);
        r.dateien = vec![
            s("src/*.c"),
            s("unit/*.c"),
            s("include/*.h"),
            s("huelle.h"),
            s("alle.c"),
        ];
        r.quellen = vec![s("src/*.c"), s("alle.c")];
        r.beigaben = vec![
            beigabe("huelle.h", "#include PROGRAMM_DATEI\n"),
            beigabe("alle.c", "#include \"programme.inc\"\n"),
        ];
        r.testprogramme = Some(crate::pruefplan::Testprogramme {
            muster: vec![s("unit/test_*.c")],
            huelle: s("huelle.h"),
            einzeln: vec![s("src/*.c"), s("alle.c")],
        });
        r
    }

    /// MA-03: Ein bestandener Lauf mit nur einem Testprogramm belegt das Rezept nicht: Er heißt
    /// anders, und der Abschlusswächter lehnt ihn als Nachweis ab. Der ganze Lauf danach genügt.
    #[test]
    fn einzelnes_testprogramm_ist_kein_nachweis_fuer_das_rezept() {
        let (_d, mut tm) = manager();
        let mut ablage = SpeicherAblage::default();
        let (mut b, starts) = broker_mit_pruefling(&mut tm, &ablage);
        let p = plan_in_version(
            &tm,
            &b,
            8,
            vec![rezept_v5()],
            crate::pruefplan::PLAN_VERSION_TESTPROGRAMME,
        );
        vorlegen(&mut tm, &p, true);
        let mut d = dateien(false);
        for t in ["unit/test_a.c", "unit/test_b.c"] {
            d.push((s(t), b"int main(void) { return 0; }\n".to_vec()));
        }
        let mut lauf = |tm: &mut TaskManager, programm: Option<&str>| {
            let frei = freigegebener_plan(tm, "h").expect("frei");
            let pr = b.programmnamen();
            ausfuehren(
                tm,
                "h",
                &frei,
                Laufwahl {
                    rezept: None,
                    testprogramm: programm,
                },
                &d,
                &mut b,
                &pr,
                &info(),
                Fristen::default(),
                &AtomicBool::new(false),
                Some(&mut ablage),
            )
        };
        // Unbekanntes Testprogramm: kein Lauf, keine Ziehung
        let e = lauf(&mut tm, Some("unit/test_c.c")).expect_err("unbekannt");
        assert!(
            e.ziehung.is_none() && e.grund.contains("test_c"),
            "{}",
            e.grund
        );
        assert_eq!(pruef_tasks(&tm, "h").expect("tasks").len(), 0);

        let l = lauf(&mut tm, Some("unit/test_b.c")).expect("lauf");
        assert_eq!(l.rezept, "tests:unit/test_b.c");
        assert_eq!(l.testprogramm.as_deref(), Some("unit/test_b.c"));
        let PruefErgebnis::Bestanden { nachweis, .. } = &l.ergebnis else {
            panic!("PASS erwartet: {:?}", l.ergebnis);
        };
        let kette = &kettenlaeufe(&tm, "h").expect("laeufe")[0];
        assert_eq!(kette.rezept, "tests:unit/test_b.c");
        let frei = freigegebener_plan(&tm, "h").expect("frei");
        assert_eq!(
            bestandener_lauf(&tm, "h", &frei, "tests", &l.dateistand).expect("lesen"),
            None
        );
        assert_eq!(
            bestandener_lauf(&tm, "h", &frei, &l.rezept, &l.dateistand).expect("lesen"),
            Some(nachweis.clone())
        );
        abschluss(&mut tm, &[nachweis]).expect_err("kein Abschluss mit einem Einzeltest");
        assert_ne!(tm.get("h").expect("h").state, TaskState::Completed);

        let l = lauf(&mut tm, None).expect("lauf");
        assert_eq!((l.rezept.as_str(), l.ziehung.k), ("tests", 2));
        assert_eq!(l.testprogramm, None);
        let PruefErgebnis::Bestanden { nachweis, .. } = &l.ergebnis else {
            panic!("PASS erwartet: {:?}", l.ergebnis);
        };
        abschluss(&mut tm, &[nachweis]).expect("abschluss");
        assert_eq!(starts.lock().expect("s").argv.len(), 2);
        assert!(tm.projection_matches_events().expect("proj"));
    }

    /// ADR-043: Ein Programmstart zieht aus seiner eigenen Zählung und belegt nichts. Ohne
    /// Testprogramm gibt es keinen, und seine Ziehung trägt keinen Lauf des ganzen Rezepts.
    #[test]
    fn programmstart_mit_eigener_zaehlung() {
        let (_d, mut tm) = manager();
        let mut ablage = SpeicherAblage::default();
        let (mut b, _) = broker_mit_pruefling(&mut tm, &ablage);
        let version = crate::pruefplan::PLAN_VERSION_TESTPROGRAMME;
        let mut p = plan_in_version(&tm, &b, 1, vec![rezept_v5()], version);
        p.max_starts = Some(3);
        vorlegen(&mut tm, &p, true);
        let mut d = dateien(false);
        d.push((
            s("unit/test_a.c"),
            b"int main(void) { return 0; }\n".to_vec(),
        ));
        let mut lauf = |tm: &mut TaskManager, start: bool, programm: Option<&str>| {
            let mut frei = freigegebener_plan(tm, "h").expect("frei");
            frei.start = start;
            let pr = b.programmnamen();
            ausfuehren(
                tm,
                "h",
                &frei,
                Laufwahl {
                    rezept: None,
                    testprogramm: programm,
                },
                &d,
                &mut b,
                &pr,
                &info(),
                Fristen::default(),
                &AtomicBool::new(false),
                Some(&mut ablage),
            )
        };
        let e = lauf(&mut tm, true, None).expect_err("ganzes Rezept");
        assert!(
            e.ziehung.is_none() && e.grund.contains("Testprogramm"),
            "{}",
            e.grund
        );
        assert_eq!(pruef_tasks(&tm, "h").expect("tasks").len(), 0);

        for k in 1..=2 {
            let l = lauf(&mut tm, true, Some("unit/test_a.c")).expect("start");
            assert_eq!((l.ziehung.k, l.ziehung.max_laeufe), (k, 3));
            assert_eq!(l.rezept, "tests:unit/test_a.c");
            let PruefErgebnis::Bestanden { nachweis, .. } = &l.ergebnis else {
                panic!("PASS erwartet: {:?}", l.ergebnis);
            };
            let frei = freigegebener_plan(&tm, "h").expect("Freigabe bleibt");
            assert_eq!(
                bestandener_lauf(&tm, "h", &frei, &l.rezept, &l.dateistand).expect("lesen"),
                None
            );
            abschluss(&mut tm, &[nachweis]).expect_err("kein Nachweis");
        }
        // Die Ziehung eines Starts genügt für ein Testprogramm, nicht für das ganze Rezept.
        let (kind, aid) = ("h.pruef-9", freigegebener_plan(&tm, "h").expect("frei"));
        tm.create(kind, "Start", Some("h"), &[], &Principal::System)
            .expect("create");
        for z in [
            TaskState::Analyzing,
            TaskState::Planning,
            TaskState::AwaitingApproval,
        ] {
            tm.transition(kind, z, uebergang("x"), &Principal::System)
                .expect("schritt");
        }
        tm.draw_program_start(kind, aid.approval_id, None, "Start", &Principal::System)
            .expect("ziehung");
        let z = tm.ready_draw(kind).expect("lesen").expect("ziehung");
        let f = Fristen::default();
        let tabelle = p.tabelle_version;
        for (programm, gut) in [(Some("unit/test_a.c"), true), (None, false)] {
            let a = rezept_v5()
                .auftrag_einzeln(&d, programm, f.schritt, Some(f.kette))
                .expect("auftrag");
            let r = crate::pruefplan::ziehung_pruefen(&tm, &z, &a, &info(), tabelle);
            match r {
                Ok((name, _)) => assert!(gut, "{name}"),
                Err(g) => assert!(!gut && g.contains("ganzes Rezept"), "{g}"),
            }
        }
        tm.transition(
            kind,
            TaskState::Cancelled,
            uebergang("x"),
            &Principal::System,
        )
        .expect("abbrechen");
        let e = lauf(&mut tm, true, Some("unit/test_a.c")).expect_err("verbraucht");
        assert!(e.grund.contains("all 3 program starts"), "{}", e.grund);

        let l = lauf(&mut tm, false, None).expect("lauf");
        assert_eq!((l.rezept.as_str(), l.ziehung.k), ("tests", 1));
        let PruefErgebnis::Bestanden { nachweis, .. } = &l.ergebnis else {
            panic!("PASS erwartet: {:?}", l.ergebnis);
        };
        abschluss(&mut tm, &[nachweis]).expect("abschluss");
        assert!(tm.projection_matches_events().expect("proj"));
    }

    /// MA-03: Ein bestandener Einzellauf zwischen zwei gleichen Fehlern beendet die Folge nicht; ein
    /// gescheiterter zählt mit.
    #[test]
    fn fehlerfolge_mit_einzellaeufen() {
        let (_d, mut tm) = manager();
        let mut ablage = SpeicherAblage::default();
        let (mut b, _) = broker_mit_pruefling(&mut tm, &ablage);
        let p = plan_in_version(
            &tm,
            &b,
            8,
            vec![rezept_v5()],
            crate::pruefplan::PLAN_VERSION_TESTPROGRAMME,
        );
        vorlegen(&mut tm, &p, true);
        let mut d = dateien(false);
        d.push((
            s("unit/test_a.c"),
            b"int main(void) { return 0; }\n".to_vec(),
        ));
        d.push((s("unit/test_b.c"), b"int main(void) { FEHLER }\n".to_vec()));
        for (programm, folge) in [
            (None, 1),
            (Some("unit/test_a.c"), 1),
            (None, 2),
            (Some("unit/test_a.c"), 2),
            (Some("unit/test_b.c"), 3),
        ] {
            let frei = freigegebener_plan(&tm, "h").expect("frei");
            let pr = b.programmnamen();
            let l = ausfuehren(
                &mut tm,
                "h",
                &frei,
                Laufwahl {
                    rezept: None,
                    testprogramm: programm,
                },
                &d,
                &mut b,
                &pr,
                &info(),
                Fristen::default(),
                &AtomicBool::new(false),
                Some(&mut ablage),
            )
            .expect("lauf");
            assert_eq!(
                matches!(l.ergebnis, PruefErgebnis::Bestanden { .. }),
                programm == Some("unit/test_a.c"),
                "{:?}",
                l.ergebnis
            );
            let f = fehlerfolge(&tm, "h", &p.sha256())
                .expect("f")
                .expect("Folge");
            assert_eq!(f.kinder.len(), folge, "{programm:?}: {f:?}");
        }
    }

    #[test]
    fn testprogramm_lesen_nennt_die_art_des_fehlers() {
        let d = vec![(s("unit/test_a.c"), b"x".to_vec())];
        assert_eq!(
            testprogramm_lesen(&rezept_v5(), &d, "test_a").as_deref(),
            Ok("unit/test_a.c")
        );
        let e = testprogramm_lesen(&rezept_v5(), &d, "test_z").expect_err("unbekannt");
        assert_eq!(e.art, Fehlerart::TestUnbekannt);
        assert!(e.text.contains("vorhanden: test_a"), "{e}");
        let e = testprogramm_lesen(&rezept_mit_test(&[]), &d, "test_a").expect_err("ohne");
        assert_eq!(e.art, Fehlerart::OhneTestprogramme);
    }

    /// ADR-049: Plan mit einem Pruefkommando und ein Broker, dessen Shell `modell` ist.
    fn kommandolage(
        max: u32,
        modell: crate::testbroker::ShellModell,
    ) -> (tempfile::TempDir, TaskManager, TestBroker, ShellOrt) {
        let (d, mut tm) = manager();
        let mut b = broker_mit_gcc(&mut tm);
        b.shell = Some(modell);
        let mut r = rezept("tests", &[]);
        r.sprache = PlanSprache::Kommando(Kommandorezept {
            text: s("cargo test --offline"),
            wandzeit_s: 60,
        });
        r.dateien.clear();
        r.optionen.clear();
        let p = plan_in_version(&tm, &b, max, vec![r], 7);
        vorlegen(&mut tm, &p, true);
        let basis = d.path().join("kopien");
        std::fs::create_dir(&basis).expect("basis");
        let ort = ShellOrt {
            kopie_basis: basis,
            pfade: Vec::new(),
        };
        (d, tm, b, ort)
    }

    fn kommando_los(
        tm: &mut TaskManager,
        b: &mut TestBroker,
        ort: Option<&ShellOrt>,
        inhalt: &str,
    ) -> Result<Prueflauf, PruefFehler> {
        let frei = freigegebener_plan(tm, "h").expect("frei");
        let programme = b.programmnamen();
        ausfuehren_mit(
            tm,
            "h",
            &frei,
            None,
            &[
                (s("src/lib.rs"), inhalt.as_bytes().to_vec()),
                (s("Cargo.toml"), b"[package]".to_vec()),
            ],
            b,
            &programme,
            &info(),
            Fristen::default(),
            &AtomicBool::new(false),
            None,
            Werkzeugorte {
                shell: ort,
                ..Default::default()
            },
        )
    }

    /// ADR-049: Das Pruefkommando laeuft in einer frischen Kopie mit genau den genannten Dateien; bestanden
    /// zaehlt als Nachweis fuer Rezept und Dateistand, gescheitert wie ein Testlauf.
    #[test]
    fn pruefkommando_in_frischer_kopie() {
        let basis = std::sync::Arc::new(std::sync::Mutex::new(std::path::PathBuf::new()));
        let b2 = basis.clone();
        let (_d, mut tm, mut b, ort) = kommandolage(
            4,
            Box::new(move |a| {
                let k = Projektkopie::unter(&b2.lock().expect("basis"), a.kopie_id.clone());
                assert!(!k.quelle().join("spur").exists(), "Kopie nicht frisch");
                std::fs::write(k.quelle().join("spur"), "x").expect("spur");
                assert!(k.quelle().join("Cargo.toml").is_file());
                let t = std::fs::read(k.quelle().join("src/lib.rs")).expect("lib.rs");
                let skript = String::from_utf8_lossy(&a.skript).into_owned();
                assert!(skript.ends_with("cargo test --offline\r\n"), "{skript}");
                (u32::from(t == b"kaputt") * 101, t)
            }),
        );
        *basis.lock().expect("basis") = ort.kopie_basis.clone();
        let l = kommando_los(&mut tm, &mut b, Some(&ort), "gut").expect("lauf");
        assert!(
            matches!(l.ergebnis, PruefErgebnis::Bestanden { .. }),
            "{l:?}"
        );
        assert_eq!((l.dateien, l.rezept.as_str()), (2, "tests"));
        let t = tm.get("h.pruef-1").expect("t");
        assert_eq!(t.state, TaskState::Completed);
        let laeufe = kettenlaeufe(&tm, "h").expect("laeufe");
        assert_eq!(laeufe[0].dateistand, l.dateistand.as_str());
        assert!(fehler_fingerabdruck(&tm, "h.pruef-1").is_none());
        for n in 2..=3 {
            let l = kommando_los(&mut tm, &mut b, Some(&ort), "kaputt").expect("lauf");
            assert!(
                matches!(&l.ergebnis, PruefErgebnis::Gescheitert { test: Some(t), ausgabe, .. }
                    if t.exit_code == 101 && ausgabe == "kaputt"),
                "{l:?}"
            );
            assert!(fehler_fingerabdruck(&tm, &format!("h.pruef-{n}")).is_some());
        }
        // Ende durch eine Grenze ist auch mit Exit 0 kein Nachweis
        b.shell_ende = Some(crate::protokoll::Ende::Wandzeit);
        let l = kommando_los(&mut tm, &mut b, Some(&ort), "gut").expect("lauf");
        assert!(matches!(l.ergebnis, PruefErgebnis::Gescheitert { .. }));
        // Kontingent verbraucht: kein weiterer Lauf, keine Kopie bleibt
        freigegebener_plan(&tm, "h").expect_err("verbraucht");
        assert_eq!(b.shell_auftraege.len(), 4);
        assert_eq!(
            std::fs::read_dir(&ort.kopie_basis).expect("basis").count(),
            0
        );
        assert!(tm.projection_matches_events().expect("rebuild"));
    }

    /// Ohne Ort der Kopien wird nichts gezogen; ohne Shell im Broker besteht nichts.
    #[test]
    fn pruefkommando_ohne_shell() {
        let (_d, mut tm, mut b, ort) = kommandolage(2, Box::new(|_| (0, Vec::new())));
        let f = kommando_los(&mut tm, &mut b, None, "gut").expect_err("kein Ort");
        assert!(f.ziehung.is_none(), "{f:?}");
        assert!(kettenlaeufe(&tm, "h").expect("laeufe").is_empty());
        // Lehnt erst der Broker ab, scheitert der Lauf und zaehlt; bestanden ist er nie
        b.shell = None;
        let f = kommando_los(&mut tm, &mut b, Some(&ort), "gut").expect_err("keine Shell");
        assert!(f.ziehung.is_some(), "{f:?}");
        assert!(tm.get("h.pruef-1").expect("t").state != TaskState::Completed);
        assert_eq!(
            std::fs::read_dir(&ort.kopie_basis).expect("basis").count(),
            0
        );
    }

    /// Geht der Broker im Pruefkommando verloren, gilt der Lauf als ungewiss, nicht als bestanden.
    #[test]
    fn pruefkommando_mit_verlorenem_broker() {
        let (_d, mut tm, mut b, ort) = kommandolage(2, Box::new(|_| (0, Vec::new())));
        b.verloren_bei_start = Some(b.starts + 1);
        let f = kommando_los(&mut tm, &mut b, Some(&ort), "gut").expect_err("verloren");
        assert!(f.ziehung.is_some(), "{f:?}");
        assert_eq!(
            tm.get("h.pruef-1").expect("t").state,
            TaskState::RecoveryRequired
        );
    }
}
