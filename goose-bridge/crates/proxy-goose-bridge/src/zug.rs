//! AP 4.G, G-V5 (Plan `ap4/AP4_4G_PLAN.md`, D-G4, D-G5, D-G7): ein Zug von Goose für einen Task.
//!
//! [`zug`] setzt Goose für eine verknüpfte Sitzung zusammen: Bridge (Policy als erster Inspector,
//! keine Plugin-Hooks, Hinweis und Stop-Gate als P-B-Operationen), die Erweiterungen `developer`,
//! `proxy_verify`, `proxy_index` und `proxy_knowledge`, und als Provider den
//! [`crate::modell::ProfilProvider`] der gewählten Stufe. Dann läuft genau ein Zug. Endet er mit
//! einem bestandenen Stop-Gate (`goose.stop_gate` mit `PASS` in diesem Zug), schließt der Task mit
//! den Nachweisen `pruefplan` ab (F-E4); sonst bleibt der Zustand, wie Goose und das Gate ihn
//! hinterlassen.
//!
//! Vor dem Zug ([`zug_pruefen`], RM-7): die Sitzung ist mit genau diesem Task verknüpft, der Task
//! ist freigegeben und läuft (`RUNNING`), der Arbeitsordner ist der der Sitzung (auch in Goose und
//! im Prüfplan). Dann der Goose-Ordner und sein Vorlagenordner (AP 4.H, D-H5,
//! [`crate::verdichtung`]). Danach Routing ([`stufe_waehlen`], D-G7) und die Identität des Servers
//! (RM-2), dann die Vorlagen und Werte der Verdichtung aus dem Kontext des Servers (IK-1b, D-H4)
//! und Auftrag und Budget der Schicht, die nach einer Verdichtung neu geladen wird (IK-1c, H-V4,
//! [`crate::kontext`]; ein zu kleiner Kontext ist ein Fehler).
//! Schlägt eine Prüfung fehl, startet kein Zug und der Task-Zustand bleibt.
//!
//! AP 4.I, I-V4: Derselbe Ablauf trägt den PLAN-Zug ([`crate::planung`]); was je Zugart verschieden
//! ist (Prüfung vor dem Zug, Erweiterungen, Nachricht, Prüfdienst), steht in [`Zugart`] und
//! `Zugteile`. Ein Workflow-Task mit Arbeitsplan bekommt keinen Ausführungszug (er läuft nur
//! Schritt für Schritt).
//!
//! AP 4.I, I-V6: Auch der Schritt-Zug ([`crate::ablauf`]) läuft über denselben Ablauf, mit der
//! Plan-Schicht des Schritts; ein Schritt-Task bekommt keinen Ausführungszug (sein Abschluss braucht
//! den Nachweis `schritt`). RM-7 prüft den Prüfplan des Inhabers ([`crate::pruefung::inhaber`]).
//!
//! AP 4.J-a, J-V1 (Plan `ap4/AP4_4J_PLAN.md`, D-J2, ADR-026): Jeder Zug schreibt
//! [`EREIGNIS_ZUG`] mit `phase: beginn` unmittelbar vor der ersten Nachricht an Goose und, wenn er
//! regulär endet, `phase: ende` mit dem [`Ausgang`]. Ein Beginn ohne Ende derselben Sitzung heißt:
//! unterbrochen ([`letzter_zug`]).
//!
//! Den Broker bekommt [`zug`] als [`BrokerZugang`]: gestartet wird er nur im Programm
//! `proxy-goose` über `proxy_sandbox::launcher` (G-4 präzisiert); die Bibliothek startet keine
//! Prozesse.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::StreamExt;
use goose::agents::{
    AgentEvent, ExtensionConfig, GoosePlatform, SessionConfig, StateMachineServices,
    StateMachineServicesConfig, TurnSettings,
};
use goose::config::PermissionManager;
use goose::conversation::message::{Message, MessageContent, MessageErrorKind};
use goose::session::SessionManager;
use oi_kit_providers::base::Provider;
use proxy_diagnostics::{Schritt, Status};
use proxy_models::{Antwort, Herkunft, Wahl};
use proxy_policy::fs::FsCheck;
use proxy_sandbox::prueflauf::Fristen;
use proxy_tasks::{CheckStatus, Evidence, Principal, TaskState, TransitionInput};
use rmcp::model::Role;
use serde_json::{json, Value};

use crate::abbildung::Sitzung;
use crate::grundanweisung;
use crate::modell::{
    routing_festhalten, server_pruefen, stufe_erfragen, Modellzugang, Protokoll, EREIGNIS_AUFRUF,
    PROPS_FRIST,
};
use crate::originale::{self, Grund, Zugnachricht, EREIGNIS_ORIGINALE};
use crate::pruefung::{BrokerZugang, EREIGNIS_TOR};
use crate::spur::{messen, messen_sync};
use crate::steuerung::Zugsteuerung;
use crate::Bridge;

/// Name der Erweiterung mit den Datei-Werkzeugen von Goose.
pub const DEVELOPER: &str = "developer";

/// AP 4.J, J-V1 (Plan `ap4/AP4_4J_PLAN.md`, D-J2): Beginn und Ende jedes Zuges am Task
/// (`phase` = `beginn` oder `ende`, `session_id`, `zugart`; zum Beginn `stufe`, zum Ende `ausgang`
/// und `tor`). Ein Beginn ohne Ende derselben Sitzung heißt: der Zug wurde unterbrochen
/// ([`letzter_zug`]). Nur Ereignisse, kein Zustandswechsel; keine Inhalte.
pub const EREIGNIS_ZUG: &str = "goose.zug";

/// Wie ein Zug endete (Feld `ausgang` des Endes von [`EREIGNIS_ZUG`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ausgang {
    /// Das Stop-Gate hat in diesem Zug zuletzt `PASS` entschieden.
    GatePass,
    /// Das Stop-Gate hat in diesem Zug zuletzt anders als `PASS` entschieden.
    GateFail,
    /// Der Zug endete ohne Entscheidung des Stop-Gate.
    OhneGate,
    /// Goose hat den Zug wegen einer Grenze beendet (`ResourceExhausted`, etwa `--max-schritte`).
    Grenze,
    /// Fehler im Strom von Goose.
    Fehler,
    /// Diese Sitzung hat im Zug eine Planänderung verlangt, oder der Task wurde im Zug
    /// abgebrochen (`CANCELLED`).
    Planaenderung,
    /// Der Koordinator (I-V12) oder die Frist (AP 4.K-a, `frist` im Ereignis) hat den Zug an Goose
    /// abgebrochen.
    Abgebrochen,
}

impl Ausgang {
    /// Alle Ausgänge.
    pub const ALLE: [Ausgang; 7] = [
        Ausgang::GatePass,
        Ausgang::GateFail,
        Ausgang::OhneGate,
        Ausgang::Grenze,
        Ausgang::Fehler,
        Ausgang::Planaenderung,
        Ausgang::Abgebrochen,
    ];

    /// Name im Ereignis.
    pub fn als_str(self) -> &'static str {
        match self {
            Ausgang::GatePass => "gate_pass",
            Ausgang::GateFail => "gate_fail",
            Ausgang::OhneGate => "ohne_gate",
            Ausgang::Grenze => "grenze",
            Ausgang::Fehler => "fehler",
            Ausgang::Planaenderung => "planaenderung",
            Ausgang::Abgebrochen => "abgebrochen",
        }
    }

    /// Ausgang aus seinem Namen.
    pub fn aus_str(s: &str) -> Option<Ausgang> {
        Ausgang::ALLE.into_iter().find(|a| a.als_str() == s)
    }
}

impl Zugart {
    /// Name im Ereignis [`EREIGNIS_ZUG`].
    pub fn als_str(self) -> &'static str {
        match self {
            Zugart::Ausfuehrung => "ausfuehrung",
            Zugart::Plan => "plan",
            Zugart::Schritt => "schritt",
        }
    }
}

/// Der letzte Zug einer Sitzung eines Task, wie der Event Store ihn kennt ([`letzter_zug`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Zugstand {
    /// Folgenummer des Beginns.
    pub beginn: i64,
    /// Zugart wie im Ereignis.
    pub zugart: String,
    /// Folgenummer des Endes; ohne: unterbrochen.
    pub ende: Option<i64>,
    /// Ausgang laut Ende (ohne Ende oder unbekannter Name: keiner).
    pub ausgang: Option<Ausgang>,
}

impl Zugstand {
    /// Der Zug hat begonnen und kein Ende im Event Store.
    pub fn unterbrochen(&self) -> bool {
        self.ende.is_none()
    }
}

/// J-V1: Der letzte Zug der Sitzung `session_id` am Task `task_id` (ohne Zug: `None`). Ein Ende
/// gehört zum letzten Beginn davor; ein Beginn ohne folgendes Ende ist ein unterbrochener Zug.
pub fn letzter_zug(
    tm: &proxy_tasks::TaskManager,
    task_id: &str,
    session_id: &str,
) -> Result<Option<Zugstand>, String> {
    let mut stand: Option<Zugstand> = None;
    for e in tm.store().task_events(task_id).map_err(|e| e.to_string())? {
        if e.kind != EREIGNIS_ZUG {
            continue;
        }
        let p = e.payload_value().map_err(|e| e.to_string())?;
        if p["session_id"].as_str() != Some(session_id) {
            continue;
        }
        match p["phase"].as_str() {
            Some("beginn") => {
                stand = Some(Zugstand {
                    beginn: e.seq,
                    zugart: p["zugart"].as_str().unwrap_or_default().to_owned(),
                    ende: None,
                    ausgang: None,
                });
            }
            Some("ende") => {
                if let Some(s) = stand.as_mut().filter(|s| s.ende.is_none()) {
                    s.ende = Some(e.seq);
                    s.ausgang = p["ausgang"].as_str().and_then(Ausgang::aus_str);
                }
            }
            _ => {}
        }
    }
    Ok(stand)
}

/// Was ein Zug braucht.
#[derive(Debug, Clone)]
pub struct Zugangaben {
    pub task_id: String,
    pub session_id: String,
    /// Arbeitsordner, den der Aufrufer erwartet; muss der der Sitzung sein (RM-7).
    pub arbeitsordner: PathBuf,
    /// Nachricht an das Modell; leer: der Auftrag aus `proxy-goose aufgabe anlegen` (AP 4.K-a,
    /// [`zugauftrag`]).
    pub auftrag: String,
    /// Höchstens so viele Schritte ohne Benutzer (Goose `max_turns`); ohne: Goose-Standard.
    pub max_schritte: Option<u32>,
    /// `clib_registry.json` für `proxy_knowledge` (ohne: `NOT_SUPPORTED`).
    pub registry: Option<String>,
    /// Goose-Ordner (`umgebung::goose_wurzel`).
    pub goose_wurzel: PathBuf,
}

/// Ergebnis eines Zuges.
#[derive(Debug, Clone)]
pub struct Zugergebnis {
    pub wahl: Wahl,
    /// Texte des Modells (sichtbare Antworten).
    pub antworten: Vec<String>,
    /// Notizen an den Benutzer (etwa vom Stop-Gate).
    pub notizen: Vec<String>,
    /// MA-08: vom Modell geänderte Dateien ohne Nachweis ([`crate::pruefung::ungeprueft`]).
    pub nicht_geprueft: Vec<String>,
    /// Letzte Entscheidung des Stop-Gate in diesem Zug (`goose.stop_gate`).
    pub tor: Option<Value>,
    /// Modellaufrufe in diesem Zug (`goose.modell_aufruf`, auch die Frage an den Entscheider).
    pub modell_aufrufe: usize,
    /// Zustand des Task nach dem Zug.
    pub zustand: TaskState,
    /// Der Zug hat den Task mit Nachweis abgeschlossen.
    pub abgeschlossen: bool,
    /// AP 4.K-a, K-V4: Die Frist hat den Zug beendet.
    pub frist_abgelaufen: bool,
}

fn gleicher_ordner(a: &Path, b: &Path) -> bool {
    a == b
}

/// Art eines Zuges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zugart {
    /// Ausführungszug: Task `RUNNING`, ohne Arbeitsplan (AP 4.G).
    Ausfuehrung,
    /// PLAN-Zug (AP 4.I, I-V4): Task ohne Eltern-Task in `CREATED`, `ANALYZING` oder `PLANNING`,
    /// keine offene oder erteilte Freigabe eines früheren Arbeitsplans.
    Plan,
    /// Schritt-Zug (AP 4.I, I-V6, [`crate::ablauf`]): Schritt-Task `RUNNING`, aus der
    /// Arbeitsplan-Freigabe seines Workflow gezogen, Workflow-Task `RUNNING`.
    Schritt,
}

/// RM-7: Sitzung mit genau diesem Task verknüpft, Task `RUNNING`, Arbeitsordner wie in der
/// Sitzung (und im Prüfplan, falls einer vorgelegt ist). Gibt die Sitzung zurück.
pub fn zug_pruefen<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    angaben: &Zugangaben,
) -> Result<Sitzung, String> {
    zug_pruefen_als(bridge, angaben, Zugart::Ausfuehrung)
}

/// Zustand des Task für die Zugart `art` (RM-7; AP 4.I, I-V4).
pub(crate) fn zustand_pruefen(
    tm: &mut proxy_tasks::TaskManager,
    task_id: &str,
    art: Zugart,
) -> Result<(), String> {
    // AP 4.J-b, J-V7: der System-Task trägt nur Einträge, er wird nie bearbeitet
    if task_id == crate::gedaechtnis::SYSTEM_TASK {
        return Err(format!(
            "task {task_id} is reserved for the project knowledge of the proxy: no turn, no work \
             plan"
        ));
    }
    let task = tm.get(task_id).map_err(|e| e.to_string())?;
    let plan = tm.work_plan(task_id).map_err(|e| e.to_string())?;
    match art {
        Zugart::Ausfuehrung => {
            if task.state != TaskState::Running {
                return Err(format!(
                    "task {task_id} is {}; a turn needs an approved task in RUNNING",
                    task.state.as_str()
                ));
            }
            if let Some(wp) = plan {
                return Err(format!(
                    "task {task_id} has a work plan (version {}): it runs step by step, not in \
                     one turn",
                    wp.version
                ));
            }
            // AP 4.I, I-V6: ein Schritt läuft nur als Schritt-Zug (Abschluss mit Nachweis `schritt`)
            if let Some(z) = tm
                .plan_draw(task_id)
                .map_err(|e| e.to_string())?
                .filter(|z| z.step.is_some())
            {
                return Err(format!(
                    "task {task_id} is a step of the work plan of {}: run `proxy-goose schritt \
                     --task {}`",
                    z.workflow, z.workflow
                ));
            }
        }
        Zugart::Schritt => {
            if task.state != TaskState::Running {
                return Err(format!(
                    "step task {task_id} is {}; a step turn needs it in RUNNING",
                    task.state.as_str()
                ));
            }
            let z = tm
                .plan_draw(task_id)
                .map_err(|e| e.to_string())?
                .filter(|z| z.step.is_some())
                .ok_or_else(|| format!("task {task_id} was not drawn as a step of a work plan"))?;
            if task.parent_id.as_deref() != Some(z.workflow.as_str()) {
                return Err(format!(
                    "step task {task_id} is not a child of its workflow {}",
                    z.workflow
                ));
            }
            let wf = tm.get(&z.workflow).map_err(|e| e.to_string())?;
            if wf.state != TaskState::Running {
                return Err(format!(
                    "workflow {} is {}; a step turn needs it in RUNNING",
                    z.workflow,
                    wf.state.as_str()
                ));
            }
        }
        Zugart::Plan => {
            if let Some(eltern) = &task.parent_id {
                return Err(format!(
                    "task {task_id} is a child task of {eltern}: only a top-level task is planned"
                ));
            }
            if !matches!(
                task.state,
                TaskState::Created | TaskState::Analyzing | TaskState::Planning
            ) {
                return Err(format!(
                    "task {task_id} is {}; a PLAN turn needs a task in CREATED, ANALYZING or \
                     PLANNING",
                    task.state.as_str()
                ));
            }
            if let Some(wp) = plan {
                let a = tm.approval(wp.approval_id).map_err(|e| e.to_string())?;
                if matches!(
                    a.status,
                    proxy_tasks::ApprovalStatus::Pending | proxy_tasks::ApprovalStatus::Granted
                ) {
                    return Err(format!(
                        "the approval {} of work plan version {} is {}: withdraw it before \
                         planning again",
                        a.id,
                        wp.version,
                        a.status.as_str()
                    ));
                }
            }
        }
    }
    Ok(())
}

/// Wie [`zug_pruefen`], für die Zugart `art`.
pub fn zug_pruefen_als<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    angaben: &Zugangaben,
    art: Zugart,
) -> Result<Sitzung, String> {
    let sitzung = bridge.innen.sitzung(&angaben.session_id).ok_or_else(|| {
        format!(
            "session {} is not linked to a proxy task",
            angaben.session_id
        )
    })?;
    if sitzung.task_id != angaben.task_id {
        return Err(format!(
            "session {} belongs to task {}, not to task {}",
            angaben.session_id, sitzung.task_id, angaben.task_id
        ));
    }
    // AP 4.I-b, I-V11: eine Strang-Sitzung arbeitet in ihrer Kopie; Angaben und Prüfplan nennen
    // den Hauptordner (logisch)
    let logisch = bridge.logischer_ordner(&sitzung);
    if !gleicher_ordner(&logisch, &angaben.arbeitsordner) {
        return Err(format!(
            "working directory {:?} is not the one of session {} ({:?})",
            angaben.arbeitsordner, angaben.session_id, logisch
        ));
    }
    bridge
        .mit_ablage(|a| -> Result<(), String> {
            let tm = a.tm();
            zustand_pruefen(tm, &angaben.task_id, art)?;
            // AP 4.I, I-V6: ein Schritt-Task baut mit dem Prüfplan seines Workflow
            let haupt = crate::pruefung::inhaber(tm, &angaben.task_id)?.haupt;
            crate::projekt::ort_pruefen(tm, &haupt)?;
            if let Some(p) = tm.check_plan(&haupt).map_err(|e| e.to_string())? {
                let ordner = p.plan["arbeitsordner"].as_str().unwrap_or_default();
                if !gleicher_ordner(Path::new(ordner), &logisch) {
                    return Err(format!(
                        "the check plan of task {haupt} builds in {ordner:?}, not in the working \
                         directory of session {}",
                        angaben.session_id
                    ));
                }
            }
            Ok(())
        })
        .ok_or("event store not available")??;
    Ok(sitzung)
}

/// RM-7 ganz: [`zug_pruefen`] und die Goose-Sitzung (vorhanden im Goose-Ordner, Arbeitsordner
/// wie in der Verknüpfung). Die Befehlszeile prüft so, bevor sie den Broker startet.
pub async fn sitzung_pruefen<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    angaben: &Zugangaben,
) -> Result<Sitzung, String> {
    sitzung_pruefen_als(bridge, angaben, Zugart::Ausfuehrung).await
}

/// Wie [`sitzung_pruefen`], für die Zugart `art`.
pub async fn sitzung_pruefen_als<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    angaben: &Zugangaben,
    art: Zugart,
) -> Result<Sitzung, String> {
    let sitzung = zug_pruefen_als(bridge, angaben, art)?;
    let sm = SessionManager::new(angaben.goose_wurzel.join("data"));
    let goose_sitzung = sm
        .get_session(&angaben.session_id, false)
        .await
        .map_err(|e| format!("Goose session {}: {e}", angaben.session_id))?;
    if !gleicher_ordner(&goose_sitzung.working_dir, &sitzung.arbeitsordner) {
        return Err(format!(
            "Goose session {} works in {:?}, not in the linked working directory {:?}",
            angaben.session_id, goose_sitzung.working_dir, sitzung.arbeitsordner
        ));
    }
    Ok(sitzung)
}

/// D-G7: Regel zuerst; ohne Regel fragt der lokale Entscheider (S1-Server, vorher dessen
/// Identität, RM-2), sonst die Standardstufe. Die Wahl steht als `goose.routing` im Event Store.
pub async fn stufe_waehlen(
    zugang: &Modellzugang,
    rolle: &str,
    auftrag: &str,
    task_id: &str,
    protokoll: &Protokoll,
) -> Result<Wahl, String> {
    let profile = zugang.profile();
    let antwort: Result<String, String> = if profile.regel(rolle).is_some() {
        Err(String::new())
    } else {
        match profile.entscheider() {
            None => Err(String::new()),
            Some((_, s1)) => match server_pruefen(s1, zugang.umgebung(), PROPS_FRIST).await {
                Err(e) => Err(e),
                Ok(_) => match zugang.entscheider(task_id, Arc::clone(protokoll)) {
                    None => Err(String::new()),
                    Some(Err(e)) => Err(e),
                    Some(Ok(ent)) => {
                        stufe_erfragen(&ent, &s1.modell_alias, &profile.optionen(), auftrag).await
                    }
                },
            },
        }
    };
    let wahl = match &antwort {
        Ok(a) => profile.waehlen(rolle, Antwort::Wahl(a)),
        Err(e) if e.is_empty() => profile.waehlen(rolle, Antwort::Keine),
        Err(e) => profile.waehlen(rolle, Antwort::Fehler(e)),
    }?;
    routing_festhalten(protokoll, rolle, &wahl)?;
    Ok(wahl)
}

/// Höchste Folgenummer im Event Store (Beginn eines Zuges).
pub(crate) fn letzte_folge<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
) -> Result<i64, String> {
    bridge
        .mit_ablage(|a| {
            a.tm()
                .store()
                .events()
                .map(|e| e.last().map(|e| e.seq).unwrap_or(0))
                .map_err(|e| e.to_string())
        })
        .ok_or("event store not available")?
}

/// Ereignisse `art` des Task seit `seit` (Folgenummer).
pub(crate) fn ereignisse_seit<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    task_id: &str,
    art: &str,
    seit: i64,
) -> Result<Vec<Value>, String> {
    bridge
        .mit_ablage(|a| {
            a.tm()
                .store()
                .task_events(task_id)
                .map_err(|e| e.to_string())
                .map(|liste| {
                    liste
                        .into_iter()
                        .filter(|e| e.seq > seit && e.kind == art)
                        .filter_map(|e| e.payload_value().ok())
                        .collect()
                })
        })
        .ok_or("event store not available")?
}

/// Nach einem `PASS` des Gate in diesem Zug: `RUNNING` → `VALIDATING` → `COMPLETED` mit einem
/// Nachweis `pruefplan` je Rezept (die Prüfung macht `proxy-tasks`, F-E4). AP 4.K-d, V3: mit
/// Warnungen des Gate `COMPLETED_WITH_WARNINGS`.
fn abschliessen<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    task_id: &str,
    nachweise: &[String],
) -> Result<(), String> {
    let belege: Vec<Evidence> = nachweise
        .iter()
        .map(|n| Evidence {
            check: proxy_tasks::CHECK_PLAN_EVIDENCE.to_owned(),
            status: CheckStatus::Passed,
            reference: n.clone(),
        })
        .collect();
    bridge
        .mit_ablage(|a| {
            let sys = Principal::System;
            let warnungen = crate::pruefung::torwarnungen(a.tm(), task_id)?;
            let ziel = if warnungen.is_empty() {
                TaskState::Completed
            } else {
                TaskState::CompletedWithWarnings
            };
            a.tm()
                .atomic(|t| {
                    t.transition(
                        task_id,
                        TaskState::Validating,
                        TransitionInput {
                            reason: "proxy-goose zug: stop gate passed".into(),
                            ..Default::default()
                        },
                        &sys,
                    )?;
                    t.transition(
                        task_id,
                        ziel,
                        TransitionInput {
                            reason: "proxy-goose zug: passed check runs of the current files"
                                .into(),
                            evidence: belege.clone(),
                            warnings: warnungen.clone(),
                            ..Default::default()
                        },
                        &sys,
                    )?;
                    Ok(())
                })
                .map_err(|e| format!("task {task_id} not completed: {e}"))
        })
        .ok_or("event store not available")?
}

/// Zustand des Task.
pub(crate) fn zustand<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    task_id: &str,
) -> Result<TaskState, String> {
    bridge
        .mit_ablage(|a| {
            a.tm()
                .get(task_id)
                .map(|t| t.state)
                .map_err(|e| e.to_string())
        })
        .ok_or("event store not available")?
}

/// Werkzeuge von Goose `developer`, die eine Proxy-Sitzung anbietet.
///
/// AP 4.K-d, V2: `shell` fehlt. Es ist in jeder Proxy-Sitzung gesperrt; in der Messung K2 rief das
/// Modell es trotzdem in 68 von 90 Läufen auf. Die Sperre in
/// [`crate::abbildung::werkzeugregel`] bleibt und gilt auch, wenn ein Aufruf den Inspector auf
/// anderem Weg erreicht.
pub const DEVELOPER_WERKZEUGE: [&str; 4] = ["edit", "read_image", "tree", "write"];

/// Die Erweiterungen einer Proxy-Sitzung.
pub fn erweiterungen() -> Vec<ExtensionConfig> {
    erweiterungen_mit_frist(None)
}

/// AP 4.I-b, I-V12 (R-B6): wie [`erweiterungen`], mit einer Frist in Sekunden für `proxy_verify`
/// (ohne: die Frist von Goose für eingebaute Erweiterungen).
pub fn erweiterungen_mit_frist(build_frist: Option<u64>) -> Vec<ExtensionConfig> {
    vec![
        ExtensionConfig::Platform {
            name: DEVELOPER.to_owned(),
            description: String::new(),
            display_name: None,
            bundled: None,
            available_tools: DEVELOPER_WERKZEUGE.map(str::to_owned).to_vec(),
        },
        crate::pruefung::erweiterung_mit_frist(build_frist),
        crate::dateien::erweiterung(),
        crate::lesewerkzeuge::erweiterung_index(),
        crate::lesewerkzeuge::erweiterung_wissen(),
    ]
}

/// Was je Zugart verschieden ist.
pub(crate) struct Zugteile {
    /// AP 4.J, J-V1: Art des Zuges (im Ereignis [`EREIGNIS_ZUG`]).
    pub(crate) art: Zugart,
    /// Erweiterungen der Goose-Sitzung für diesen Zug.
    pub(crate) erweiterungen: Vec<ExtensionConfig>,
    /// Nachricht an das Modell.
    pub(crate) nachricht: String,
    /// Prüfdienst für `proxy_verify` und das Stop-Gate.
    pub(crate) pruefung: Pruefquelle,
    /// AP 4.I, I-V6: Schritt des Arbeitsplans für die Plan-Schicht (nur im Schritt-Zug).
    pub(crate) plan: Option<proxy_context::PlanSchritt>,
    /// AP 4.I-b, I-V12: Stufe, die der Koordinator vor der Runde gewählt hat (Slots und
    /// Kontextgröße, F-P7); ohne: Routing wie bisher ([`stufe_waehlen`]).
    pub(crate) wahl: Option<Wahl>,
    /// AP 4.I-b, I-V12: Abbruch des Zuges an Goose (Planänderung in einem anderen Strang).
    pub(crate) abbruch: Option<tokio_util::sync::CancellationToken>,
    /// AP 4.K-a, K-V4: Frist und Mitschrift.
    pub(crate) steuerung: Zugsteuerung,
}

/// Woher der Prüfdienst eines Zuges kommt (AP 4.I-b, I-V10).
pub(crate) enum Pruefquelle {
    /// Kein Prüfdienst (PLAN-Zug).
    Keine,
    /// Eigener Broker: der Zug meldet einen Prüfdienst nur für seine Sitzung an.
    Eigen(Box<dyn BrokerZugang>),
    /// Der Aufrufer hat einen Prüfdienst für diese Sitzung angemeldet
    /// ([`Bridge::pruefung_fuer`], ein Broker für mehrere Züge eines Prozesses).
    Gemeinsam,
}

/// Ergebnis von [`goose_zug`].
pub(crate) struct Rohzug {
    pub(crate) wahl: Wahl,
    /// Folgenummer vor dem Zug (Ereignisse danach gehören zum Zug).
    pub(crate) beginn: i64,
    pub(crate) antworten: Vec<String>,
    pub(crate) notizen: Vec<String>,
    /// MA-08: siehe [`Zugergebnis::nicht_geprueft`].
    pub(crate) nicht_geprueft: Vec<String>,
    /// Fehler im Strom von Goose (der Zug brach ab).
    pub(crate) fehler: Option<String>,
    /// AP 4.K-a, K-V4: Die Frist hat den Zug beendet ([`Zugsteuerung::frist`]).
    pub(crate) frist_abgelaufen: bool,
}

/// Meldung an den Benutzer, wenn die Frist einen Zug beendet hat.
pub(crate) const FRIST_ABGELAUFEN: &str = "the time limit (--frist-s) ended this turn; the task \
     stays RUNNING and the next turn continues in the same session";

/// Schritt 5: So beginnt die Notiz, mit der ein Zug einen Fehler des Modellservers nennt.
pub(crate) const MODELLFEHLER: &str = "model error: ";

/// AP 4.K-e, E-V4: Alle ursprünglichen Nachrichten, die eine Verdichtung in dieser Sitzung überstehen
/// müssen, belegen zusammen höchstens ein Viertel des Kontexts. Sonst beginnt der Zug nicht: keine
/// Anfrage an das Arbeitsmodell, kein Zustandswechsel, nie eine stille Kürzung. Die Ablehnung steht
/// mit Bedarf und Grenze im Event Store ([`EREIGNIS_ORIGINALE`]).
async fn originale_passen(
    sm: &SessionManager,
    angaben: &Zugangaben,
    zugnachricht: &Zugnachricht,
    nachricht: &Message,
    kontext: usize,
    protokoll: &Protokoll,
) -> Result<(), String> {
    let mut nachrichten = sm
        .get_session(&angaben.session_id, true)
        .await
        .map_err(|e| format!("Goose session {}: {e}", angaben.session_id))?
        .conversation
        .map(|c| c.messages().clone())
        .unwrap_or_default();
    nachrichten.push(nachricht.clone());
    let soll = originale::soll(&nachrichten, &zugnachricht.id, zugnachricht.art)
        .map_err(|g| format!("message of the turn not usable ({})", g.als_str()))?;
    let (bedarf, grenze) = originale::bedarf(&soll, kontext);
    if bedarf <= grenze {
        return Ok(());
    }
    let mut payload = originale::ereignis(&soll, Err(Grund::ZuGross));
    payload["session_id"] = json!(angaben.session_id);
    payload["anlass"] = json!(crate::kontext::NOTIZ_ZUGBEGINN);
    payload["bedarf_tokens"] = json!(bedarf);
    payload["grenze_tokens"] = json!(grenze);
    protokoll(EREIGNIS_ORIGINALE, payload)?;
    let bytes: usize = soll.iter().map(|o| o.text.len()).sum();
    Err(format!(
        "turn not started: the messages the model must keep word for word are too long for its \
         context ({n} message{s}, {bytes} bytes, about {bedarf} tokens; at most {grenze} of \
         {kontext} tokens, {max} bytes). Nothing was shortened and the task is unchanged. Use a \
         shorter message, a new session for this task (`proxy-goose starten`) or a model profile \
         with a larger context",
        n = soll.len(),
        s = if soll.len() == 1 { "" } else { "s" },
        max = grenze * originale::BYTES_JE_TOKEN,
    ))
}

/// Der gemeinsame Teil eines Zuges (nach der Prüfung vor dem Zug): Vorlagenordner, Routing,
/// Identität des Servers, Verdichtung, Dienste der Bridge, Goose-Sitzung und der Zug selbst.
/// AP 4.L: mit Spur ein eigener Ausführungszweig ([`crate::spur::zug`]).
pub(crate) async fn goose_zug<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    zugang: &Modellzugang,
    angaben: &Zugangaben,
    sitzung: &Sitzung,
    teile: Zugteile,
) -> Result<Rohzug, String> {
    let mut schritt = Schritt::neu("zug", "goose_zug", "zug")
        .wert("zugart", teile.art.als_str())
        .wert("rolle", sitzung.rolle.as_str())
        .wert("frist_gesetzt", teile.steuerung.frist.is_some())
        .wert("mitschrift", teile.steuerung.mitschrift.is_some());
    if let Some(n) = angaben.max_schritte {
        schritt = schritt.wert("max_schritte", i64::from(n));
    }
    crate::spur::zug(
        bridge,
        &angaben.task_id,
        &angaben.session_id,
        schritt,
        goose_zug_ausfuehren(bridge, zugang, angaben, sitzung, teile),
    )
    .await
}

async fn goose_zug_ausfuehren<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    zugang: &Modellzugang,
    angaben: &Zugangaben,
    sitzung: &Sitzung,
    teile: Zugteile,
) -> Result<Rohzug, String> {
    // D-H5: Goose liest Konfiguration und Vorlagen aus dem Goose-Ordner dieses Event Store, und
    // dort liegt keine fremde Vorlage (vor jedem Modellaufruf, auch dem des Entscheiders)
    messen_sync(
        Schritt::neu("verdichtung", "vorlagenordner_pruefen", "zug.vorlagen"),
        || crate::verdichtung::vorlagenordner_pruefen(&angaben.goose_wurzel),
    )?;
    // Alles ab hier gehört zum Zug (auch die Frage an den Entscheider)
    let beginn = messen_sync(
        Schritt::neu("zug", "letzte_folge", "zug.eventstore"),
        || letzte_folge(bridge),
    )?;
    let sm = Arc::new(SessionManager::new(angaben.goose_wurzel.join("data")));

    let protokoll = bridge.protokoll(&angaben.task_id);
    let wahl = match teile.wahl {
        // I-V12: die Stufe der Runde (festgehalten wie jede Wahl)
        Some(w) => {
            routing_festhalten(&protokoll, &sitzung.rolle, &w)?;
            w
        }
        None => {
            messen(
                Schritt::neu("modell", "stufe_waehlen", "analyse.stufe"),
                stufe_waehlen(
                    zugang,
                    &sitzung.rolle,
                    &angaben.auftrag,
                    &angaben.task_id,
                    &protokoll,
                ),
            )
            .await?
        }
    };
    crate::spur::merken(|_, s| {
        s.wert("stufe", wahl.stufe.als_str())
            .wert("profil", wahl.profil.as_str())
            .wert("server", wahl.server.as_str())
            .wert("herkunft", wahl.herkunft.als_str())
    });
    let server = zugang.server(&wahl)?.clone();
    messen(
        Schritt::neu("modell", "server_pruefen", "modell.server_pruefen"),
        server_pruefen(&server, zugang.umgebung(), PROPS_FRIST),
    )
    .await?;
    let provider = zugang.provider(&wahl, &angaben.task_id, Arc::clone(&protokoll))?;
    let mc = zugang.model_config(&wahl)?;
    // IK-1b: kürzere Vorlagen für die Verdichtung, Zielgröße aus dem Kontext des Servers; belegt
    // bis zum Ende des Zuges (I-V10, NB-4: kein gleichzeitiger Zug mit anderer Kontextgröße)
    let kontext = server.kontext as usize;
    let _vorlagen = crate::verdichtung::vorlagen_belegen(&angaben.goose_wurzel, kontext)?;
    // AP 4.K-e: eigene ID und Notiz; zu lange Originale lehnt E-V4 ab, bevor der Zug beginnt
    let (zugnachricht, nachricht) = Zugnachricht::neu(teile.art, &teile.nachricht);
    messen(
        Schritt::neu("originale", "originale_passen", "kontext.originale"),
        originale_passen(&sm, angaben, &zugnachricht, &nachricht, kontext, &protokoll),
    )
    .await?;
    // Dienste der Bridge nur für diese Sitzung (leben bis zum Ende des Zuges; I-V10, NB-1)
    let eigene = [angaben.session_id.clone()];
    let lesen = messen_sync(
        Schritt::neu(
            "lesewerkzeuge",
            "lesewerkzeuge_fuer",
            "kontext.lesewerkzeuge",
        ),
        || bridge.lesewerkzeuge_fuer(angaben.registry.as_deref(), server.kontext, &eigene),
    )?;
    let _dateien = bridge.dateiwerkzeuge_fuer(&eigene);
    // IK-1c (H-V4, H-V7, H-V8): Budget, Registry und S1 der Schichten zu Zugbeginn und nach einer
    // Verdichtung; ein zu kleiner Kontext ist ein Fehler, bevor der Zug beginnt
    // H-V8 (D-H8): Zusammenfassungen nur mit S1 im Profil
    let zusammenfasser = zugang
        .zusammenfasser(&angaben.task_id, Arc::clone(&protokoll))
        .transpose()?
        .map(Arc::new);
    let _kontext = messen_sync(
        Schritt::neu("kontext", "kontext_zug_mit", "kontext.vorbereiten")
            .wert("kontext_tokens", kontext),
        || {
            bridge.kontext_zug_mit(
                &angaben.session_id,
                &zugnachricht,
                kontext,
                crate::kontext::Zugquellen {
                    registry: lesen.registry(),
                    zusammenfasser,
                    plan: teile.plan,
                },
            )
        },
    )?;
    let _pruefung = match teile.pruefung {
        Pruefquelle::Eigen(b) => Some(bridge.pruefung_fuer(b, Fristen::default(), &eigene)),
        Pruefquelle::Keine | Pruefquelle::Gemeinsam => None,
    };

    let pm = Arc::new(PermissionManager::new(angaben.goose_wurzel.join("config")));
    let mut config =
        StateMachineServicesConfig::new(Arc::clone(&sm), pm, None, true, GoosePlatform::GooseCli);
    config.turn_settings = Some(crate::verdichtung::einstellungen(
        TurnSettings {
            // Goose fragt keine eigenen Entscheider und wählt keinen Aufwand selbst (D-G7)
            context_relevance: None,
            auto_effort: None,
            ..TurnSettings::from_config(provider.as_ref(), &mc)
        },
        // D-H4: Verdichtungswerte ausdrücklich, nicht aus Goose-Standard oder `config.yaml`
        kontext,
    ));
    let services = StateMachineServices::with_config(bridge.dienste(config));
    // AP 4.J-b, J-V8 (F-M6): `memory` nur mit Regel und Einträgen in diesem Arbeitsordner
    let mut erweiterungen = teile.erweiterungen;
    let task_zustand = zustand(bridge, &angaben.task_id)?;
    if messen_sync(
        Schritt::neu("gedaechtnis", "angeboten", "kontext.gedaechtnis"),
        || crate::gedaechtnis::angeboten(bridge, sitzung, task_zustand.as_str()),
    )? {
        crate::lesewerkzeuge::memory_anbieten(&mut erweiterungen);
    }
    // MA-01: nur anbieten, was in dieser Sitzung erlaubt sein und etwas bewirken kann; die
    // Grundanweisung passt dazu. Der Inspector prüft weiter jeden Aufruf.
    let (erweiterungen, anweisung) = messen_sync(
        Schritt::neu("kontext", "werkzeugliste", "kontext.werkzeugliste"),
        || {
            let build = bridge
                .mit_ablage(|a| crate::pruefung::build_moeglich(a.tm(), &angaben.task_id))
                .unwrap_or_else(|| Err("event store not available".to_owned()));
            let start = bridge
                .mit_ablage(|a| crate::start::moeglich(a.tm(), &angaben.task_id))
                .unwrap_or_else(|| Err("event store not available".to_owned()));
            let (e, angebot) = grundanweisung::filtern(
                bridge,
                sitzung,
                task_zustand.as_str(),
                lesen.registry().is_some(),
                build,
                start,
                erweiterungen,
            );
            let mut text = grundanweisung::text(teile.art, &angebot);
            if bridge.innen.zugriff(&angaben.task_id).is_some() {
                text.push_str("\n\n");
                text.push_str(grundanweisung::AUSSEN);
            }
            protokoll(
                grundanweisung::EREIGNIS_WERKZEUGE,
                angebot.ereignis(&angaben.session_id, teile.art, &text),
            )?;
            Ok::<_, String>((e, text))
        },
    )?;
    messen(
        Schritt::neu("goose", "update_provider", "goose.sitzung"),
        async {
            sm.update_enabled_extensions(&angaben.session_id, |gewaehlt| {
                *gewaehlt = erweiterungen;
            })
            .await
            .map_err(|e| format!("extensions of session {}: {e}", angaben.session_id))?;
            sm.update(&angaben.session_id)
                .system_prompt_override(Some(anweisung))
                .apply()
                .await
                .map_err(|e| format!("instructions of session {}: {e}", angaben.session_id))?;
            services
                .update_provider(provider as Arc<dyn Provider>, mc, &angaben.session_id)
                .await
                .map_err(|e| format!("provider of session {}: {e}", angaben.session_id))
        },
    )
    .await?;

    // J-V1: Ab hier kann das Modell handeln; ein Beginn ohne Ende heißt unterbrochen.
    // K-V4: Die Frist bricht nur diesen Zug ab, nie die übrigen einer Runde (Kind-Token).
    let abbruch = teile.abbruch.clone();
    let frist = teile.steuerung.frist;
    let frist_token = frist.map(|_| {
        teile
            .abbruch
            .as_ref()
            .map_or_else(Default::default, |t| t.child_token())
    });
    let mut frist_abgelaufen = false;
    let mitschrift = teile.steuerung.mitschrift;
    let mut mitschrift_fehler = None;
    protokoll(
        EREIGNIS_ZUG,
        json!({
            "phase": "beginn",
            "session_id": angaben.session_id,
            "zugart": teile.art.als_str(),
            "stufe": wahl.stufe.als_str(),
            "nachricht": zugnachricht.als_json(),
        }),
    )?;
    crate::spur::zugnachricht(&zugnachricht.id, &teile.nachricht);
    let mut antworten = Vec::new();
    let mut notizen = Vec::new();
    let mut ereignisse = 0_u64;
    let mut fehler = None;
    let mut grenze = false;
    messen(Schritt::neu("goose", "reply", "goose.lauf"), async {
        let mut strom = services
            .reply(
                nachricht,
                SessionConfig {
                    id: angaben.session_id.clone(),
                    schedule_id: None,
                    max_turns: angaben.max_schritte,
                },
                frist_token.clone().or(teile.abbruch),
            )
            .await
            .map_err(|e| format!("turn not started: {e}"))?;
        loop {
            let ereignis = tokio::select! {
                biased;
                () = crate::steuerung::bis(frist), if !frist_abgelaufen => {
                    frist_abgelaufen = true;
                    if let Some(t) = &frist_token {
                        t.cancel();
                    }
                    crate::spur::abbruch_merken();
                    continue;
                }
                e = strom.next() => match e {
                    Some(e) => e,
                    None => break,
                },
            };
            ereignisse += 1;
            match ereignis {
                Ok(AgentEvent::Message(m)) => {
                    crate::spur::nachricht_von_goose(&m);
                    if let (Some(datei), None) = (&mitschrift, &mitschrift_fehler) {
                        mitschrift_fehler = datei.schreiben(&angaben.session_id, &m).err();
                    }
                    match m.error() {
                        Some(e) if e.kind == MessageErrorKind::ResourceExhausted => grenze = true,
                        // Schritt 5: Goose beendet den Zug mit dieser Nachricht; sie ist kein Text
                        // des Modells und stünde sonst nirgends
                        Some(e) => notizen.push(format!("{MODELLFEHLER}{}", e.message)),
                        None => {}
                    }
                    for c in &m.content {
                        if let MessageContent::SystemNotification(n) = c {
                            notizen.push(n.msg.clone());
                        }
                    }
                    let text = m.as_concat_text();
                    if m.role == Role::Assistant && !text.trim().is_empty() {
                        antworten.push(text);
                    }
                }
                Ok(_) => {}
                Err(e) => {
                    fehler = Some(e.to_string());
                    crate::spur::status_merken(Status::Fehler);
                    break;
                }
            }
        }
        crate::spur::merken(|_, s| s.wert("ereignisse", ereignisse));
        Ok::<_, String>(())
    })
    .await?;
    notizen.extend(mitschrift_fehler);
    // J-V1: Ende mit Ausgang (fehlt es, war der Zug unterbrochen)
    let tor = ereignisse_seit(bridge, &angaben.task_id, EREIGNIS_TOR, beginn)?
        .pop()
        .and_then(|t| t["ergebnis"].as_str().map(str::to_owned));
    let ausgang = if eigene_planaenderung(bridge, angaben, beginn)? {
        Ausgang::Planaenderung
    } else if frist_abgelaufen || abbruch.is_some_and(|t| t.is_cancelled()) {
        Ausgang::Abgebrochen
    } else if zustand(bridge, &angaben.task_id)? == TaskState::Cancelled {
        Ausgang::Planaenderung
    } else if fehler.is_some() {
        Ausgang::Fehler
    } else if let Some(t) = &tor {
        if t == "PASS" {
            Ausgang::GatePass
        } else {
            Ausgang::GateFail
        }
    } else if grenze {
        Ausgang::Grenze
    } else {
        Ausgang::OhneGate
    };
    // MA-08: Was das Modell zuletzt geändert hat, steht auch dann im Event Store, wenn der Zug mitten
    // in der Arbeit endete (Grenze, Frist, Fehler); danach steht fest, was ohne Nachweis bleibt.
    let gespraech = sm
        .get_session(&angaben.session_id, true)
        .await
        .map_err(|e| format!("Goose session {}: {e}", angaben.session_id))?
        .conversation;
    if let Some(c) = &gespraech {
        crate::aenderungen::nachtragen(bridge, &angaben.session_id, c.messages())?;
    }
    let nicht_geprueft = bridge
        .mit_ablage(|a| {
            crate::pruefung::ungeprueft(a.tm(), &angaben.task_id, ausgang == Ausgang::GatePass)
        })
        .ok_or("event store not available")??;
    if let Some(n) = &nicht_geprueft {
        notizen.extend(n.notiz.clone());
    }
    let nicht_geprueft = nicht_geprueft.map_or_else(Vec::new, |n| n.dateien);
    // J-V2: Stand der geschriebenen Dateien am Ende (Pfad und SHA-256, jede Datei mit der
    // Richtlinie geprüft); Grundlage für den Vergleich bei der Wiederaufnahme
    let dateien = messen_sync(
        Schritt::neu("kontext", "geaenderte_dateien", "zug.dateistand"),
        || {
            crate::kontext::geaenderte_dateien_als(
                bridge,
                &angaben.session_id,
                sitzung,
                crate::wiederaufnahme::WERKZEUG,
            )
        },
    )?;
    crate::spur::merken(|_, s| s.wert("ausgang", ausgang.als_str()));
    match ausgang {
        _ if frist_abgelaufen => crate::spur::status_merken(Status::Frist),
        Ausgang::Abgebrochen | Ausgang::Planaenderung => {
            crate::spur::status_merken(Status::Abgebrochen)
        }
        Ausgang::Fehler => crate::spur::status_merken(Status::Fehler),
        _ => {}
    }
    let mut ende = json!({
        "phase": "ende",
        "session_id": angaben.session_id,
        "zugart": teile.art.als_str(),
        "ausgang": ausgang.als_str(),
        "tor": tor,
        "dateien": dateien.als_json(),
        "weitere_dateien": dateien.weitere,
        "dateistand": dateien.dateistand(),
    });
    if frist_abgelaufen {
        ende["frist"] = json!(true);
    }
    protokoll(EREIGNIS_ZUG, ende)?;
    Ok(Rohzug {
        wahl,
        beginn,
        antworten,
        notizen,
        nicht_geprueft,
        fehler,
        frist_abgelaufen,
    })
}

/// J-V1: Diese Sitzung hat seit `beginn` eine Planänderung verlangt (`goose.planaenderung` am
/// Eltern-Task mit ihrer `session_id`). Der Koordinator bricht danach auch den eigenen Zug ab,
/// der Ausgang bleibt `planaenderung`.
fn eigene_planaenderung<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    angaben: &Zugangaben,
    beginn: i64,
) -> Result<bool, String> {
    let eltern = bridge
        .mit_ablage(|a| a.tm().get(&angaben.task_id).map(|t| t.parent_id))
        .ok_or("event store not available")?
        .map_err(|e| e.to_string())?;
    let Some(wf) = eltern else {
        return Ok(false);
    };
    Ok(ereignisse_seit(
        bridge,
        &wf,
        crate::planaenderung::EREIGNIS_PLANAENDERUNG,
        beginn,
    )?
    .iter()
    .any(|p| p["session_id"].as_str() == Some(angaben.session_id.as_str())))
}

/// Ein Zug (siehe Modul). `broker`: Zugang für `proxy_verify` und das Stop-Gate
/// ([`crate::pruefung::KeinBroker`] ohne Broker).
pub async fn zug<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    zugang: &Modellzugang,
    broker: Box<dyn BrokerZugang>,
    angaben: &Zugangaben,
) -> Result<Zugergebnis, String> {
    zug_gesteuert(bridge, zugang, broker, angaben, Zugsteuerung::default()).await
}

/// AP 4.K-a, K-V4: wie [`zug`], mit Frist und Mitschrift.
pub async fn zug_gesteuert<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    zugang: &Modellzugang,
    broker: Box<dyn BrokerZugang>,
    angaben: &Zugangaben,
    steuerung: Zugsteuerung,
) -> Result<Zugergebnis, String> {
    zug_mit(
        bridge,
        zugang,
        Pruefquelle::Eigen(broker),
        angaben,
        steuerung,
    )
    .await
}

/// AP 4.I-b, I-V10: wie [`zug`], aber mit dem Prüfdienst, den der Aufrufer für diese Sitzung
/// angemeldet hat ([`Bridge::pruefung_fuer`]); so teilen sich mehrere Züge eines Prozesses einen
/// Broker. Ohne angemeldeten Prüfdienst zieht das Stop-Gate nicht (fail closed).
pub async fn zug_gemeinsam<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    zugang: &Modellzugang,
    angaben: &Zugangaben,
) -> Result<Zugergebnis, String> {
    zug_mit(
        bridge,
        zugang,
        Pruefquelle::Gemeinsam,
        angaben,
        Zugsteuerung::default(),
    )
    .await
}

/// AP 4.K-a, K-V3: Nachricht des Ausführungszuges und Auftrag für die Wahl der Stufe. Hat der Task
/// einen Auftrag aus `aufgabe anlegen`, ist das immer sein Auftrag; der erste Zug der Sitzung gibt
/// ihn unverändert (ein Mensch hat genau ihn freigegeben), jeder weitere darf eine Nachricht des
/// Menschen geben (`--auftrag`, etwa zum Fortsetzen nach einem Abbruch).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Zugauftrag {
    pub nachricht: String,
    pub auftrag: String,
}

/// Siehe [`Zugauftrag`].
pub fn zugauftrag<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    angaben: &Zugangaben,
) -> Result<Zugauftrag, String> {
    let (gespeichert, begonnen) = bridge
        .mit_ablage(|a| -> Result<_, String> {
            let tm = a.tm();
            Ok((
                crate::arbeitsplan::auftrag(tm, &angaben.task_id)?,
                letzter_zug(tm, &angaben.task_id, &angaben.session_id)?.is_some(),
            ))
        })
        .ok_or("event store not available")??;
    let angegeben = angaben.auftrag.clone();
    match gespeichert {
        None if angegeben.is_empty() => Err(format!(
            "--auftrag is required: task {} has no assignment from `proxy-goose aufgabe anlegen`",
            angaben.task_id
        )),
        None => Ok(Zugauftrag {
            nachricht: angegeben.clone(),
            auftrag: angegeben,
        }),
        Some(a) if angegeben.is_empty() => Ok(Zugauftrag {
            nachricht: a.text.clone(),
            auftrag: a.text,
        }),
        Some(_) if !begonnen => Err(format!(
            "task {} has an assignment from `proxy-goose aufgabe anlegen`; omit --auftrag in the \
             first turn of a session",
            angaben.task_id
        )),
        Some(a) => Ok(Zugauftrag {
            nachricht: angegeben,
            auftrag: a.text,
        }),
    }
}

async fn zug_mit<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    zugang: &Modellzugang,
    pruefung: Pruefquelle,
    angaben: &Zugangaben,
    steuerung: Zugsteuerung,
) -> Result<Zugergebnis, String> {
    let sitzung = sitzung_pruefen(bridge, angaben).await?;
    let Zugauftrag { nachricht, auftrag } =
        messen_sync(Schritt::neu("zug", "zugauftrag", "analyse.auftrag"), || {
            zugauftrag(bridge, angaben)
        })?;
    crate::spur::auftrag("zug", &auftrag, &nachricht);
    let angaben = &Zugangaben {
        auftrag,
        ..angaben.clone()
    };
    let roh = goose_zug(
        bridge,
        zugang,
        angaben,
        &sitzung,
        Zugteile {
            art: Zugart::Ausfuehrung,
            erweiterungen: erweiterungen(),
            nachricht,
            pruefung,
            plan: None,
            wahl: None,
            abbruch: None,
            steuerung,
        },
    )
    .await?;
    let beginn = roh.beginn;

    let tor = ereignisse_seit(bridge, &angaben.task_id, EREIGNIS_TOR, beginn)?
        .pop()
        .map(|mut t| {
            if let Some(o) = t.as_object_mut() {
                o.remove("goose");
            }
            t
        });
    let modell_aufrufe = ereignisse_seit(bridge, &angaben.task_id, EREIGNIS_AUFRUF, beginn)?.len();
    let mut abgeschlossen = false;
    if let Some(t) = &tor {
        if t["ergebnis"] == "PASS" && zustand(bridge, &angaben.task_id)? == TaskState::Running {
            let nachweise: Vec<String> = t["nachweise"]
                .as_array()
                .map(|l| {
                    l.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            messen_sync(
                Schritt::neu("zug", "abschliessen", "aufgabe.abschluss"),
                || abschliessen(bridge, &angaben.task_id, &nachweise),
            )?;
            abgeschlossen = true;
        }
    }
    if let Some(f) = roh.fehler {
        if !abgeschlossen && !roh.frist_abgelaufen {
            return Err(format!("turn failed: {f}"));
        }
    }
    Ok(Zugergebnis {
        wahl: roh.wahl,
        antworten: roh.antworten,
        notizen: roh.notizen,
        nicht_geprueft: roh.nicht_geprueft,
        tor,
        modell_aufrufe,
        zustand: zustand(bridge, &angaben.task_id)?,
        abgeschlossen,
        frist_abgelaufen: roh.frist_abgelaufen,
    })
}

/// Wahl der Stufe als JSON (Befehlszeile).
pub(crate) fn wahl_json(w: &Wahl) -> Value {
    let mut wahl = json!({
        "stufe": w.stufe.als_str(),
        "profil": w.profil,
        "server": w.server,
        "herkunft": w.herkunft.als_str(),
    });
    if let Herkunft::Standard(g) = &w.herkunft {
        wahl["grund"] = json!(g);
    }
    wahl
}

/// Ergebnis als JSON für die Befehlszeile.
pub fn als_json(task_id: &str, e: &Zugergebnis) -> Value {
    let mut aus = json!({
        "task_id": task_id,
        "wahl": wahl_json(&e.wahl),
        "antworten": e.antworten,
        "notizen": e.notizen,
        "nicht_geprueft": e.nicht_geprueft,
        "stop_gate": e.tor,
        "modell_aufrufe": e.modell_aufrufe,
        "zustand": e.zustand.as_str(),
        "abgeschlossen": e.abgeschlossen,
    });
    if e.frist_abgelaufen {
        aus["frist_abgelaufen"] = json!(true);
        aus["meldung"] = json!(FRIST_ABGELAUFEN);
    }
    aus
}
