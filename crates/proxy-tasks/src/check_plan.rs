//! AP 4.E-1 (ADR-019): approval per check plan ("Freigabe je Prüfplan").
//!
//! The system presents a check plan for a task (event `pruefplan.vorgelegt`) and requests an
//! approval with the subject `pruefplan:<sha256>`. A human grants it as any other approval. The
//! approval is then a quota of at most `max_laeufe` (1 to [`MAX_CHECK_RUNS`]) check runs until
//! `gueltig_bis_ms` (at most [`MAX_CHECK_PLAN_VALIDITY_MS`] after presenting): each run is a
//! child task created by the system ("check task") that a *draw* (`approval.drawn`) moves into
//! `READY`. The guards W-1 to W-7 of the specification apply in one transaction; the draw counter
//! and the state of the approval are derived from events, not from the projection (A-14). The
//! last draw consumes the approval.
//!
//! A check-plan approval never moves its own task into `READY` (A-9), cannot be consumed without a
//! state change, and cannot be requested through [`TaskTx::request_approval`]. A task with a
//! presented plan completes only with a passed check run of its latest plan for every recipe, at
//! the file state named in the evidence (F-E4, A-11).
//!
//! AP 4.E-b (specification 4.E-b, approved 2026-12-11): a recipe with a test step (plan version 2 to 5)
//! also runs the program it links, once, as a *test task* (child of the check task). A *test draw*
//! (`approval.test_drawn`) moves it into `READY` through the draw of its parent check task, without
//! using the quota (guards WT-1 to WT-6 in [`TaskTx::draw_test_run`]). For such a recipe, F-E4 also
//! needs the evidence `test` of the check task naming a completed test task of that draw.

use sha2::{Digest, Sha256};

use super::*;

/// F-E2: at most 8 check runs per check-plan approval. AP 4.K-d, V5 (D-V1): for a task with an
/// approved work plan, at most 8 per step; a task without steps keeps 8 in total.
pub const MAX_CHECK_RUNS: u32 = 8;
/// AP 4.K-d, V5 (D-V1): at most 32 check runs per check-plan approval, whatever the number of steps.
pub const MAX_CHECK_RUNS_TOTAL: u32 = 32;
/// ADR-043: a check plan may also allow program starts (`max_starts`), counted apart from its check
/// runs: at most this many per step, and per approval as many as [`MAX_CHECK_RUNS_TOTAL`].
pub const MAX_PROGRAM_STARTS: u32 = MAX_CHECK_RUNS;
/// F-E2: a check plan is valid for at most 24 hours after it was presented.
pub const MAX_CHECK_PLAN_VALIDITY_MS: i64 = 24 * 60 * 60 * 1000;
/// Subject prefix of a check-plan approval (`pruefplan:<sha256>`).
pub const CHECK_PLAN_SUBJECT_PREFIX: &str = "pruefplan:";
/// Evidence of the parent task: reference `<check task id>:<file state sha256>`.
pub const CHECK_PLAN_EVIDENCE: &str = "pruefplan";
/// Evidence of a check task: reference = file state (SHA-256) that was built.
pub const FILE_STATE_EVIDENCE: &str = "dateistand";
/// Evidence of a check task: reference = recipe name.
pub const RECIPE_EVIDENCE: &str = "rezept";
/// AP 4.E-b: evidence of a check task with a test step (reference = id of its passed test task)
/// and of the test task itself.
pub const TEST_EVIDENCE: &str = "test";
/// AP 4.E-b: event on the check task when the linked program was stored as `pruefling`
/// (payload: `pruefplan_sha256`, `k`, `rezept`, `programm`, `sha256`, `groesse`). Recorded by the
/// sandbox harness through [`crate::TaskManager::record`]; `draw_test_run` requires it (WT-3, WT-5).
pub const PROGRAM_STORED_EVENT: &str = "sandbox.pruefling_abgelegt";

/// Field of `approval.drawn`: the step task this check run was drawn for (AP 4.K-d, V5).
const STEP_TASK: &str = "schritt_task";
/// Field of `approval.drawn`: number of this draw within the step.
const STEP_K: &str = "schritt_k";
/// Field of `approval.drawn`, `true` for a program start (ADR-043); absent for a check run.
const START: &str = "start";

/// Whether the payload `p` of `approval.drawn` is the draw of a program start (ADR-043). It has its
/// own quota and is never evidence.
pub fn is_start_draw(p: &serde_json::Value) -> bool {
    p[START].as_bool() == Some(true)
}

/// The latest check plan presented for a task.
#[derive(Debug, Clone, PartialEq)]
pub struct CheckPlan {
    pub sha256: String,
    pub max_runs: u32,
    /// ADR-043: program starts the plan allows on top (0: none, a start uses a check run).
    pub max_starts: u32,
    pub valid_until_ms: i64,
    /// The plan as presented (JSON object).
    pub plan: serde_json::Value,
}

/// A draw: a check task in `READY` with the check-plan approval of its parent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckDraw {
    pub approval_id: i64,
    pub parent_id: String,
    /// 1-based number of this draw among those of its kind.
    pub k: u32,
    /// Check runs the approval allows; for a start, its program starts.
    pub max_runs: u32,
    /// ADR-043: a program start, not a check run.
    pub start: bool,
    /// AP 4.K-d, V5: number of this draw within its step of the work plan (1 = first), if it was
    /// drawn for a step.
    pub step_k: Option<u32>,
    pub plan_sha256: String,
}

impl CheckDraw {
    /// Draws of this kind left after this one: of the approval and, for a step, of the step.
    pub fn remaining(&self) -> u32 {
        let all = self.max_runs.saturating_sub(self.k);
        self.step_k
            .map_or(all, |n| all.min(MAX_CHECK_RUNS.saturating_sub(n)))
    }
}

/// AP 4.E-b: a test draw, a test task in `READY` through the draw of its parent check task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestDraw {
    pub approval_id: i64,
    /// The check task (parent of the test task).
    pub check_task: String,
    /// The task with the check plan (parent of the check task).
    pub main_task: String,
    pub recipe: String,
    /// Draw `k` of the check task.
    pub k: u32,
    pub plan_sha256: String,
    /// SHA-256 of the stored program the test run starts (from [`PROGRAM_STORED_EVENT`]).
    pub program_sha256: String,
}

pub(crate) fn is_check_plan_subject(subject: &str) -> bool {
    subject.starts_with(CHECK_PLAN_SUBJECT_PREFIX)
}

pub(crate) fn sha256_hex(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// SHA-256 (lowercase hex) of the canonical JSON of a plan ([`proxy_store::canonical_json`]).
pub fn check_plan_sha256(plan: &serde_json::Value) -> String {
    Sha256::digest(proxy_store::canonical_json(plan).as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub(crate) fn guard(to: TaskState, reason: impl Into<String>) -> TaskError {
    TaskError::GuardFailed {
        to,
        reason: reason.into(),
    }
}

pub(crate) fn json_err(e: serde_json::Error) -> TaskError {
    TaskError::Store(StoreError::Json(e))
}

/// Recipe names of a plan: non-empty, unique strings.
fn recipe_names(plan: &serde_json::Value) -> Option<Vec<String>> {
    let mut names: Vec<String> = Vec::new();
    for r in plan.get("rezepte")?.as_array()? {
        let n = r.get("name")?.as_str()?;
        if n.is_empty() || names.iter().any(|x| x == n) {
            return None;
        }
        names.push(n.to_owned());
    }
    (!names.is_empty()).then_some(names)
}

/// Names of the recipes with a test step (AP 4.E-b): the plan runs the program such a recipe
/// links once inside the container. Only plan versions 2 to 5 have test steps.
pub(crate) fn test_recipes(plan: &serde_json::Value) -> Vec<String> {
    plan.get("rezepte")
        .and_then(|r| r.as_array())
        .map(|rs| {
            rs.iter()
                .filter(|r| r.get("test").is_some_and(|t| !t.is_null()))
                .filter_map(|r| r.get("name").and_then(|n| n.as_str()).map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// Events of one task as (kind, payload).
pub(crate) fn task_event_rows(
    conn: &rusqlite::Connection,
    task_id: &str,
) -> Result<Vec<(String, serde_json::Value)>> {
    let mut stmt =
        conn.prepare("SELECT kind, payload FROM events WHERE task_id = ?1 ORDER BY seq")?;
    let rows = stmt.query_map([task_id], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })?;
    let mut out = Vec::new();
    for r in rows {
        let (k, p) = r?;
        out.push((k, serde_json::from_str(&p).map_err(json_err)?));
    }
    Ok(out)
}

fn parse_plan_event(p: &serde_json::Value) -> Option<CheckPlan> {
    Some(CheckPlan {
        sha256: p.get("sha256")?.as_str()?.to_owned(),
        max_runs: u32::try_from(p.get("max_laeufe")?.as_u64()?).ok()?,
        max_starts: match p.get("max_starts") {
            Some(n) => u32::try_from(n.as_u64()?).ok()?,
            None => 0,
        },
        valid_until_ms: p.get("gueltig_bis_ms")?.as_i64()?,
        plan: p.get("plan")?.clone(),
    })
}

/// AP 4.K-d, V5: the most check runs one approval may allow for this task: [`MAX_CHECK_RUNS`] per
/// step of its latest work plan (1 without a work plan), at most [`MAX_CHECK_RUNS_TOTAL`].
pub(crate) fn run_limit(conn: &rusqlite::Connection, task_id: &str) -> Result<u32> {
    let steps = crate::work_plan::latest_work_plan(conn, task_id)?
        .map_or(1, |w| w.plan.schritte.len().max(1));
    Ok(u32::try_from(steps)
        .unwrap_or(u32::MAX)
        .saturating_mul(MAX_CHECK_RUNS)
        .min(MAX_CHECK_RUNS_TOTAL))
}

/// Draws of this approval for the step task `step` (from the events): its program starts or its check
/// runs.
fn step_draws(
    conn: &rusqlite::Connection,
    approval_id: i64,
    step: &str,
    start: bool,
) -> Result<u32> {
    let mut stmt = conn.prepare("SELECT payload FROM events WHERE kind = 'approval.drawn'")?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    let mut n = 0;
    for r in rows {
        let p: serde_json::Value = serde_json::from_str(&r?).map_err(json_err)?;
        if p["approval_id"].as_i64() == Some(approval_id)
            && p[STEP_TASK].as_str() == Some(step)
            && is_start_draw(&p) == start
        {
            n += 1;
        }
    }
    Ok(n)
}

/// Latest `pruefplan.vorgelegt` of a task (from events).
pub(crate) fn latest_plan(conn: &rusqlite::Connection, task_id: &str) -> Result<Option<CheckPlan>> {
    let row: Option<String> = conn
        .query_row(
            "SELECT payload FROM events WHERE task_id = ?1 AND kind = 'pruefplan.vorgelegt'
             ORDER BY seq DESC LIMIT 1",
            [task_id],
            |r| r.get(0),
        )
        .optional()?;
    let Some(text) = row else {
        return Ok(None);
    };
    let v: serde_json::Value = serde_json::from_str(&text).map_err(json_err)?;
    parse_plan_event(&v).map(Some).ok_or_else(|| {
        guard(
            TaskState::RecoveryRequired,
            "malformed pruefplan.vorgelegt event",
        )
    })
}

/// State of one approval according to the events alone.
#[derive(Debug, Default)]
pub(crate) struct ApprovalHistory {
    pub(crate) task_id: Option<String>,
    pub(crate) subject: Option<String>,
    /// AP 4.I: decided at all (granted or denied).
    pub(crate) decided: bool,
    pub(crate) granted: bool,
    pub(crate) cancelled: bool,
    pub(crate) consumed: bool,
    pub(crate) draws: u32,
    /// ADR-043: draws of program starts, not in `draws`.
    pub(crate) starts: u32,
}

pub(crate) fn approval_history(
    conn: &rusqlite::Connection,
    approval_id: i64,
) -> Result<ApprovalHistory> {
    let mut stmt = conn.prepare(
        "SELECT task_id, kind, payload FROM events
         WHERE kind IN ('approval.requested', 'approval.decided', 'approval.cancelled',
                        'approval.consumed', 'approval.drawn')
         ORDER BY seq",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, Option<String>>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    })?;
    let mut h = ApprovalHistory::default();
    for r in rows {
        let (task, kind, payload) = r?;
        let p: serde_json::Value = serde_json::from_str(&payload).map_err(json_err)?;
        if p["approval_id"].as_i64() != Some(approval_id) {
            continue;
        }
        match kind.as_str() {
            "approval.requested" => {
                h.task_id = task;
                h.subject = p["subject"].as_str().map(str::to_owned);
            }
            "approval.decided" => {
                h.decided = true;
                h.granted = p["granted"].as_bool() == Some(true);
            }
            "approval.cancelled" => h.cancelled = true,
            "approval.consumed" => h.consumed = true,
            _ if is_start_draw(&p) => h.starts += 1,
            _ => h.draws += 1,
        }
    }
    Ok(h)
}

/// The task `child_id` was created by the system as a child of `parent` and went only
/// CREATED -> ANALYZING -> PLANNING -> AWAITING_APPROVAL; nothing else happened to it (W-7, and
/// Z-2 of the work plan, AP 4.I).
pub(crate) fn fresh_system_child(
    conn: &rusqlite::Connection,
    child_id: &str,
    parent: &str,
) -> Result<bool> {
    let rows = task_event_rows(conn, child_id)?;
    let expected = [
        (TaskState::Created, TaskState::Analyzing),
        (TaskState::Analyzing, TaskState::Planning),
        (TaskState::Planning, TaskState::AwaitingApproval),
    ];
    Ok(rows.len() == 1 + expected.len()
        && rows[0].0 == "task.created"
        && rows[0].1["by"] == json!(Principal::System)
        && rows[0].1["parent_id"].as_str() == Some(parent)
        && rows[1..]
            .iter()
            .zip(expected)
            .all(|((kind, p), (from, to))| {
                kind == "task.transition"
                    && p["from"].as_str() == Some(from.as_str())
                    && p["to"].as_str() == Some(to.as_str())
            }))
}

/// W-7: the check task was created by the system for `parent` without dependencies and went
/// only CREATED -> ANALYZING -> PLANNING -> AWAITING_APPROVAL; nothing else happened to it.
fn check_fresh_check_task(conn: &rusqlite::Connection, child: &Task, parent: &str) -> Result<()> {
    let to = TaskState::Ready;
    if !child.depends_on.is_empty() {
        return Err(guard(to, "a check task has no dependencies"));
    }
    if !fresh_system_child(conn, &child.id, parent)? {
        return Err(guard(
            to,
            format!(
                "task {} is not a fresh check task (created by the system, only \
                 CREATED -> ANALYZING -> PLANNING -> AWAITING_APPROVAL, no earlier draw)",
                child.id
            ),
        ));
    }
    Ok(())
}

/// The draw of a check task (`approval.drawn`): approval, task with the plan, `k`, plan hash.
fn check_task_draw(
    conn: &rusqlite::Connection,
    check_task: &str,
) -> Result<Option<(i64, String, u32, String)>> {
    let rows = task_event_rows(conn, check_task)?;
    let Some((_, p)) = rows.iter().find(|(k, _)| k == "approval.drawn") else {
        return Ok(None);
    };
    let parsed = (|| {
        Some((
            p["approval_id"].as_i64()?,
            p["parent_id"].as_str()?.to_owned(),
            u32::try_from(p["k"].as_u64()?).ok()?,
            p["pruefplan_sha256"].as_str()?.to_owned(),
        ))
    })();
    parsed.map(Some).ok_or_else(|| {
        guard(
            TaskState::RecoveryRequired,
            "malformed approval.drawn event",
        )
    })
}

/// Test draws (`approval.test_drawn`) for the check task `check_task`, from the events.
fn test_draws_for(conn: &rusqlite::Connection, check_task: &str) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT task_id, payload FROM events WHERE kind = 'approval.test_drawn' ORDER BY seq",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((r.get::<_, Option<String>>(0)?, r.get::<_, String>(1)?))
    })?;
    let mut aus = Vec::new();
    for r in rows {
        let (task, payload) = r?;
        let p: serde_json::Value = serde_json::from_str(&payload).map_err(json_err)?;
        if p["check_task"].as_str() == Some(check_task) {
            aus.push(task.unwrap_or_default());
        }
    }
    Ok(aus)
}

/// The plan with hash `sha256` as presented for `task_id` (newest such event).
fn plan_with_sha(
    conn: &rusqlite::Connection,
    task_id: &str,
    sha256: &str,
) -> Result<Option<serde_json::Value>> {
    Ok(task_event_rows(conn, task_id)?
        .into_iter()
        .rev()
        .find(|(k, p)| k == "pruefplan.vorgelegt" && p["sha256"].as_str() == Some(sha256))
        .map(|(_, p)| p["plan"].clone()))
}

/// Evidence of the last transition of `task` into `COMPLETED`/`COMPLETED_WITH_WARNINGS`.
pub(crate) fn completion_evidence(
    rows: &[(String, serde_json::Value)],
) -> Result<Option<Vec<Evidence>>> {
    let Some((_, done)) = rows.iter().rev().find(|(k, p)| {
        k == "task.transition"
            && matches!(
                p["to"].as_str(),
                Some("COMPLETED") | Some("COMPLETED_WITH_WARNINGS")
            )
    }) else {
        return Ok(None);
    };
    serde_json::from_value(done["input"]["evidence"].clone())
        .map(Some)
        .map_err(json_err)
}

/// AP 4.E-b: `test_task` is a completed test task of `check_task` for `recipe` of the plan
/// `sha256`, with a passed `test` evidence.
fn passed_test_run(
    conn: &rusqlite::Connection,
    check_task: &str,
    test_task: &str,
    recipe: &str,
    sha256: &str,
) -> Result<bool> {
    let Some(t) = load_task(conn, test_task)? else {
        return Ok(false);
    };
    if t.parent_id.as_deref() != Some(check_task)
        || !matches!(
            t.state,
            TaskState::Completed | TaskState::CompletedWithWarnings
        )
    {
        return Ok(false);
    }
    let rows = task_event_rows(conn, test_task)?;
    let drawn = rows.iter().any(|(k, p)| {
        k == "approval.test_drawn"
            && p["check_task"].as_str() == Some(check_task)
            && p["rezept"].as_str() == Some(recipe)
            && p["pruefplan_sha256"].as_str() == Some(sha256)
    });
    let passed = completion_evidence(&rows)?.is_some_and(|ev| {
        ev.iter()
            .any(|e| e.check == TEST_EVIDENCE && e.status == CheckStatus::Passed)
    });
    Ok(drawn && passed)
}

/// The check task `reference` = `<child>:<file state>` passed the recipe of the plan `sha256`
/// of `parent` at exactly that file state.
fn passed_check_run(
    conn: &rusqlite::Connection,
    parent: &str,
    sha256: &str,
    recipe: &str,
    reference: &str,
) -> Result<bool> {
    let Some((child_id, file_state)) = reference.split_once(':') else {
        return Ok(false);
    };
    let Some(child) = load_task(conn, child_id)? else {
        return Ok(false);
    };
    if child.parent_id.as_deref() != Some(parent)
        || !matches!(
            child.state,
            TaskState::Completed | TaskState::CompletedWithWarnings
        )
    {
        return Ok(false);
    }
    let rows = task_event_rows(conn, child_id)?;
    let drawn = rows.iter().any(|(k, p)| {
        k == "approval.drawn" && p["pruefplan_sha256"].as_str() == Some(sha256) && !is_start_draw(p)
    });
    let Some(evidence) = completion_evidence(&rows)? else {
        return Ok(false);
    };
    let has = |check: &str, reference: &str| {
        evidence.iter().any(|e| {
            e.check == check && e.reference == reference && e.status == CheckStatus::Passed
        })
    };
    if !(drawn && has(FILE_STATE_EVIDENCE, file_state) && has(RECIPE_EVIDENCE, recipe)) {
        return Ok(false);
    }
    // AP 4.E-b: a recipe with a test step also needs its passed test run (B-14)
    let with_test = plan_with_sha(conn, parent, sha256)?
        .is_some_and(|plan| test_recipes(&plan).iter().any(|r| r == recipe));
    if !with_test {
        return Ok(true);
    }
    for e in evidence
        .iter()
        .filter(|e| e.check == TEST_EVIDENCE && e.status == CheckStatus::Passed)
    {
        if passed_test_run(conn, child_id, &e.reference, recipe, sha256)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// F-E4 / A-11: completion guard of a task with a presented check plan.
pub(crate) fn check_plan_completion(
    conn: &rusqlite::Connection,
    task_id: &str,
    to: TaskState,
    input: &TransitionInput,
) -> Result<()> {
    let Some(plan) = latest_plan(conn, task_id)? else {
        // AP 4.K-a (F-K3): started without a check plan
        return unchecked::completion(conn, task_id, to);
    };
    let recipes = recipe_names(&plan.plan)
        .ok_or_else(|| guard(to, "the presented check plan has no valid recipes"))?;
    for recipe in recipes {
        let mut ok = false;
        for e in input
            .evidence
            .iter()
            .filter(|e| e.check == CHECK_PLAN_EVIDENCE && e.status == CheckStatus::Passed)
        {
            if passed_check_run(conn, task_id, &plan.sha256, &recipe, &e.reference)? {
                ok = true;
                break;
            }
        }
        if !ok {
            return Err(guard(
                to,
                format!(
                    "check plan {}: no passed check run of recipe {recipe} at the given file \
                     state (evidence `{CHECK_PLAN_EVIDENCE}` with reference \
                     `<check task>:<file state>`)",
                    plan.sha256
                ),
            ));
        }
    }
    Ok(())
}

impl TaskTx<'_, '_> {
    /// Presents a check plan for `task_id` (event `pruefplan.vorgelegt` with the plan) and
    /// requests the approval `pruefplan:<sha256>`. Only [`Principal::System`]. `sha256` must be
    /// the hash of the canonical plan ([`check_plan_sha256`]); the plan must name
    /// `max_laeufe` (1 to 8; with a work plan 1 to 8 per step, at most 32, AP 4.K-d V5),
    /// `gueltig_bis_ms` (in the future, at most 24 hours from now) and at
    /// least one recipe with a unique name. Recipes with a test step (AP 4.E-b) need plan version
    /// 2; the event then names them in `fuehrt_programme_aus` (the plan runs built programs). Such a
    /// plan may also name `max_starts` (ADR-043, same limits as `max_laeufe`).
    pub fn present_check_plan(
        &mut self,
        task_id: &str,
        sha256: &str,
        plan: &serde_json::Value,
        by: &Principal,
    ) -> Result<Approval> {
        if *by != Principal::System {
            return Err(TaskError::NotAuthorized(by.label()));
        }
        let task = self.get(task_id)?;
        let to = task.state;
        if task.state.is_final() {
            return Err(guard(to, "task is in a final state"));
        }
        if !sha256_hex(sha256) {
            return Err(guard(to, "check plan hash must be 64 lowercase hex digits"));
        }
        // the approved hash belongs to exactly the plan recorded in the event
        if check_plan_sha256(plan) != sha256 {
            return Err(guard(
                to,
                "check plan hash does not match the canonical plan",
            ));
        }
        let limit = run_limit(self.sql(), task_id)?;
        let max_runs = plan["max_laeufe"]
            .as_u64()
            .filter(|n| (1..=u64::from(limit)).contains(n))
            .ok_or_else(|| {
                guard(
                    to,
                    format!(
                        "max_laeufe must be 1..{limit} ({MAX_CHECK_RUNS} per step of the work plan \
                         presented before, at most {MAX_CHECK_RUNS_TOTAL})"
                    ),
                )
            })?;
        let now = self.now_ms();
        let valid_until = plan["gueltig_bis_ms"]
            .as_i64()
            .filter(|t| {
                t.checked_sub(now)
                    .is_some_and(|r| r > 0 && r <= MAX_CHECK_PLAN_VALIDITY_MS)
            })
            .ok_or_else(|| {
                guard(
                    to,
                    "gueltig_bis_ms must be in the future and at most 24 hours from now",
                )
            })?;
        if recipe_names(plan).is_none() {
            return Err(guard(to, "a check plan needs recipes with unique names"));
        }
        // AP 4.E-b: test steps only from plan version 2 on (version 3: AP 4.K-a, ADR-028; version 4:
        // AP 4.K-d; version 5: MA-03, ADR-033); the event names them for the approver
        let tests = test_recipes(plan);
        if !tests.is_empty() && !matches!(plan["version"].as_u64(), Some(2..=5)) {
            return Err(guard(to, "test steps need check plan version 2 to 5"));
        }
        // ADR-043: program starts of their own, only for a plan that runs programs at all
        let max_starts = match plan.get("max_starts") {
            None => None,
            Some(n) => Some(
                n.as_u64()
                    .filter(|n| !tests.is_empty() && (1..=u64::from(limit)).contains(n))
                    .ok_or_else(|| {
                        guard(
                            to,
                            format!(
                                "max_starts must be 1..{limit} and needs a recipe with a test step"
                            ),
                        )
                    })?,
            ),
        };
        let mut payload = json!({ "sha256": sha256, "max_laeufe": max_runs,
                                  "gueltig_bis_ms": valid_until, "plan": plan, "by": by });
        if let Some(n) = max_starts {
            payload["max_starts"] = json!(n);
        }
        if !tests.is_empty() {
            payload["fuehrt_programme_aus"] = json!(tests);
        }
        self.tx
            .append(NewEvent::new(Some(task_id), "pruefplan.vorgelegt", payload))?;
        self.insert_approval_request(task_id, &format!("{CHECK_PLAN_SUBJECT_PREFIX}{sha256}"), by)
    }

    /// [`Self::draw_check_run_for`] without a step.
    pub fn draw_check_run(
        &mut self,
        child_id: &str,
        approval_id: i64,
        reason: &str,
        by: &Principal,
    ) -> Result<(Task, CheckDraw)> {
        self.draw_check_run_for(child_id, approval_id, None, reason, by)
    }

    /// Draws one check run: moves the check task `child_id` from `AWAITING_APPROVAL` into
    /// `READY` with the check-plan approval `approval_id` of its parent (guards W-1 to W-7, W-9).
    /// Records `approval.drawn` (`k`); the last draw also consumes the approval. `step`: the step
    /// task of the parent's work plan the run is for (AP 4.K-d, V5); needed when the approval allows
    /// more than [`MAX_CHECK_RUNS`] runs, so that no step uses more than that.
    pub fn draw_check_run_for(
        &mut self,
        child_id: &str,
        approval_id: i64,
        step: Option<&str>,
        reason: &str,
        by: &Principal,
    ) -> Result<(Task, CheckDraw)> {
        self.draw(child_id, approval_id, step, false, reason, by)
    }

    /// ADR-043: draws one program start. Same guards as [`Self::draw_check_run_for`], but counted
    /// against `max_starts` of the plan (0 without the field) and, for a step, at most
    /// [`MAX_PROGRAM_STARTS`]. `approval.drawn` carries `start: true`; the draw uses no check run,
    /// never consumes the approval and is never evidence. When the check runs are used up, the
    /// approval is consumed and there is no start either.
    pub fn draw_program_start(
        &mut self,
        child_id: &str,
        approval_id: i64,
        step: Option<&str>,
        reason: &str,
        by: &Principal,
    ) -> Result<(Task, CheckDraw)> {
        self.draw(child_id, approval_id, step, true, reason, by)
    }

    fn draw(
        &mut self,
        child_id: &str,
        approval_id: i64,
        step: Option<&str>,
        start: bool,
        reason: &str,
        by: &Principal,
    ) -> Result<(Task, CheckDraw)> {
        let to = TaskState::Ready;
        // W-1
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
        // W-2 (projection and events must agree)
        let parent_id = child
            .parent_id
            .clone()
            .ok_or_else(|| guard(to, format!("task {child_id} has no parent")))?;
        let a = self.approval(approval_id)?;
        if a.task_id != parent_id {
            return Err(guard(
                to,
                format!(
                    "approval {approval_id} belongs to task {}, not to the parent {parent_id}",
                    a.task_id
                ),
            ));
        }
        let h = approval_history(self.sql(), approval_id)?;
        if h.task_id.as_deref() != Some(parent_id.as_str())
            || h.subject.as_deref() != Some(a.subject.as_str())
        {
            return Err(guard(
                to,
                format!("approval {approval_id}: events do not match the projection"),
            ));
        }
        if a.status != ApprovalStatus::Granted || !h.granted || h.cancelled || h.consumed {
            return Err(TaskError::ApprovalState {
                id: approval_id,
                status: if a.status == ApprovalStatus::Granted {
                    "not GRANTED according to the events".into()
                } else {
                    a.status.as_str().into()
                },
                expected: "GRANTED".into(),
            });
        }
        // W-3
        let hash = a
            .subject
            .strip_prefix(CHECK_PLAN_SUBJECT_PREFIX)
            .ok_or_else(|| {
                guard(
                    to,
                    format!("approval {approval_id} is not a check-plan approval"),
                )
            })?;
        let plan = latest_plan(self.sql(), &parent_id)?
            .ok_or_else(|| guard(to, format!("no check plan presented for {parent_id}")))?;
        if plan.sha256 != hash {
            return Err(guard(
                to,
                format!(
                    "approval {approval_id} is for check plan {hash}, the latest plan is {}",
                    plan.sha256
                ),
            ));
        }
        // W-4 (counted from events); ADR-043: starts and check runs apart
        let (before, max, per_step, what) = if start {
            (
                h.starts,
                plan.max_starts,
                MAX_PROGRAM_STARTS,
                "program starts",
            )
        } else {
            (h.draws, plan.max_runs, MAX_CHECK_RUNS, "check runs")
        };
        if before >= max {
            return Err(guard(
                to,
                format!("all {max} {what} of approval {approval_id} are used"),
            ));
        }
        // W-5
        if self.now_ms() >= plan.valid_until_ms {
            return Err(guard(to, format!("check plan {hash} has expired")));
        }
        // W-6
        let parent = self.get(&parent_id)?;
        if !matches!(parent.state, TaskState::Running | TaskState::Validating) {
            return Err(guard(
                to,
                format!(
                    "parent {parent_id} is {}, not RUNNING or VALIDATING",
                    parent.state
                ),
            ));
        }
        // W-7
        check_fresh_check_task(self.sql(), &child, &parent_id)?;
        let k = before + 1;
        // W-9 (AP 4.K-d, V5): at most `per_step` draws of a kind per step of the work plan
        let step_k = match step {
            None if max > per_step => {
                return Err(guard(
                    to,
                    format!(
                        "approval {approval_id} allows {max} {what}, {per_step} per step: a draw \
                         must name the step"
                    ),
                ))
            }
            None => None,
            Some(id) => {
                if !crate::work_plan::is_step_of(self.sql(), id, &parent_id)? {
                    return Err(guard(to, format!("{id} is not a step task of {parent_id}")));
                }
                let used = step_draws(self.sql(), approval_id, id, start)?;
                if used >= per_step {
                    return Err(guard(
                        to,
                        format!(
                            "all {per_step} {what} of step {id} from approval {approval_id} are used"
                        ),
                    ));
                }
                Some(used + 1)
            }
        };

        let mut drawn = json!({ "approval_id": approval_id, "parent_id": parent_id, "k": k,
                "max_laeufe": max, "pruefplan_sha256": plan.sha256, "by": by });
        if start {
            drawn[START] = json!(true);
        }
        if let Some((id, n)) = step.zip(step_k) {
            drawn[STEP_TASK] = json!(id);
            drawn[STEP_K] = json!(n);
        }
        self.tx
            .append(NewEvent::new(Some(child_id), "approval.drawn", drawn))?;
        if k == max && !start {
            self.tx.append(NewEvent::new(
                Some(child_id),
                "approval.consumed",
                json!({ "approval_id": approval_id, "by": by }),
            ))?;
            set_approval(self.tx, approval_id, ApprovalStatus::Consumed, None)?;
        }
        let input = TransitionInput {
            reason: reason.to_owned(),
            approval_id: Some(approval_id),
            ..Default::default()
        };
        let ev = self.tx.append(NewEvent::new(
            Some(child_id),
            "task.transition",
            json!({ "from": child.state.as_str(), "to": to.as_str(), "input": input, "by": by }),
        ))?;
        set_state(self.tx, child_id, to, ev.seq)?;
        let draw = CheckDraw {
            approval_id,
            parent_id,
            k,
            max_runs: max,
            start,
            step_k,
            plan_sha256: plan.sha256,
        };
        Ok((self.get(child_id)?, draw))
    }
}

impl TaskTx<'_, '_> {
    /// AP 4.E-b: moves the test task `child_id` (a fresh child of a check task, created by the
    /// system) from `AWAITING_APPROVAL` into `READY` through the draw of its parent check task, for
    /// the test step of `recipe`. Guards: WT-1 only the system; WT-2 the parent check task has a
    /// draw and is `VALIDATING` (its chain passed); WT-3 the latest plan is the drawn one and
    /// `recipe` has a test step; WT-4 at most one test draw per check task; WT-6 the approval is
    /// still granted (the last draw may have consumed it), not cancelled, the plan not expired, the
    /// task with the plan `RUNNING` or `VALIDATING`. Records `approval.test_drawn`; uses no quota.
    pub fn draw_test_run(
        &mut self,
        child_id: &str,
        recipe: &str,
        reason: &str,
        by: &Principal,
    ) -> Result<(Task, TestDraw)> {
        let to = TaskState::Ready;
        // WT-1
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
        let check_task = child
            .parent_id
            .clone()
            .ok_or_else(|| guard(to, format!("task {child_id} has no parent")))?;
        check_fresh_check_task(self.sql(), &child, &check_task)?;
        // WT-2
        let (approval_id, main_task, k, sha) = check_task_draw(self.sql(), &check_task)?
            .ok_or_else(|| guard(to, format!("{check_task} is not a drawn check task")))?;
        let parent = self.get(&check_task)?;
        if parent.state != TaskState::Validating {
            return Err(guard(
                to,
                format!(
                    "check task {check_task} is {}, not VALIDATING (its chain did not pass)",
                    parent.state
                ),
            ));
        }
        // WT-3
        let plan = latest_plan(self.sql(), &main_task)?
            .ok_or_else(|| guard(to, format!("no check plan presented for {main_task}")))?;
        if plan.sha256 != sha {
            return Err(guard(
                to,
                format!(
                    "check plan of {main_task} changed since the draw ({} instead of {sha})",
                    plan.sha256
                ),
            ));
        }
        if !test_recipes(&plan.plan).iter().any(|r| r == recipe) {
            return Err(guard(
                to,
                format!("recipe {recipe:?} has no test step in check plan {sha}"),
            ));
        }
        // WT-3 and WT-5: the program of exactly this recipe was stored for this draw
        let program_sha256 = task_event_rows(self.sql(), &check_task)?
            .into_iter()
            .rev()
            .find(|(kind, _)| kind == PROGRAM_STORED_EVENT)
            .and_then(|(_, p)| {
                let bound = p["pruefplan_sha256"].as_str() == Some(sha.as_str())
                    && p["k"].as_u64() == Some(u64::from(k))
                    && p["rezept"].as_str() == Some(recipe);
                p["sha256"]
                    .as_str()
                    .filter(|h| bound && sha256_hex(h))
                    .map(str::to_owned)
            })
            .ok_or_else(|| {
                guard(
                    to,
                    format!(
                        "check task {check_task} has no stored program of recipe {recipe:?} \
                         for draw {k}"
                    ),
                )
            })?;
        // WT-4 (from events)
        if !test_draws_for(self.sql(), &check_task)?.is_empty() {
            return Err(guard(
                to,
                format!("check task {check_task} already has its test run"),
            ));
        }
        // WT-6
        let h = approval_history(self.sql(), approval_id)?;
        if h.task_id.as_deref() != Some(main_task.as_str()) || !h.granted || h.cancelled {
            return Err(TaskError::ApprovalState {
                id: approval_id,
                status: if h.cancelled {
                    "CANCELLED".into()
                } else {
                    "not granted according to the events".into()
                },
                expected: "GRANTED".into(),
            });
        }
        if self.now_ms() >= plan.valid_until_ms {
            return Err(guard(to, format!("check plan {sha} has expired")));
        }
        let main = self.get(&main_task)?;
        if !matches!(main.state, TaskState::Running | TaskState::Validating) {
            return Err(guard(
                to,
                format!("{main_task} is {}, not RUNNING or VALIDATING", main.state),
            ));
        }
        self.tx.append(NewEvent::new(
            Some(child_id),
            "approval.test_drawn",
            json!({ "approval_id": approval_id, "check_task": check_task,
                    "main_task": main_task, "rezept": recipe, "k": k,
                    "pruefplan_sha256": sha, "programm_sha256": program_sha256, "by": by }),
        ))?;
        let input = TransitionInput {
            reason: reason.to_owned(),
            approval_id: Some(approval_id),
            ..Default::default()
        };
        let ev = self.tx.append(NewEvent::new(
            Some(child_id),
            "task.transition",
            json!({ "from": child.state.as_str(), "to": to.as_str(), "input": input, "by": by }),
        ))?;
        set_state(self.tx, child_id, to, ev.seq)?;
        let draw = TestDraw {
            approval_id,
            check_task,
            main_task,
            recipe: recipe.to_owned(),
            k,
            plan_sha256: sha,
            program_sha256,
        };
        Ok((self.get(child_id)?, draw))
    }
}

impl TaskManager {
    /// See [`TaskTx::draw_test_run`].
    pub fn draw_test_run(
        &mut self,
        child_id: &str,
        recipe: &str,
        reason: &str,
        by: &Principal,
    ) -> Result<(Task, TestDraw)> {
        self.atomic(|t| t.draw_test_run(child_id, recipe, reason, by))
    }

    /// AP 4.E-b: the test draw behind the current `READY` state of a test task, if any.
    pub fn ready_test_draw(&self, task_id: &str) -> Result<Option<TestDraw>> {
        let Some(aid) = self.ready_approval(task_id)? else {
            return Ok(None);
        };
        let rows = task_event_rows(self.store.conn(), task_id)?;
        let Some((_, p)) = rows
            .iter()
            .rev()
            .find(|(k, p)| k == "approval.test_drawn" && p["approval_id"].as_i64() == Some(aid))
        else {
            return Ok(None);
        };
        let text = |name: &str| p[name].as_str().map(str::to_owned);
        let parsed = (|| {
            Some(TestDraw {
                approval_id: aid,
                check_task: text("check_task")?,
                main_task: text("main_task")?,
                recipe: text("rezept")?,
                k: u32::try_from(p["k"].as_u64()?).ok()?,
                plan_sha256: text("pruefplan_sha256")?,
                program_sha256: text("programm_sha256")?,
            })
        })();
        parsed.map(Some).ok_or_else(|| {
            guard(
                TaskState::RecoveryRequired,
                "malformed approval.test_drawn event",
            )
        })
    }
}

impl TaskManager {
    /// See [`TaskTx::present_check_plan`].
    pub fn present_check_plan(
        &mut self,
        task_id: &str,
        sha256: &str,
        plan: &serde_json::Value,
        by: &Principal,
    ) -> Result<Approval> {
        self.atomic(|t| t.present_check_plan(task_id, sha256, plan, by))
    }

    /// See [`TaskTx::draw_check_run`].
    pub fn draw_check_run(
        &mut self,
        child_id: &str,
        approval_id: i64,
        reason: &str,
        by: &Principal,
    ) -> Result<(Task, CheckDraw)> {
        self.atomic(|t| t.draw_check_run(child_id, approval_id, reason, by))
    }

    /// See [`TaskTx::draw_check_run_for`].
    pub fn draw_check_run_for(
        &mut self,
        child_id: &str,
        approval_id: i64,
        step: Option<&str>,
        reason: &str,
        by: &Principal,
    ) -> Result<(Task, CheckDraw)> {
        self.atomic(|t| t.draw_check_run_for(child_id, approval_id, step, reason, by))
    }

    /// See [`TaskTx::draw_program_start`].
    pub fn draw_program_start(
        &mut self,
        child_id: &str,
        approval_id: i64,
        step: Option<&str>,
        reason: &str,
        by: &Principal,
    ) -> Result<(Task, CheckDraw)> {
        self.atomic(|t| t.draw_program_start(child_id, approval_id, step, reason, by))
    }

    /// AP 4.K-d, V5: the largest `max_laeufe` a check plan of this task may name now
    /// ([`MAX_CHECK_RUNS`] per step of its latest work plan, at most [`MAX_CHECK_RUNS_TOTAL`]); also
    /// the largest `max_starts` (ADR-043).
    pub fn check_run_limit(&self, task_id: &str) -> Result<u32> {
        self.get(task_id)?;
        run_limit(self.store.conn(), task_id)
    }

    /// AP 4.K-d, V5: check runs already drawn from `approval_id` for the step task `step`.
    pub fn step_check_runs(&self, approval_id: i64, step: &str) -> Result<u32> {
        step_draws(self.store.conn(), approval_id, step, false)
    }

    /// ADR-043: program starts already drawn from `approval_id`, for the step task `step` or, without
    /// one, for all.
    pub fn program_starts(&self, approval_id: i64, step: Option<&str>) -> Result<u32> {
        match step {
            Some(s) => step_draws(self.store.conn(), approval_id, s, true),
            None => Ok(approval_history(self.store.conn(), approval_id)?.starts),
        }
    }

    /// Whether `reference` (`<check task>:<file state>`) names a passed check run of `recipe` from
    /// the check plan `sha256` of `parent`: the rule of the completion guard (F-E4), without a
    /// transition.
    pub fn check_run_passed(
        &self,
        parent: &str,
        sha256: &str,
        recipe: &str,
        reference: &str,
    ) -> Result<bool> {
        passed_check_run(self.store.conn(), parent, sha256, recipe, reference)
    }

    /// The latest check plan presented for a task, if any.
    pub fn check_plan(&self, task_id: &str) -> Result<Option<CheckPlan>> {
        latest_plan(self.store.conn(), task_id)
    }

    /// The draw behind the current `READY` state of a check task, if the task is `READY` through
    /// a draw (see [`TaskManager::ready_approval`]).
    pub fn ready_draw(&self, task_id: &str) -> Result<Option<CheckDraw>> {
        let Some(aid) = self.ready_approval(task_id)? else {
            return Ok(None);
        };
        let rows = task_event_rows(self.store.conn(), task_id)?;
        let Some((_, p)) = rows
            .iter()
            .rev()
            .find(|(k, p)| k == "approval.drawn" && p["approval_id"].as_i64() == Some(aid))
        else {
            return Ok(None);
        };
        let field = |name: &str| {
            p[name]
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(|| {
                    guard(
                        TaskState::RecoveryRequired,
                        "malformed approval.drawn event",
                    )
                })
        };
        Ok(Some(CheckDraw {
            approval_id: aid,
            parent_id: p["parent_id"].as_str().unwrap_or_default().to_owned(),
            k: field("k")?,
            max_runs: field("max_laeufe")?,
            start: is_start_draw(p),
            step_k: p.get(STEP_K).map(|_| field(STEP_K)).transpose()?,
            plan_sha256: p["pruefplan_sha256"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
        }))
    }
}
