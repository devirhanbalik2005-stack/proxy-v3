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
//! Das Einlesen der Dateien gehört nicht hierher (siehe [`crate::pruefplan`]): der Aufrufer prüft
//! Links und Grenzen beim Lesen und übergibt Namen relativ zum Arbeitsordner.

use std::sync::atomic::AtomicBool;
use std::time::Duration;

use proxy_tasks::{
    ApprovalStatus, CheckStatus, Evidence, Principal, Task, TaskManager, TaskState,
    TransitionInput, FILE_STATE_EVIDENCE, RECIPE_EVIDENCE,
};
use serde_json::Value;

use crate::gcc::{auftrag_pruefen, gcc_kette_ausfuehren};
use crate::harness::{BrokerInfo, HarnessFehler, SandboxDienst};
use crate::protokoll::{JobId, Programmname, Sha256Hex};
use crate::pruefplan::{dateistand, Pruefplan, Rezept};

/// Name des Nachweises für die gebaute Kette (Referenz: Kettenkennung).
pub const BUILD_NACHWEIS: &str = "build";
/// Frist je Schritt, wenn der Aufrufer nichts anderes angibt [Annahme: reicht für eine Quelle].
pub const STANDARD_SCHRITT: Duration = Duration::from_secs(300);
/// Gesamtfrist je Kette, wenn der Aufrufer nichts anderes angibt.
pub const STANDARD_KETTE: Duration = Duration::from_secs(20 * 60);
/// Präfix der Prüf-Tasks: `<haupt>.pruef-<n>`.
pub const KIND_PRAEFIX: &str = ".pruef-";

/// Der zuletzt vorgelegte Prüfplan eines Haupt-Task mit seiner erteilten Freigabe.
#[derive(Debug, Clone)]
pub struct Freigegeben {
    pub plan: Pruefplan,
    pub approval_id: i64,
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
    },
    /// FAIL: die Kette ist gescheitert; der Prüf-Task steht in `endzustand`.
    Gescheitert {
        grund: String,
        endzustand: TaskState,
        /// Auszug der Ausgabe des gescheiterten Schritts (leer, wenn es keinen gibt).
        ausgabe: String,
    },
}

/// Ein durchgeführter Prüflauf.
#[derive(Debug, Clone)]
pub struct Prueflauf {
    pub ziehung: Ziehung,
    pub rezept: String,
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

/// Liest den zuletzt vorgelegten Prüfplan von `haupt` und die Freigabe seines Gegenstands. Fehler,
/// wenn es keinen Plan gibt, die Freigabe nicht erteilt (oder verbraucht, abgelehnt, zurückgezogen)
/// oder der Plan abgelaufen ist.
pub fn freigegebener_plan(tm: &TaskManager, haupt: &str) -> Result<Freigegeben, String> {
    let vorgelegt = tm
        .check_plan(haupt)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("fuer {haupt} ist kein Pruefplan vorgelegt"))?;
    let plan: Pruefplan = serde_json::from_value(vorgelegt.plan)
        .map_err(|e| format!("vorgelegter Pruefplan ungueltig: {e}"))?;
    if plan.sha256().as_str() != vorgelegt.sha256 {
        return Err("vorgelegter Pruefplan passt nicht zu seinem Hash".into());
    }
    let gegenstand = plan.gegenstand();
    let approval_id = tm
        .store()
        .task_events(haupt)
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|e| e.kind == "approval.requested")
        .filter_map(|e| serde_json::from_str::<Value>(&e.payload).ok())
        .filter(|p| p["subject"].as_str() == Some(gegenstand.as_str()))
        .filter_map(|p| p["approval_id"].as_i64())
        .next_back()
        .ok_or_else(|| format!("keine Freigabe fuer {gegenstand} angefordert"))?;
    let a = tm.approval(approval_id).map_err(|e| e.to_string())?;
    match a.status {
        ApprovalStatus::Granted => {}
        ApprovalStatus::Pending => {
            return Err(format!(
                "Pruefplan-Freigabe {approval_id} wartet auf einen Menschen"
            ))
        }
        ApprovalStatus::Consumed => {
            return Err(format!(
                "alle {} Laeufe der Pruefplan-Freigabe {approval_id} sind verbraucht",
                plan.max_laeufe
            ))
        }
        s => {
            return Err(format!(
                "Pruefplan-Freigabe {approval_id} ist {}",
                s.as_str()
            ))
        }
    }
    if tm.store().now_ms() >= plan.gueltig_bis_ms {
        return Err(format!("Pruefplan {} ist abgelaufen", plan.sha256()));
    }
    Ok(Freigegeben { plan, approval_id })
}

/// Rezept nach Namen; ohne Namen das einzige Rezept des Plans.
pub fn rezept_waehlen<'a>(plan: &'a Pruefplan, name: Option<&str>) -> Result<&'a Rezept, String> {
    let namen = || {
        plan.rezepte
            .iter()
            .map(|r| r.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    match name {
        Some(n) => plan
            .rezept(n)
            .ok_or_else(|| format!("Rezept {n:?} steht nicht im Pruefplan ({})", namen())),
        None if plan.rezepte.len() == 1 => Ok(&plan.rezepte[0]),
        None => Err(format!(
            "der Pruefplan hat mehrere Rezepte, eines waehlen: {}",
            namen()
        )),
    }
}

/// Nächste freie Kennung `<haupt>.pruef-<n>`.
fn kind_kennung(tm: &TaskManager, haupt: &str) -> Result<String, String> {
    let alle = tm.list().map_err(|e| e.to_string())?;
    let praefix = format!("{haupt}{KIND_PRAEFIX}");
    let mut n = alle.iter().filter(|t| t.id.starts_with(&praefix)).count() + 1;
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
            .find(|e| e.kind == "sandbox.kette_begonnen");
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
/// wenn der letzte Lauf mit Kette mit Compiler-Fehlern scheiterte. Läufe ohne Kette zählen nicht;
/// ein bestandener, anders gescheiterter oder aus einem anderen Plan gezogener Lauf beendet die
/// Folge.
pub fn fehlerfolge(
    tm: &TaskManager,
    haupt: &str,
    plan_sha256: &Sha256Hex,
) -> Result<Option<Fehlerfolge>, String> {
    let mut folge: Option<Fehlerfolge> = None;
    for l in kettenlaeufe(tm, haupt)?.into_iter().rev() {
        let fp = if l.task.state == TaskState::Failed && l.plan_sha256 == plan_sha256.as_str() {
            crate::diagnose::fingerabdruck(&crate::diagnose::zerlegen(&letzte_ausgabe(
                tm, &l.task.id,
            )))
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
/// abgeglichenen Brokers.
#[allow(clippy::too_many_arguments)]
pub fn ausfuehren(
    tm: &mut TaskManager,
    haupt: &str,
    frei: &Freigegeben,
    rezept: Option<&str>,
    vorhanden: &[(String, Vec<u8>)],
    dienst: &mut dyn SandboxDienst,
    programme: &[Programmname],
    broker: &BrokerInfo,
    fristen: Fristen,
    abbruch: &AtomicBool,
) -> Result<Prueflauf, PruefFehler> {
    // 1. ohne Ziehung: Rezept, Auftrag, Broker (W-8)
    let r = rezept_waehlen(&frei.plan, rezept).map_err(PruefFehler::vorher)?;
    let a = r
        .auftrag(vorhanden, fristen.schritt, Some(fristen.kette))
        .map_err(PruefFehler::vorher)?;
    auftrag_pruefen(&a, programme).map_err(PruefFehler::vorher)?;
    frei.plan
        .broker_pruefen(broker, dienst.garantien().tabelle_version)
        .map_err(PruefFehler::vorher)?;
    let stand = dateistand(&a.dateien);

    // 2. Prüf-Task anlegen und ziehen
    let sys = Principal::System;
    let kind = kind_kennung(tm, haupt).map_err(PruefFehler::vorher)?;
    tm.create(
        &kind,
        &format!("Prueflauf {}", r.name),
        Some(haupt),
        &[],
        &sys,
    )
    .map_err(|e| PruefFehler::vorher(format!("Pruef-Task nicht angelegt: {e}")))?;
    for z in [
        TaskState::Analyzing,
        TaskState::Planning,
        TaskState::AwaitingApproval,
    ] {
        if let Err(e) = tm.transition(&kind, z, uebergang(format!("Prueflauf {}", r.name)), &sys) {
            let grund = format!("Pruef-Task {kind}: {e}");
            abbrechen(tm, &kind, &grund);
            return Err(PruefFehler::vorher(grund));
        }
    }
    let draw = match tm.draw_check_run(
        &kind,
        frei.approval_id,
        &format!("Prueflauf {} (Pruefplan {})", r.name, frei.plan.sha256()),
        &sys,
    ) {
        Ok((_, d)) => d,
        Err(e) => {
            let grund = format!("keine Ziehung: {e}");
            let ziehung_fehlt = grund.clone();
            tm.transition(&kind, TaskState::Cancelled, uebergang(ziehung_fehlt), &sys)
                .map_err(|e2| PruefFehler::vorher(format!("{grund}; Abbruch: {e2}")))?;
            return Err(PruefFehler::vorher(grund));
        }
    };
    let ziehung = Ziehung {
        kind: kind.clone(),
        k: draw.k,
        max_laeufe: draw.max_runs,
    };

    // 3. Kette
    match gcc_kette_ausfuehren(tm, &kind, dienst, &a, programme, broker, abbruch) {
        Ok(bericht) => {
            // 4. PASS mit Nachweis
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
                        "Prueflauf {}/{}: Rezept {} gebaut (GCC {})",
                        draw.k, draw.max_runs, r.name, bericht.gcc_version
                    ),
                    evidence: vec![
                        nachweis(BUILD_NACHWEIS, bericht.kette_id.as_str()),
                        nachweis(FILE_STATE_EVIDENCE, stand.as_str()),
                        nachweis(RECIPE_EVIDENCE, &r.name),
                    ],
                    ..Default::default()
                },
                &sys,
            )
            .map_err(|e| PruefFehler {
                grund: format!("Pruef-Task {kind} nicht abgeschlossen: {e}"),
                ziehung: Some(ziehung.clone()),
            })?;
            Ok(Prueflauf {
                ziehung,
                rezept: r.name.clone(),
                dateistand: stand.clone(),
                dateien: a.dateien.len(),
                quellen: a.quellen.len(),
                ergebnis: PruefErgebnis::Bestanden {
                    kette_id: bericht.kette_id,
                    gcc_version: bericht.gcc_version,
                    nachweis: format!("{kind}:{}", stand.as_str()),
                },
            })
        }
        Err(HarnessFehler::Kette { grund, endzustand }) => Ok(Prueflauf {
            rezept: r.name.clone(),
            dateistand: stand,
            dateien: a.dateien.len(),
            quellen: a.quellen.len(),
            ergebnis: PruefErgebnis::Gescheitert {
                ausgabe: letzte_ausgabe(tm, &kind),
                grund,
                endzustand,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gcc::tests::broker_mit_gcc;
    use crate::harness::tests::{bis_ready, info, manager, mensch};
    use crate::pruefplan::{BrokerBindung, PlanSprache, PlanZiel};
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
            test: None,
        }
    }

    fn plan(tm: &TaskManager, b: &TestBroker, max: u32, rezepte: Vec<Rezept>) -> Pruefplan {
        let jetzt = tm.store().now_ms();
        let p = Pruefplan {
            version: 1,
            projekt: s("clib"),
            arbeitsordner: s("/w/clib"),
            rezepte,
            max_laeufe: max,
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
                max_laeufe: 8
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
}
