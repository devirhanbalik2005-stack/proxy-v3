//! AP 4.I, I-V3 (ADR-024; specification `ap4/AP4_4I_SPEZIFIKATION_ARBEITSPLAN.md`, approved
//! 2026-12-15, 23:46): approval per work plan ("Arbeitsplan-Freigabe").
//!
//! The system presents a work plan (format 1 of `proxy-plan`) for a *workflow task* (event
//! `arbeitsplan.vorgelegt`, guards V-1 to V-6) and requests an approval with the subject
//! `arbeitsplan:<sha256>`. A human decides it as any other approval. A granted work-plan approval
//! is not consumed by a transition; instead the system *draws* from it (event
//! `approval.plan_drawn`):
//!
//! * the start draw moves the workflow task from `AWAITING_APPROVAL` into `READY` (S-1 to S-4);
//! * a step draw moves a fresh step task `<workflow>.schritt-<id>` (child of the workflow, created
//!   by the system) into `READY` (Z-1 to Z-9), at most once per step and plan version, and only
//!   while no other step of the workflow is active (4.I-a runs steps one after another).
//!
//! A work-plan approval never moves a task into `READY` through [`TaskTx::transition`] and is
//! never consumed through [`TaskTx::consume_approval`] (Z-10). A workflow task with a presented
//! work plan and its step tasks reach `READY` only through draws. A step task completes only with
//! a passed check run of the workflow's check plan drawn after the step started (AB-1); the
//! workflow completes only when every step of its latest plan completed (AB-2), which consumes
//! the approval. All counters and states come from the events, not from the projection.
//!
//! The draw event is `approval.plan_drawn`, not `approval.drawn`: a task in `READY` through a
//! work-plan draw has no approval for a sandbox run ([`TaskManager::ready_approval`] is `None`),
//! so a step task never starts a sandbox run itself; builds run as check tasks of the workflow.

use proxy_plan::Plan;

use super::check_plan::{
    approval_history, completion_evidence, fresh_system_child, guard, json_err, task_event_rows,
};
use super::*;

/// Subject prefix of a work-plan approval (`arbeitsplan:<sha256>`).
pub const WORK_PLAN_SUBJECT_PREFIX: &str = "arbeitsplan:";
/// Event on the workflow task: a work plan was presented (payload `sha256`, `version`,
/// `vorgaenger`, `plan`, `by`).
pub const WORK_PLAN_PRESENTED: &str = "arbeitsplan.vorgelegt";
/// Event of a draw from a work-plan approval (payload `approval_id`, `workflow`, `schritt`,
/// `k`, `arbeitsplan_sha256`, `by`).
pub const PLAN_DRAWN: &str = "approval.plan_drawn";
/// Evidence of a step task: reference = id of a passed check task of the workflow (AB-1).
pub const STEP_EVIDENCE: &str = "schritt";
/// Evidence of a workflow task: reference = SHA-256 of its latest work plan (AB-2).
pub const WORK_PLAN_EVIDENCE: &str = "arbeitsplan";

/// The latest work plan presented for a workflow task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkPlan {
    pub sha256: String,
    pub version: u32,
    pub plan: Plan,
    /// The approval requested for this plan.
    pub approval_id: i64,
}

/// A draw from a work-plan approval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanDraw {
    pub approval_id: i64,
    pub workflow: String,
    /// `None` for the start draw of the workflow task.
    pub step: Option<String>,
    /// 0 for the start draw, then 1, 2, … for the steps.
    pub k: u32,
    pub plan_sha256: String,
}

pub(crate) fn is_work_plan_subject(subject: &str) -> bool {
    subject.starts_with(WORK_PLAN_SUBJECT_PREFIX)
}

fn malformed(what: &str) -> TaskError {
    guard(
        TaskState::RecoveryRequired,
        format!("malformed {what} event"),
    )
}

/// The draw from a work-plan approval recorded on this task, if any (from events).
fn latest_plan_draw(conn: &rusqlite::Connection, task_id: &str) -> Result<Option<PlanDraw>> {
    let rows = task_event_rows(conn, task_id)?;
    let Some((_, p)) = rows.iter().rev().find(|(k, _)| k == PLAN_DRAWN) else {
        return Ok(None);
    };
    let parsed = (|| {
        Some(PlanDraw {
            approval_id: p["approval_id"].as_i64()?,
            workflow: p["workflow"].as_str()?.to_owned(),
            step: p["schritt"].as_str().map(str::to_owned),
            k: u32::try_from(p["k"].as_u64()?).ok()?,
            plan_sha256: p["arbeitsplan_sha256"].as_str()?.to_owned(),
        })
    })();
    parsed.map(Some).ok_or_else(|| malformed(PLAN_DRAWN))
}

/// AP 4.K-d, V5: whether `task_id` is a step task of the workflow `workflow` (it was drawn from the
/// work-plan approval of that workflow for a step).
pub(crate) fn is_step_of(
    conn: &rusqlite::Connection,
    task_id: &str,
    workflow: &str,
) -> Result<bool> {
    Ok(
        latest_plan_draw(conn, task_id)?
            .is_some_and(|d| d.workflow == workflow && d.step.is_some()),
    )
}

/// Latest `arbeitsplan.vorgelegt` of a task, read again with `proxy_plan::lesen` (from events).
pub(crate) fn latest_work_plan(
    conn: &rusqlite::Connection,
    task_id: &str,
) -> Result<Option<WorkPlan>> {
    let row: Option<String> = conn
        .query_row(
            "SELECT payload FROM events WHERE task_id = ?1 AND kind = 'arbeitsplan.vorgelegt'
             ORDER BY seq DESC LIMIT 1",
            [task_id],
            |r| r.get(0),
        )
        .optional()?;
    let Some(text) = row else {
        return Ok(None);
    };
    let p: serde_json::Value = serde_json::from_str(&text).map_err(json_err)?;
    let sha256 = p["sha256"]
        .as_str()
        .ok_or_else(|| malformed(WORK_PLAN_PRESENTED))?
        .to_owned();
    let plan =
        proxy_plan::lesen(&p["plan"], task_id).map_err(|_| malformed(WORK_PLAN_PRESENTED))?;
    if plan.sha256() != sha256 {
        return Err(malformed(WORK_PLAN_PRESENTED));
    }
    let subject = format!("{WORK_PLAN_SUBJECT_PREFIX}{sha256}");
    let approval_id = task_event_rows(conn, task_id)?
        .into_iter()
        .rev()
        .find(|(k, p)| k == "approval.requested" && p["subject"].as_str() == Some(&subject))
        .and_then(|(_, p)| p["approval_id"].as_i64())
        .ok_or_else(|| malformed(WORK_PLAN_PRESENTED))?;
    Ok(Some(WorkPlan {
        sha256,
        version: plan.version,
        plan,
        approval_id,
    }))
}

/// Draws (`approval.plan_drawn`) from the approval `approval_id` as (task, step), from events.
fn plan_draws(
    conn: &rusqlite::Connection,
    approval_id: i64,
) -> Result<Vec<(String, Option<String>)>> {
    let mut stmt = conn.prepare(
        "SELECT task_id, payload FROM events WHERE kind = 'approval.plan_drawn' ORDER BY seq",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((r.get::<_, Option<String>>(0)?, r.get::<_, String>(1)?))
    })?;
    let mut aus = Vec::new();
    for r in rows {
        let (task, payload) = r?;
        let p: serde_json::Value = serde_json::from_str(&payload).map_err(json_err)?;
        if p["approval_id"].as_i64() == Some(approval_id) {
            aus.push((
                task.unwrap_or_default(),
                p["schritt"].as_str().map(str::to_owned),
            ));
        }
    }
    Ok(aus)
}

/// Whether the task has a draw from a work-plan approval (event on the task itself).
fn has_plan_draw(conn: &rusqlite::Connection, task_id: &str) -> Result<bool> {
    Ok(task_event_rows(conn, task_id)?
        .iter()
        .any(|(k, _)| k == PLAN_DRAWN))
}

/// The step tasks of a workflow: children named `<workflow>.schritt-<id>`.
fn step_tasks(conn: &rusqlite::Connection, workflow: &str) -> Result<Vec<Task>> {
    let praefix = proxy_plan::schritt_task_id(workflow, "");
    let mut stmt = conn.prepare("SELECT id FROM tasks WHERE parent_id = ?1 ORDER BY id")?;
    let ids: Vec<String> = stmt
        .query_map([workflow], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut aus = Vec::new();
    for id in ids.into_iter().filter(|i| i.starts_with(&praefix)) {
        if let Some(t) = load_task(conn, &id)? {
            aus.push(t);
        }
    }
    Ok(aus)
}

/// `(workflow, step id)` if `task` is a step task: a child named `<parent>.schritt-<id>` of a
/// task with a presented work plan.
pub(crate) fn step_of(
    conn: &rusqlite::Connection,
    task: &Task,
) -> Result<Option<(String, String)>> {
    let Some(parent) = task.parent_id.as_deref() else {
        return Ok(None);
    };
    let Some(id) = task
        .id
        .strip_prefix(&proxy_plan::schritt_task_id(parent, ""))
    else {
        return Ok(None);
    };
    if latest_work_plan(conn, parent)?.is_none() {
        return Ok(None);
    }
    Ok(Some((parent.to_owned(), id.to_owned())))
}

/// The approval `approval_id` is granted and neither cancelled nor consumed, according to the
/// projection and the events, belongs to `task_id` and has exactly `subject`.
fn check_granted(
    conn: &rusqlite::Connection,
    a: &Approval,
    task_id: &str,
    subject: &str,
    to: TaskState,
) -> Result<()> {
    if a.task_id != task_id {
        return Err(guard(
            to,
            format!(
                "approval {} belongs to task {}, not to the workflow {task_id}",
                a.id, a.task_id
            ),
        ));
    }
    let h = approval_history(conn, a.id)?;
    if h.task_id.as_deref() != Some(task_id) || h.subject.as_deref() != Some(a.subject.as_str()) {
        return Err(guard(
            to,
            format!("approval {}: events do not match the projection", a.id),
        ));
    }
    if a.subject != subject {
        return Err(guard(
            to,
            format!(
                "approval {} is for {}, the latest work plan needs {subject}",
                a.id, a.subject
            ),
        ));
    }
    if a.status != ApprovalStatus::Granted || !h.granted || h.cancelled || h.consumed {
        return Err(TaskError::ApprovalState {
            id: a.id,
            status: if a.status == ApprovalStatus::Granted {
                "not GRANTED according to the events".into()
            } else {
                a.status.as_str().into()
            },
            expected: "GRANTED".into(),
        });
    }
    Ok(())
}

/// Z-10 and section 5.2 of the specification, for a transition into `READY` with an ordinary
/// approval: work-plan approvals are only drawn; a workflow task with a work plan and its step
/// tasks reach `READY` only through a draw.
pub(crate) fn ordinary_ready(
    conn: &rusqlite::Connection,
    task: &Task,
    subject: &str,
) -> Result<()> {
    let to = TaskState::Ready;
    if is_work_plan_subject(subject) {
        return Err(guard(
            to,
            "a work-plan approval is only drawn (start of the workflow, steps)",
        ));
    }
    if latest_work_plan(conn, &task.id)?.is_some() {
        return Err(guard(
            to,
            format!(
                "task {} has a work plan: it reaches READY only through the draw of its work-plan approval",
                task.id
            ),
        ));
    }
    if step_of(conn, task)?.is_some() {
        return Err(guard(
            to,
            format!(
                "task {} is a step task: it reaches READY only through a step draw",
                task.id
            ),
        ));
    }
    Ok(())
}

/// AB-1 and AB-2: completion guards. Returns the work-plan approval that the completion of a
/// workflow task consumes.
pub(crate) fn completion(
    conn: &rusqlite::Connection,
    task: &Task,
    to: TaskState,
    input: &TransitionInput,
) -> Result<Option<i64>> {
    // AB-1: a step task needs a passed check run of the workflow drawn after the step started
    if let Some((workflow, _)) = step_of(conn, task)? {
        let rows = rows_with_seq(conn, &task.id)?;
        let started = rows
            .iter()
            .rev()
            .find(|(_, k, p)| {
                k == "task.transition" && p["to"].as_str() == Some(TaskState::Running.as_str())
            })
            .map(|(seq, _, _)| *seq)
            .ok_or_else(|| guard(to, format!("step task {} never ran", task.id)))?;
        let mut ok = false;
        for e in input
            .evidence
            .iter()
            .filter(|e| e.check == STEP_EVIDENCE && e.status == CheckStatus::Passed)
        {
            if passed_check_after(conn, &workflow, &e.reference, started)? {
                ok = true;
                break;
            }
        }
        if !ok {
            return Err(guard(
                to,
                format!(
                    "step task {} needs evidence `{STEP_EVIDENCE}` naming a passed check task of \
                     {workflow} drawn after the step started",
                    task.id
                ),
            ));
        }
    }
    // AB-2: a workflow task with a work plan completes when every step of its latest plan did
    let Some(wp) = latest_work_plan(conn, &task.id)? else {
        return Ok(None);
    };
    let a =
        load_approval(conn, wp.approval_id)?.ok_or(TaskError::ApprovalNotFound(wp.approval_id))?;
    check_granted(
        conn,
        &a,
        &task.id,
        &format!("{WORK_PLAN_SUBJECT_PREFIX}{}", wp.sha256),
        to,
    )?;
    for s in &wp.plan.schritte {
        let id = s.task_id(&task.id);
        let done = load_task(conn, &id)?.is_some_and(|t| {
            t.parent_id.as_deref() == Some(task.id.as_str()) && t.state.is_successful()
        });
        if !done {
            return Err(guard(
                to,
                format!(
                    "step {} of work plan {} is not completed ({id})",
                    s.id, wp.sha256
                ),
            ));
        }
    }
    let named = input.evidence.iter().any(|e| {
        e.check == WORK_PLAN_EVIDENCE && e.status == CheckStatus::Passed && e.reference == wp.sha256
    });
    if !named {
        return Err(guard(
            to,
            format!(
                "a workflow with a work plan needs evidence `{WORK_PLAN_EVIDENCE}` with reference {}",
                wp.sha256
            ),
        ));
    }
    Ok(Some(wp.approval_id))
}

/// Events of one task as (seq, kind, payload).
fn rows_with_seq(
    conn: &rusqlite::Connection,
    task_id: &str,
) -> Result<Vec<(i64, String, serde_json::Value)>> {
    let mut stmt =
        conn.prepare("SELECT seq, kind, payload FROM events WHERE task_id = ?1 ORDER BY seq")?;
    let rows = stmt.query_map([task_id], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    })?;
    let mut out = Vec::new();
    for r in rows {
        let (seq, k, p) = r?;
        out.push((seq, k, serde_json::from_str(&p).map_err(json_err)?));
    }
    Ok(out)
}

/// `check_task` is a completed check task of `workflow` with a passed file state, drawn from the
/// workflow's check plan after the event `after`.
fn passed_check_after(
    conn: &rusqlite::Connection,
    workflow: &str,
    check_task: &str,
    after: i64,
) -> Result<bool> {
    let Some(t) = load_task(conn, check_task)? else {
        return Ok(false);
    };
    if t.parent_id.as_deref() != Some(workflow) || !t.state.is_successful() {
        return Ok(false);
    }
    let rows = rows_with_seq(conn, check_task)?;
    let drawn = rows.iter().any(|(seq, k, p)| {
        k == "approval.drawn"
            && p["parent_id"].as_str() == Some(workflow)
            && *seq > after
            && !crate::is_start_draw(p)
    });
    let plain: Vec<(String, serde_json::Value)> =
        rows.into_iter().map(|(_, k, p)| (k, p)).collect();
    let passed = completion_evidence(&plain)?.is_some_and(|ev| {
        ev.iter()
            .any(|e| e.check == FILE_STATE_EVIDENCE && e.status == CheckStatus::Passed)
    });
    Ok(drawn && passed)
}

impl TaskTx<'_, '_> {
    /// Presents a work plan for the workflow task `task_id` (event `arbeitsplan.vorgelegt` with
    /// the plan), requests the approval `arbeitsplan:<sha256>` and moves the task from `PLANNING`
    /// into `AWAITING_APPROVAL`. Only [`Principal::System`]. Guards V-1 to V-6: the task is a
    /// top-level task in `PLANNING`; `proxy_plan::lesen` accepts the plan, `sha256` is its hash
    /// and `plan` its canonical form; the version follows the latest presented plan; that plan's
    /// approval is no longer pending or granted; no step task is open, every completed step task
    /// is marked done in the plan and no unmarked step reuses the id of an existing step task.
    pub fn present_work_plan(
        &mut self,
        task_id: &str,
        sha256: &str,
        plan: &serde_json::Value,
        by: &Principal,
    ) -> Result<Approval> {
        // V-1
        if *by != Principal::System {
            return Err(TaskError::NotAuthorized(by.label()));
        }
        // V-2
        let task = self.get(task_id)?;
        let to = TaskState::AwaitingApproval;
        if task.state != TaskState::Planning {
            return Err(guard(
                to,
                format!(
                    "a work plan is presented in PLANNING, task {task_id} is {}",
                    task.state
                ),
            ));
        }
        if task.parent_id.is_some() {
            return Err(guard(
                to,
                format!("task {task_id} is a child task: only top-level workflow tasks have a work plan"),
            ));
        }
        // V-3
        let p = proxy_plan::lesen(plan, task_id)
            .map_err(|e| guard(to, format!("invalid work plan:\n{e}")))?;
        if p.sha256() != sha256 {
            return Err(guard(
                to,
                "work plan hash does not match the canonical plan",
            ));
        }
        if proxy_store::canonical_json(plan) != p.kanonisch() {
            return Err(guard(to, "work plan is not in its complete canonical form"));
        }
        // V-4 and V-5
        match latest_work_plan(self.sql(), task_id)? {
            None => {
                if p.version != 1 {
                    return Err(guard(to, "the first work plan of a task has version 1"));
                }
            }
            Some(alt) => {
                if p.version != alt.version + 1
                    || p.vorgaenger.as_deref() != Some(alt.sha256.as_str())
                {
                    return Err(guard(
                        to,
                        format!(
                            "work plan must be version {} with predecessor {}",
                            alt.version + 1,
                            alt.sha256
                        ),
                    ));
                }
                let h = approval_history(self.sql(), alt.approval_id)?;
                if !((h.decided && !h.granted) || h.cancelled || h.consumed) {
                    return Err(guard(
                        to,
                        format!(
                            "the approval {} of work plan {} is still pending or granted: withdraw it first",
                            alt.approval_id, alt.sha256
                        ),
                    ));
                }
            }
        }
        // V-6
        let vorhanden = step_tasks(self.sql(), task_id)?;
        if let Some(t) = vorhanden.iter().find(|t| !t.state.is_final()) {
            return Err(guard(
                to,
                format!("step task {} is still open ({})", t.id, t.state),
            ));
        }
        for t in vorhanden.iter().filter(|t| t.state.is_successful()) {
            let markiert = p
                .schritte
                .iter()
                .any(|s| s.task_id(task_id) == t.id && s.erledigt.is_some());
            if !markiert {
                return Err(guard(
                    to,
                    format!(
                        "completed step task {} must stay in the plan, marked as done",
                        t.id
                    ),
                ));
            }
        }
        for s in &p.schritte {
            let id = s.task_id(task_id);
            let t = vorhanden.iter().find(|t| t.id == id);
            match (&s.erledigt, t) {
                (Some(_), Some(t)) if t.state.is_successful() => {}
                (Some(_), _) => {
                    return Err(guard(
                        to,
                        format!("step {} is marked as done, but {id} did not complete", s.id),
                    ))
                }
                (None, Some(_)) => {
                    return Err(guard(
                        to,
                        format!(
                            "step id {} is already used by task {id}: plan a new step",
                            s.id
                        ),
                    ))
                }
                (None, None) => {}
            }
        }
        self.tx.append(NewEvent::new(
            Some(task_id),
            WORK_PLAN_PRESENTED,
            json!({ "sha256": sha256, "version": p.version, "vorgaenger": p.vorgaenger,
                    "plan": p.to_value(), "by": by }),
        ))?;
        let a = self.insert_approval_request(
            task_id,
            &format!("{WORK_PLAN_SUBJECT_PREFIX}{sha256}"),
            by,
        )?;
        self.transition(
            task_id,
            to,
            TransitionInput {
                reason: format!("work plan {sha256} presented"),
                ..Default::default()
            },
            by,
        )?;
        Ok(a)
    }

    /// Start draw: moves the workflow task `task_id` from `AWAITING_APPROVAL` into `READY` with
    /// its granted work-plan approval (S-1 to S-4); the approval stays granted for the steps.
    pub fn draw_workflow_start(
        &mut self,
        task_id: &str,
        approval_id: i64,
        reason: &str,
        by: &Principal,
    ) -> Result<(Task, PlanDraw)> {
        let to = TaskState::Ready;
        // S-1
        if *by != Principal::System {
            return Err(TaskError::NotAuthorized(by.label()));
        }
        let task = self.get(task_id)?;
        if task.state != TaskState::AwaitingApproval {
            return Err(TaskError::TransitionNotAllowed {
                from: task.state,
                to,
            });
        }
        // S-2, S-3
        let wp = latest_work_plan(self.sql(), task_id)?
            .ok_or_else(|| guard(to, format!("no work plan presented for {task_id}")))?;
        let a = self.approval(approval_id)?;
        check_granted(
            self.sql(),
            &a,
            task_id,
            &format!("{WORK_PLAN_SUBJECT_PREFIX}{}", wp.sha256),
            to,
        )?;
        // S-4
        if plan_draws(self.sql(), approval_id)?
            .iter()
            .any(|(_, s)| s.is_none())
        {
            return Err(guard(
                to,
                format!("approval {approval_id} already started the workflow"),
            ));
        }
        self.plan_draw(&task, approval_id, None, 0, &wp.sha256, reason, by)
    }

    /// Step draw: moves the fresh step task `child_id` (`<workflow>.schritt-<id>`, created by
    /// the system) from `AWAITING_APPROVAL` into `READY` with the work-plan approval of its
    /// workflow (Z-1 to Z-9).
    pub fn draw_step(
        &mut self,
        child_id: &str,
        approval_id: i64,
        reason: &str,
        by: &Principal,
    ) -> Result<(Task, PlanDraw)> {
        let to = TaskState::Ready;
        // Z-1
        if *by != Principal::System {
            return Err(TaskError::NotAuthorized(by.label()));
        }
        let child = self.get(child_id)?;
        if child.state != TaskState::AwaitingApproval {
            return Err(TaskError::TransitionNotAllowed {
                from: child.state,
                to,
            });
        }
        // Z-3, Z-4
        let workflow = child
            .parent_id
            .clone()
            .ok_or_else(|| guard(to, format!("task {child_id} has no parent")))?;
        let wp = latest_work_plan(self.sql(), &workflow)?
            .ok_or_else(|| guard(to, format!("no work plan presented for {workflow}")))?;
        let a = self.approval(approval_id)?;
        check_granted(
            self.sql(),
            &a,
            &workflow,
            &format!("{WORK_PLAN_SUBJECT_PREFIX}{}", wp.sha256),
            to,
        )?;
        // Z-2
        if !fresh_system_child(self.sql(), child_id, &workflow)? {
            return Err(guard(
                to,
                format!(
                    "task {child_id} is not a fresh step task (created by the system, only \
                     CREATED -> ANALYZING -> PLANNING -> AWAITING_APPROVAL, no earlier draw)"
                ),
            ));
        }
        // Z-5
        let step_id = child_id
            .strip_prefix(&proxy_plan::schritt_task_id(&workflow, ""))
            .ok_or_else(|| {
                guard(
                    to,
                    format!("{child_id} is not named <workflow>.schritt-<id>"),
                )
            })?;
        let step = wp.plan.schritt(step_id).ok_or_else(|| {
            guard(
                to,
                format!("step {step_id} is not in work plan {}", wp.sha256),
            )
        })?;
        if step.erledigt.is_some() {
            return Err(guard(
                to,
                format!(
                    "step {step_id} is marked as done in work plan {}",
                    wp.sha256
                ),
            ));
        }
        // Z-6
        let mut soll: Vec<String> = step
            .abhaengig_von
            .iter()
            .map(|d| proxy_plan::schritt_task_id(&workflow, d))
            .collect();
        soll.sort();
        let mut ist = child.depends_on.clone();
        ist.sort();
        if ist != soll {
            return Err(guard(
                to,
                format!("task {child_id} depends on {ist:?}, the plan says {soll:?}"),
            ));
        }
        // Z-7
        let parent = self.get(&workflow)?;
        if parent.state != TaskState::Running {
            return Err(guard(
                to,
                format!("workflow {workflow} is {}, not RUNNING", parent.state),
            ));
        }
        // Z-8' (AP 4.I-b, S-C): weniger als K gezogene, nicht finale Schritt-Tasks; K aus dem
        // zuletzt vorgelegten Plan (Feld `parallel`, ohne Feld 1: dann gilt Z-8 wörtlich)
        let k = usize::try_from(wp.plan.k()).unwrap_or(1).max(1);
        let mut aktiv = Vec::new();
        for t in step_tasks(self.sql(), &workflow)? {
            if t.id != child_id && !t.state.is_final() && has_plan_draw(self.sql(), &t.id)? {
                aktiv.push(t);
            }
        }
        if aktiv.len() >= k {
            let text = if k == 1 {
                format!(
                    "step task {} is still active ({}): one step at a time",
                    aktiv[0].id, aktiv[0].state
                )
            } else {
                let liste: Vec<String> = aktiv
                    .iter()
                    .map(|t| format!("{} ({})", t.id, t.state))
                    .collect();
                format!(
                    "{} step tasks are still active ({}): at most {k} at a time (parallel)",
                    aktiv.len(),
                    liste.join(", ")
                )
            };
            return Err(guard(to, text));
        }
        // Z-9
        let draws = plan_draws(self.sql(), approval_id)?;
        if draws.iter().any(|(_, s)| s.as_deref() == Some(step_id)) {
            return Err(guard(
                to,
                format!("step {step_id} was already drawn from approval {approval_id}"),
            ));
        }
        let k = u32::try_from(draws.iter().filter(|(_, s)| s.is_some()).count() + 1)
            .unwrap_or(u32::MAX);
        let step_id = step_id.to_owned();
        self.plan_draw(
            &child,
            approval_id,
            Some(step_id),
            k,
            &wp.sha256,
            reason,
            by,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn plan_draw(
        &mut self,
        task: &Task,
        approval_id: i64,
        step: Option<String>,
        k: u32,
        sha256: &str,
        reason: &str,
        by: &Principal,
    ) -> Result<(Task, PlanDraw)> {
        let to = TaskState::Ready;
        let workflow = match &step {
            Some(_) => task.parent_id.clone().unwrap_or_default(),
            None => task.id.clone(),
        };
        self.tx.append(NewEvent::new(
            Some(&task.id),
            PLAN_DRAWN,
            json!({ "approval_id": approval_id, "workflow": workflow, "schritt": step, "k": k,
                    "arbeitsplan_sha256": sha256, "by": by }),
        ))?;
        let input = TransitionInput {
            reason: reason.to_owned(),
            approval_id: Some(approval_id),
            ..Default::default()
        };
        let ev = self.tx.append(NewEvent::new(
            Some(&task.id),
            "task.transition",
            json!({ "from": task.state.as_str(), "to": to.as_str(), "input": input, "by": by }),
        ))?;
        set_state(self.tx, &task.id, to, ev.seq)?;
        Ok((
            self.get(&task.id)?,
            PlanDraw {
                approval_id,
                workflow,
                step,
                k,
                plan_sha256: sha256.to_owned(),
            },
        ))
    }
}

impl TaskManager {
    /// See [`TaskTx::present_work_plan`].
    pub fn present_work_plan(
        &mut self,
        task_id: &str,
        sha256: &str,
        plan: &serde_json::Value,
        by: &Principal,
    ) -> Result<Approval> {
        self.atomic(|t| t.present_work_plan(task_id, sha256, plan, by))
    }

    /// See [`TaskTx::draw_workflow_start`].
    pub fn draw_workflow_start(
        &mut self,
        task_id: &str,
        approval_id: i64,
        reason: &str,
        by: &Principal,
    ) -> Result<(Task, PlanDraw)> {
        self.atomic(|t| t.draw_workflow_start(task_id, approval_id, reason, by))
    }

    /// See [`TaskTx::draw_step`].
    pub fn draw_step(
        &mut self,
        child_id: &str,
        approval_id: i64,
        reason: &str,
        by: &Principal,
    ) -> Result<(Task, PlanDraw)> {
        self.atomic(|t| t.draw_step(child_id, approval_id, reason, by))
    }

    /// The latest work plan presented for a task, if any (from events).
    pub fn work_plan(&self, task_id: &str) -> Result<Option<WorkPlan>> {
        latest_work_plan(self.store.conn(), task_id)
    }

    /// The draw from a work-plan approval recorded on this task, if any.
    pub fn plan_draw(&self, task_id: &str) -> Result<Option<PlanDraw>> {
        latest_plan_draw(self.store.conn(), task_id)
    }
}
