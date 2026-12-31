//! Project shell (ADR-048, ADR-049): one approval per task for the shell, one per takeover.
//!
//! **Shell** (`shell:<sha256>`): a human approves exactly the recorded statement (task, project folder,
//! limits, broker configuration, tools). The approval is a quota: each command is a child task the system
//! creates and moves into `READY` by a draw (`approval.shell_drawn`). Rules, all read from the events:
//!
//! - Only the system presents and draws, only for a top-level task. The latest statement counts; a new one
//!   makes the approval of an older one useless.
//! - At most [`MAX_SHELL_CALLS`] draws, at most [`MAX_CHECK_PLAN_VALIDITY_MS`] after presenting, only while
//!   the task is `RUNNING`.
//! - A draw is never evidence: the completion guards know nothing about it.
//!
//! **Takeover** (`uebernahme:<sha256>`): files that can start programs outside the sandbox, and deletions,
//! reach the project only after a human said yes to exactly this list of names and contents.
//!
//! Neither approval moves its own task into `READY`, and neither is consumed.

use serde_json::{json, Value};

use proxy_store::NewEvent;

use crate::check_plan::{
    approval_history, check_plan_sha256, fresh_system_child, guard, sha256_hex, task_event_rows,
    MAX_CHECK_PLAN_VALIDITY_MS,
};
use crate::{
    set_state, Approval, ApprovalStatus, Principal, Result, Task, TaskError, TaskManager,
    TaskState, TaskTx, TransitionInput,
};

/// Subject prefix of the approval of the shell.
pub const SHELL_SUBJECT_PREFIX: &str = "shell:";
/// Subject prefix of the approval of a takeover.
pub const TAKEOVER_SUBJECT_PREFIX: &str = "uebernahme:";
/// Event with the statement a human approves: `sha256`, `angabe`, `by`.
pub const SHELL_PRESENTED: &str = "shell.vorgelegt";
/// Event with the list a human approves: `sha256`, `liste`, `by`.
pub const TAKEOVER_PRESENTED: &str = "uebernahme.vorgelegt";
/// Event of a draw, on the child task of the command.
pub const SHELL_DRAWN: &str = "approval.shell_drawn";
/// So many commands an approval allows at most.
pub const MAX_SHELL_CALLS: u32 = 200;

/// The latest statement about the shell of a task.
#[derive(Debug, Clone, PartialEq)]
pub struct ShellGrant {
    pub sha256: String,
    /// As presented: `auftrag`, `projekt`, `max_aufrufe`, `gueltig_bis_ms`, `konfig_sha256` and whatever
    /// else the human saw.
    pub statement: Value,
    pub max_calls: u32,
    pub valid_until_ms: i64,
    pub approval_id: i64,
    pub status: ApprovalStatus,
    /// Commands drawn so far.
    pub used: u32,
}

/// A draw: the child task of one command in `READY`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellDraw {
    pub approval_id: i64,
    pub parent_id: String,
    /// 1-based number of this command.
    pub k: u32,
    pub max_calls: u32,
    pub grant_sha256: String,
}

/// These approvals authorise something inside a task; they never start a task.
pub(crate) fn is_shell_subject(subject: &str) -> bool {
    subject.starts_with(SHELL_SUBJECT_PREFIX) || subject.starts_with(TAKEOVER_SUBJECT_PREFIX)
}

fn malformed(what: &str) -> TaskError {
    guard(
        TaskState::RecoveryRequired,
        format!("malformed {what} event"),
    )
}

/// Draws of `approval_id`, from the events.
fn draws(conn: &rusqlite::Connection, approval_id: i64) -> Result<u32> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM events WHERE kind = ?1 AND json_extract(payload, '$.approval_id') = ?2",
        rusqlite::params![SHELL_DRAWN, approval_id],
        |r| r.get(0),
    )?;
    u32::try_from(n).map_err(|_| malformed(SHELL_DRAWN))
}

/// The latest approval of `task_id` with `subject`.
fn latest_approval(
    conn: &rusqlite::Connection,
    task_id: &str,
    subject: &str,
) -> Result<Option<Approval>> {
    let id = task_event_rows(conn, task_id)?
        .iter()
        .rev()
        .find(|(k, p)| k == "approval.requested" && p["subject"].as_str() == Some(subject))
        .and_then(|(_, p)| p["approval_id"].as_i64());
    let Some(id) = id else { return Ok(None) };
    Ok(crate::load_approval(conn, id)?.filter(|a| a.task_id == task_id && a.subject == subject))
}

fn grant(conn: &rusqlite::Connection, task_id: &str) -> Result<Option<ShellGrant>> {
    let Some((_, p)) = task_event_rows(conn, task_id)?
        .into_iter()
        .rev()
        .find(|(k, _)| k == SHELL_PRESENTED)
    else {
        return Ok(None);
    };
    let bad = || malformed(SHELL_PRESENTED);
    let statement = p["angabe"].clone();
    let sha256 = p["sha256"].as_str().ok_or_else(bad)?.to_owned();
    if check_plan_sha256(&statement) != sha256 {
        return Err(bad());
    }
    let max_calls = statement["max_aufrufe"]
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(bad)?;
    let valid_until_ms = statement["gueltig_bis_ms"].as_i64().ok_or_else(bad)?;
    let a = latest_approval(conn, task_id, &format!("{SHELL_SUBJECT_PREFIX}{sha256}"))?
        .ok_or_else(bad)?;
    let used = draws(conn, a.id)?;
    Ok(Some(ShellGrant {
        sha256,
        statement,
        max_calls,
        valid_until_ms,
        approval_id: a.id,
        status: a.status,
        used,
    }))
}

impl TaskTx<'_, '_> {
    fn top_level(&self, task_id: &str, by: &Principal) -> Result<Task> {
        if *by != Principal::System {
            return Err(TaskError::NotAuthorized(by.label()));
        }
        let task = self.get(task_id)?;
        if task.parent_id.is_some() {
            return Err(guard(
                task.state,
                format!("task {task_id} is a child task: the shell belongs to the whole task"),
            ));
        }
        if task.state.is_final() {
            return Err(guard(task.state, "task is in a final state"));
        }
        Ok(task)
    }

    /// Presents the statement about the shell for `task_id` and requests its approval. The statement is an
    /// object that names the task (`auftrag`), the project folder (`projekt`), `max_aufrufe`,
    /// `gueltig_bis_ms` and `konfig_sha256` of the broker.
    pub fn present_shell(
        &mut self,
        task_id: &str,
        statement: &Value,
        by: &Principal,
    ) -> Result<Approval> {
        let to = self.top_level(task_id, by)?.state;
        if statement["auftrag"].as_str() != Some(task_id)
            || statement["projekt"].as_str().is_none_or(str::is_empty)
            || !statement["konfig_sha256"].as_str().is_some_and(sha256_hex)
        {
            return Err(guard(
                to,
                "the shell statement must name this task, the project and the broker configuration",
            ));
        }
        if !statement["max_aufrufe"]
            .as_u64()
            .is_some_and(|n| (1..=u64::from(MAX_SHELL_CALLS)).contains(&n))
        {
            return Err(guard(
                to,
                format!("max_aufrufe must be 1..{MAX_SHELL_CALLS}"),
            ));
        }
        let now = self.now_ms();
        if !statement["gueltig_bis_ms"].as_i64().is_some_and(|t| {
            t.checked_sub(now)
                .is_some_and(|r| r > 0 && r <= MAX_CHECK_PLAN_VALIDITY_MS)
        }) {
            return Err(guard(
                to,
                "gueltig_bis_ms must be in the future and at most 24 hours from now",
            ));
        }
        let sha256 = check_plan_sha256(statement);
        self.tx.append(NewEvent::new(
            Some(task_id),
            SHELL_PRESENTED,
            json!({ "sha256": sha256, "angabe": statement, "by": by }),
        ))?;
        self.insert_approval_request(task_id, &format!("{SHELL_SUBJECT_PREFIX}{sha256}"), by)
    }

    /// Draws one command: moves the fresh child task `child_id` from `AWAITING_APPROVAL` into `READY`.
    pub fn draw_shell(
        &mut self,
        child_id: &str,
        reason: &str,
        by: &Principal,
    ) -> Result<(Task, ShellDraw)> {
        let to = TaskState::Ready;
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
        let parent_id = child
            .parent_id
            .clone()
            .ok_or_else(|| guard(to, format!("task {child_id} has no parent")))?;
        if !child.depends_on.is_empty() || !fresh_system_child(self.sql(), child_id, &parent_id)? {
            return Err(guard(
                to,
                format!("task {child_id} is not a fresh task of the system"),
            ));
        }
        let g = grant(self.sql(), &parent_id)?
            .ok_or_else(|| guard(to, format!("the shell was never presented for {parent_id}")))?;
        // projection and events must agree
        let h = approval_history(self.sql(), g.approval_id)?;
        if g.status != ApprovalStatus::Granted
            || !h.granted
            || h.cancelled
            || h.consumed
            || h.task_id.as_deref() != Some(parent_id.as_str())
        {
            return Err(TaskError::ApprovalState {
                id: g.approval_id,
                status: g.status.as_str().into(),
                expected: "GRANTED".into(),
            });
        }
        if g.used >= g.max_calls {
            return Err(guard(
                to,
                format!("all {} commands of the shell are used", g.max_calls),
            ));
        }
        if self.now_ms() >= g.valid_until_ms {
            return Err(guard(to, "the approval of the shell has expired"));
        }
        let parent = self.get(&parent_id)?;
        if parent.state != TaskState::Running {
            return Err(guard(
                to,
                format!("parent {parent_id} is {}, not RUNNING", parent.state),
            ));
        }
        let k = g.used + 1;
        self.tx.append(NewEvent::new(
            Some(child_id),
            SHELL_DRAWN,
            json!({ "approval_id": g.approval_id, "parent_id": parent_id, "k": k,
                    "max_aufrufe": g.max_calls, "shell_sha256": g.sha256, "by": by }),
        ))?;
        let input = TransitionInput {
            reason: reason.to_owned(),
            approval_id: Some(g.approval_id),
            ..Default::default()
        };
        let ev = self.tx.append(NewEvent::new(
            Some(child_id),
            "task.transition",
            json!({ "from": child.state.as_str(), "to": to.as_str(), "input": input, "by": by }),
        ))?;
        set_state(self.tx, child_id, to, ev.seq)?;
        Ok((
            self.get(child_id)?,
            ShellDraw {
                approval_id: g.approval_id,
                parent_id,
                k,
                max_calls: g.max_calls,
                grant_sha256: g.sha256,
            },
        ))
    }

    /// Requests the approval of a takeover for exactly `list` (JSON, with names and contents), or returns
    /// the one the task already has for the same list.
    pub fn request_takeover(
        &mut self,
        task_id: &str,
        list: &Value,
        by: &Principal,
    ) -> Result<Approval> {
        let to = self.top_level(task_id, by)?.state;
        if !list.as_array().is_some_and(|l| !l.is_empty()) {
            return Err(guard(to, "a takeover needs a list of files"));
        }
        let sha256 = takeover_sha256(task_id, list);
        let subject = format!("{TAKEOVER_SUBJECT_PREFIX}{sha256}");
        if let Some(a) = latest_approval(self.sql(), task_id, &subject)? {
            return Ok(a);
        }
        self.tx.append(NewEvent::new(
            Some(task_id),
            TAKEOVER_PRESENTED,
            json!({ "sha256": sha256, "liste": list, "by": by }),
        ))?;
        self.insert_approval_request(task_id, &subject, by)
    }
}

/// SHA-256 of exactly this list for `task_id`.
pub fn takeover_sha256(task_id: &str, list: &Value) -> String {
    check_plan_sha256(&json!({ "auftrag": task_id, "liste": list }))
}

impl TaskManager {
    /// See [`TaskTx::present_shell`].
    pub fn present_shell(
        &mut self,
        task_id: &str,
        statement: &Value,
        by: &Principal,
    ) -> Result<Approval> {
        self.atomic(|t| t.present_shell(task_id, statement, by))
    }

    /// See [`TaskTx::draw_shell`].
    pub fn draw_shell(
        &mut self,
        child_id: &str,
        reason: &str,
        by: &Principal,
    ) -> Result<(Task, ShellDraw)> {
        self.atomic(|t| t.draw_shell(child_id, reason, by))
    }

    /// See [`TaskTx::request_takeover`].
    pub fn request_takeover(
        &mut self,
        task_id: &str,
        list: &Value,
        by: &Principal,
    ) -> Result<Approval> {
        self.atomic(|t| t.request_takeover(task_id, list, by))
    }

    /// The latest statement about the shell of `task_id` with the state of its approval.
    pub fn shell_grant(&self, task_id: &str) -> Result<Option<ShellGrant>> {
        grant(self.store.conn(), task_id)
    }

    /// The approval of exactly this takeover, if it was requested.
    pub fn takeover(&self, task_id: &str, list: &Value) -> Result<Option<Approval>> {
        let subject = format!(
            "{TAKEOVER_SUBJECT_PREFIX}{}",
            takeover_sha256(task_id, list)
        );
        latest_approval(self.store.conn(), task_id, &subject)
    }

    /// The latest takeover presented for `task_id`: its list and its approval.
    pub fn latest_takeover(&self, task_id: &str) -> Result<Option<(Value, Approval)>> {
        let Some((_, p)) = task_event_rows(self.store.conn(), task_id)?
            .into_iter()
            .rev()
            .find(|(k, _)| k == TAKEOVER_PRESENTED)
        else {
            return Ok(None);
        };
        let list = p["liste"].clone();
        match self.takeover(task_id, &list)? {
            Some(a) if p["sha256"].as_str() == Some(&takeover_sha256(task_id, &list)) => {
                Ok(Some((list, a)))
            }
            _ => Err(malformed(TAKEOVER_PRESENTED)),
        }
    }

    /// The draw behind the current `READY` state of the child task of a command, if there is one.
    pub fn ready_shell_draw(&self, task_id: &str) -> Result<Option<ShellDraw>> {
        let Some(approval_id) = self.ready_approval(task_id)? else {
            return Ok(None);
        };
        let rows = task_event_rows(self.store.conn(), task_id)?;
        let Some((_, p)) = rows
            .iter()
            .rev()
            .find(|(k, p)| k == SHELL_DRAWN && p["approval_id"].as_i64() == Some(approval_id))
        else {
            return Ok(None);
        };
        let number = |n: &str| p[n].as_u64().and_then(|n| u32::try_from(n).ok());
        (|| {
            Some(ShellDraw {
                approval_id,
                parent_id: p["parent_id"].as_str()?.to_owned(),
                k: number("k")?,
                max_calls: number("max_aufrufe")?,
                grant_sha256: p["shell_sha256"].as_str()?.to_owned(),
            })
        })()
        .map(Some)
        .ok_or_else(|| malformed(SHELL_DRAWN))
    }
}
