//! AP 4.I, I-V6 (Plan `ap4/AP4_4I_PLAN.md`, D-I6, D-I7; ADR-024): Schritt-Ausführung nacheinander.
//!
//! [`schritt`] führt genau einen Zug des nächsten Schritts eines freigegebenen Arbeitsplans aus
//! (`proxy-goose schritt`, beliebig oft wiederholbar). Alles, was der Aufruf entscheidet, liest er
//! aus dem Event Store ([`lage`]); im Gespräch steht kein Zustand.
//!
//! 1. **Prüfung vor jeder Änderung** ([`lage`]): Projektion der Tasks und Freigaben gleich dem,
//!    was die Ereignisse ergeben (sonst [`PROJEKTION_ABWEICHEND`], I-V8); Workflow-Task ohne
//!    Eltern-Task mit Arbeitsplan,
//!    dessen Freigabe erteilt ist; Workflow in `AWAITING_APPROVAL`, `READY` oder `RUNNING`; der
//!    nächste Schritt nach [`proxy_plan::naechster`]; für einen Zug ein gültiger Prüfplan des
//!    Workflow-Task (erteilt, nicht verbraucht, nicht abgelaufen) für genau diesen Arbeitsordner.
//!    Fehlt etwas, gibt es keinen Zug, keine Ziehung und keinen Zustandswechsel.
//! 2. **Ziehung 0:** Workflow `AWAITING_APPROVAL` → `READY` (Ziehung des Workflow-Starts aus der
//!    Arbeitsplan-Freigabe) → `RUNNING`, in einer Transaktion.
//! 3. **Schritt bereitstellen:** Schritt-Task `<wf>.schritt-<id>` als Kind des Workflow mit den
//!    Abhängigkeiten des Plans (vom System angelegt), über `ANALYZING` und `PLANNING` nach
//!    `AWAITING_APPROVAL`, Ziehung des Schritts (`READY`) und `RUNNING` in einer Transaktion. Ein
//!    laufender Schritt wird fortgesetzt: keine neue Ziehung, dieselbe Sitzung.
//! 4. **Sitzung je Schritt (D-I7, E-1):** eine eigene Goose-Sitzung je Schritt-Task, Rolle aus dem
//!    Plan, verknüpft mit genau diesem Schritt-Task.
//! 5. **Zug** mit Auftrag und Plan-Schicht (`step k of n`, [`proxy_plan::schicht_mit`]); das
//!    Stop-Gate baut mit dem Prüfplan des Workflow ([`crate::pruefung::inhaber`]).
//! 6. **Abschluss:** Endet der Zug mit einem bestandenen Stop-Gate, schließt der Schritt-Task ab
//!    (`VALIDATING` → `COMPLETED` mit den Nachweisen `schritt` und `pruefplan`, AB-1). Hat der
//!    Schritt Dateien außerhalb seiner `dateien` geschrieben (D-I6), steht das als
//!    [`EREIGNIS_ABWEICHUNG`] im Event Store und der Schritt endet mit `COMPLETED_WITH_WARNINGS`;
//!    gesperrt wird nichts. Nach dem letzten Schritt schließt der Workflow-Task ab (`VALIDATING` →
//!    `COMPLETED` mit den Nachweisen `arbeitsplan` und `pruefplan`, AB-2 und F-E4; mit Warnungen,
//!    wenn ein Schritt welche hatte). Endet der Schritt `NOT_VERIFIED`, geht der Workflow nach
//!    `BLOCKED`: ein Mensch entscheidet. Ohne bestandenes Gate bleibt der Schritt `RUNNING`; der
//!    nächste Aufruf setzt ihn fort. Was das Modell schreibt (etwa „Schritt erledigt“), ändert keinen
//!    Zustand.
//!
//! Planänderung (I-V7, [`crate::planaenderung`]): Im Schritt-Zug bietet `proxy_plan` nur
//! `request_replan`. Verlangt das Modell damit eine neue Version, endet der Schritt `CANCELLED`,
//! die Freigabe ist zurückgezogen und der Workflow steht in `PLANNING`; der Aufruf meldet das
//! (`planaenderung`), ohne Fehler. Ein Workflow in `PLANNING` bekommt keinen Schritt-Zug, bis eine
//! neue Version freigegeben ist.
//!
//! AP 4.I-b, I-V11 (Workspace Manager, [`crate::strang`]): Mit [`Schrittoptionen::kopie`] arbeitet
//! ein Schritt in einer Arbeitskopie im Ordner des Event Store (Strang): Kopie und Goose-Sitzung
//! entstehen nach der Ziehung; nach dem bestandenen Stop-Gate übernimmt das System die geänderten
//! Dateien als schnellen Vorlauf in den Hauptordner und schließt erst danach ab (Nachweise der
//! Übernahme), dann wird die Kopie entfernt. Hat sich der Hauptordner geändert, wird die Kopie
//! aufgefrischt und der nächste Aufruf baut neu; bei einem Konflikt gehen Schritt und Workflow nach
//! `BLOCKED`. Eine unterbrochene Übernahme setzt der nächste Aufruf ohne Zug fort. Lässt sich keine
//! Kopie anlegen (Grenzen, Links, Namen), arbeitet der Schritt mit einer Meldung im Hauptordner.
//! Ohne die Option bleibt bei K = 1 alles wie in 4.I-a (im Programm gibt es sie nicht).
//!
//! AP 4.I-b, I-V12 (Koordinator, [`runde`]): Nennt der freigegebene Plan `parallel` > 1 (K, Teil
//! des Hash), arbeitet `proxy-goose schritt` als Koordinator: je Aufruf eine Runde mit bis zu K
//! Strängen (`--straenge` senkt K, hebt es nie), je Strang eine Arbeitskopie und eine eigene
//! Goose-Sitzung. Laufende Stränge setzen fort (keine neue Ziehung), freie Plätze füllen Schritte,
//! die beginnen können ([`proxy_plan::bereite`]); höchstens so viele wie der Server der Stufe ihrer
//! Rolle Slots hat, und nur Stränge mit gleicher Kontextgröße (F-P7). Die Stufe eines Strangs ist
//! in einer Runde die seiner Rolle ohne Entscheider (Regel, sonst Standardstufe), damit Slots und
//! Kontextgröße vor der Ziehung feststehen. Die Züge laufen gleichzeitig mit einem Brokerzugang
//! (Prüfläufe nacheinander); `build` hat eine Frist, die das Warten auf die Läufe der anderen
//! abdeckt ([`build_frist`], R-B6). Danach übernimmt das System nacheinander jeden Strang mit
//! eigenem PASS. Scheitert ein Strang, gibt es keine neue Ziehung, die anderen enden regulär, dann
//! geht der Workflow nach `BLOCKED`. Verlangt ein Strang eine Planänderung, bricht der Koordinator
//! die übrigen Züge an Goose ab; die Kopien bleiben. Kernwächter Z-8' (`proxy-tasks`) begrenzt die
//! gezogenen, nicht finalen Schritte auf K.
//!
//! Absturzfenster (I-V8): Jeder Aufruf beginnt mit [`lage`] und setzt fort, was ein abgebrochener
//! Aufruf hinterließ; nichts wird zweimal gezogen oder abgeschlossen. Ziehung 0 und `RUNNING` des
//! Workflow sowie Ziehung und `RUNNING` eines Schritts sind je eine Transaktion. Danach bleiben:
//! ein angelegter, noch nicht gezogener Schritt-Task (wird gezogen); ein laufender Schritt mit
//! oder ohne Sitzung, auch mit begonnener Arbeit (neuer Zug in derselben Sitzung, keine
//! Ziehung); ein bestandenes Stop-Gate ohne Abschluss (abgeschlossen wird nur nach dem Gate des
//! eigenen Zuges, ein bestandener Lauf zum selben Dateistand gilt dort ohne neue Ziehung);
//! erledigte Schritte ohne Abschluss des Workflow (Abschluss ohne Zug); ein gescheiterter Schritt
//! ohne angehaltenen Workflow (wird angehalten). Wie unterbrochene Arbeit zu bewerten ist, bleibt
//! 4.J (D-I9).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use goose::config::GooseMode;
use goose::session::session_manager::SessionType;
use goose::session::SessionManager;
use proxy_diagnostics::Schritt as Messschritt;
use proxy_models::{Antwort, Herkunft, Wahl};
use proxy_plan::{Auswahl, Blockade, Plan, Schritt};
use proxy_policy::fs::FsCheck;
use proxy_policy::path::PathFlavor;
use proxy_sandbox::prueflauf;
use proxy_tasks::{
    ApprovalStatus, CheckStatus, Evidence, Principal, Task, TaskManager, TaskState,
    TransitionInput, WorkPlan, CHECK_PLAN_EVIDENCE, STEP_EVIDENCE, WORK_PLAN_EVIDENCE,
};
use serde_json::{json, Value};

use crate::abbildung::Sitzung;
use crate::arbeitsplan;
use crate::modell::{Modellzugang, EREIGNIS_AUFRUF};
use crate::planaenderung::EREIGNIS_PLANAENDERUNG;
use crate::pruefung::{BrokerZugang, EREIGNIS_TOR};
use crate::spur::{messen, messen_sync};
use crate::steuerung::Zugsteuerung;
use crate::zug::{
    ereignisse_seit, erweiterungen, goose_zug, sitzung_pruefen_als, wahl_json, zustand, Zugangaben,
    Zugart, Zugteile, FRIST_ABGELAUFEN,
};
use crate::Bridge;

/// Ereignis am Schritt-Task: Dateien außerhalb der `dateien` des Schritts geschrieben (D-I6).
pub const EREIGNIS_ABWEICHUNG: &str = "goose.schritt_abweichung";
/// Anfang der Nachricht eines Schritt-Zuges an das Modell.
pub const PRAEFIX: &str = "[proxy step]";
/// Meldung, wenn die Projektion der Tasks und Freigaben nicht zu den Ereignissen passt (I-V8).
pub const PROJEKTION_ABWEICHEND: &str = "the tasks and approvals of the event store do not match \
     its events (changed or damaged outside the proxy); no step runs and nothing changes: check \
     the store with `proxy-goose pruefen --db <file>`";

fn fehler(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn eingabe(reason: &str) -> TransitionInput {
    TransitionInput {
        reason: reason.to_owned(),
        ..Default::default()
    }
}

/// Angaben eines Aufrufs von [`schritt`].
#[derive(Debug, Clone)]
pub struct Schrittangaben {
    /// Workflow-Task.
    pub workflow: String,
    /// Arbeitsordner (der des Prüfplans und jeder Schritt-Sitzung, RM-7).
    pub arbeitsordner: PathBuf,
    /// `--auftrag`; leer: der Auftrag aus `aufgabe anlegen`.
    pub auftrag: String,
    /// Projekt neuer Schritt-Sitzungen (wie `proxy-goose starten --projekt`).
    pub projekt: Option<String>,
    /// Höchstens so viele Schritte ohne Benutzer je Zug (Goose `max_turns`).
    pub max_schritte: Option<u32>,
    /// `clib_registry.json` für `proxy_knowledge`.
    pub registry: Option<String>,
    /// Goose-Ordner (`umgebung::goose_wurzel`).
    pub goose_wurzel: PathBuf,
}

/// AP 4.I-b, I-V11: Optionen eines Aufrufs von [`schritt_mit`] und [`runde`].
#[derive(Debug, Clone, Default)]
pub struct Schrittoptionen {
    /// Der Schritt arbeitet in einer Arbeitskopie ([`crate::strang`]), auch bei K = 1 (nur für
    /// Tests); ohne: bei K = 1 wie in 4.I-a im Hauptordner. In einer Runde (K > 1) arbeitet jeder
    /// Strang in einer Kopie.
    pub kopie: bool,
    /// I-V12: `--straenge <n>`: höchstens so viele Stränge (senkt K des Plans, hebt es nie).
    pub straenge: Option<u32>,
    /// AP 4.K-a, K-V4: Frist und Mitschrift der Züge dieses Aufrufs.
    pub steuerung: Zugsteuerung,
}

/// Was der nächste Aufruf tut, nur aus dem Event Store gelesen ([`lage`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lage {
    /// Der Workflow ist schon erfolgreich abgeschlossen: nichts zu tun.
    Abgeschlossen(TaskState),
    /// Alle Schritte sind erledigt; der Workflow schließt ohne Zug ab.
    Fertig,
    /// Der Schritt ist gescheitert; der Workflow wird (oder ist) angehalten.
    Gescheitert {
        /// Id des Schritts.
        schritt: String,
    },
    /// Ein Zug für diesen Schritt. `neu`: der Schritt beginnt mit diesem Aufruf.
    Zug {
        /// Id des Schritts.
        schritt: String,
        /// Der Schritt hat noch keinen Schritt-Task.
        neu: bool,
    },
}

/// Der zuletzt vorgelegte Arbeitsplan von `wf` mit erteilter Freigabe.
fn freigegebener_arbeitsplan(tm: &TaskManager, wf: &str) -> Result<WorkPlan, String> {
    let wp = tm.work_plan(wf).map_err(fehler)?.ok_or_else(|| {
        format!(
            "task {wf} has no work plan: plan it (`proxy-goose planen` or `arbeitsplan vorlegen`) \
             and let a human approve it"
        )
    })?;
    let a = tm.approval(wp.approval_id).map_err(fehler)?;
    match a.status {
        ApprovalStatus::Granted => Ok(wp),
        ApprovalStatus::Pending => Err(format!(
            "work plan version {} of {wf} waits for approval {} (`proxy-goose arbeitsplan \
             freigeben`)",
            wp.version, a.id
        )),
        s => Err(format!(
            "the approval {} of work plan version {} of {wf} is {}; no step runs",
            a.id,
            wp.version,
            s.as_str()
        )),
    }
}

/// Stand der Schritte von `wf` (aus den Schritt-Tasks).
fn staende(tm: &TaskManager, wf: &str) -> Result<std::collections::BTreeMap<String, Task>, String> {
    arbeitsplan::schritt_tasks(tm, wf)
}

/// Gemeinsamer Anfang von [`lage`] und [`runde_lage`]: Projektion gleich den Ereignissen (I-V8),
/// Workflow-Task ohne Eltern-Task, in einem Zustand, in dem Schritte laufen. `Ok(Err(st))`: der
/// Workflow ist schon erfolgreich abgeschlossen.
fn workflow_pruefen(tm: &TaskManager, wf: &str) -> Result<Result<Task, TaskState>, String> {
    // I-V8 (Plan AW-15, KI-8.3): Ereignisse sind die Quelle; weicht die Projektion ab, läuft nichts
    if !tm.projection_matches_events().map_err(fehler)? {
        return Err(PROJEKTION_ABWEICHEND.to_owned());
    }
    let task = tm.get(wf).map_err(fehler)?;
    if let Some(eltern) = &task.parent_id {
        return Err(format!(
            "task {wf} is a child task of {eltern}: steps run for a top-level workflow task"
        ));
    }
    if task.state.is_successful() {
        return Ok(Err(task.state));
    }
    match task.state {
        TaskState::AwaitingApproval | TaskState::Ready | TaskState::Running => {}
        TaskState::Blocked => {
            return Err(format!(
                "workflow {wf} is BLOCKED: a step did not end with a passing build (see \
                 `proxy-goose aufgabe zeigen`); a human decides (for example a new plan version \
                 with `proxy-goose arbeitsplan neu --task {wf} --grund ...`)"
            ))
        }
        TaskState::Planning => {
            return Err(format!(
                "workflow {wf} is PLANNING: a new work plan version is needed (`proxy-goose \
                 planen` or `arbeitsplan vorlegen`) and a human approves it before any step runs"
            ))
        }
        s => {
            return Err(format!(
                "workflow {wf} is {}; steps run once its work plan is approved \
                 (AWAITING_APPROVAL) and while it is RUNNING",
                s.as_str()
            ))
        }
    }
    Ok(Ok(task))
}

/// Kein Zug ohne gültigen Prüfplan des Workflow für genau diesen Arbeitsordner.
fn pruefplan_pruefen(tm: &TaskManager, angaben: &Schrittangaben) -> Result<(), String> {
    let wf = angaben.workflow.as_str();
    let frei = prueflauf::freigegebener_plan(tm, wf).map_err(|g| {
        format!(
            "no usable check plan for workflow {wf} ({g}): a human presents and approves one \
             (`proxy-goose plan vorlegen` and `plan freigeben` with --task {wf})"
        )
    })?;
    if std::path::Path::new(&frei.plan.arbeitsordner) != angaben.arbeitsordner.as_path() {
        return Err(format!(
            "the check plan of workflow {wf} builds in {:?}, not in {:?}",
            frei.plan.arbeitsordner, angaben.arbeitsordner
        ));
    }
    Ok(())
}

/// Prüft, was der nächste Aufruf für `angaben.workflow` tut, ohne etwas zu ändern (siehe Modul).
pub fn lage(tm: &TaskManager, angaben: &Schrittangaben) -> Result<Lage, String> {
    let wf = angaben.workflow.as_str();
    let task = match workflow_pruefen(tm, wf)? {
        Ok(t) => t,
        Err(st) => return Ok(Lage::Abgeschlossen(st)),
    };
    let wp = freigegebener_arbeitsplan(tm, wf)?;
    let tasks = staende(tm, wf)?;
    let auswahl = proxy_plan::naechster(&wp.plan, |s| arbeitsplan::stand(tasks.get(&s.id)));
    let lage = match auswahl {
        Auswahl::Fertig => {
            if task.state != TaskState::Running {
                return Err(format!(
                    "all steps of {wf} are done, but the workflow is {}",
                    task.state.as_str()
                ));
            }
            return Ok(Lage::Fertig);
        }
        Auswahl::Blockiert {
            schritt,
            grund: Blockade::Gescheitert,
        } => {
            return Ok(Lage::Gescheitert {
                schritt: schritt.id.clone(),
            })
        }
        Auswahl::Blockiert {
            schritt,
            grund: Blockade::AbhaengigkeitOffen,
        } => {
            return Err(format!(
                "no step of {wf} can begin: step {} depends on steps that are not done",
                schritt.id
            ))
        }
        Auswahl::Beginnen(s) => Lage::Zug {
            schritt: s.id.clone(),
            neu: true,
        },
        Auswahl::Fortsetzen(s) => {
            let t = tasks.get(&s.id).ok_or("step task missing")?;
            if !matches!(
                t.state,
                TaskState::Created
                    | TaskState::Analyzing
                    | TaskState::Planning
                    | TaskState::AwaitingApproval
                    | TaskState::Ready
                    | TaskState::Running
            ) {
                return Err(format!(
                    "step task {} is {}; a human decides",
                    t.id,
                    t.state.as_str()
                ));
            }
            Lage::Zug {
                schritt: s.id.clone(),
                neu: false,
            }
        }
    };
    pruefplan_pruefen(tm, angaben)?;
    Ok(lage)
}

/// Ziehung 0: Workflow `AWAITING_APPROVAL` → `READY` → `RUNNING` (eine Transaktion); aus `READY`
/// nur `RUNNING`. `true`: der Workflow wurde mit diesem Aufruf gestartet.
fn workflow_starten(tm: &mut TaskManager, wf: &str) -> Result<bool, String> {
    let sys = Principal::System;
    match tm.get(wf).map_err(fehler)?.state {
        TaskState::Running => Ok(false),
        TaskState::Ready => {
            tm.transition(
                wf,
                TaskState::Running,
                eingabe("proxy-goose schritt: the workflow runs step by step"),
                &sys,
            )
            .map_err(fehler)?;
            Ok(false)
        }
        TaskState::AwaitingApproval => {
            let wp = freigegebener_arbeitsplan(tm, wf)?;
            tm.atomic(|t| {
                t.draw_workflow_start(
                    wf,
                    wp.approval_id,
                    "proxy-goose schritt: start of the workflow (draw 0)",
                    &sys,
                )?;
                t.transition(
                    wf,
                    TaskState::Running,
                    eingabe("proxy-goose schritt: the workflow runs step by step"),
                    &sys,
                )?;
                Ok(())
            })
            .map_err(|e| format!("workflow {wf} not started: {e}"))?;
            Ok(true)
        }
        s => Err(format!("workflow {wf} is {}; not started", s.as_str())),
    }
}

/// Schritt-Task anlegen (falls nötig), bis `AWAITING_APPROVAL` führen, ziehen und nach `RUNNING`
/// (siehe Modul). `true`: der Schritt wurde mit diesem Aufruf gezogen.
fn bereitstellen(
    tm: &mut TaskManager,
    wf: &str,
    wp: &WorkPlan,
    s: &Schritt,
) -> Result<bool, String> {
    let sys = Principal::System;
    let id = s.task_id(wf);
    if !staende(tm, wf)?.contains_key(&s.id) {
        let deps: Vec<String> = s
            .abhaengig_von
            .iter()
            .map(|d| proxy_plan::schritt_task_id(wf, d))
            .collect();
        let deps: Vec<&str> = deps.iter().map(String::as_str).collect();
        tm.create(&id, &s.titel, Some(wf), &deps, &sys)
            .map_err(|e| format!("step task {id} not created: {e}"))?;
    }
    let grund = format!(
        "proxy-goose schritt: step {} of work plan {}",
        s.id, wp.sha256
    );
    tm.atomic(|t| {
        let mut gezogen = false;
        let mut zustand = t.get(&id)?.state;
        for (von, nach) in [
            (TaskState::Created, TaskState::Analyzing),
            (TaskState::Analyzing, TaskState::Planning),
            (TaskState::Planning, TaskState::AwaitingApproval),
        ] {
            if zustand == von {
                t.transition(&id, nach, eingabe(&grund), &sys)?;
                zustand = nach;
            }
        }
        if zustand == TaskState::AwaitingApproval {
            t.draw_step(&id, wp.approval_id, &grund, &sys)?;
            gezogen = true;
            zustand = TaskState::Ready;
        }
        if zustand == TaskState::Ready {
            t.transition(&id, TaskState::Running, eingabe(&grund), &sys)?;
        }
        Ok(gezogen)
    })
    .map_err(|e| format!("step task {id} not started: {e}"))
}

/// Die Sitzung des Schritt-Task `task_id`: die verknüpfte (genau eine) oder eine neue (Goose-Sitzung
/// anlegen und mit dem Schritt-Task verknüpfen). `true`: neu angelegt.
async fn sitzung_fuer<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    angaben: &Schrittangaben,
    task_id: &str,
    rolle: &str,
) -> Result<(String, bool), String> {
    let vorhanden: Vec<_> = bridge
        .verknuepfungen()
        .map_err(fehler)?
        .into_iter()
        .filter(|v| v.aktiv && v.sitzung.task_id == task_id)
        .collect();
    match vorhanden.as_slice() {
        [v] => {
            if let Some(p) = &angaben.projekt {
                if v.sitzung.projekt.as_deref() != Some(p.as_str()) {
                    return Err(format!(
                        "session {} of step task {task_id} belongs to project {:?}, not {p:?}",
                        v.session_id, v.sitzung.projekt
                    ));
                }
            }
            return Ok((v.session_id.clone(), false));
        }
        [] => {}
        _ => {
            return Err(format!(
                "step task {task_id} has {} linked sessions; a human decides",
                vorhanden.len()
            ))
        }
    }
    let sm = SessionManager::new(angaben.goose_wurzel.join("data"));
    let session = sm
        .create_session(
            angaben.arbeitsordner.clone(),
            format!("proxy:{task_id}"),
            SessionType::User,
            GooseMode::Auto,
        )
        .await
        .map_err(|e| format!("Goose session not created: {e}"))?;
    bridge
        .sitzung_anmelden(
            &session.id,
            Sitzung {
                task_id: task_id.to_owned(),
                rolle: rolle.to_owned(),
                projekt: angaben.projekt.clone(),
                arbeitsordner: angaben.arbeitsordner.clone(),
            },
        )
        .map_err(|e| {
            format!(
                "Goose session {} created but not linked (all its tool calls are denied): {e}",
                session.id
            )
        })?;
    Ok((session.id, true))
}

/// Erfolgreicher Abschluss eines Task (letzter Übergang nach `COMPLETED` oder
/// `COMPLETED_WITH_WARNINGS`).
pub(crate) struct Abschluss {
    pub(crate) belege: Vec<Evidence>,
    warnungen: Vec<String>,
    /// Folgenummer des Übergangs.
    seq: i64,
}

/// Der erfolgreiche Abschluss von `task_id`, falls es einen gibt.
pub(crate) fn abschluss(tm: &TaskManager, task_id: &str) -> Result<Option<Abschluss>, String> {
    let Some(e) = tm
        .store()
        .task_events(task_id)
        .map_err(fehler)?
        .into_iter()
        .filter(|e| e.kind == "task.transition")
        .rfind(|e| {
            e.payload_value().is_ok_and(|p| {
                matches!(
                    p["to"].as_str(),
                    Some("COMPLETED") | Some("COMPLETED_WITH_WARNINGS")
                )
            })
        })
    else {
        return Ok(None);
    };
    let p = e.payload_value().map_err(fehler)?;
    Ok(Some(Abschluss {
        belege: serde_json::from_value(p["input"]["evidence"].clone()).map_err(fehler)?,
        warnungen: serde_json::from_value(p["input"]["warnings"].clone()).unwrap_or_default(),
        seq: e.seq,
    }))
}

/// Höchstens so viele geänderte Dateien nennt die Plan-Schicht je erledigtem Schritt.
const MAX_SCHRITTDATEIEN: usize = 8;

/// Kurzform des Nachweises eines erledigten Schritts für die Plan-Schicht, mit den Dateien, die er
/// geändert hat.
fn kurzform(tm: &TaskManager, task_id: &str) -> Option<String> {
    let Abschluss {
        belege, warnungen, ..
    } = abschluss(tm, task_id).ok()??;
    let laeufe: Vec<&str> = belege
        .iter()
        .filter(|b| b.check == STEP_EVIDENCE)
        .map(|b| b.reference.as_str())
        .collect();
    if laeufe.is_empty() {
        return None;
    }
    let mut t = format!("passed check run {}", laeufe.join(", "));
    if !warnungen.is_empty() {
        t.push_str("; with warnings");
    }
    // ADR-051: Sonst weiß ein späterer Schritt nicht, wo schon etwas steht
    let dateien = crate::aenderungen::geaenderte(tm, task_id).unwrap_or_default();
    if !dateien.is_empty() {
        let mut namen: Vec<String> = dateien
            .iter()
            .take(MAX_SCHRITTDATEIEN)
            .map(|d| proxy_index::text::sichtbar(d, 120))
            .collect();
        if dateien.len() > MAX_SCHRITTDATEIEN {
            namen.push(format!("and {} more", dateien.len() - MAX_SCHRITTDATEIEN));
        }
        t.push_str(&format!("; changed {}", namen.join(", ")));
    }
    Some(t)
}

/// Plan-Schicht für den Schritt `id`.
fn plan_schicht(
    tm: &TaskManager,
    wf: &str,
    plan: &Plan,
    id: &str,
) -> Result<proxy_context::PlanSchritt, String> {
    let tasks = staende(tm, wf)?;
    let a = proxy_plan::schicht_mit(
        plan,
        id,
        |s| arbeitsplan::stand(tasks.get(&s.id)),
        |s| kurzform(tm, &s.task_id(wf)),
    )
    .ok_or_else(|| format!("step {id} is not in the work plan of {wf}"))?;
    Ok(proxy_context::PlanSchritt {
        nummer: a.nummer,
        gesamt: a.gesamt,
        text: a.text,
    })
}

/// Nachricht an das Modell für einen Schritt-Zug: was zu tun ist; der Schritt selbst steht als
/// Daten in der Plan-Schicht, der Auftrag des Menschen am Ende.
///
/// AP 4.J-a, J-V3 (ADR-026): Bei einer Fortsetzung mit Befund, der dem Modell etwas zu sagen hat
/// ([`crate::wiederaufnahme::Befund::hinweis`]), folgt nach dem Auftrag ein Block mit festem Text
/// und Datenzeilen. Ohne Befund oder ohne Hinweis ist die Nachricht bitgleich zu der ohne J-V3
/// (Anfang des Prompts stabil).
///
/// AP 4.K-d, V2: `rezepte` sind die Namen der Rezepte des freigegebenen Prüfplans
/// ([`rezeptnamen`]); in der Messung K2 riet das Modell sonst Namen wie `linux-gcc`. Leer: die
/// Nachricht nennt keine.
pub fn nachricht(
    wf: &str,
    task_id: &str,
    schritt: &proxy_context::PlanSchritt,
    auftrag: &str,
    rezepte: &[String],
    befund: Option<&crate::wiederaufnahme::Befund>,
) -> String {
    nachricht_mit(wf, task_id, schritt, auftrag, rezepte, befund, true)
}

/// Wie [`nachricht`]; `neu_planen` (MA-01): `proxy_plan__request_replan` wird in diesem Zug
/// angeboten. Sonst nennt die Nachricht das Werkzeug nicht.
fn nachricht_mit(
    wf: &str,
    task_id: &str,
    schritt: &proxy_context::PlanSchritt,
    auftrag: &str,
    rezepte: &[String],
    befund: Option<&crate::wiederaufnahme::Befund>,
    neu_planen: bool,
) -> String {
    let geht_nicht = if neu_planen {
        "call proxy_plan__request_replan with the reason; a human approves a new plan."
    } else {
        "stop and explain in your answer why it cannot work; a human decides about a new plan."
    };
    let rezepte = match rezepte {
        [] => String::new(),
        [r] => format!(", recipe {r}"),
        mehrere => format!(", recipes {}", mehrere.join(", ")),
    };
    // ADR-051: Beim ersten Schritt gibt es nichts Früheres
    let frueher = if schritt.nummer > 1 {
        " An earlier step may already have done part of this one: read a file before you change it, \
         keep what is there and add only what is missing."
    } else {
        ""
    };
    let mut text = format!(
        "{PRAEFIX} Step {k} of {n} of the approved work plan for task {wf} (step task {task_id}). \
         The proxy context below shows this step as data: title, description, criteria and \
         expected files, and the steps that are already done. Work only on this step; do not \
         repeat completed steps and do not start later ones.{frueher} Before you finish, build with the \
         approved check plan (proxy_verify__build{rezepte}): the proxy completes the step only after a \
         passing build of the current files. Writing that the step is done changes nothing. If \
         the approved plan cannot work, do not improvise: {geht_nicht}\n\n\
         Task:\n{auftrag}",
        k = schritt.nummer,
        n = schritt.gesamt
    );
    if let Some(h) = befund.and_then(crate::wiederaufnahme::Befund::hinweis) {
        text.push_str("\n\n");
        text.push_str(&h);
    }
    text
}

/// MA-01: Ob die Richtlinie `proxy_plan__request_replan` in einem laufenden Schritt zulassen kann.
fn neu_planen_moeglich<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    sitzung: &Sitzung,
) -> bool {
    bridge
        .werkzeug_aussichtslos(
            sitzung,
            TaskState::Running.as_str(),
            crate::planung::WERKZEUG_NEU_VOLL,
        )
        .is_none()
}

/// Namen der Rezepte des vorgelegten Prüfplans von `wf` (`[a-z0-9_-]`, vom Plan geprüft).
fn rezeptnamen(tm: &TaskManager, wf: &str) -> Result<Vec<String>, String> {
    let (plan, _) = prueflauf::vorgelegter_plan(tm, wf)?;
    Ok(plan.rezepte.into_iter().map(|r| r.name).collect())
}

/// D-I6: Pfade (relativ zum Arbeitsordner), die der Schritt-Task geschrieben hat und die nicht in
/// den `dateien` des Schritts stehen. Ohne `dateien` im Plan gibt es keine Erwartung und damit keine
/// Abweichung.
///
/// AP 4.I-b, I-V11: relativ zum Hauptordner `logisch` (die Entscheidungen nennen ihn auch für eine
/// Strang-Sitzung).
fn abweichung<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    logisch: &Path,
    task_id: &str,
    s: &Schritt,
) -> Result<Vec<String>, String> {
    if s.dateien.is_empty() {
        return Ok(Vec::new());
    }
    let ordner = logisch
        .to_str()
        .ok_or("the working directory is not valid Unicode")?;
    let ao = proxy_index::Arbeitsordner::neu(ordner).map_err(|e| e.to_string())?;
    let windows = matches!(PathFlavor::native(), PathFlavor::Windows);
    // ADR-041: Was das Modell wieder gelöscht hat, nennt der Bericht an anderer Stelle
    let geloescht = mit_tm(bridge, |tm| {
        crate::aenderungen::wieder_geloeschte(tm, &[task_id])
    })?;
    let mut aus = BTreeSet::new();
    for p in crate::kontext::geschriebene_pfade(bridge, task_id)? {
        // Außerhalb des Projekts (ADR-038) zählt der volle Pfad
        let rel = match Path::new(&p).starts_with(logisch) {
            true => ao.aufloesen(&p).map(|m| m.relativ).unwrap_or(p),
            false => p,
        };
        let erwartet = s.dateien.iter().any(|d| {
            if windows {
                d.eq_ignore_ascii_case(&rel)
            } else {
                *d == rel
            }
        });
        if !erwartet && !geloescht.contains_key(&rel) {
            aus.insert(rel);
        }
    }
    Ok(aus.into_iter().collect())
}

/// Schritt-Task nach bestandenem Stop-Gate abschließen (eine Transaktion): Abweichung festhalten,
/// `VALIDATING`, dann `COMPLETED` oder `COMPLETED_WITH_WARNINGS` mit den Nachweisen `schritt` (je
/// Prüf-Task des Gate) und `pruefplan` (wie das Gate sie nannte).
fn schritt_abschliessen(
    tm: &mut TaskManager,
    task_id: &str,
    s: &Schritt,
    session_id: &str,
    nachweise: &[String],
    abweichung: &[String],
) -> Result<TaskState, String> {
    let sys = Principal::System;
    let mut kinder: Vec<&str> = Vec::new();
    for n in nachweise {
        let k = n.split_once(':').map_or(n.as_str(), |(k, _)| k);
        if !kinder.contains(&k) {
            kinder.push(k);
        }
    }
    let mut belege: Vec<Evidence> = kinder
        .iter()
        .map(|k| Evidence {
            check: STEP_EVIDENCE.to_owned(),
            status: CheckStatus::Passed,
            reference: (*k).to_owned(),
        })
        .collect();
    belege.extend(nachweise.iter().map(|n| Evidence {
        check: CHECK_PLAN_EVIDENCE.to_owned(),
        status: CheckStatus::Passed,
        reference: n.clone(),
    }));
    // AP 4.K-d, V3: was das Stop-Gate nicht belegen konnte
    let mut warnungen: Vec<String> = crate::pruefung::torwarnungen(tm, task_id)?
        .iter()
        .map(|w| format!("step {}: {w}", s.id))
        .collect();
    if !abweichung.is_empty() {
        warnungen.push(format!(
            "step {} changed files outside its expected files: {}",
            s.id,
            abweichung.join(", ")
        ));
    }
    let ziel = if warnungen.is_empty() {
        TaskState::Completed
    } else {
        TaskState::CompletedWithWarnings
    };
    tm.atomic(|t| {
        if !abweichung.is_empty() {
            t.record_goose(
                task_id,
                EREIGNIS_ABWEICHUNG,
                json!({ "schritt": s.id, "dateien": abweichung, "erwartet": s.dateien,
                        "session_id": session_id }),
                &sys,
            )?;
        }
        t.transition(
            task_id,
            TaskState::Validating,
            eingabe("proxy-goose schritt: stop gate passed"),
            &sys,
        )?;
        t.transition(
            task_id,
            ziel,
            TransitionInput {
                reason: "proxy-goose schritt: passed check run of the workflow's check plan \
                         after the step started"
                    .into(),
                evidence: belege.clone(),
                warnings: warnungen.clone(),
                approval_id: None,
            },
            &sys,
        )?;
        Ok(())
    })
    .map_err(|e| format!("step task {task_id} not completed: {e}"))?;
    Ok(ziel)
}

/// Workflow-Task abschließen, wenn alle Schritte erledigt sind (eine Transaktion): `VALIDATING`,
/// dann `COMPLETED` (oder mit Warnungen der Schritte `COMPLETED_WITH_WARNINGS`) mit den Nachweisen
/// `arbeitsplan` (Hash des Plans) und `pruefplan` (die des zuletzt abgeschlossenen Schritts).
///
/// AP 4.J-b, J-V7: In derselben Transaktion entsteht der Memory-Eintrag des Systems
/// ([`crate::gedaechtnis::system_vorbereiten`]). Gibt es keinen (keine vollständige Dateiliste, Text
/// nicht abgelegt), schließt der Workflow trotzdem ab. Ergebnis: Angabe `wissen` für die Ausgabe,
/// die Id des Eintrags oder der Grund, warum es keinen gibt.
fn workflow_abschliessen<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    angaben: &Schrittangaben,
) -> Result<Value, String> {
    let ende = Messschritt::neu("ablauf", "workflow_abschliessen", "aufgabe.abschluss");
    messen_sync(ende, || {
        bridge
            .mit_ablage(|a| workflow_abschliessen_in(a, angaben, None))
            .ok_or("event store not available")?
    })
}

fn workflow_abschliessen_in(
    ablage: &mut proxy_sandbox::ablage::Ablage,
    angaben: &Schrittangaben,
    // ADR-049: Nachweise der Übernahme statt der des letzten Schritts
    nachweise: Option<&[String]>,
) -> Result<Value, String> {
    let wf = angaben.workflow.as_str();
    let tm = ablage.tm();
    let wp = freigegebener_arbeitsplan(tm, wf)?;
    let mut letzte: Option<(Vec<Evidence>, i64)> = None;
    let mut warnungen = Vec::new();
    for s in &wp.plan.schritte {
        let id = s.task_id(wf);
        let Some(a) = abschluss(tm, &id)? else {
            return Err(format!("step {} of {wf} is not completed ({id})", s.id));
        };
        warnungen.extend(a.warnungen.iter().map(|w| format!("{id}: {w}")));
        if letzte.as_ref().is_none_or(|(_, l)| a.seq > *l) {
            letzte = Some((a.belege, a.seq));
        }
    }
    let mut belege = vec![Evidence {
        check: WORK_PLAN_EVIDENCE.to_owned(),
        status: CheckStatus::Passed,
        reference: wp.sha256.clone(),
    }];
    match nachweise {
        Some(l) => belege.extend(l.iter().map(|n| Evidence {
            check: CHECK_PLAN_EVIDENCE.to_owned(),
            status: CheckStatus::Passed,
            reference: n.clone(),
        })),
        None => belege.extend(
            letzte
                .map(|(b, _)| b)
                .unwrap_or_default()
                .into_iter()
                .filter(|b| b.check == CHECK_PLAN_EVIDENCE && b.status == CheckStatus::Passed),
        ),
    }
    let ziel = if warnungen.is_empty() {
        TaskState::Completed
    } else {
        TaskState::CompletedWithWarnings
    };
    let eintrag = crate::gedaechtnis::system_vorbereiten(
        ablage,
        wf,
        &wp,
        &belege,
        ziel,
        &angaben.arbeitsordner,
        angaben.projekt.as_deref(),
    );
    let sys = Principal::System;
    ablage
        .tm()
        .atomic(|t| {
            t.transition(
                wf,
                TaskState::Validating,
                eingabe("proxy-goose schritt: all steps of the work plan are done"),
                &sys,
            )?;
            t.transition(
                wf,
                ziel,
                TransitionInput {
                    reason: format!(
                        "proxy-goose schritt: every step of work plan {} completed",
                        wp.sha256
                    ),
                    evidence: belege.clone(),
                    warnings: warnungen.clone(),
                    approval_id: None,
                },
                &sys,
            )?;
            if let Ok(e) = &eintrag {
                e.eintragen(t, None)?;
            }
            Ok(())
        })
        .map_err(|e| format!("workflow {wf} not completed: {e}"))?;
    Ok(match eintrag {
        Ok(e) => json!({ "id": e.id(), "grund": null }),
        Err(g) => json!({ "id": null, "grund": format!("no knowledge entry: {g}") }),
    })
}

/// Workflow `RUNNING` → `BLOCKED`, weil der Schritt `id` gescheitert ist (ein Mensch entscheidet).
/// `true`: mit diesem Aufruf angehalten.
fn workflow_anhalten(tm: &mut TaskManager, wf: &str, id: &str) -> Result<bool, String> {
    if tm.get(wf).map_err(fehler)?.state != TaskState::Running {
        return Ok(false);
    }
    let step = proxy_plan::schritt_task_id(wf, id);
    let st = tm.get(&step).map_err(fehler)?.state;
    tm.transition(
        wf,
        TaskState::Blocked,
        eingabe(&format!(
            "proxy-goose schritt: step {id} ({step}) ended {}; a human decides",
            st.as_str()
        )),
        &Principal::System,
    )
    .map_err(|e| format!("workflow {wf} not blocked: {e}"))?;
    Ok(true)
}

/// Ein Schritt-Zug in einem Aufruf.
#[derive(Debug, Clone)]
pub struct Schrittzug {
    /// Id des Schritts im Plan.
    pub schritt: String,
    pub nummer: u32,
    pub gesamt: u32,
    /// Schritt-Task.
    pub task_id: String,
    /// Goose-Sitzung des Schritt-Task.
    pub session_id: String,
    /// Der Schritt wurde mit diesem Aufruf gezogen.
    pub gezogen: bool,
    /// Die Sitzung wurde mit diesem Aufruf angelegt.
    pub sitzung_neu: bool,
    pub wahl: proxy_models::Wahl,
    pub antworten: Vec<String>,
    pub notizen: Vec<String>,
    /// MA-08: vom Modell geänderte Dateien ohne Nachweis ([`crate::pruefung::ungeprueft`]).
    pub nicht_geprueft: Vec<String>,
    /// Letzte Entscheidung des Stop-Gate in diesem Zug.
    pub tor: Option<Value>,
    pub modell_aufrufe: usize,
    /// Zustand des Schritt-Task nach dem Zug.
    pub zustand: TaskState,
    /// Der Schritt wurde mit diesem Aufruf abgeschlossen.
    pub abgeschlossen: bool,
    /// D-I6: Dateien außerhalb der `dateien` des Schritts (nur beim Abschluss ermittelt).
    pub abweichung: Vec<String>,
    /// I-V7: Planänderung des Modells in diesem Zug (Schritt, Grund, abgebrochene Tasks,
    /// Freigabe).
    pub planaenderung: Option<Value>,
    /// AP 4.J-a, J-V2: Wiederaufnahme-Befund vor dem Zug (nur wenn es etwas zu melden gab).
    pub wiederaufnahme: Option<Value>,
    /// AP 4.K-a, K-V4: Die Frist hat den Zug beendet.
    pub frist_abgelaufen: bool,
}

/// Ergebnis von [`schritt`].
#[derive(Debug, Clone)]
pub struct Schrittergebnis {
    pub workflow: String,
    /// Ziehung 0 in diesem Aufruf.
    pub workflow_gestartet: bool,
    pub zug: Option<Schrittzug>,
    /// Zustand des Workflow-Task nach dem Aufruf.
    pub workflow_zustand: TaskState,
    /// Der Workflow wurde mit diesem Aufruf abgeschlossen.
    pub workflow_abgeschlossen: bool,
    /// Hinweis an den Menschen, wenn es keinen Zug gab.
    pub meldung: Option<String>,
    /// Fortschritt nach dem Aufruf: erledigte und alle Schritte.
    pub erledigt: u32,
    pub gesamt: u32,
    /// AP 4.I-b, I-V11: Strang des Schritts (Kopie, Übernahme), wenn es einen gibt.
    pub strang: Option<Value>,
    /// AP 4.J-b, J-V7: Memory-Eintrag zum Abschluss des Workflow (`id` oder `grund`), nur wenn
    /// dieser Aufruf ihn abgeschlossen hat.
    pub wissen: Option<Value>,
    /// ADR-049: Übernahme eines Auftrags mit Projekt-Shell ([`crate::shellkopie::Uebernahme`]).
    pub uebernahme: Option<Value>,
}

fn fortschritt(tm: &TaskManager, wf: &str) -> Result<(u32, u32), String> {
    let Some(wp) = tm.work_plan(wf).map_err(fehler)? else {
        return Ok((0, 0));
    };
    let tasks = staende(tm, wf)?;
    let f = proxy_plan::fortschritt(&wp.plan, |s| arbeitsplan::stand(tasks.get(&s.id)));
    Ok((f.erledigt, f.gesamt))
}

fn mit_tm<F: FsCheck + Send + Sync + 'static, T>(
    bridge: &Bridge<F>,
    f: impl FnOnce(&mut TaskManager) -> Result<T, String>,
) -> Result<T, String> {
    bridge
        .mit_ablage(|a| f(a.tm()))
        .ok_or("event store not available")?
}

fn ergebnis<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    wf: &str,
    workflow_gestartet: bool,
    zug: Option<Schrittzug>,
    workflow_abgeschlossen: bool,
    meldung: Option<String>,
) -> Result<Schrittergebnis, String> {
    let (erledigt, gesamt) = mit_tm(bridge, |tm| fortschritt(tm, wf))?;
    Ok(Schrittergebnis {
        workflow: wf.to_owned(),
        workflow_gestartet,
        zug,
        workflow_zustand: zustand(bridge, wf)?,
        workflow_abgeschlossen,
        meldung,
        erledigt,
        gesamt,
        strang: None,
        wissen: None,
        uebernahme: None,
    })
}

/// Ein Aufruf (siehe Modul). `broker`: Zugang für `proxy_verify` und das Stop-Gate
/// ([`crate::pruefung::KeinBroker`] ohne Broker). Fehler ohne Zug lassen den Zustand, wie er war;
/// nur ein gescheiterter Schritt hält dabei noch den laufenden Workflow an.
pub async fn schritt<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    zugang: &Modellzugang,
    broker: Box<dyn BrokerZugang>,
    angaben: &Schrittangaben,
) -> Result<Schrittergebnis, String> {
    schritt_mit(bridge, zugang, broker, angaben, Schrittoptionen::default()).await
}

/// Wie [`schritt`], mit Optionen (AP 4.I-b, I-V11: Arbeitskopie).
pub async fn schritt_mit<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    zugang: &Modellzugang,
    mut broker: Box<dyn BrokerZugang>,
    angaben: &Schrittangaben,
    optionen: Schrittoptionen,
) -> Result<Schrittergebnis, String> {
    let wf = angaben.workflow.as_str();
    let mit_shell = mit_tm(bridge, |tm| crate::shellkopie::mit_shell(tm, wf))?;
    let (id, _) = match messen_sync(Messschritt::neu("ablauf", "lage", "analyse.lage"), || {
        mit_tm(bridge, |tm| lage(tm, angaben))
    })? {
        Lage::Abgeschlossen(st) => {
            return ergebnis(
                bridge,
                wf,
                false,
                None,
                false,
                Some(format!(
                    "workflow {wf} is already {}; nothing to do",
                    st.as_str()
                )),
            )
        }
        Lage::Fertig if mit_shell => return shell_uebernehmen(bridge, angaben, broker.as_mut()),
        Lage::Fertig => {
            let wissen = workflow_abschliessen(bridge, angaben)?;
            let _ = crate::strang::aufraeumen(bridge, wf);
            let mut e = ergebnis(
                bridge,
                wf,
                false,
                None,
                true,
                Some(format!(
                    "all steps of {wf} were done; the workflow is completed"
                )),
            )?;
            e.wissen = Some(wissen);
            return Ok(e);
        }
        Lage::Gescheitert { schritt } => {
            mit_tm(bridge, |tm| workflow_anhalten(tm, wf, &schritt))?;
            return Err(format!(
                "step {schritt} of {wf} did not end with a passing build; the workflow is \
                 BLOCKED and a human decides"
            ));
        }
        Lage::Zug { schritt, neu } => (schritt, neu),
    };

    // ADR-049: Ohne Shell des Brokers beginnt nichts; es gibt keinen stillen Wechsel ins Projekt
    let shell = if mit_shell {
        let z = broker
            .shell()
            .map_err(|g| format!("the project shell of {wf} is not available: {g}"))?;
        Some(z.ort)
    } else {
        None
    };

    // Ziehung 0, Schritt bereitstellen, Plan-Schicht und Auftrag
    let bereit = Messschritt::neu("ablauf", "bereitstellen", "planung.schritt");
    let (gestartet, gezogen, s, plan_schicht, auftrag) = messen_sync(bereit, || {
        mit_tm(bridge, |tm| {
            let gestartet = workflow_starten(tm, wf)?;
            let wp = freigegebener_arbeitsplan(tm, wf)?;
            let s = wp
                .plan
                .schritt(&id)
                .cloned()
                .ok_or_else(|| format!("step {id} is not in the work plan of {wf}"))?;
            let gezogen = bereitstellen(tm, wf, &wp, &s)?;
            let schicht = plan_schicht(tm, wf, &wp.plan, &id)?;
            let auftrag =
                crate::planung::auftrag_fuer(arbeitsplan::auftrag(tm, wf)?, wf, &angaben.auftrag)?;
            Ok((gestartet, gezogen, s, schicht, auftrag))
        })
    })?;
    let task_id = s.task_id(wf);
    // AP 4.I-b, I-V11: Strang des Schritts, nur aus dem Event Store
    let strang = mit_tm(bridge, |tm| crate::strang::stand(tm, &task_id))?.filter(|st| !st.entfernt);
    // UW-8, UW-9: eine begonnene oder beendete Übernahme ohne Zug zu Ende bringen
    if let Some(st) = strang
        .as_ref()
        .filter(|st| st.beginn.is_some() && st.konflikt.is_none())
    {
        let u = strang_uebernehmen(bridge, angaben, &s, &task_id, &st.session_id)?;
        let mut wissen = None;
        if u.abgeschlossen
            && mit_tm(bridge, |tm| lage(tm, angaben).map(|l| l == Lage::Fertig)).unwrap_or(false)
        {
            wissen = Some(workflow_abschliessen(bridge, angaben)?);
            let _ = crate::strang::aufraeumen(bridge, wf);
        }
        let meldung = u.meldung.clone().or_else(|| {
            Some(format!(
                "the interrupted takeover of step {} was finished without a turn; the step is {}",
                s.id,
                zustand(bridge, &task_id)
                    .map(|z| z.as_str().to_owned())
                    .unwrap_or_default()
            ))
        });
        let mut e = ergebnis(bridge, wf, gestartet, None, wissen.is_some(), meldung)?;
        e.strang = Some(u.json);
        e.wissen = wissen;
        return Ok(e);
    }
    let mut strang_meldung = None;
    let verknuepft = bridge
        .verknuepfungen()
        .map_err(fehler)?
        .iter()
        .any(|v| v.aktiv && v.sitzung.task_id == task_id);
    let (session_id, sitzung_neu) = if let Some(ort) = &shell {
        shell_sitzung(bridge, angaben, &task_id, &s.rolle, ort, verknuepft).await?
    } else if optionen.kopie && strang.is_none() && !verknuepft {
        let vorlage = Sitzung {
            task_id: task_id.clone(),
            rolle: s.rolle.clone(),
            projekt: angaben.projekt.clone(),
            arbeitsordner: angaben.arbeitsordner.clone(),
        };
        match messen_sync(
            Messschritt::neu("strang", "anlegen", "strang.anlegen"),
            || crate::strang::anlegen(bridge, &vorlage),
        ) {
            Ok(anlage) => (
                strang_sitzung(bridge, angaben, &vorlage, &anlage).await?,
                true,
            ),
            Err(g) => {
                strang_meldung = Some(format!(
                    "no working copy for step {}: {g}; the step works in the main folder",
                    s.id
                ));
                sitzung_fuer(bridge, angaben, &task_id, &s.rolle).await?
            }
        }
    } else {
        sitzung_fuer(bridge, angaben, &task_id, &s.rolle).await?
    };
    let mut zangaben = Zugangaben {
        task_id: task_id.clone(),
        session_id: session_id.clone(),
        arbeitsordner: angaben.arbeitsordner.clone(),
        // J-V3: die Nachricht folgt nach dem Befund (die Prüfung der Sitzung liest sie nicht)
        auftrag: String::new(),
        max_schritte: angaben.max_schritte,
        registry: angaben.registry.clone(),
        goose_wurzel: angaben.goose_wurzel.clone(),
    };
    let sitzung = sitzung_pruefen_als(bridge, &zangaben, Zugart::Schritt).await?;
    // J-V2: Befund der Fortsetzung (eine neue Sitzung hat keinen früheren Zug)
    let befund = if sitzung_neu {
        None
    } else {
        Some(
            messen(
                Messschritt::neu("wiederaufnahme", "festhalten", "kontext.wiederaufnahme"),
                crate::wiederaufnahme::festhalten(
                    bridge,
                    &angaben.goose_wurzel,
                    &session_id,
                    &sitzung,
                ),
            )
            .await?,
        )
    };
    let wiederaufnahme = befund
        .as_ref()
        .filter(|b| b.zu_melden())
        .map(|b| b.als_json(&session_id));
    // J-V3: Nachricht mit Hinweis aus dem Befund
    let rezepte = mit_tm(bridge, |tm| rezeptnamen(tm, wf))?;
    let mut text = nachricht_mit(
        wf,
        &task_id,
        &plan_schicht,
        &auftrag,
        &rezepte,
        befund.as_ref(),
        neu_planen_moeglich(bridge, &sitzung),
    );
    if let Some(aufbau) = mit_tm(bridge, |tm| crate::projekt::aufbau(tm, wf))? {
        text.push_str("\n\n");
        text.push_str(aufbau);
    }
    if mit_shell {
        text.push_str("\n\n");
        text.push_str(crate::shell::HINWEIS);
    }
    // ADR-038: was der Mensch über Ordner außerhalb des Projekts entschieden hat
    if let Some(h) = mit_tm(bridge, |tm| crate::bereiche::hinweis(tm, wf))? {
        text.push_str("\n\n");
        text.push_str(&h);
    }
    crate::spur::auftrag("ablauf", &auftrag, &text);
    zangaben.auftrag = text.clone();
    let (nummer, gesamt) = (plan_schicht.nummer, plan_schicht.gesamt);
    // I-V7: `proxy_plan__request_replan` nur für diese Sitzung und diesen Schritt
    let _planaenderung = bridge.planaenderung(&session_id, wf, &s.id);
    let mut erweiterungen = erweiterungen();
    erweiterungen.push(crate::planung::erweiterung_schritt());
    erweiterungen.extend(mit_tm(bridge, |tm| crate::shell::erweiterung_fuer(tm, wf))?);
    let roh = goose_zug(
        bridge,
        zugang,
        &zangaben,
        &sitzung,
        Zugteile {
            art: Zugart::Schritt,
            erweiterungen,
            nachricht: text,
            pruefung: crate::zug::Pruefquelle::Eigen(broker),
            plan: Some(plan_schicht),
            wahl: None,
            abbruch: None,
            steuerung: optionen.steuerung,
        },
    )
    .await?;

    let tor = ereignisse_seit(bridge, &task_id, EREIGNIS_TOR, roh.beginn)?
        .pop()
        .map(|mut t| {
            if let Some(o) = t.as_object_mut() {
                o.remove("goose");
            }
            t
        });
    let modell_aufrufe = ereignisse_seit(bridge, &task_id, EREIGNIS_AUFRUF, roh.beginn)?.len();
    let planaenderung = ereignisse_seit(bridge, wf, EREIGNIS_PLANAENDERUNG, roh.beginn)?
        .pop()
        .map(|p| {
            json!({ "schritt": p["schritt"], "grund": p["grund"],
                    "abgebrochen": p["abgebrochen"], "freigabe": p["freigabe"] })
        });
    let mut abgeschlossen = false;
    let mut abw = Vec::new();
    let mut strang_json = None;
    if let Some(t) = &tor {
        if t["ergebnis"] == "PASS"
            && zustand(bridge, &task_id)? == TaskState::Running
            && bridge.strangpfade(&sitzung).is_some_and(|p| !p.shell)
        {
            // AP 4.I-b, I-V11: erst übernehmen (UW-1 bis UW-9), dann abschließen
            let u = strang_uebernehmen(bridge, angaben, &s, &task_id, &session_id)?;
            abgeschlossen = u.abgeschlossen;
            abw = u.abweichung;
            strang_json = Some(u.json);
            if u.meldung.is_some() {
                strang_meldung = u.meldung;
            }
        } else if t["ergebnis"] == "PASS" && zustand(bridge, &task_id)? == TaskState::Running {
            let nachweise: Vec<String> = t["nachweise"]
                .as_array()
                .map(|l| {
                    l.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            abw = abweichung(bridge, &angaben.arbeitsordner, &task_id, &s)?;
            let ende = Messschritt::neu("ablauf", "schritt_abschliessen", "aufgabe.schritt");
            messen_sync(ende, || {
                mit_tm(bridge, |tm| {
                    schritt_abschliessen(tm, &task_id, &s, &session_id, &nachweise, &abw)
                })
            })?;
            abgeschlossen = true;
        }
    }
    let schritt_zustand = zustand(bridge, &task_id)?;
    let mut wissen = None;
    let mut meldung = None;
    if planaenderung.is_some() {
        meldung = Some(format!(
            "the model requested a plan change during step {}: the step is {}, the approval is \
             withdrawn and workflow {wf} is {}; plan again (`proxy-goose planen --task {wf}`) and \
             approve the new version",
            s.id,
            schritt_zustand.as_str(),
            zustand(bridge, wf)?.as_str()
        ));
    } else if abgeschlossen {
        if !mit_tm(bridge, |tm| lage(tm, angaben).map(|l| l == Lage::Fertig)).unwrap_or(false) {
            // der nächste Aufruf macht den nächsten Schritt
        } else if mit_shell {
            meldung = Some(format!(
                "all steps of {wf} are done in the working copy; the next call checks and takes over \
                 the files"
            ));
        } else {
            wissen = Some(workflow_abschliessen(bridge, angaben)?);
            let _ = crate::strang::aufraeumen(bridge, wf);
        }
    } else if arbeitsplan::stand(Some(&mit_tm(bridge, |tm| {
        tm.get(&task_id).map_err(fehler)
    })?))
        == proxy_plan::Stand::Gescheitert
    {
        mit_tm(bridge, |tm| workflow_anhalten(tm, wf, &s.id))?;
        meldung = Some(format!(
            "step {} ended {}; the workflow is BLOCKED and a human decides",
            s.id,
            schritt_zustand.as_str()
        ));
    }
    if let Some(f) = roh.fehler {
        if !abgeschlossen && planaenderung.is_none() && !roh.frist_abgelaufen {
            return Err(format!("turn failed: {f}"));
        }
    }
    if roh.frist_abgelaufen && meldung.is_none() && !abgeschlossen {
        meldung = Some(FRIST_ABGELAUFEN.to_owned());
    }
    if meldung.is_none() {
        meldung = strang_meldung;
    }
    if strang_json.is_none() {
        strang_json = strang_anzeige(bridge, &task_id)?;
    }
    let zug = Schrittzug {
        schritt: s.id.clone(),
        nummer,
        gesamt,
        task_id,
        session_id,
        gezogen,
        sitzung_neu,
        wahl: roh.wahl,
        antworten: roh.antworten,
        notizen: roh.notizen,
        nicht_geprueft: roh.nicht_geprueft,
        tor,
        modell_aufrufe,
        zustand: schritt_zustand,
        abgeschlossen,
        abweichung: abw,
        planaenderung,
        wiederaufnahme,
        frist_abgelaufen: roh.frist_abgelaufen,
    };
    let mut e = ergebnis(bridge, wf, gestartet, Some(zug), wissen.is_some(), meldung)?;
    e.strang = strang_json;
    e.wissen = wissen;
    Ok(e)
}

/// ADR-049: Sitzung eines Schritts in der Arbeitskopie des Auftrags. Alle Schritte eines Auftrags teilen
/// sich eine Kopie; sie entsteht mit dem ersten.
async fn shell_sitzung<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    angaben: &Schrittangaben,
    task_id: &str,
    rolle: &str,
    ort: &proxy_sandbox::shelllauf::ShellOrt,
    verknuepft: bool,
) -> Result<(String, bool), String> {
    let vorlage = Sitzung {
        task_id: task_id.to_owned(),
        rolle: rolle.to_owned(),
        projekt: angaben.projekt.clone(),
        arbeitsordner: angaben.arbeitsordner.clone(),
    };
    let pfade = messen_sync(
        Messschritt::neu("shell", "bereitstellen", "strang.anlegen"),
        || crate::shellkopie::bereitstellen(bridge, &angaben.workflow, &vorlage, ort),
    )?;
    if verknuepft {
        return sitzung_fuer(bridge, angaben, task_id, rolle).await;
    }
    let session = SessionManager::new(angaben.goose_wurzel.join("data"))
        .create_session(
            pfade.kopie.clone(),
            format!("proxy:{task_id}"),
            SessionType::User,
            GooseMode::Auto,
        )
        .await
        .map_err(|e| format!("Goose session not created: {e}"))?;
    let sitzung = Sitzung {
        arbeitsordner: pfade.kopie.clone(),
        ..vorlage
    };
    bridge
        .shellsitzung_anmelden(&session.id, sitzung, pfade)
        .map_err(|e| {
            format!(
                "Goose session {} created but not linked (all its tool calls are denied): {e}",
                session.id
            )
        })?;
    Ok((session.id, true))
}

/// ADR-049: Alle Schritte sind fertig. Prüft den Stand der Arbeitskopie, fragt den Menschen, wenn die Liste
/// es verlangt, übernimmt die Dateien ins Projekt, schließt den Auftrag ab und löscht die Kopie.
fn shell_uebernehmen<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    angaben: &Schrittangaben,
    broker: &mut dyn BrokerZugang,
) -> Result<Schrittergebnis, String> {
    use crate::shellkopie::{self, Uebernahme};
    let wf = angaben.workflow.as_str();
    let (u, wissen) = messen_sync(
        Messschritt::neu("shell", "uebernehmen", "strang.uebernahme"),
        || {
            bridge
                .mit_ablage(|a| {
                    let store = crate::strang::absolut(a.ordner())?;
                    let rolle = freigegebener_arbeitsplan(a.tm(), wf)?
                        .plan
                        .schritte
                        .last()
                        .map(|s| s.rolle.clone())
                        .ok_or("the work plan has no steps")?;
                    let vorlage = Sitzung {
                        task_id: wf.to_owned(),
                        rolle,
                        projekt: angaben.projekt.clone(),
                        arbeitsordner: angaben.arbeitsordner.clone(),
                    };
                    let u =
                        shellkopie::uebernehmen(bridge, &store, a.tm(), &vorlage, |tm, _, d| {
                            crate::pruefung::nachweise_der_uebernahme(tm, wf, d, broker)
                        })?;
                    let wissen = match &u {
                        Uebernahme::Uebernommen { nachweise, .. } => {
                            let w = workflow_abschliessen_in(a, angaben, Some(nachweise))?;
                            shellkopie::aufraeumen(a.tm(), wf)?;
                            Some(w)
                        }
                        _ => None,
                    };
                    Ok::<_, String>((u, wissen))
                })
                .ok_or("event store not available")?
        },
    )?;
    let meldung = match &u {
        Uebernahme::Uebernommen { dateien, .. } => format!(
            "{} files of {wf} were checked and taken over; the workflow is completed",
            dateien.len()
        ),
        Uebernahme::Frage {
            abgelehnt: false, ..
        } => format!(
            "nothing was taken over yet: a human decides about the files of {wf} \
             (`proxy-goose uebernahme zeigen --task {wf}`)"
        ),
        Uebernahme::Frage { .. } => {
            format!("nothing was taken over: a human rejected the files of {wf}")
        }
        Uebernahme::Konflikt { grund } => {
            format!("nothing was taken over: {grund}; the workflow is BLOCKED")
        }
    };
    let mut e = ergebnis(bridge, wf, false, None, wissen.is_some(), Some(meldung))?;
    e.uebernahme = Some(u.als_json());
    e.wissen = wissen;
    Ok(e)
}

/// AP 4.I-b, I-V11: Goose-Sitzung in der Kopie anlegen und mit dem Schritt-Task verknüpfen
/// (Ereignis `goose.strang` in derselben Transaktion, SW-7).
async fn strang_sitzung<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    angaben: &Schrittangaben,
    vorlage: &Sitzung,
    anlage: &crate::strang::Anlage,
) -> Result<String, String> {
    let sm = SessionManager::new(angaben.goose_wurzel.join("data"));
    let session = sm
        .create_session(
            anlage.pfade.kopie.clone(),
            format!("proxy:{}", vorlage.task_id),
            SessionType::User,
            GooseMode::Auto,
        )
        .await
        .map_err(|e| format!("Goose session not created: {e}"))?;
    bridge
        .strang_anmelden(
            &session.id,
            Sitzung {
                arbeitsordner: anlage.pfade.kopie.clone(),
                ..vorlage.clone()
            },
            anlage,
        )
        .map_err(|e| {
            format!(
                "Goose session {} created but not linked (all its tool calls are denied): {e}",
                session.id
            )
        })?;
    Ok(session.id)
}

/// Ergebnis von [`strang_uebernehmen`].
struct Strangabschluss {
    abgeschlossen: bool,
    abweichung: Vec<String>,
    json: Value,
    meldung: Option<String>,
}

/// AP 4.I-b, I-V11: Übernahme ([`crate::strang::uebernehmen`]); nach `ende` Abschluss des Schritts
/// mit den Nachweisen der Übernahme und Entfernen der Kopie.
fn strang_uebernehmen<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    angaben: &Schrittangaben,
    s: &Schritt,
    task_id: &str,
    session_id: &str,
) -> Result<Strangabschluss, String> {
    use crate::strang::Uebernahme;
    let u = messen_sync(
        Messschritt::neu("strang", "uebernehmen", "strang.uebernahme"),
        || crate::strang::uebernehmen(bridge, session_id),
    )?;
    let mut json = u.als_json();
    match u {
        Uebernahme::Uebernommen { nachweise, .. } => {
            let abw = abweichung(bridge, &angaben.arbeitsordner, task_id, s)?;
            mit_tm(bridge, |tm| {
                schritt_abschliessen(tm, task_id, s, session_id, &nachweise, &abw)
            })?;
            let meldung = match crate::strang::entfernen(bridge, task_id) {
                Ok(_) => {
                    json["kopie_entfernt"] = json!(true);
                    None
                }
                Err(g) => Some(format!(
                    "step {} is completed, but its working copy was not removed: {g}",
                    s.id
                )),
            };
            Ok(Strangabschluss {
                abgeschlossen: true,
                abweichung: abw,
                json,
                meldung,
            })
        }
        Uebernahme::Aufgefrischt { nr, dateien } => Ok(Strangabschluss {
            abgeschlossen: false,
            abweichung: Vec::new(),
            json,
            meldung: Some(format!(
                "the main folder changed since step {} began ({}): its working copy was \
                 refreshed ({nr} of {}); the next call builds again before the takeover",
                s.id,
                dateien.join(", "),
                crate::strang::MAX_AUFFRISCHUNGEN
            )),
        }),
        Uebernahme::Konflikt { dateien, grund } => Ok(Strangabschluss {
            abgeschlossen: false,
            abweichung: Vec::new(),
            json,
            meldung: Some(format!(
                "step {} cannot be taken over: {grund} ({}); the step and the workflow are \
                 BLOCKED, the working copy stays for review and a human decides",
                s.id,
                dateien.join(", ")
            )),
        }),
    }
}

/// AP 4.I-b, I-V11: Kopie des Strangs für die Ausgabe, wenn es eine gibt.
fn strang_anzeige<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    task_id: &str,
) -> Result<Option<Value>, String> {
    let st = mit_tm(bridge, |tm| crate::strang::stand(tm, task_id))?;
    Ok(st.map(|st| {
        json!({ "kopie": st.pfade.kopie, "entfernt": st.entfernt,
                "auffrischungen": st.auffrischungen })
    }))
}

/// Ein Schritt-Zug als JSON (Ausgabe von `schritt`, je Strang auch in einer Runde).
fn zug_json(z: &Schrittzug) -> Value {
    let mut aus = json!({
        "id": z.schritt,
        "nummer": z.nummer,
        "gesamt": z.gesamt,
        "task_id": z.task_id,
        "session_id": z.session_id,
        "gezogen": z.gezogen,
        "sitzung_neu": z.sitzung_neu,
        "wahl": wahl_json(&z.wahl),
        "antworten": z.antworten,
        "notizen": z.notizen,
        "nicht_geprueft": z.nicht_geprueft,
        "stop_gate": z.tor,
        "modell_aufrufe": z.modell_aufrufe,
        "zustand": z.zustand.as_str(),
        "abgeschlossen": z.abgeschlossen,
        "abweichung": z.abweichung,
        "planaenderung": z.planaenderung,
        "wiederaufnahme": z.wiederaufnahme,
    });
    if z.frist_abgelaufen {
        aus["frist_abgelaufen"] = json!(true);
    }
    aus
}

/// Ergebnis als JSON für die Befehlszeile.
pub fn als_json(e: &Schrittergebnis) -> Value {
    let mut aus = json!({
        "task_id": e.workflow,
        "workflow_gestartet": e.workflow_gestartet,
        "schritt": e.zug.as_ref().map(zug_json),
        "zustand": e.workflow_zustand.as_str(),
        "abgeschlossen": e.workflow_abgeschlossen,
        "fortschritt": { "erledigt": e.erledigt, "gesamt": e.gesamt },
        "meldung": e.meldung,
    });
    // AP 4.I-b, I-V11: nur mit Strang (die Ausgabe von 4.I-a bleibt gleich)
    if let Some(st) = &e.strang {
        aus["strang"] = st.clone();
    }
    // AP 4.J-b, J-V7: nur beim Abschluss des Workflow
    if let Some(w) = &e.wissen {
        aus["wissen"] = w.clone();
    }
    // ADR-049: nur mit Projekt-Shell
    if let Some(u) = &e.uebernahme {
        aus["uebernahme"] = u.clone();
    }
    aus
}

// ---------------------------------------------------------------------------------------------
// AP 4.I-b, I-V12: Koordinator (Runde mit bis zu K Strängen)

/// Was die nächste Runde tut, nur aus dem Event Store gelesen ([`runde_lage`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rundenlage {
    /// Der Workflow ist schon erfolgreich abgeschlossen: nichts zu tun.
    Abgeschlossen(TaskState),
    /// Alle Schritte sind erledigt; der Workflow schließt ohne Zug ab.
    Fertig,
    /// Ein Schritt ist gescheitert; der Workflow wird (oder ist) angehalten.
    Gescheitert {
        /// Id des Schritts.
        schritt: String,
    },
    /// Eine Runde, je in Planreihenfolge.
    Runde {
        /// Gezogene, laufende Schritte (Stränge; keine neue Ziehung).
        laufend: Vec<String>,
        /// Schritte, die beginnen können: angelegt und noch nicht gezogen (I-V8), oder bereit
        /// ([`proxy_plan::bereite`]).
        neu: Vec<String>,
    },
}

/// K des freigegebenen Arbeitsplans von `wf`: Feld `parallel`, ohne Feld oder ohne freigegebenen
/// Plan 1 (dann gilt [`lage`] mit seinen Meldungen). Mit Projekt-Shell immer 1: Alle Schritte teilen sich
/// eine Arbeitskopie (ADR-049).
pub fn k_des_plans(tm: &TaskManager, wf: &str) -> u32 {
    if crate::shellkopie::mit_shell(tm, wf).unwrap_or(true) {
        return 1;
    }
    freigegebener_arbeitsplan(tm, wf).map_or(1, |wp| wp.plan.k())
}

/// Wie [`lage`], für eine Runde (K > 1): alle laufenden Stränge und alle Schritte, die beginnen
/// können; ohne Änderung.
pub fn runde_lage(tm: &TaskManager, angaben: &Schrittangaben) -> Result<Rundenlage, String> {
    let wf = angaben.workflow.as_str();
    let task = match workflow_pruefen(tm, wf)? {
        Ok(t) => t,
        Err(st) => return Ok(Rundenlage::Abgeschlossen(st)),
    };
    let wp = freigegebener_arbeitsplan(tm, wf)?;
    let tasks = staende(tm, wf)?;
    let stand = |s: &Schritt| arbeitsplan::stand(tasks.get(&s.id));
    if let Some(s) = wp
        .plan
        .schritte
        .iter()
        .find(|s| stand(s) == proxy_plan::Stand::Gescheitert)
    {
        return Ok(Rundenlage::Gescheitert {
            schritt: s.id.clone(),
        });
    }
    if wp
        .plan
        .schritte
        .iter()
        .all(|s| stand(s) == proxy_plan::Stand::Erledigt)
    {
        if task.state != TaskState::Running {
            return Err(format!(
                "all steps of {wf} are done, but the workflow is {}",
                task.state.as_str()
            ));
        }
        return Ok(Rundenlage::Fertig);
    }
    let bereit: BTreeSet<&str> = proxy_plan::bereite(&wp.plan, stand)
        .into_iter()
        .map(|s| s.id.as_str())
        .collect();
    let (mut laufend, mut neu) = (Vec::new(), Vec::new());
    for s in &wp.plan.schritte {
        match tasks.get(&s.id).map(|t| t.state) {
            None if bereit.contains(s.id.as_str()) => neu.push(s.id.clone()),
            None => {}
            Some(TaskState::Ready | TaskState::Running) => laufend.push(s.id.clone()),
            Some(
                TaskState::Created
                | TaskState::Analyzing
                | TaskState::Planning
                | TaskState::AwaitingApproval,
            ) => neu.push(s.id.clone()),
            Some(st) if st.is_successful() => {}
            Some(st) => {
                return Err(format!(
                    "step task {} is {}; a human decides",
                    s.task_id(wf),
                    st.as_str()
                ))
            }
        }
    }
    if laufend.is_empty() && neu.is_empty() {
        return Err(format!(
            "no step of {wf} can begin: every open step depends on steps that are not done"
        ));
    }
    pruefplan_pruefen(tm, angaben)?;
    Ok(Rundenlage::Runde { laufend, neu })
}

/// Stufe eines Strangs in einer Runde: die Stufe seiner Rolle ohne Entscheider (Regel, sonst die
/// Standardstufe). So stehen Server, Slots und Kontextgröße vor der Ziehung fest (F-P7, NB-4).
/// Ergebnis: Wahl, Kontext je Slot, Slots des Servers.
fn stufe_der_rolle(zugang: &Modellzugang, rolle: &str) -> Result<(Wahl, u32, u32), String> {
    let mut w = zugang.profile().waehlen(rolle, Antwort::Keine)?;
    if let Herkunft::Standard(_) = w.herkunft {
        w.herkunft = Herkunft::Standard(
            "parallel strands: no rule for the role; the default stage applies without asking \
             the decider (slots and context size are fixed before the round)"
                .to_owned(),
        );
    }
    let server = zugang.server(&w)?;
    Ok((w, server.kontext, server.slots))
}

/// Ein Strang, der in einer Runde einen Zug bekommen könnte.
#[derive(Debug, Clone)]
struct Kandidat {
    schritt: String,
    /// Schon gezogen (läuft).
    gezogen: bool,
    /// Profil und Server der Stufe seiner Rolle.
    server: (String, String),
    kontext: u32,
    slots: u32,
}

/// Wählt die Stränge einer Runde: Kandidaten in ihrer Reihenfolge (laufende zuerst), höchstens `k`
/// Züge; eine neue Ziehung nur, solange weniger als `k` Stränge gezogen sind (`gezogen`); je
/// Server höchstens seine Slots; nur Stränge mit der Kontextgröße des ersten (F-P7). Je Kandidat
/// `Ok` (Zug) oder `Err` mit dem Grund, warum er wartet.
fn runde_waehlen(kandidaten: &[Kandidat], k: u32, gezogen: u32) -> Vec<Result<(), String>> {
    let mut aus = Vec::with_capacity(kandidaten.len());
    let (mut zuege, mut gezogen) = (0u32, gezogen);
    let mut kontext: Option<u32> = None;
    let mut belegt: std::collections::BTreeMap<&(String, String), u32> =
        std::collections::BTreeMap::new();
    for c in kandidaten {
        let n = belegt.get(&c.server).copied().unwrap_or(0);
        let r = if zuege >= k {
            Err(format!("at most {k} strands at a time"))
        } else if !c.gezogen && gezogen >= k {
            Err(format!(
                "{gezogen} strands are active, at most {k} at a time (parallel)"
            ))
        } else if kontext.is_some_and(|x| x != c.kontext) {
            Err(format!(
                "its model server {} has a context of {} tokens per slot, the strands of this \
                 round {}; strands with different context sizes run one after another (F-P7)",
                c.server.1,
                c.kontext,
                kontext.unwrap_or_default()
            ))
        } else if n >= c.slots {
            Err(format!(
                "all {} slots of model server {} are taken by strands of this round",
                c.slots, c.server.1
            ))
        } else {
            Ok(())
        };
        if r.is_ok() {
            zuege += 1;
            if !c.gezogen {
                gezogen += 1;
            }
            kontext.get_or_insert(c.kontext);
            *belegt.entry(&c.server).or_default() += 1;
        }
        aus.push(r);
    }
    aus
}

/// Frist eines Aufrufs von `build` in einer Runde mit `k` Strängen (R-B6): der eigene Prüflauf und
/// bis zu `k − 1` Läufe anderer Stränge, je höchstens die Frist einer Kette, und eine Minute.
pub fn build_frist(k: u32) -> u64 {
    let kette = proxy_sandbox::prueflauf::Fristen::default().kette.as_secs();
    kette.saturating_mul(u64::from(k.max(1))).saturating_add(60)
}

/// Ergebnis eines Strangs in einer Runde.
#[derive(Debug, Clone)]
pub struct Strangergebnis {
    /// Id des Schritts im Plan.
    pub schritt: String,
    /// Schritt-Task.
    pub task_id: String,
    /// Zug des Strangs; ohne: eine unterbrochene Übernahme wurde ohne Zug zu Ende gebracht, oder
    /// der Zug begann nicht (`fehler`).
    pub zug: Option<Schrittzug>,
    /// Kopie und Übernahme, wenn es einen Strang gibt.
    pub strang: Option<Value>,
    pub meldung: Option<String>,
    /// Der Zug begann nicht oder brach ab (die anderen Stränge laufen weiter).
    pub fehler: Option<String>,
}

/// Ergebnis von [`runde`].
#[derive(Debug, Clone)]
pub struct Rundenergebnis {
    pub workflow: String,
    /// Ziehung 0 in diesem Aufruf.
    pub workflow_gestartet: bool,
    /// K des freigegebenen Plans.
    pub k: u32,
    /// K dieser Runde (`--straenge` senkt es).
    pub k_wirksam: u32,
    /// Je Strang der Runde, in Planreihenfolge.
    pub straenge: Vec<Strangergebnis>,
    /// Schritte ohne Zug in dieser Runde, mit Grund.
    pub wartend: Vec<(String, String)>,
    /// Zustand des Workflow-Task nach dem Aufruf.
    pub workflow_zustand: TaskState,
    /// Der Workflow wurde mit diesem Aufruf abgeschlossen.
    pub workflow_abgeschlossen: bool,
    pub meldung: Option<String>,
    pub erledigt: u32,
    pub gesamt: u32,
    /// AP 4.J-b, J-V7: Memory-Eintrag zum Abschluss des Workflow (wie
    /// [`Schrittergebnis::wissen`]).
    pub wissen: Option<Value>,
}

impl Rundenergebnis {
    /// Ein Strang hat einen Fehler (Exit-Code 1 der Befehlszeile).
    pub fn mit_fehler(&self) -> bool {
        self.straenge.iter().any(|g| g.fehler.is_some())
    }
}

/// Ein vorbereiteter Zug eines Strangs.
struct Strangzug {
    /// J-V2: Wiederaufnahme-Befund vor dem Zug.
    wiederaufnahme: Option<Value>,
    s: Schritt,
    task_id: String,
    session_id: String,
    gezogen: bool,
    sitzung_neu: bool,
    zangaben: Zugangaben,
    sitzung: Sitzung,
    schicht: proxy_context::PlanSchritt,
    text: String,
    wahl: Wahl,
    meldung: Option<String>,
}

#[allow(clippy::too_many_arguments)]
fn rundenergebnis<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    wf: &str,
    workflow_gestartet: bool,
    k: (u32, u32),
    straenge: Vec<Strangergebnis>,
    wartend: Vec<(String, String)>,
    workflow_abgeschlossen: bool,
    meldung: Option<String>,
) -> Result<Rundenergebnis, String> {
    let (erledigt, gesamt) = mit_tm(bridge, |tm| fortschritt(tm, wf))?;
    Ok(Rundenergebnis {
        workflow: wf.to_owned(),
        workflow_gestartet,
        k: k.0,
        k_wirksam: k.1,
        straenge,
        wartend,
        workflow_zustand: zustand(bridge, wf)?,
        workflow_abgeschlossen,
        meldung,
        erledigt,
        gesamt,
        wissen: None,
    })
}

/// Schritt des Plans, dessen begonnene Übernahme nicht beendet ist (`beginn` ohne `ende` und ohne
/// Konflikt, Kopie vorhanden), außer dem Schritt-Task `ausser`. Solange es einen gibt, übernimmt
/// eine Runde keinen anderen Strang und beginnt keinen Zug: sonst stünde im Hauptordner ein Stand,
/// den kein Prüflauf gebaut hat (Befund I-V12, UW-8).
fn unterbrochene_uebernahme<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    plan: &Plan,
    wf: &str,
    ausser: Option<&str>,
) -> Result<Option<String>, String> {
    for s in &plan.schritte {
        let task_id = s.task_id(wf);
        if ausser == Some(task_id.as_str()) {
            continue;
        }
        let st = mit_tm(bridge, |tm| crate::strang::stand(tm, &task_id))?;
        if st.is_some_and(|st| {
            !st.entfernt && st.beginn.is_some() && st.ende.is_none() && st.konflikt.is_none()
        }) {
            return Ok(Some(s.id.clone()));
        }
    }
    Ok(None)
}

/// AP 4.I-b, I-V12 (Spezifikation Abschnitt 5): eine Runde des Koordinators für einen Workflow mit
/// `parallel` > 1. Laufende Stränge bekommen ihren Zug in ihrer Sitzung und Kopie (keine neue
/// Ziehung); freie Plätze werden mit Schritten gefüllt, die beginnen können (`runde_waehlen`).
/// Alle Züge laufen gleichzeitig mit **einem** Brokerzugang (Prüfläufe nacheinander, NB-3); die
/// Runde endet, wenn alle Züge geendet haben. Danach übernimmt das System nacheinander jeden
/// Strang mit eigenem bestandenem Stop-Gate (UW-1 bis UW-9). Ist ein Strang gescheitert, gibt es
/// keine neue Ziehung; die übrigen Züge enden regulär und der Workflow geht nach `BLOCKED`.
/// Verlangt ein Strang eine Planänderung, bricht der Koordinator die übrigen Züge an Goose ab;
/// Kopien bleiben liegen. Ein Strang ohne Kopie (Grenzen, Links, Namen) arbeitet im Hauptordner und
/// läuft dann allein. Solange eine begonnene Übernahme nicht beendet ist, beginnt kein Zug und wird
/// kein anderer Strang übernommen (`unterbrochene_uebernahme`).
pub async fn runde<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    zugang: &Modellzugang,
    broker: Box<dyn BrokerZugang>,
    angaben: &Schrittangaben,
    optionen: Schrittoptionen,
) -> Result<Rundenergebnis, String> {
    let wf = angaben.workflow.as_str();
    let k_plan = mit_tm(bridge, |tm| Ok(k_des_plans(tm, wf)))?;
    let k = k_plan.min(optionen.straenge.unwrap_or(k_plan)).max(1);
    let (laufend, neu) = match mit_tm(bridge, |tm| runde_lage(tm, angaben))? {
        Rundenlage::Abgeschlossen(st) => {
            return rundenergebnis(
                bridge,
                wf,
                false,
                (k_plan, k),
                Vec::new(),
                Vec::new(),
                false,
                Some(format!(
                    "workflow {wf} is already {}; nothing to do",
                    st.as_str()
                )),
            )
        }
        Rundenlage::Fertig => {
            let wissen = workflow_abschliessen(bridge, angaben)?;
            let _ = crate::strang::aufraeumen(bridge, wf);
            let mut e = rundenergebnis(
                bridge,
                wf,
                false,
                (k_plan, k),
                Vec::new(),
                Vec::new(),
                true,
                Some(format!(
                    "all steps of {wf} were done; the workflow is completed"
                )),
            )?;
            e.wissen = Some(wissen);
            return Ok(e);
        }
        Rundenlage::Gescheitert { schritt } => {
            mit_tm(bridge, |tm| workflow_anhalten(tm, wf, &schritt))?;
            return Err(format!(
                "step {schritt} of {wf} did not end with a passing build; the workflow is \
                 BLOCKED and a human decides"
            ));
        }
        Rundenlage::Runde { laufend, neu } => (laufend, neu),
    };
    let (gestartet, wp, auftrag) = mit_tm(bridge, |tm| {
        let gestartet = workflow_starten(tm, wf)?;
        let wp = freigegebener_arbeitsplan(tm, wf)?;
        let auftrag =
            crate::planung::auftrag_fuer(arbeitsplan::auftrag(tm, wf)?, wf, &angaben.auftrag)?;
        Ok((gestartet, wp, auftrag))
    })?;
    let schritt_von = |id: &str| -> Result<Schritt, String> {
        wp.plan
            .schritt(id)
            .cloned()
            .ok_or_else(|| format!("step {id} is not in the work plan of {wf}"))
    };
    let mut ergebnisse: Vec<Strangergebnis> = Vec::new();
    let mut wartend: Vec<(String, String)> = Vec::new();

    // UW-8, UW-9: begonnene Übernahmen laufender Stränge ohne Zug zu Ende bringen
    let mut noch_laufend = Vec::new();
    for id in laufend {
        let s = schritt_von(&id)?;
        let task_id = s.task_id(wf);
        let st = mit_tm(bridge, |tm| crate::strang::stand(tm, &task_id))?
            .filter(|st| !st.entfernt && st.beginn.is_some() && st.konflikt.is_none());
        let Some(st) = st else {
            noch_laufend.push(id);
            continue;
        };
        // Ein Fehler betrifft nur diesen Strang (die anderen bekommen ihren Zug)
        let (strang, meldung, fehler) =
            match strang_uebernehmen(bridge, angaben, &s, &task_id, &st.session_id) {
                Ok(u) => {
                    let meldung = u.meldung.clone().or_else(|| {
                        Some(format!(
                            "the interrupted takeover of step {} was finished without a turn; the \
                             step is {}",
                            s.id,
                            zustand(bridge, &task_id)
                                .map(|z| z.as_str().to_owned())
                                .unwrap_or_default()
                        ))
                    });
                    (Some(u.json), meldung, None)
                }
                Err(e) => (
                    strang_anzeige(bridge, &task_id)?,
                    None,
                    Some(format!("takeover not finished: {e}")),
                ),
            };
        ergebnisse.push(Strangergebnis {
            schritt: s.id.clone(),
            task_id,
            zug: None,
            strang,
            meldung,
            fehler,
        });
    }

    // Befund I-V12: Ist eine begonnene Übernahme nicht beendet, läuft kein anderer Strang
    let angehalten = unterbrochene_uebernahme(bridge, &wp.plan, wf, None)?;
    if let Some(x) = &angehalten {
        let grund = format!(
            "the takeover of step {x} was interrupted and is not finished; no other strand runs \
             until it is (the main folder would hold files that no check run built together)"
        );
        for id in noch_laufend.iter().chain(neu.iter()) {
            wartend.push((id.clone(), grund.clone()));
        }
    }

    // Kandidaten: laufende Stränge zuerst, dann neue, je in Planreihenfolge
    let mut kandidaten = Vec::new();
    if angehalten.is_none() && zustand(bridge, wf)? == TaskState::Running {
        for (id, gezogen) in noch_laufend
            .iter()
            .map(|i| (i, true))
            .chain(neu.iter().map(|i| (i, false)))
        {
            let s = schritt_von(id)?;
            let (wahl, kontext, slots) = stufe_der_rolle(zugang, &s.rolle)?;
            kandidaten.push((
                Kandidat {
                    schritt: id.clone(),
                    gezogen,
                    server: (wahl.profil.clone(), wahl.server.clone()),
                    kontext,
                    slots,
                },
                wahl,
            ));
        }
    }
    let liste: Vec<Kandidat> = kandidaten.iter().map(|(c, _)| c.clone()).collect();
    let gezogen_vorher = u32::try_from(noch_laufend.len()).unwrap_or(u32::MAX);
    let gewaehlt = runde_waehlen(&liste, k, gezogen_vorher);

    // Ziehen, Kopie und Sitzung je gewähltem Strang
    let mut zuege: Vec<Strangzug> = Vec::new();
    let mut allein = false;
    for ((c, wahl), r) in kandidaten.into_iter().zip(gewaehlt) {
        if let Err(g) = r {
            wartend.push((c.schritt, g));
            continue;
        }
        if allein {
            wartend.push((
                c.schritt,
                "a strand of this round works in the main folder and runs alone".to_owned(),
            ));
            continue;
        }
        let s = schritt_von(&c.schritt)?;
        let task_id = s.task_id(wf);
        let gezogen = if c.gezogen {
            false
        } else {
            mit_tm(bridge, |tm| bereitstellen(tm, wf, &wp, &s))?
        };
        let strang =
            mit_tm(bridge, |tm| crate::strang::stand(tm, &task_id))?.filter(|st| !st.entfernt);
        let verknuepft = bridge
            .verknuepfungen()
            .map_err(fehler)?
            .iter()
            .any(|v| v.aktiv && v.sitzung.task_id == task_id);
        let mut meldung = None;
        let (session_id, sitzung_neu, hauptordner) = if strang.is_some() {
            let (id, neu) = sitzung_fuer(bridge, angaben, &task_id, &s.rolle).await?;
            (id, neu, false)
        } else if verknuepft {
            // ein Strang ohne Kopie aus einer früheren Runde: läuft allein
            if !zuege.is_empty() {
                wartend.push((
                    s.id.clone(),
                    "it works in the main folder and runs alone, in a later round".to_owned(),
                ));
                continue;
            }
            let (id, neu) = sitzung_fuer(bridge, angaben, &task_id, &s.rolle).await?;
            (id, neu, true)
        } else {
            let vorlage = Sitzung {
                task_id: task_id.clone(),
                rolle: s.rolle.clone(),
                projekt: angaben.projekt.clone(),
                arbeitsordner: angaben.arbeitsordner.clone(),
            };
            match crate::strang::anlegen(bridge, &vorlage) {
                Ok(anlage) => (
                    strang_sitzung(bridge, angaben, &vorlage, &anlage).await?,
                    true,
                    false,
                ),
                Err(g) if !zuege.is_empty() => {
                    wartend.push((
                        s.id.clone(),
                        format!(
                            "no working copy ({g}); in the main folder it runs alone, in a \
                             later round"
                        ),
                    ));
                    continue;
                }
                Err(g) => {
                    meldung = Some(format!(
                        "no working copy for step {}: {g}; the step works in the main folder and \
                         runs alone",
                        s.id
                    ));
                    let (id, neu) = sitzung_fuer(bridge, angaben, &task_id, &s.rolle).await?;
                    (id, neu, true)
                }
            }
        };
        allein = hauptordner;
        let schicht = mit_tm(bridge, |tm| plan_schicht(tm, wf, &wp.plan, &s.id))?;
        let mut zangaben = Zugangaben {
            task_id: task_id.clone(),
            session_id: session_id.clone(),
            arbeitsordner: angaben.arbeitsordner.clone(),
            // J-V3: die Nachricht folgt nach dem Befund
            auftrag: String::new(),
            max_schritte: angaben.max_schritte,
            registry: angaben.registry.clone(),
            goose_wurzel: angaben.goose_wurzel.clone(),
        };
        let sitzung = sitzung_pruefen_als(bridge, &zangaben, Zugart::Schritt).await?;
        // J-V2: Befund der Fortsetzung eines Strangs
        let befund = if sitzung_neu {
            None
        } else {
            Some(
                crate::wiederaufnahme::festhalten(
                    bridge,
                    &angaben.goose_wurzel,
                    &session_id,
                    &sitzung,
                )
                .await?,
            )
        };
        let wiederaufnahme = befund
            .as_ref()
            .filter(|b| b.zu_melden())
            .map(|b| b.als_json(&session_id));
        // J-V3: Nachricht mit Hinweis aus dem Befund
        let rezepte = mit_tm(bridge, |tm| rezeptnamen(tm, wf))?;
        let text = nachricht_mit(
            wf,
            &task_id,
            &schicht,
            &auftrag,
            &rezepte,
            befund.as_ref(),
            neu_planen_moeglich(bridge, &sitzung),
        );
        crate::spur::auftrag("ablauf", &auftrag, &text);
        zangaben.auftrag = text.clone();
        zuege.push(Strangzug {
            wiederaufnahme,
            s,
            task_id,
            session_id,
            gezogen,
            sitzung_neu,
            zangaben,
            sitzung,
            schicht,
            text,
            wahl,
            meldung,
        });
    }
    if allein {
        // der Strang im Hauptordner läuft allein: die übrigen gewählten warten
        let erster = zuege.first().map(|z| z.s.id.clone()).unwrap_or_default();
        wartend.retain(|(id, _)| *id != erster);
    }

    // Züge gleichzeitig: ein Prüfdienst mit einem Broker für alle Sitzungen der Runde (NB-1,
    // NB-3); Planänderung in einem Strang bricht die übrigen ab
    let abbruch: Vec<tokio_util::sync::CancellationToken> = zuege
        .iter()
        .map(|_| tokio_util::sync::CancellationToken::new())
        .collect();
    let sitzungen: Vec<String> = zuege.iter().map(|z| z.session_id.clone()).collect();
    let _pruefung = (!zuege.is_empty()).then(|| {
        bridge.pruefung_fuer(
            broker,
            proxy_sandbox::prueflauf::Fristen::default(),
            &sitzungen,
        )
    });
    let _planaenderungen: Vec<_> = zuege
        .iter()
        .enumerate()
        .map(|(i, z)| {
            let andere: Vec<_> = abbruch
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != i)
                .map(|(_, t)| t.clone())
                .collect();
            let danach: Box<dyn Fn() + Send + Sync> = Box::new(move || {
                for t in &andere {
                    t.cancel();
                }
            });
            bridge.planaenderung_mit(&z.session_id, wf, &z.s.id, Some(danach))
        })
        .collect();
    let frist = build_frist(k);
    let rohe = futures::future::join_all(zuege.iter().zip(&abbruch).map(|(z, token)| {
        let alle = &abbruch;
        let steuerung = optionen.steuerung.clone();
        async move {
            let mut erweiterungen = crate::zug::erweiterungen_mit_frist(Some(frist));
            erweiterungen.push(crate::planung::erweiterung_schritt());
            let r = goose_zug(
                bridge,
                zugang,
                &z.zangaben,
                &z.sitzung,
                Zugteile {
                    art: Zugart::Schritt,
                    erweiterungen,
                    nachricht: z.text.clone(),
                    pruefung: crate::zug::Pruefquelle::Gemeinsam,
                    plan: Some(z.schicht.clone()),
                    wahl: Some(z.wahl.clone()),
                    abbruch: Some(token.clone()),
                    steuerung,
                },
            )
            .await;
            // Läuft der Workflow nicht mehr (Planänderung), enden die übrigen Züge
            if zustand(bridge, wf) != Ok(TaskState::Running) {
                for t in alle {
                    t.cancel();
                }
            }
            r
        }
    }))
    .await;
    drop(_planaenderungen);
    drop(_pruefung);

    // Auswertung je Strang, Übernahmen nacheinander in Planreihenfolge
    for ((z, roh), token) in zuege.into_iter().zip(rohe).zip(&abbruch) {
        let roh = match roh {
            Ok(r) => r,
            Err(e) => {
                ergebnisse.push(Strangergebnis {
                    schritt: z.s.id.clone(),
                    strang: strang_anzeige(bridge, &z.task_id)?,
                    task_id: z.task_id,
                    zug: None,
                    meldung: z.meldung,
                    fehler: Some(e),
                });
                continue;
            }
        };
        let tor = ereignisse_seit(bridge, &z.task_id, EREIGNIS_TOR, roh.beginn)?
            .pop()
            .map(|mut t| {
                if let Some(o) = t.as_object_mut() {
                    o.remove("goose");
                }
                t
            });
        let modell_aufrufe =
            ereignisse_seit(bridge, &z.task_id, EREIGNIS_AUFRUF, roh.beginn)?.len();
        let planaenderung = ereignisse_seit(bridge, wf, EREIGNIS_PLANAENDERUNG, roh.beginn)?
            .into_iter()
            .rfind(|p| p["schritt"] == z.s.id.as_str())
            .map(|p| {
                json!({ "schritt": p["schritt"], "grund": p["grund"],
                        "abgebrochen": p["abgebrochen"], "freigabe": p["freigabe"] })
            });
        let mut abgeschlossen = false;
        let mut abw = Vec::new();
        let mut strang_json = None;
        let mut meldung = z.meldung.clone();
        let mut uebernahme_fehler = None;
        if let Some(t) = &tor {
            if t["ergebnis"] == "PASS" && zustand(bridge, &z.task_id)? == TaskState::Running {
                if bridge.strangpfade(&z.sitzung).is_some() {
                    // Befund I-V12: nicht übernehmen, solange eine andere Übernahme unterbrochen ist
                    let unterbrochen =
                        unterbrochene_uebernahme(bridge, &wp.plan, wf, Some(&z.task_id))?;
                    if let Some(x) = unterbrochen {
                        meldung = Some(format!(
                            "the takeover of step {x} did not finish, so step {} is not taken over \
                             in this round; it stays RUNNING with its working copy until that \
                             takeover is finished",
                            z.s.id
                        ));
                    } else {
                        // Ein Fehler der Übernahme betrifft nur diesen Strang
                        match strang_uebernehmen(bridge, angaben, &z.s, &z.task_id, &z.session_id) {
                            Ok(u) => {
                                abgeschlossen = u.abgeschlossen;
                                abw = u.abweichung;
                                strang_json = Some(u.json);
                                if u.meldung.is_some() {
                                    meldung = u.meldung;
                                }
                            }
                            Err(e) => uebernahme_fehler = Some(format!("takeover not done: {e}")),
                        }
                    }
                } else {
                    let nachweise: Vec<String> = t["nachweise"]
                        .as_array()
                        .map(|l| {
                            l.iter()
                                .filter_map(Value::as_str)
                                .map(str::to_owned)
                                .collect()
                        })
                        .unwrap_or_default();
                    abw = abweichung(bridge, &angaben.arbeitsordner, &z.task_id, &z.s)?;
                    mit_tm(bridge, |tm| {
                        schritt_abschliessen(tm, &z.task_id, &z.s, &z.session_id, &nachweise, &abw)
                    })?;
                    abgeschlossen = true;
                }
            }
        }
        let schritt_zustand = zustand(bridge, &z.task_id)?;
        let abgebrochen = token.is_cancelled() && planaenderung.is_none();
        if abgebrochen && meldung.is_none() {
            meldung = Some(format!(
                "the turn of step {} was cancelled: another strand of this round requested a \
                 plan change; its working copy stays",
                z.s.id
            ));
        }
        if roh.frist_abgelaufen && meldung.is_none() && !abgeschlossen {
            meldung = Some(FRIST_ABGELAUFEN.to_owned());
        }
        let beendet = abgebrochen || roh.frist_abgelaufen;
        let fehler_text = uebernahme_fehler.or_else(|| {
            roh.fehler
                .filter(|_| !abgeschlossen && planaenderung.is_none() && !beendet)
                .map(|f| format!("turn failed: {f}"))
        });
        if strang_json.is_none() {
            strang_json = strang_anzeige(bridge, &z.task_id)?;
        }
        ergebnisse.push(Strangergebnis {
            schritt: z.s.id.clone(),
            task_id: z.task_id.clone(),
            zug: Some(Schrittzug {
                schritt: z.s.id.clone(),
                nummer: z.schicht.nummer,
                gesamt: z.schicht.gesamt,
                task_id: z.task_id,
                session_id: z.session_id,
                gezogen: z.gezogen,
                sitzung_neu: z.sitzung_neu,
                wahl: roh.wahl,
                antworten: roh.antworten,
                notizen: roh.notizen,
                nicht_geprueft: roh.nicht_geprueft,
                tor,
                modell_aufrufe,
                zustand: schritt_zustand,
                abgeschlossen,
                abweichung: abw,
                planaenderung,
                wiederaufnahme: z.wiederaufnahme,
                frist_abgelaufen: roh.frist_abgelaufen,
            }),
            strang: strang_json,
            meldung,
            fehler: fehler_text,
        });
    }

    // Nach der Runde: Planänderung melden, gescheiterte Stränge anhalten, sonst abschließen
    let mut wissen = None;
    let mut meldung = None;
    let wf_zustand = zustand(bridge, wf)?;
    if let Some(p) = ergebnisse
        .iter()
        .find_map(|g| g.zug.as_ref().and_then(|z| z.planaenderung.as_ref()))
    {
        meldung = Some(format!(
            "the model requested a plan change during step {}: the open steps are cancelled \
             (the other turns of this round were stopped, working copies stay), the approval is \
             withdrawn and workflow {wf} is {}; plan again (`proxy-goose planen --task {wf}`) \
             and approve the new version",
            p["schritt"].as_str().unwrap_or_default(),
            wf_zustand.as_str()
        ));
    } else if wf_zustand == TaskState::Running {
        let gescheitert = mit_tm(bridge, |tm| {
            let tasks = staende(tm, wf)?;
            Ok(wp
                .plan
                .schritte
                .iter()
                .find(|s| arbeitsplan::stand(tasks.get(&s.id)) == proxy_plan::Stand::Gescheitert)
                .map(|s| (s.id.clone(), tasks.get(&s.id).map(|t| t.state))))
        })?;
        if let Some((id, st)) = gescheitert {
            mit_tm(bridge, |tm| workflow_anhalten(tm, wf, &id))?;
            meldung = Some(format!(
                "step {id} ended {}; no further step is drawn, the other strands of this round \
                 ended regularly, the workflow is BLOCKED and a human decides",
                st.map(|s| s.as_str()).unwrap_or_default()
            ));
        } else if mit_tm(bridge, |tm| {
            runde_lage(tm, angaben).map(|l| l == Rundenlage::Fertig)
        })
        .unwrap_or(false)
        {
            wissen = Some(workflow_abschliessen(bridge, angaben)?);
            let _ = crate::strang::aufraeumen(bridge, wf);
        }
    } else if wf_zustand == TaskState::Blocked {
        meldung = Some(format!(
            "workflow {wf} is BLOCKED (see the strands of this round); a human decides"
        ));
    }
    let mut e = rundenergebnis(
        bridge,
        wf,
        gestartet,
        (k_plan, k),
        ergebnisse,
        wartend,
        wissen.is_some(),
        meldung,
    )?;
    e.wissen = wissen;
    Ok(e)
}

/// Ergebnis einer Runde als JSON für die Befehlszeile: je Strang wie `schritt` (Zug, Strang,
/// Meldung), dazu die wartenden Schritte.
pub fn runde_als_json(e: &Rundenergebnis) -> Value {
    let mut aus = json!({
        "task_id": e.workflow,
        "workflow_gestartet": e.workflow_gestartet,
        "parallel": { "k": e.k, "wirksam": e.k_wirksam },
        "runde": e.straenge.iter().map(|g| json!({
            "id": g.schritt,
            "task_id": g.task_id,
            "schritt": g.zug.as_ref().map(zug_json),
            "strang": g.strang,
            "meldung": g.meldung,
            "fehler": g.fehler,
        })).collect::<Vec<_>>(),
        "wartend": e.wartend.iter().map(|(id, grund)| json!({
            "id": id, "grund": grund,
        })).collect::<Vec<_>>(),
        "zustand": e.workflow_zustand.as_str(),
        "abgeschlossen": e.workflow_abgeschlossen,
        "fortschritt": { "erledigt": e.erledigt, "gesamt": e.gesamt },
        "meldung": e.meldung,
    });
    if let Some(w) = &e.wissen {
        aus["wissen"] = w.clone();
    }
    aus
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(id: &str, gezogen: bool, server: &str, kontext: u32, slots: u32) -> Kandidat {
        Kandidat {
            schritt: id.to_owned(),
            gezogen,
            server: ("p".to_owned(), server.to_owned()),
            kontext,
            slots,
        }
    }

    fn ok(r: &[Result<(), String>]) -> Vec<bool> {
        r.iter().map(Result::is_ok).collect()
    }

    /// KI-12.4 (Teil, reine Auswahl): Slots, Kontextgröße, K und Ziehungen.
    #[test]
    fn auswahl_der_runde() {
        // K = 3, ein Server mit 2 Slots: zwei Stränge
        let r = runde_waehlen(
            &[
                c("a", false, "k1", 100, 2),
                c("b", false, "k1", 100, 2),
                c("c", false, "k1", 100, 2),
            ],
            3,
            0,
        );
        assert_eq!(ok(&r), [true, true, false]);
        assert!(r[2].as_ref().expect_err("wartet").contains("all 2 slots"));
        // verschiedene Kontextgrößen nacheinander
        let r = runde_waehlen(
            &[c("a", true, "k1", 100, 4), c("b", false, "k2", 50, 4)],
            2,
            1,
        );
        assert_eq!(ok(&r), [true, false]);
        assert!(r[1].as_ref().expect_err("wartet").contains("F-P7"));
        // gleiche Kontextgröße auf zwei Servern: gleichzeitig
        let r = runde_waehlen(
            &[c("a", false, "k1", 100, 1), c("b", false, "k2", 100, 1)],
            2,
            0,
        );
        assert_eq!(ok(&r), [true, true]);
        // K = 2: laufende zuerst; keine dritte Ziehung
        let r = runde_waehlen(
            &[
                c("a", true, "k1", 100, 4),
                c("b", true, "k1", 100, 4),
                c("c", false, "k1", 100, 4),
            ],
            2,
            2,
        );
        assert_eq!(ok(&r), [true, true, false]);
        assert!(r[2].as_ref().expect_err("wartet").contains("at most 2"));
        // --straenge 1 bei zwei laufenden: einer wartet, keiner wird gezogen
        let r = runde_waehlen(
            &[
                c("a", true, "k1", 100, 4),
                c("b", true, "k1", 100, 4),
                c("c", false, "k1", 100, 4),
            ],
            1,
            2,
        );
        assert_eq!(ok(&r), [true, false, false]);
    }

    #[test]
    fn frist_deckt_das_warten() {
        let kette = proxy_sandbox::prueflauf::Fristen::default().kette.as_secs();
        assert_eq!(build_frist(1), kette + 60);
        assert_eq!(build_frist(4), 4 * kette + 60);
        assert!(build_frist(2) > goose::config::extensions::DEFAULT_EXTENSION_TIMEOUT);
    }
}
