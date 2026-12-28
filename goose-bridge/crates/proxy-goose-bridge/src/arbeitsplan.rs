//! AP 4.I, I-V5 (Plan `ap4/AP4_4I_PLAN.md`, D-I8, ADR-024): Arbeitsplan aus Sicht des Menschen.
//!
//! Gemeinsame Teile für den PLAN-Zug ([`crate::planung`]) und die Befehle `aufgabe` und
//! `arbeitsplan` von `proxy-goose`:
//!
//! - **Auftrag:** Ein Mensch legt einen Workflow-Task mit Titel und Auftrag an ([`anlegen`]); der
//!   Auftrag steht als [`EREIGNIS_AUFTRAG`] im Event Store, in derselben Transaktion wie
//!   `task.created`. Der PLAN-Zug liest ihn von dort ([`auftrag`]).
//! - **Vorlage:** [`vorbereiten`] prüft einen Plan (`proxy_plan::pruefen`) und schreibt ihn fort,
//!   wenn es schon einen gibt; [`vorlegen`] legt ihn als System vor (`present_work_plan`) und hält
//!   die Einreichung fest, für den PLAN-Zug wie für einen Plan, den ein Mensch als Datei vorlegt
//!   (D-I8).
//! - **Entscheidung:** nur ein Mensch (`Principal::User`, Name aus `--von`), nur für den zuletzt
//!   vorgelegten Plan mit genau seinem Hash: [`freigeben`] (nur `PENDING`, nur einmal) und
//!   [`zuruecknehmen`] (ablehnen oder zurückziehen, mit Grund). Danach führt das System einen
//!   wartenden Workflow nach `PLANNING` zurück und hält den Grund als [`EREIGNIS_RUECKNAHME`] fest;
//!   der nächste PLAN-Zug zeigt ihn dem Modell als Daten ([`ruecknahme`]).
//! - **Anzeige:** [`anzeige`] (Plan, Hash, Freigabe, Unterschied zur Vorversion) und
//!   [`uebersicht`] (Zustand, Planversion, „Schritt k von n“, Schritte mit Zustand, verbrauchte
//!   Prüfläufe). Alles aus dem Event Store.

use std::collections::{BTreeMap, BTreeSet};

use proxy_plan::{Auswahl, Belegung, Blockade, Fehlerliste, Plan, Schritt, Stand};
use proxy_sandbox::protokoll::Sha256Hex;
use proxy_tasks::{
    Approval, ApprovalStatus, Principal, Task, TaskManager, TaskState, TaskTx, TransitionInput,
    WorkPlan, CHECK_PLAN_SUBJECT_PREFIX, WORK_PLAN_PRESENTED,
};
use serde_json::{json, Map, Value};

/// Ereignis mit dem Auftrag eines Workflow-Task (`text`, `sha256`, `zeichen`, `von`).
pub const EREIGNIS_AUFTRAG: &str = "goose.auftrag";
/// Ereignis einer Rücknahme durch einen Menschen (`art`: `abgelehnt` oder `zurueckgezogen`,
/// `sha256`, `version`, `freigabe`, `von`, `grund`).
pub const EREIGNIS_RUECKNAHME: &str = "goose.arbeitsplan_ruecknahme";
/// Größte Auftragsdatei in Bytes; zugleich höchstens so viele Zeichen.
pub const MAX_AUFTRAG: usize = 16 * 1024;
/// Längster Grund einer Ablehnung oder Rücknahme (Zeichen).
pub const MAX_GRUND: usize = proxy_plan::MAX_BESCHREIBUNG;
/// Größte Plandatei, die ein Mensch vorlegt (Bytes, auch eingerückt); die kanonische Form prüft
/// `proxy_plan::pruefen` (`proxy_plan::MAX_PLAN_BYTES`).
pub const MAX_PLAN_DATEI: usize = 4 * proxy_plan::MAX_PLAN_BYTES;

fn fehler(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Text eines Auftrags oder Grunds: ein Byte-Order-Mark am Anfang entfällt, `\r\n` wird `\n`
/// (Windows), Leerraum am Ende entfällt; dann gelten die Regeln für mehrzeilige Plantexte
/// (`proxy_plan::text_fehler`: keine Steuerzeichen außer `\n` und `\t`, kein einzelnes `\r`, keine
/// Bidi-Steuerung oder Null-Breite).
pub fn text_lesen(roh: &str, max: usize, was: &str) -> Result<String, String> {
    let t = roh.strip_prefix('\u{FEFF}').unwrap_or(roh);
    let t = t.replace("\r\n", "\n");
    let t = t.trim_end().to_owned();
    match proxy_plan::text_fehler(&t, max, true) {
        None => Ok(t),
        Some(g) => Err(format!("{was}: {g}")),
    }
}

/// Payloads der Ereignisse `kind` von `task_id`, in Reihenfolge.
fn ereignisse(tm: &TaskManager, task_id: &str, kind: &str) -> Result<Vec<Value>, String> {
    tm.store()
        .task_events(task_id)
        .map_err(fehler)?
        .into_iter()
        .filter(|e| e.kind == kind)
        .map(|e| serde_json::from_str::<Value>(&e.payload).map_err(fehler))
        .collect()
}

fn sha256_von(text: &str) -> String {
    Sha256Hex::von_bytes(text.as_bytes()).as_str().to_owned()
}

// ---------------------------------------------------------------------------------------------
// Auftrag

/// Auftrag eines Workflow-Task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Auftrag {
    pub text: String,
    pub sha256: String,
    /// Der Mensch, der den Task angelegt hat.
    pub von: String,
}

/// Legt den Workflow-Task `task_id` an (`Principal::User`) und hält seinen Auftrag fest, in einer
/// Transaktion. `auftrag` kommt aus [`text_lesen`].
pub fn anlegen(
    tm: &mut TaskManager,
    task_id: &str,
    titel: &str,
    auftrag: &str,
    von: &str,
) -> Result<Task, String> {
    anlegen_im_projekt(tm, task_id, titel, auftrag, von, None)
}

/// Wie [`anlegen`]; `projekt` (Schritt 5): in derselben Transaktion der Projektordner und der
/// Ausgangsstand seiner Dateien ([`crate::projekt::EREIGNIS_PROJEKT`]).
pub fn anlegen_im_projekt(
    tm: &mut TaskManager,
    task_id: &str,
    titel: &str,
    auftrag: &str,
    von: &str,
    projekt: Option<&crate::projekt::Projekt>,
) -> Result<Task, String> {
    if task_id == crate::gedaechtnis::SYSTEM_TASK {
        return Err(format!(
            "--task {task_id:?} is reserved for the project knowledge of the proxy"
        ));
    }
    if let Some(g) = proxy_plan::text_fehler(titel, proxy_plan::MAX_TITEL, false) {
        return Err(format!("--titel: {g}"));
    }
    if let Some(g) = proxy_plan::text_fehler(auftrag, MAX_AUFTRAG, true) {
        return Err(format!("assignment: {g}"));
    }
    // Die Ids der Schritt-Tasks (`<task>.schritt-<id>`) müssen passen.
    let laengste = proxy_plan::schritt_task_id(task_id, &"x".repeat(proxy_plan::MAX_ID));
    if laengste.len() > proxy_plan::MAX_TASK_ID {
        return Err(format!(
            "--task {task_id:?} is too long: step task ids ({laengste}) may have at most {} \
             characters",
            proxy_plan::MAX_TASK_ID
        ));
    }
    let payload = json!({
        "text": auftrag,
        "sha256": sha256_von(auftrag),
        "zeichen": auftrag.chars().count(),
        "von": von,
    });
    let projekt = projekt.map(|p| p.als_ereignis()).transpose()?;
    tm.atomic(|t| {
        let task = t.create(task_id, titel, &Principal::User(von.to_owned()))?;
        t.record_goose(task_id, EREIGNIS_AUFTRAG, payload, &Principal::System)?;
        if let Some(p) = projekt {
            t.record_goose(
                task_id,
                crate::projekt::EREIGNIS_PROJEKT,
                p,
                &Principal::System,
            )?;
        }
        Ok(task)
    })
    .map_err(fehler)
}

/// Der Mensch `von` gibt die Aufgabe auf (Schritt 5): offene und erteilte Freigaben zurückgezogen,
/// offene Schritt-Tasks und die Aufgabe selbst nach `CANCELLED`. Dateien im Arbeitsordner bleiben,
/// wie sie sind. Prüf-Tasks bleiben unberührt: Einen offenen schließt nur `broker recover`.
pub fn abbrechen(tm: &mut TaskManager, wf: &str, von: &str, grund: &str) -> Result<Task, String> {
    if let Some(g) = proxy_plan::text_fehler(grund, MAX_GRUND, true) {
        return Err(format!("--grund: {g}"));
    }
    let task = tm.get(wf).map_err(fehler)?;
    if let Some(eltern) = &task.parent_id {
        return Err(format!(
            "task {wf} is a child task of {eltern}: only a top-level task can be cancelled"
        ));
    }
    if task.state.is_final() {
        return Err(format!("task {wf} is already {}", task.state.as_str()));
    }
    let mensch = Principal::User(von.to_owned());
    // Zuerst die Freigaben: danach keine Ziehung mehr, auch nach einem Absturz an dieser Stelle
    for p in ereignisse(tm, wf, "approval.requested")? {
        let Some(id) = p["approval_id"].as_i64() else {
            continue;
        };
        let a = tm.approval(id).map_err(fehler)?;
        if matches!(a.status, ApprovalStatus::Pending | ApprovalStatus::Granted) {
            tm.cancel_approval(id, &mensch).map_err(fehler)?;
        }
    }
    let offene: Vec<String> = schritt_tasks(tm, wf)?
        .into_values()
        .filter(|t| !t.state.is_final())
        .map(|t| t.id)
        .collect();
    let ein = |reason: String| TransitionInput {
        reason,
        ..Default::default()
    };
    tm.atomic(|t| {
        for id in &offene {
            t.transition(
                id,
                TaskState::Cancelled,
                ein(format!("workflow {wf} cancelled by {von}")),
                &mensch,
            )?;
        }
        t.transition(wf, TaskState::Cancelled, ein(grund.to_owned()), &mensch)
    })
    .map_err(|e| format!("task {wf} not cancelled: {e}"))
}

/// Der Auftrag von `task_id` (das letzte [`EREIGNIS_AUFTRAG`]), Hash nachgerechnet.
pub fn auftrag(tm: &TaskManager, task_id: &str) -> Result<Option<Auftrag>, String> {
    let Some(p) = ereignisse(tm, task_id, EREIGNIS_AUFTRAG)?.pop() else {
        return Ok(None);
    };
    let (Some(text), Some(sha256)) = (p["text"].as_str(), p["sha256"].as_str()) else {
        return Err(format!("{EREIGNIS_AUFTRAG} of task {task_id} is malformed"));
    };
    if sha256_von(text) != sha256 {
        return Err(format!(
            "{EREIGNIS_AUFTRAG} of task {task_id} does not match its hash"
        ));
    }
    Ok(Some(Auftrag {
        text: text.to_owned(),
        sha256: sha256.to_owned(),
        von: p["von"].as_str().unwrap_or_default().to_owned(),
    }))
}

// ---------------------------------------------------------------------------------------------
// Schritte

/// Die Schritt-Tasks des Workflow `wf` (Kinder `<wf>.schritt-<id>`) nach Schritt-Id.
pub fn schritt_tasks(tm: &TaskManager, wf: &str) -> Result<BTreeMap<String, Task>, String> {
    let praefix = proxy_plan::schritt_task_id(wf, "");
    let mut aus = BTreeMap::new();
    for t in tm.list().map_err(fehler)? {
        if t.parent_id.as_deref() != Some(wf) {
            continue;
        }
        if let Some(id) = t.id.strip_prefix(&praefix) {
            aus.insert(id.to_owned(), t.clone());
        }
    }
    Ok(aus)
}

/// Stand eines Schritts aus seinem Schritt-Task: ohne Task offen; erfolgreich abgeschlossen
/// erledigt; sonst abgeschlossen oder `NOT_VERIFIED` gescheitert; sonst aktiv.
pub fn stand(t: Option<&Task>) -> Stand {
    match t {
        None => Stand::Offen,
        Some(t) if t.state.is_successful() => Stand::Erledigt,
        Some(t) if t.state.is_final() || t.state == TaskState::NotVerified => Stand::Gescheitert,
        Some(_) => Stand::Aktiv,
    }
}

/// Stand der Schritt-Tasks von `wf` für [`proxy_plan::fortschreiben`].
pub fn vorstand(tm: &TaskManager, wf: &str) -> Result<BTreeMap<String, Belegung>, String> {
    Ok(schritt_tasks(tm, wf)?
        .into_iter()
        .map(|(id, t)| {
            let b = if t.state.is_successful() {
                Belegung::Erledigt
            } else {
                Belegung::Verbraucht
            };
            (id, b)
        })
        .collect())
}

// ---------------------------------------------------------------------------------------------
// Vorlage

/// Warum ein Plan nicht vorgelegt wird.
#[derive(Debug, Clone)]
pub enum Ablehnung {
    /// Der Plan ist ungültig.
    Ungueltig(Fehlerliste),
    /// Nicht vorgelegt aus einem anderen Grund.
    Abgelehnt(String),
}

/// Fehler einer Fehlerliste als Zeilen (`ort: text`).
pub fn zeilen(f: &Fehlerliste) -> Vec<String> {
    f.fehler
        .iter()
        .map(|x| {
            if x.ort.is_empty() {
                x.text.clone()
            } else {
                format!("{}: {}", x.ort, x.text)
            }
        })
        .collect()
}

/// Prüft `plan` für den Workflow `wf` (Rollen der Profildatei) und schreibt ihn als neue Version
/// fort, wenn es schon einen Plan gibt (Stand der Schritt-Tasks aus dem Event Store). Eine neue
/// Version braucht einen offenen Schritt; ohne ihn liefe nach der Freigabe nichts mehr (ADR-041).
/// Schreibt nichts.
pub fn vorbereiten(
    tm: &TaskManager,
    wf: &str,
    plan: &Value,
    rollen: &BTreeSet<String>,
) -> Result<Plan, Ablehnung> {
    let neu = proxy_plan::pruefen(plan, wf, rollen).map_err(Ablehnung::Ungueltig)?;
    match tm
        .work_plan(wf)
        .map_err(|e| Ablehnung::Abgelehnt(e.to_string()))?
    {
        None => Ok(neu),
        Some(alt) => {
            let stand = vorstand(tm, wf).map_err(Ablehnung::Abgelehnt)?;
            let neu =
                proxy_plan::fortschreiben(neu, &alt.plan, &stand).map_err(Ablehnung::Ungueltig)?;
            if neu.schritte.iter().all(|s| s.erledigt.is_some()) {
                return Err(Ablehnung::Ungueltig(Fehlerliste {
                    fehler: vec![proxy_plan::Fehler {
                        ort: "schritte".to_owned(),
                        text: crate::planform::OHNE_OFFENEN.to_owned(),
                    }],
                    weitere: 0,
                }));
            }
            Ok(neu)
        }
    }
}

/// Wie [`vorbereiten`] für eine Einreichung des Modells: [`crate::planform::ordnen`] bringt sie
/// vorher in Form. `ordner`: Projektordner. Dazu, was dabei geschah (für das Protokoll).
pub fn vorbereiten_geordnet(
    tm: &TaskManager,
    wf: &str,
    plan: &Value,
    rollen: &BTreeSet<String>,
    ordner: &std::path::Path,
) -> Result<(Plan, Value), Ablehnung> {
    let alt = tm
        .work_plan(wf)
        .map_err(|e| Ablehnung::Abgelehnt(e.to_string()))?;
    let stand = vorstand(tm, wf).map_err(Ablehnung::Abgelehnt)?;
    let g = crate::planform::ordnen(
        plan,
        wf,
        rollen,
        alt.as_ref().map(|w| &w.plan),
        &stand,
        ordner,
    )
    .map_err(Ablehnung::Ungueltig)?;
    match vorbereiten(tm, wf, &g.plan, rollen) {
        Ok(p) => Ok((p, g.angaben)),
        Err(Ablehnung::Ungueltig(f)) => Err(Ablehnung::Ungueltig(g.uebersetzen(f))),
        Err(a) => Err(a),
    }
}

/// Führt `wf` als System aus `CREATED` oder `ANALYZING` nach `PLANNING`; in anderen Zuständen
/// geschieht nichts.
pub(crate) fn nach_planung(
    t: &mut TaskTx<'_, '_>,
    wf: &str,
    grund: &str,
) -> proxy_tasks::Result<()> {
    let mut s = t.get(wf)?.state;
    for (von, nach) in [
        (TaskState::Created, TaskState::Analyzing),
        (TaskState::Analyzing, TaskState::Planning),
    ] {
        if s == von {
            t.transition(
                wf,
                nach,
                TransitionInput {
                    reason: grund.to_owned(),
                    ..Default::default()
                },
                &Principal::System,
            )?;
            s = nach;
        }
    }
    Ok(())
}

/// Legt `neu` als System vor, in einer Transaktion: mit `in_planung` zuerst `CREATED` oder
/// `ANALYZING` → `PLANNING`; dann `present_work_plan` (Freigabeanfrage, `AWAITING_APPROVAL`) und
/// das Ereignis der Einreichung (`angaben` und `ergebnis`, `sha256`, `version`, `vorgaenger`,
/// `freigabe`). Gibt die Payload dieses Ereignisses zurück.
pub fn vorlegen(
    tm: &mut TaskManager,
    wf: &str,
    neu: &Plan,
    angaben: Map<String, Value>,
    in_planung: bool,
) -> Result<Value, String> {
    let sha = neu.sha256();
    let wert = neu.to_value();
    let sys = Principal::System;
    tm.atomic(|t| {
        if in_planung {
            nach_planung(
                t,
                wf,
                "proxy-goose arbeitsplan vorlegen: work plan from a human",
            )?;
        }
        let a = t.present_work_plan(wf, &sha, &wert, &sys)?;
        let mut payload = angaben;
        payload.insert("ergebnis".into(), json!("vorgelegt"));
        payload.insert("sha256".into(), json!(sha));
        payload.insert("version".into(), json!(neu.version));
        payload.insert("vorgaenger".into(), json!(neu.vorgaenger));
        payload.insert("freigabe".into(), json!(a.id));
        let payload = Value::Object(payload);
        t.record_goose(
            wf,
            crate::planung::EREIGNIS_EINREICHUNG,
            payload.clone(),
            &sys,
        )?;
        Ok(payload)
    })
    .map_err(fehler)
}

/// Der vorgelegte Plan `version` von `wf` (aus `arbeitsplan.vorgelegt`, Hash nachgerechnet).
pub fn version(tm: &TaskManager, wf: &str, version: u32) -> Result<Option<Plan>, String> {
    for p in ereignisse(tm, wf, WORK_PLAN_PRESENTED)?.into_iter().rev() {
        if p["version"].as_u64() != Some(u64::from(version)) {
            continue;
        }
        let plan = proxy_plan::lesen(&p["plan"], wf)
            .map_err(|f| format!("work plan version {version} of {wf} is malformed: {f}"))?;
        if Some(plan.sha256().as_str()) != p["sha256"].as_str() {
            return Err(format!(
                "work plan version {version} of {wf} does not match its hash"
            ));
        }
        return Ok(Some(plan));
    }
    Ok(None)
}

// ---------------------------------------------------------------------------------------------
// Entscheidung eines Menschen

/// Der zuletzt vorgelegte Plan von `wf`, wenn `sha256` genau sein Hash ist.
fn genau(tm: &TaskManager, wf: &str, sha256: &str) -> Result<WorkPlan, String> {
    let wp = tm
        .work_plan(wf)
        .map_err(fehler)?
        .ok_or_else(|| format!("no work plan has been presented for task {wf}"))?;
    if wp.sha256 != sha256 {
        return Err(format!(
            "--sha256 {sha256} is not the latest work plan of task {wf} (latest: version {}, \
             {}); review it with `proxy-goose arbeitsplan zeigen`",
            wp.version, wp.sha256
        ));
    }
    Ok(wp)
}

/// Erteilt die Freigabe des zuletzt vorgelegten Plans von `wf` (Hash `sha256`) durch den Menschen
/// `von`: nur, solange sie `PENDING` ist und der Workflow auf sie wartet (`AWAITING_APPROVAL`).
pub fn freigeben(
    tm: &mut TaskManager,
    wf: &str,
    sha256: &str,
    von: &str,
) -> Result<(WorkPlan, Approval), String> {
    let wp = genau(tm, wf, sha256)?;
    let a = tm.approval(wp.approval_id).map_err(fehler)?;
    if a.status != ApprovalStatus::Pending {
        return Err(format!(
            "work plan approval {} is already {}",
            a.id,
            a.status.as_str()
        ));
    }
    let task = tm.get(wf).map_err(fehler)?;
    if task.state != TaskState::AwaitingApproval {
        return Err(format!(
            "task {wf} is {}, not AWAITING_APPROVAL",
            task.state.as_str()
        ));
    }
    let a = tm
        .decide(wp.approval_id, true, &Principal::User(von.to_owned()))
        .map_err(fehler)?;
    Ok((wp, a))
}

/// Art einer Rücknahme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Art {
    /// Freigabe abgelehnt (`DENIED`), nur aus `PENDING`.
    Abgelehnt,
    /// Freigabe zurückgezogen (`CANCELLED`), aus `PENDING` oder `GRANTED`.
    Zurueckgezogen,
}

impl Art {
    pub fn as_str(self) -> &'static str {
        match self {
            Art::Abgelehnt => "abgelehnt",
            Art::Zurueckgezogen => "zurueckgezogen",
        }
    }

    fn ziel(self) -> ApprovalStatus {
        match self {
            Art::Abgelehnt => ApprovalStatus::Denied,
            Art::Zurueckgezogen => ApprovalStatus::Cancelled,
        }
    }

    fn offen(self, s: ApprovalStatus) -> bool {
        match self {
            Art::Abgelehnt => s == ApprovalStatus::Pending,
            Art::Zurueckgezogen => matches!(s, ApprovalStatus::Pending | ApprovalStatus::Granted),
        }
    }
}

/// Rücknahme des zuletzt vorgelegten Plans.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ruecknahme {
    pub art: Art,
    pub sha256: String,
    pub version: u32,
    pub freigabe: i64,
    pub von: String,
    /// Leer, wenn kein Grund angegeben ist.
    pub grund: String,
}

/// Ergebnis von [`zuruecknehmen`].
#[derive(Debug, Clone)]
pub struct Zuruecknahme {
    pub plan: WorkPlan,
    pub freigabe: Approval,
    pub zustand: TaskState,
    /// Die Freigabe war schon abgelehnt oder zurückgezogen und der Workflow wartete noch (Abbruch
    /// zwischen den beiden Schritten): nur die Rückführung nach `PLANNING` wurde nachgeholt.
    pub nachgeholt: bool,
}

/// Lehnt die Freigabe des zuletzt vorgelegten Plans von `wf` (Hash `sha256`) ab oder zieht sie
/// zurück (Mensch `von`); dann führt das System einen wartenden Workflow (`AWAITING_APPROVAL`)
/// nach `PLANNING` zurück und hält Art und Grund fest ([`EREIGNIS_RUECKNAHME`], eine
/// Transaktion). Ein laufender Workflow behält seinen Zustand: Ohne erteilte Freigabe zieht er
/// keinen Schritt mehr.
pub fn zuruecknehmen(
    tm: &mut TaskManager,
    wf: &str,
    sha256: &str,
    von: &str,
    grund: &str,
    art: Art,
) -> Result<Zuruecknahme, String> {
    if !grund.is_empty() {
        if let Some(g) = proxy_plan::text_fehler(grund, MAX_GRUND, true) {
            return Err(format!("--grund: {g}"));
        }
    }
    let wp = genau(tm, wf, sha256)?;
    let a = tm.approval(wp.approval_id).map_err(fehler)?;
    let zustand = tm.get(wf).map_err(fehler)?.state;
    let offen = art.offen(a.status);
    let nachholen = a.status == art.ziel() && zustand == TaskState::AwaitingApproval;
    if !offen && !nachholen {
        return Err(format!(
            "work plan approval {} is {}: it cannot be {}",
            a.id,
            a.status.as_str(),
            match art {
                Art::Abgelehnt => "rejected (only PENDING)",
                Art::Zurueckgezogen => "withdrawn (only PENDING or GRANTED)",
            }
        ));
    }
    let mensch = Principal::User(von.to_owned());
    if offen {
        match art {
            Art::Abgelehnt => tm.decide(a.id, false, &mensch),
            Art::Zurueckgezogen => tm.cancel_approval(a.id, &mensch),
        }
        .map_err(fehler)?;
    }
    let payload = json!({
        "art": art.as_str(),
        "sha256": wp.sha256,
        "version": wp.version,
        "freigabe": a.id,
        "von": von,
        "grund": grund,
        "nachgeholt": !offen,
    });
    let sys = Principal::System;
    let zustand = tm
        .atomic(|t| {
            if t.get(wf)?.state == TaskState::AwaitingApproval {
                t.transition(
                    wf,
                    TaskState::Planning,
                    TransitionInput {
                        reason: format!(
                            "work plan version {} {} by a human: back to PLANNING",
                            wp.version,
                            match art {
                                Art::Abgelehnt => "rejected",
                                Art::Zurueckgezogen => "withdrawn",
                            }
                        ),
                        ..Default::default()
                    },
                    &sys,
                )?;
            }
            t.record_goose(wf, EREIGNIS_RUECKNAHME, payload, &sys)?;
            Ok(t.get(wf)?.state)
        })
        .map_err(fehler)?;
    let freigabe = tm.approval(a.id).map_err(fehler)?;
    Ok(Zuruecknahme {
        plan: wp,
        freigabe,
        zustand,
        nachgeholt: !offen,
    })
}

/// Die Rücknahme des zuletzt vorgelegten Plans von `wf`, falls seine Freigabe abgelehnt oder
/// zurückgezogen ist (Grund aus [`EREIGNIS_RUECKNAHME`], sonst leer).
pub fn ruecknahme(tm: &TaskManager, wf: &str) -> Result<Option<Ruecknahme>, String> {
    let Some(wp) = tm.work_plan(wf).map_err(fehler)? else {
        return Ok(None);
    };
    let a = tm.approval(wp.approval_id).map_err(fehler)?;
    let art = match a.status {
        ApprovalStatus::Denied => Art::Abgelehnt,
        ApprovalStatus::Cancelled => Art::Zurueckgezogen,
        _ => return Ok(None),
    };
    let ev = ereignisse(tm, wf, EREIGNIS_RUECKNAHME)?
        .into_iter()
        .rev()
        .find(|p| p["sha256"].as_str() == Some(wp.sha256.as_str()));
    let von = |p: &Value| p["von"].as_str().map(str::to_owned);
    Ok(Some(Ruecknahme {
        art,
        version: wp.version,
        freigabe: a.id,
        von: ev
            .as_ref()
            .and_then(von)
            .or_else(|| {
                a.decided_by
                    .as_deref()
                    .map(|d| d.strip_prefix("user:").unwrap_or(d).to_owned())
            })
            .unwrap_or_default(),
        grund: ev
            .as_ref()
            .and_then(|p| p["grund"].as_str())
            .unwrap_or_default()
            .to_owned(),
        sha256: wp.sha256,
    }))
}

// ---------------------------------------------------------------------------------------------
// Anzeige

fn freigabe_json(a: &Approval) -> Value {
    json!({ "id": a.id, "status": a.status.as_str(), "entschieden_von": a.decided_by })
}

/// `proxy-goose arbeitsplan zeigen`: der zuletzt vorgelegte Plan vollständig (auch kanonisch, zum
/// Nachrechnen des Hash), Freigabe und Unterschied zur Vorversion.
pub fn anzeige(tm: &TaskManager, wf: &str) -> Result<Value, String> {
    let wp = tm
        .work_plan(wf)
        .map_err(fehler)?
        .ok_or_else(|| format!("no work plan has been presented for task {wf}"))?;
    let a = tm.approval(wp.approval_id).map_err(fehler)?;
    let unterschied = match wp.version.checked_sub(1).filter(|v| *v >= 1) {
        None => Value::Null,
        Some(v) => {
            let alt = version(tm, wf, v)?
                .ok_or_else(|| format!("work plan version {v} of {wf} not found"))?;
            json!(proxy_plan::unterschied(&alt, &wp.plan)
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>())
        }
    };
    let mut aus = json!({
        "task_id": wf,
        "version": wp.version,
        "sha256": wp.sha256,
        "vorgaenger": wp.plan.vorgaenger,
        "freigabe": freigabe_json(&a),
        "unterschied": unterschied,
        // AP 4.I-b, I-V12: Grenze K (Feld `parallel`, ohne Feld 1), Teil des freigegebenen Hash
        "parallel": wp.plan.k(),
        "plan": wp.plan.to_value(),
        "kanonisch": wp.plan.kanonisch(),
    });
    if a.status == ApprovalStatus::Pending {
        aus["entscheidung"] = json!(
            "a human reviews the whole plan and runs `proxy-goose arbeitsplan freigeben` or \
             `arbeitsplan ablehnen` with this sha256 and --von"
        );
        if wp.plan.k() > 1 {
            aus["parallel_hinweis"] = json!(format!(
                "this plan lets up to {} independent steps run at the same time, each in its own \
                 working copy; the system takes a copy over into the main folder after its own \
                 passing build",
                wp.plan.k()
            ));
        }
    }
    Ok(aus)
}

fn stand_str(s: Stand) -> &'static str {
    match s {
        Stand::Offen => "offen",
        Stand::Aktiv => "aktiv",
        Stand::Erledigt => "erledigt",
        Stand::Gescheitert => "gescheitert",
    }
}

/// Verbrauchte Läufe der Prüfplan-Freigabe `aid` von `wf` (Ziehungen der Prüf-Tasks), ohne
/// Programmstarts mit eigener Zählung (ADR-043).
fn laeufe(tm: &TaskManager, wf: &str, aid: i64) -> Result<usize, String> {
    let mut n = 0;
    for t in proxy_sandbox::prueflauf::pruef_tasks(tm, wf)? {
        n += ereignisse(tm, &t.id, "approval.drawn")?
            .iter()
            .filter(|p| p["approval_id"].as_i64() == Some(aid) && !proxy_tasks::is_start_draw(p))
            .count();
    }
    Ok(n)
}

/// `proxy-goose aufgabe zeigen`: Zustand, Auftrag, Planversion und Freigabe, Fortschritt
/// („step k of n“), nächster Schritt, Schritte mit Zustand, Prüfplan mit verbrauchten Läufen;
/// seit I-V7 auch der Grund einer Planänderung, die die laufende PLAN-Phase auslöste.
pub fn uebersicht(tm: &TaskManager, wf: &str) -> Result<Value, String> {
    let task = tm.get(wf).map_err(fehler)?;
    let auftrag = auftrag(tm, wf)?.map(|a| {
        json!({ "sha256": a.sha256, "zeichen": a.text.chars().count(), "von": a.von,
                "text": a.text })
    });
    let arbeitsplan = match tm.work_plan(wf).map_err(fehler)? {
        None => Value::Null,
        Some(wp) => {
            let a = tm.approval(wp.approval_id).map_err(fehler)?;
            let tasks = schritt_tasks(tm, wf)?;
            let st = |s: &Schritt| stand(tasks.get(&s.id));
            let f = proxy_plan::fortschritt(&wp.plan, st);
            let naechster = match proxy_plan::naechster(&wp.plan, st) {
                Auswahl::Fertig => json!({ "aktion": "fertig" }),
                Auswahl::Fortsetzen(s) => json!({ "aktion": "fortsetzen", "schritt": s.id }),
                Auswahl::Beginnen(s) => json!({ "aktion": "beginnen", "schritt": s.id }),
                Auswahl::Blockiert { schritt, grund } => json!({
                    "aktion": "blockiert",
                    "schritt": schritt.id,
                    "grund": match grund {
                        Blockade::Gescheitert => "gescheitert",
                        Blockade::AbhaengigkeitOffen => "abhaengigkeit_offen",
                    },
                }),
            };
            let schritte: Vec<Value> = wp
                .plan
                .schritte
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    let t = tasks.get(&s.id);
                    let mut e = json!({
                        "nummer": i + 1,
                        "id": s.id,
                        "titel": s.titel,
                        "rolle": s.rolle,
                        "abhaengig_von": s.abhaengig_von,
                        "task_id": s.task_id(wf),
                        "zustand": t.map(|t| t.state.as_str()),
                        "stand": stand_str(stand(t)),
                        "erledigt_vermerkt": s.erledigt.is_some(),
                    });
                    // AP 4.I-b, I-V11 (Spezifikation 4.4): eine (liegengebliebene) Arbeitskopie,
                    // etwa nach Konflikt oder Abbruch; nur wenn es sie gibt
                    if let Some(st) =
                        crate::strang::stand(tm, &s.task_id(wf))?.filter(|st| !st.entfernt)
                    {
                        e["kopie"] = json!({
                            "ordner": st.pfade.kopie,
                            "auffrischungen": st.auffrischungen,
                            "konflikt": st.konflikt.is_some(),
                            "unterbrochen": st.beginn.is_some()
                                && st.ende.is_none()
                                && st.konflikt.is_none(),
                        });
                    }
                    Ok(e)
                })
                .collect::<Result<_, String>>()?;
            let text = match f.aktuell {
                Some(k) => format!("step {k} of {} ({} done)", f.gesamt, f.erledigt),
                None => format!("{} of {} steps done", f.erledigt, f.gesamt),
            };
            json!({
                "version": wp.version,
                "sha256": wp.sha256,
                "freigabe": freigabe_json(&a),
                "fortschritt": { "erledigt": f.erledigt, "gesamt": f.gesamt,
                                 "aktuell": f.aktuell, "text": text },
                "naechster": naechster,
                "schritte": schritte,
            })
        }
    };
    let pruefplan = match tm.check_plan(wf).map_err(fehler)? {
        None => Value::Null,
        Some(cp) => {
            let gegenstand = format!("{CHECK_PLAN_SUBJECT_PREFIX}{}", cp.sha256);
            let aid = ereignisse(tm, wf, "approval.requested")?
                .iter()
                .rev()
                .find(|p| p["subject"].as_str() == Some(gegenstand.as_str()))
                .and_then(|p| p["approval_id"].as_i64())
                .ok_or_else(|| format!("no approval requested for {gegenstand}"))?;
            let a = tm.approval(aid).map_err(fehler)?;
            json!({
                "sha256": cp.sha256,
                "freigabe": freigabe_json(&a),
                "max_laeufe": cp.max_runs,
                "laeufe_verbraucht": laeufe(tm, wf, aid)?,
                "gueltig_bis_ms": cp.valid_until_ms,
            })
        }
    };
    // I-V7: Grund der laufenden PLAN-Phase, wenn eine Planänderung sie auslöste
    let planaenderung = crate::planaenderung::anlass(tm, wf)?.map(|a| {
        let (quelle, von, schritt) = match &a.quelle {
            crate::planaenderung::Quelle::Mensch { von } => ("mensch", Some(von.clone()), None),
            crate::planaenderung::Quelle::Modell { schritt, .. } => {
                ("modell", None, Some(schritt.clone()))
            }
        };
        json!({ "quelle": quelle, "von": von, "schritt": schritt, "grund": a.grund,
                "version": a.version })
    });
    let mut aus = json!({
        "task_id": wf,
        "titel": task.title,
        "zustand": task.state.as_str(),
        "eltern_task": task.parent_id,
        "auftrag": auftrag,
        "arbeitsplan": arbeitsplan,
        "planaenderung": planaenderung,
        "pruefplan": pruefplan,
    });
    // AP 4.K-a (F-K3): nur, wenn ein Mensch die Aufgabe ohne Prüfplan gestartet hat
    if let Some(s) = tm.unchecked_start(wf).map_err(fehler)? {
        aus["ohne_pruefplan"] =
            json!({ "freigabe": s.approval_id, "auftrag_sha256": s.assignment_sha256 });
    }
    Ok(aus)
}
