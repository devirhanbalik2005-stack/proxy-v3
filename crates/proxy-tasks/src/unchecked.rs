//! Tasks without a check plan (AP 4.K-a, specification `AP4_4K_A_SPEZIFIKATION_MESSFAEHIGKEIT.md`
//! section 3, F-K3, approved 2026-12-22, ADR-028).
//!
//! Some tasks change files no check plan can build. A human may start such a task by approving
//! exactly its assignment: subject `ohne-pruefplan:<sha256 of the assignment>`. Only
//! [`TaskTx::request_unchecked_start`] requests such an approval, and only for a top-level task
//! that was never given a work plan or a check plan. Its consumption moves the task into `READY`
//! like any other approval.
//!
//! Completion guard: a task started this way never becomes `COMPLETED` or
//! `COMPLETED_WITH_WARNINGS` on any other evidence than passed check runs of a check plan that was
//! presented later (F-E4 then applies). Whether a task was started this way is read from the
//! events, not from the projection.

use crate::check_plan::{self, guard, sha256_hex, task_event_rows};
use crate::{
    work_plan, Approval, Principal, Result, Task, TaskError, TaskManager, TaskState, TaskTx,
};

/// Subject prefix of the approval that starts a task without a check plan.
pub const UNCHECKED_SUBJECT_PREFIX: &str = "ohne-pruefplan:";

/// The approval that started a task without a check plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UncheckedStart {
    pub approval_id: i64,
    /// SHA-256 of the assignment the human approved.
    pub assignment_sha256: String,
}

pub(crate) fn is_unchecked_subject(subject: &str) -> bool {
    subject.starts_with(UNCHECKED_SUBJECT_PREFIX)
}

/// The latest consumed approval with the subject `ohne-pruefplan:<sha256>` of `task_id`.
pub(crate) fn unchecked_start(
    conn: &rusqlite::Connection,
    task_id: &str,
) -> Result<Option<UncheckedStart>> {
    let rows = task_event_rows(conn, task_id)?;
    let mut start = None;
    for (kind, p) in &rows {
        if kind != "approval.consumed" {
            continue;
        }
        let Some(id) = p["approval_id"].as_i64() else {
            continue;
        };
        let subject = rows.iter().find_map(|(k, r)| {
            (k == "approval.requested" && r["approval_id"].as_i64() == Some(id))
                .then(|| r["subject"].as_str())
                .flatten()
        });
        if let Some(sha) = subject.and_then(|s| s.strip_prefix(UNCHECKED_SUBJECT_PREFIX)) {
            start = Some(UncheckedStart {
                approval_id: id,
                assignment_sha256: sha.to_owned(),
            });
        }
    }
    Ok(start)
}

/// A top-level task without any work plan or check plan.
fn without_plans(conn: &rusqlite::Connection, task: &Task, to: TaskState) -> Result<()> {
    if task.parent_id.is_some() {
        return Err(guard(
            to,
            format!(
                "task {} is a child task: only a top-level task runs without a check plan",
                task.id
            ),
        ));
    }
    if work_plan::latest_work_plan(conn, &task.id)?.is_some() {
        return Err(guard(
            to,
            format!("task {} has a work plan: it runs step by step", task.id),
        ));
    }
    if check_plan::latest_plan(conn, &task.id)?.is_some() {
        return Err(guard(
            to,
            format!(
                "task {} has a check plan: approve or reject that plan",
                task.id
            ),
        ));
    }
    Ok(())
}

/// Guard for a transition into `READY` with the approval `subject`.
pub(crate) fn ready(conn: &rusqlite::Connection, task: &Task, subject: &str) -> Result<()> {
    if is_unchecked_subject(subject) {
        without_plans(conn, task, TaskState::Ready)?;
    }
    Ok(())
}

/// Completion guard for a task that has no check plan.
pub(crate) fn completion(conn: &rusqlite::Connection, task_id: &str, to: TaskState) -> Result<()> {
    match unchecked_start(conn, task_id)? {
        None => Ok(()),
        Some(s) => Err(guard(
            to,
            format!(
                "task {task_id} was started without a check plan (approval {}): it can only end \
                 NOT_VERIFIED, FAILED or CANCELLED until an approved check plan passed",
                s.approval_id
            ),
        )),
    }
}

impl TaskTx<'_, '_> {
    /// Requests the approval to start `task_id` without a check plan. Only [`Principal::System`];
    /// the task is a top-level task in `AWAITING_APPROVAL` without work plan and check plan.
    /// `assignment_sha256` is the hash of the assignment the human approves (the caller compares it
    /// with the recorded assignment).
    pub fn request_unchecked_start(
        &mut self,
        task_id: &str,
        assignment_sha256: &str,
        by: &Principal,
    ) -> Result<Approval> {
        if *by != Principal::System {
            return Err(TaskError::NotAuthorized(by.label()));
        }
        let task = self.get(task_id)?;
        let to = TaskState::Ready;
        if task.state != TaskState::AwaitingApproval {
            return Err(guard(
                to,
                format!(
                    "a start without a check plan is approved in AWAITING_APPROVAL, task {task_id} \
                     is {}",
                    task.state
                ),
            ));
        }
        if !sha256_hex(assignment_sha256) {
            return Err(guard(to, "assignment hash must be 64 lowercase hex digits"));
        }
        without_plans(self.sql(), &task, to)?;
        self.insert_approval_request(
            task_id,
            &format!("{UNCHECKED_SUBJECT_PREFIX}{assignment_sha256}"),
            by,
        )
    }
}

impl TaskManager {
    /// The approval that started `task_id` without a check plan, if it was started that way.
    pub fn unchecked_start(&self, task_id: &str) -> Result<Option<UncheckedStart>> {
        unchecked_start(self.store.conn(), task_id)
    }
}
