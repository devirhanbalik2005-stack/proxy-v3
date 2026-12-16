//! AP 4.I, I-V7 (Plan `ap4/AP4_4I_PLAN.md`, D-I8; Spezifikation I-V1 mit F-I5 und F-I6;
//! ADR-024): Planänderung mit neuer Freigabe.
//!
//! Ein Mensch (`proxy-goose arbeitsplan neu --grund`) oder das Modell im Schritt-Zug (Werkzeug
//! `proxy_plan__request_replan`, [`crate::planung`]) verlangt eine neue Version des Arbeitsplans.
//! [`aendern`] hält die Ausführung an und führt den Workflow zurück in die PLAN-Phase:
//!
//! 1. Die Freigabe des zuletzt vorgelegten Plans wird zurückgezogen (`PENDING` oder `GRANTED` →
//!    `CANCELLED`; für einen Menschen mit seinem Namen, für das Modell durch das System). Ab hier
//!    zieht der Workflow keinen Schritt mehr (Z-3, Z-4); die Freigabe ist nie wieder verwendbar.
//! 2. In **einer** Transaktion: jeder offene Schritt-Task des Workflow → `CANCELLED` (F-I6, V-6),
//!    der Workflow `RUNNING` oder `READY` → `BLOCKED` → `PLANNING` (aus `BLOCKED` und
//!    `NEEDS_REVIEW` direkt nach `PLANNING`) und das Ereignis [`EREIGNIS_PLANAENDERUNG`] mit
//!    Quelle, Grund, Version, Hash, Freigabe und den abgebrochenen Schritt-Tasks.
//!
//! Bricht der Prozess zwischen 1 und 2 ab, holt dieselbe Anforderung des Menschen Schritt 2 nach
//! (`nachgeholt`), ohne die Freigabe ein zweites Mal anzufassen; ebenso nach `arbeitsplan
//! zurueckziehen` an einem laufenden Workflow (I-V5).
//!
//! Danach braucht es einen PLAN-Zug (`proxy-goose planen`) oder einen Plan des Menschen
//! (`arbeitsplan vorlegen`). Die neue Version schreibt `proxy_plan::fortschreiben` fort:
//! erledigte Schritte stehen unverändert darin und werden vermerkt, Ids abgebrochener Schritte
//! sind gesperrt (F-I5: eine Wiederholung ist ein neuer Schritt mit neuer Id). Jede neue Version
//! braucht eine neue Freigabe durch einen Menschen (D-I8, auch für kleine Änderungen). Der
//! PLAN-Zug zeigt dem Modell den Grund und die vorige Version mit ihrem Stand als Daten
//! ([`anlass`]).

use proxy_tasks::{Approval, ApprovalStatus, Principal, TaskManager, TaskState, TransitionInput};
use serde_json::{json, Value};

use crate::arbeitsplan::{self, MAX_GRUND};

/// Ereignis am Workflow-Task: eine Planänderung (`quelle` = `mensch` oder `modell`, `von`,
/// `session_id`, `tool_request_id`, `schritt`, `grund`, `version`, `sha256`, `freigabe`,
/// `freigabe_vorher`, `abgebrochen`, `vorher`, `nachgeholt`).
pub const EREIGNIS_PLANAENDERUNG: &str = "goose.planaenderung";

fn fehler(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Wer die Planänderung verlangt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Quelle {
    /// Ein Mensch über `proxy-goose arbeitsplan neu` (Name aus `--von`).
    Mensch {
        /// Name des Menschen.
        von: String,
    },
    /// Das Modell im Schritt-Zug über `proxy_plan__request_replan`.
    Modell {
        /// Goose-Sitzung des Schritt-Task.
        session_id: String,
        /// Id des Werkzeugaufrufs.
        aufruf: String,
        /// Id des laufenden Schritts im Plan.
        schritt: String,
    },
}

impl Quelle {
    fn as_str(&self) -> &'static str {
        match self {
            Quelle::Mensch { .. } => "mensch",
            Quelle::Modell { .. } => "modell",
        }
    }

    fn wer(&self) -> String {
        match self {
            Quelle::Mensch { von } => format!("a human ({von})"),
            Quelle::Modell { schritt, .. } => format!("the model during step {schritt}"),
        }
    }
}

/// Ergebnis von [`aendern`].
#[derive(Debug, Clone)]
pub struct Planaenderung {
    /// Version und Hash des zuletzt vorgelegten Plans (fehlen, wenn es noch keinen gab).
    pub version: Option<u32>,
    pub sha256: Option<String>,
    /// Die Freigabe dieses Plans nach der Änderung.
    pub freigabe: Option<Approval>,
    /// Abgebrochene Schritt-Tasks.
    pub abgebrochen: Vec<String>,
    /// Zustand des Workflow vorher und nachher.
    pub vorher: TaskState,
    pub zustand: TaskState,
    /// Die Freigabe war schon zurückgezogen: nur Schritt 2 wurde (nach-)geholt.
    pub nachgeholt: bool,
}

fn eingabe(reason: String) -> TransitionInput {
    TransitionInput {
        reason,
        ..Default::default()
    }
}

/// Prüft den Grund einer Planänderung: Pflicht, Regeln für mehrzeilige Plantexte
/// (`proxy_plan::text_fehler`, höchstens [`MAX_GRUND`] Zeichen).
pub fn grund_pruefen(grund: &str) -> Result<(), String> {
    if grund.trim().is_empty() {
        return Err("a plan change needs a reason".into());
    }
    match proxy_plan::text_fehler(grund, MAX_GRUND, true) {
        None => Ok(()),
        Some(g) => Err(format!("reason: {g}")),
    }
}

/// Planänderung für den Workflow `wf` (siehe Modul). Zulässig für einen Workflow-Task ohne
/// Eltern-Task in `RUNNING`, `READY`, `BLOCKED` oder `NEEDS_REVIEW`; für das Modell nur aus dem
/// laufenden Schritt `schritt` (Schritt-Task `RUNNING`, aus der erteilten Freigabe gezogen,
/// Workflow `RUNNING`).
pub fn aendern(
    tm: &mut TaskManager,
    wf: &str,
    quelle: &Quelle,
    grund: &str,
) -> Result<Planaenderung, String> {
    grund_pruefen(grund)?;
    let task = tm.get(wf).map_err(fehler)?;
    if let Some(eltern) = &task.parent_id {
        return Err(format!(
            "task {wf} is a child task of {eltern}: only the work plan of a top-level workflow \
             task changes"
        ));
    }
    let wp = tm.work_plan(wf).map_err(fehler)?;
    let freigabe = match &wp {
        Some(w) => Some(tm.approval(w.approval_id).map_err(fehler)?),
        None => None,
    };
    let offen = freigabe
        .as_ref()
        .is_some_and(|a| matches!(a.status, ApprovalStatus::Pending | ApprovalStatus::Granted));
    let vorher = task.state;
    match vorher {
        TaskState::Running | TaskState::Ready | TaskState::Blocked | TaskState::NeedsReview => {}
        TaskState::AwaitingApproval => {
            return Err(format!(
                "workflow {wf} has not started (AWAITING_APPROVAL): reject or withdraw work plan \
                 version {} with a reason instead (`proxy-goose arbeitsplan ablehnen` or \
                 `arbeitsplan zurueckziehen` with --grund)",
                wp.as_ref().map_or(0, |w| w.version)
            ))
        }
        TaskState::Planning => {
            return Err(format!(
                "workflow {wf} is already in PLANNING: plan it (`proxy-goose planen` or \
                 `arbeitsplan vorlegen`)"
            ))
        }
        s => {
            return Err(format!(
                "workflow {wf} is {}; its work plan cannot change",
                s.as_str()
            ))
        }
    }
    if wp.is_none() && vorher != TaskState::NeedsReview {
        return Err(format!("task {wf} has no work plan; nothing to change"));
    }
    if let Quelle::Modell { schritt, .. } = quelle {
        if vorher != TaskState::Running || !offen {
            return Err(format!(
                "workflow {wf} is {} with approval {}: a plan change from a step needs a running \
                 workflow with a granted work plan",
                vorher.as_str(),
                freigabe.as_ref().map_or("none", |a| a.status.as_str())
            ));
        }
        let id = proxy_plan::schritt_task_id(wf, schritt);
        let st = tm.get(&id).map_err(fehler)?;
        let gezogen = tm
            .plan_draw(&id)
            .map_err(fehler)?
            .is_some_and(|z| z.workflow == wf && z.step.as_deref() == Some(schritt.as_str()));
        if st.state != TaskState::Running || !gezogen {
            return Err(format!(
                "step task {id} is {} and {}drawn from the work plan of {wf}: no plan change",
                st.state.as_str(),
                if gezogen { "" } else { "not " }
            ));
        }
    }
    let nachgeholt = !offen && freigabe.is_some();
    let freigabe_vorher = freigabe.as_ref().map(|a| a.status);

    // 1. Freigabe zurückziehen: danach keine Ziehung mehr
    if let (true, Some(a)) = (offen, &freigabe) {
        let by = match quelle {
            Quelle::Mensch { von } => Principal::User(von.clone()),
            Quelle::Modell { .. } => Principal::System,
        };
        tm.cancel_approval(a.id, &by)
            .map_err(|e| format!("work plan approval {} not withdrawn: {e}", a.id))?;
    }

    // 2. Offene Schritt-Tasks abbrechen, Workflow nach PLANNING, Ereignis (eine Transaktion)
    let offene: Vec<String> = arbeitsplan::schritt_tasks(tm, wf)?
        .into_values()
        .filter(|t| !t.state.is_final())
        .map(|t| t.id)
        .collect();
    let wer = quelle.wer();
    let mut payload = json!({
        "quelle": quelle.as_str(),
        "grund": grund,
        "version": wp.as_ref().map(|w| w.version),
        "sha256": wp.as_ref().map(|w| w.sha256.clone()),
        "freigabe": freigabe.as_ref().map(|a| a.id),
        "freigabe_vorher": freigabe_vorher.map(|s| s.as_str()),
        "abgebrochen": offene,
        "vorher": vorher.as_str(),
        "nachgeholt": nachgeholt,
    });
    match quelle {
        Quelle::Mensch { von } => payload["von"] = json!(von),
        Quelle::Modell {
            session_id,
            aufruf,
            schritt,
        } => {
            payload["session_id"] = json!(session_id);
            payload["tool_request_id"] = json!(aufruf);
            payload["schritt"] = json!(schritt);
        }
    }
    let sys = Principal::System;
    let zustand = tm
        .atomic(|t| {
            for id in &offene {
                t.transition(
                    id,
                    TaskState::Cancelled,
                    eingabe(format!(
                        "plan change requested by {wer}: the step of the old work plan ends"
                    )),
                    &sys,
                )?;
            }
            if matches!(t.get(wf)?.state, TaskState::Running | TaskState::Ready) {
                t.transition(
                    wf,
                    TaskState::Blocked,
                    eingabe(format!("plan change requested by {wer}: execution stops")),
                    &sys,
                )?;
            }
            t.transition(
                wf,
                TaskState::Planning,
                eingabe(format!(
                    "plan change requested by {wer}: a new work plan version is needed"
                )),
                &sys,
            )?;
            t.record_goose(wf, EREIGNIS_PLANAENDERUNG, payload.clone(), &sys)?;
            Ok(t.get(wf)?.state)
        })
        .map_err(|e| format!("plan change of {wf} not recorded: {e}"))?;
    let freigabe = match &freigabe {
        Some(a) => Some(tm.approval(a.id).map_err(fehler)?),
        None => None,
    };
    Ok(Planaenderung {
        version: wp.as_ref().map(|w| w.version),
        sha256: wp.map(|w| w.sha256),
        freigabe,
        abgebrochen: payload["abgebrochen"]
            .as_array()
            .map(|l| {
                l.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default(),
        vorher,
        zustand,
        nachgeholt,
    })
}

/// Der Anlass der laufenden PLAN-Phase, wenn es eine Planänderung ist: die letzte
/// [`EREIGNIS_PLANAENDERUNG`] von `wf` nach der letzten Vorlage eines Plans.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Anlass {
    pub quelle: Quelle,
    pub grund: String,
    /// Version des Plans, dessen Ausführung anhielt (fehlt ohne Plan).
    pub version: Option<u32>,
}

/// Siehe [`Anlass`].
pub fn anlass(tm: &TaskManager, wf: &str) -> Result<Option<Anlass>, String> {
    let ev = tm.store().task_events(wf).map_err(fehler)?;
    let Some(e) = ev
        .iter()
        .rev()
        .take_while(|e| e.kind != proxy_tasks::WORK_PLAN_PRESENTED)
        .find(|e| e.kind == EREIGNIS_PLANAENDERUNG)
    else {
        return Ok(None);
    };
    let p = e.payload_value().map_err(fehler)?;
    let text = |k: &str| p[k].as_str().unwrap_or_default().to_owned();
    let quelle = match p["quelle"].as_str() {
        Some("modell") => Quelle::Modell {
            session_id: text("session_id"),
            aufruf: text("tool_request_id"),
            schritt: text("schritt"),
        },
        _ => Quelle::Mensch { von: text("von") },
    };
    Ok(Some(Anlass {
        quelle,
        grund: text("grund"),
        version: p["version"].as_u64().and_then(|v| u32::try_from(v).ok()),
    }))
}

/// Ergebnis als JSON für die Befehlszeile.
pub fn als_json(wf: &str, a: &Planaenderung) -> Value {
    json!({
        "task_id": wf,
        "version": a.version,
        "sha256": a.sha256,
        "freigabe": a.freigabe.as_ref().map(|f| json!({ "id": f.id, "status": f.status.as_str() })),
        "abgebrochen": a.abgebrochen,
        "vorher": a.vorher.as_str(),
        "zustand": a.zustand.as_str(),
        "nachgeholt": a.nachgeholt,
        "naechster_schritt": format!(
            "plan again: `proxy-goose planen --task {wf}` (PLAN turn) or `proxy-goose \
             arbeitsplan vorlegen --task {wf}`; a human approves the new version before any step \
             runs"
        ),
    })
}
