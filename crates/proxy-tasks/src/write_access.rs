//! Write access outside the project (AP 4, step 6b, ADR-038).
//!
//! In a task for a project of the user, the model may write inside the project. For another folder,
//! or for a file that can start programs, a human decides: subject `schreibzugriff:<sha256>` of
//! exactly one folder or file, the action and the task. Rules:
//!
//! - Only [`TaskTx::request_write_access`] requests such an approval, only for a top-level task, and
//!   only [`Principal::System`] calls it. The same folder or file is never asked for twice in a task:
//!   the existing request comes back, whatever was decided. A task asks for at most
//!   [`MAX_WRITE_ACCESS_REQUESTS`] of them.
//! - A granted approval authorises writing for this task only. It never moves a task into `READY` and
//!   is not consumed: it stays granted for the whole task.
//! - What was requested is read from the events, not from the projection. A request whose hash does
//!   not match its folder and its task is an error, never an access.

use serde_json::json;
use sha2::{Digest, Sha256};

use proxy_store::NewEvent;

use crate::check_plan::{guard, task_event_rows};
use crate::{
    Approval, ApprovalStatus, Principal, Result, TaskError, TaskManager, TaskState, TaskTx,
};

/// Subject prefix of an approval to write outside the project.
pub const WRITE_ACCESS_SUBJECT_PREFIX: &str = "schreibzugriff:";
/// Event with the folder or file a request is about: `sha256`, `path`, `folder`, `by`, and for the
/// human `file` and `step` ([`Occasion`]).
pub const WRITE_ACCESS_REQUESTED: &str = "schreibzugriff.angefragt";
/// So many folders and files a task asks for at most.
pub const MAX_WRITE_ACCESS_REQUESTS: usize = 5;
/// Longest path (bytes).
pub const MAX_WRITE_ACCESS_PATH: usize = 1_024;

/// A folder with everything below it, or one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteAccess {
    /// Absolute path.
    pub path: String,
    pub folder: bool,
}

/// What led to a request; shown to the human, not part of the hash.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Occasion {
    /// The file the model wanted to write (absolute path).
    pub file: String,
    /// Task of the step that wanted to write it.
    pub step: String,
}

/// A request with the current state of its approval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteAccessRequest {
    pub access: WriteAccess,
    pub occasion: Occasion,
    pub sha256: String,
    pub approval_id: i64,
    pub status: ApprovalStatus,
}

pub(crate) fn is_write_access_subject(subject: &str) -> bool {
    subject.starts_with(WRITE_ACCESS_SUBJECT_PREFIX)
}

/// SHA-256 of exactly this access of `task_id` (action `write`).
pub fn write_access_sha256(task_id: &str, access: &WriteAccess) -> String {
    let text = json!([
        "write-access",
        1,
        task_id,
        "write",
        if access.folder { "folder" } else { "file" },
        access.path,
    ])
    .to_string();
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// All requests of `task_id`, oldest first.
fn requests(conn: &rusqlite::Connection, task_id: &str) -> Result<Vec<WriteAccessRequest>> {
    let malformed = || TaskError::GuardFailed {
        to: TaskState::Running,
        reason: format!("{WRITE_ACCESS_REQUESTED} of task {task_id} is malformed"),
    };
    let rows = task_event_rows(conn, task_id)?;
    let mut all = Vec::new();
    for (kind, p) in &rows {
        if kind != WRITE_ACCESS_REQUESTED {
            continue;
        }
        let access = WriteAccess {
            path: p["path"].as_str().ok_or_else(malformed)?.to_owned(),
            folder: p["folder"].as_bool().ok_or_else(malformed)?,
        };
        let sha256 = write_access_sha256(task_id, &access);
        if p["sha256"].as_str() != Some(sha256.as_str()) {
            return Err(malformed());
        }
        let subject = format!("{WRITE_ACCESS_SUBJECT_PREFIX}{sha256}");
        let approval_id = rows
            .iter()
            .find_map(|(k, r)| {
                (k == "approval.requested" && r["subject"].as_str() == Some(subject.as_str()))
                    .then(|| r["approval_id"].as_i64())
                    .flatten()
            })
            .ok_or_else(malformed)?;
        let approval = crate::load_approval(conn, approval_id)?
            .filter(|a| a.task_id == task_id && a.subject == subject)
            .ok_or_else(malformed)?;
        let text = |field: &str| p[field].as_str().unwrap_or_default().to_owned();
        all.push(WriteAccessRequest {
            access,
            occasion: Occasion {
                file: text("file"),
                step: text("step"),
            },
            sha256,
            approval_id,
            status: approval.status,
        });
    }
    Ok(all)
}

impl TaskTx<'_, '_> {
    /// Requests write access to one folder or file for the running task `task_id`, or returns the
    /// request the task already has for it.
    pub fn request_write_access(
        &mut self,
        task_id: &str,
        access: &WriteAccess,
        occasion: &Occasion,
        by: &Principal,
    ) -> Result<Approval> {
        if *by != Principal::System {
            return Err(TaskError::NotAuthorized(by.label()));
        }
        let task = self.get(task_id)?;
        let to = task.state;
        if task.parent_id.is_some() {
            return Err(guard(
                to,
                format!("task {task_id} is a child task: access is granted to the whole task"),
            ));
        }
        if task.state.is_final() {
            return Err(guard(to, "task is in a final state"));
        }
        let plain = |p: &str| p.len() <= MAX_WRITE_ACCESS_PATH && !p.chars().any(char::is_control);
        if access.path.is_empty() || !plain(&access.path) || !plain(&occasion.file) {
            return Err(guard(
                to,
                "write access needs a plain path of at most 1024 bytes",
            ));
        }
        let sha256 = write_access_sha256(task_id, access);
        let earlier = requests(self.sql(), task_id)?;
        if let Some(r) = earlier.iter().find(|r| r.sha256 == sha256) {
            return self.approval(r.approval_id);
        }
        if earlier.len() >= MAX_WRITE_ACCESS_REQUESTS {
            return Err(guard(
                to,
                format!(
                    "task {task_id} already asked for {MAX_WRITE_ACCESS_REQUESTS} folders or files"
                ),
            ));
        }
        self.tx.append(NewEvent::new(
            Some(task_id),
            WRITE_ACCESS_REQUESTED,
            json!({ "sha256": sha256, "path": access.path, "folder": access.folder,
                    "file": occasion.file, "step": occasion.step, "by": by }),
        ))?;
        self.insert_approval_request(
            task_id,
            &format!("{WRITE_ACCESS_SUBJECT_PREFIX}{sha256}"),
            by,
        )
    }
}

impl TaskManager {
    /// See [`TaskTx::request_write_access`].
    pub fn request_write_access(
        &mut self,
        task_id: &str,
        access: &WriteAccess,
        occasion: &Occasion,
        by: &Principal,
    ) -> Result<Approval> {
        self.atomic(|t| t.request_write_access(task_id, access, occasion, by))
    }

    /// Requests for write access of `task_id`, oldest first.
    pub fn write_access(&self, task_id: &str) -> Result<Vec<WriteAccessRequest>> {
        requests(self.store.conn(), task_id)
    }
}
