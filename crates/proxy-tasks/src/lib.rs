//! Task manager of the Proxy agent harness.
//!
//! * 15 task states (master plan section 2.3) with an explicit transition table.
//! * Every change is an event in [`proxy_store`]; the `tasks`, `task_deps`
//!   and `approvals` tables are projections that can be rebuilt from events.
//! * `COMPLETED` and `COMPLETED_WITH_WARNINGS` require evidence; failed or
//!   unexecuted checks can never end in a completed state.
//! * Approvals can only be decided by a human user, never by an agent.
//! * AP 4.E-1: approval per check plan ([`check_plan`]): a granted check-plan approval is a quota
//!   of check runs that the system draws for child tasks (guards W-1 to W-7, ADR-019).
//! * AP 4.I: approval per work plan ([`work_plan`]): a granted work-plan approval starts the
//!   workflow task and its step tasks through draws (guards V, S, Z and AB, ADR-024).
//! * AP 4.K-a: a human may start a task without a check plan ([`unchecked`]); such a task never
//!   completes without an approved check plan that passed (ADR-028).
//! * AP 4, step 6b: a human may let the model write to one folder or file outside the project, for
//!   one task ([`write_access`], ADR-038).
//! * ADR-049: a human may let the model use the project shell for one task ([`shell_access`]).

pub mod check_plan;
pub mod shell_access;
mod state;
pub mod unchecked;
pub mod work_plan;
pub mod write_access;

use std::collections::BTreeMap;

use proxy_store::{NewEvent, Store, StoreError, StoreTx};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::json;

pub use check_plan::{
    check_plan_sha256, is_start_draw, CheckDraw, CheckPlan, TestDraw, CHECK_PLAN_EVIDENCE,
    CHECK_PLAN_SUBJECT_PREFIX, FILE_STATE_EVIDENCE, MAX_CHECK_PLAN_VALIDITY_MS, MAX_CHECK_RUNS,
    MAX_CHECK_RUNS_TOTAL, MAX_PROGRAM_STARTS, PROGRAM_STORED_EVENT, RECIPE_EVIDENCE, TEST_EVIDENCE,
};
pub use shell_access::{
    takeover_sha256, ShellDraw, ShellGrant, MAX_SHELL_CALLS, SHELL_DRAWN, SHELL_PRESENTED,
    SHELL_SUBJECT_PREFIX, TAKEOVER_PRESENTED, TAKEOVER_SUBJECT_PREFIX,
};
pub use state::{TaskState, ALL_STATES};
pub use unchecked::{UncheckedStart, UNCHECKED_SUBJECT_PREFIX};
pub use work_plan::{
    PlanDraw, WorkPlan, PLAN_DRAWN, STEP_EVIDENCE, WORK_PLAN_EVIDENCE, WORK_PLAN_PRESENTED,
    WORK_PLAN_SUBJECT_PREFIX,
};
pub use write_access::{
    write_access_sha256, Occasion, WriteAccess, WriteAccessRequest, MAX_WRITE_ACCESS_PATH,
    MAX_WRITE_ACCESS_REQUESTS, WRITE_ACCESS_REQUESTED, WRITE_ACCESS_SUBJECT_PREFIX,
};

/// Projection schema of this component (see [`Store::migrate_component`]).
pub const MIGRATIONS: &[&str] = &["
    CREATE TABLE tasks (
        id         TEXT PRIMARY KEY,
        parent_id  TEXT,
        title      TEXT NOT NULL,
        state      TEXT NOT NULL,
        last_seq   INTEGER NOT NULL
    );
    CREATE TABLE task_deps (
        task_id    TEXT NOT NULL,
        depends_on TEXT NOT NULL,
        PRIMARY KEY (task_id, depends_on)
    );
    CREATE TABLE approvals (
        id         INTEGER PRIMARY KEY,
        task_id    TEXT NOT NULL,
        subject    TEXT NOT NULL,
        status     TEXT NOT NULL,
        decided_by TEXT
    );
"];

const COMPONENT: &str = "proxy-tasks";

/// Errors of the task manager.
#[derive(Debug, thiserror::Error)]
pub enum TaskError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("sqlite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("task {0} not found")]
    NotFound(String),
    #[error("task {0} already exists")]
    Exists(String),
    #[error("invalid task id {0:?}")]
    InvalidId(String),
    #[error("transition {from} -> {to} is not allowed")]
    TransitionNotAllowed { from: TaskState, to: TaskState },
    #[error("transition to {to} rejected: {reason}")]
    GuardFailed { to: TaskState, reason: String },
    #[error("approval {0} not found")]
    ApprovalNotFound(i64),
    #[error("approval {id} is {status}, expected {expected}")]
    ApprovalState {
        id: i64,
        status: String,
        expected: String,
    },
    #[error("only a human user may decide approvals, not {0}")]
    NotAuthorized(String),
}

pub type Result<T> = std::result::Result<T, TaskError>;

/// Who performs an operation. Only [`Principal::User`] may decide approvals.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "name", rename_all = "snake_case")]
pub enum Principal {
    /// A human user (name as configured).
    User(String),
    /// The harness itself (deterministic code).
    System,
    /// An agent / LLM role, for example `coder`.
    Agent(String),
}

impl Principal {
    fn label(&self) -> String {
        match self {
            Principal::User(n) => format!("user:{n}"),
            Principal::System => "system".into(),
            Principal::Agent(n) => format!("agent:{n}"),
        }
    }
}

/// Result status of one check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CheckStatus {
    Passed,
    Failed,
    NotExecuted,
    NotSupported,
}

/// One piece of evidence (build, test, analysis, ...).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evidence {
    /// For example `build`, `unit-tests`, `sanitizer`.
    pub check: String,
    pub status: CheckStatus,
    /// Reference to the proof (log path, report hash, ...).
    pub reference: String,
}

/// Additional data for a transition.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransitionInput {
    pub reason: String,
    pub evidence: Vec<Evidence>,
    pub warnings: Vec<String>,
    /// Required for every transition into `READY`: a granted approval of this task.
    pub approval_id: Option<i64>,
}

/// A task as stored in the projection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub id: String,
    pub parent_id: Option<String>,
    pub title: String,
    pub state: TaskState,
    pub depends_on: Vec<String>,
}

/// Status of an approval.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalStatus {
    Pending,
    Granted,
    Denied,
    Consumed,
    Cancelled,
}

impl ApprovalStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            ApprovalStatus::Pending => "PENDING",
            ApprovalStatus::Granted => "GRANTED",
            ApprovalStatus::Denied => "DENIED",
            ApprovalStatus::Consumed => "CONSUMED",
            ApprovalStatus::Cancelled => "CANCELLED",
        }
    }
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "PENDING" => ApprovalStatus::Pending,
            "GRANTED" => ApprovalStatus::Granted,
            "DENIED" => ApprovalStatus::Denied,
            "CONSUMED" => ApprovalStatus::Consumed,
            "CANCELLED" => ApprovalStatus::Cancelled,
            _ => return None,
        })
    }
}

/// An approval request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approval {
    pub id: i64,
    pub task_id: String,
    pub subject: String,
    pub status: ApprovalStatus,
    pub decided_by: Option<String>,
}

/// The task manager. All writes go through the event store.
pub struct TaskManager {
    store: Store,
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.')
}

impl TaskManager {
    /// Wraps a store and creates the projection tables if needed.
    pub fn new(mut store: Store) -> Result<Self> {
        store.migrate_component(COMPONENT, MIGRATIONS)?;
        Ok(Self { store })
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn into_store(self) -> Store {
        self.store
    }

    /// Creates a task in state `CREATED`.
    pub fn create(
        &mut self,
        id: &str,
        title: &str,
        parent_id: Option<&str>,
        depends_on: &[&str],
        by: &Principal,
    ) -> Result<Task> {
        for i in std::iter::once(id)
            .chain(parent_id)
            .chain(depends_on.iter().copied())
        {
            if !valid_id(i) {
                return Err(TaskError::InvalidId(i.to_owned()));
            }
        }
        if depends_on.contains(&id) || parent_id == Some(id) {
            return Err(TaskError::InvalidId(format!(
                "{id} cannot depend on itself"
            )));
        }
        let mut deps: Vec<String> = depends_on.iter().map(|s| (*s).to_owned()).collect();
        deps.sort();
        deps.dedup();
        self.store
            .transaction(|tx| {
                if load_task(tx.sql(), id)?.is_some() {
                    return Err(StoreError::InvalidEvent(format!(
                        "task {id} already exists"
                    )));
                }
                for p in parent_id
                    .iter()
                    .map(|s| (*s).to_owned())
                    .chain(deps.iter().cloned())
                {
                    if load_task(tx.sql(), &p)?.is_none() {
                        return Err(StoreError::InvalidEvent(format!("task {p} not found")));
                    }
                }
                let ev = tx.append(NewEvent::new(
                    Some(id),
                    "task.created",
                    json!({ "title": title, "parent_id": parent_id, "depends_on": deps, "by": by }),
                ))?;
                apply_created(tx, id, title, parent_id, &deps, ev.seq)?;
                Ok(())
            })
            .map_err(map_create_err)?;
        self.get(id)
    }

    /// Reads a task.
    pub fn get(&self, id: &str) -> Result<Task> {
        load_task(self.store.conn(), id)?.ok_or_else(|| TaskError::NotFound(id.to_owned()))
    }

    /// All tasks, ordered by id.
    pub fn list(&self) -> Result<Vec<Task>> {
        let mut stmt = self
            .store
            .conn()
            .prepare("SELECT id FROM tasks ORDER BY id")?;
        let ids: Vec<String> = stmt
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        ids.iter().map(|i| self.get(i)).collect()
    }

    /// Changes the state of a task after checking the transition table and guards.
    pub fn transition(
        &mut self,
        id: &str,
        to: TaskState,
        input: TransitionInput,
        by: &Principal,
    ) -> Result<Task> {
        self.atomic(|t| t.transition(id, to, input, by))
    }

    /// Requests an approval for a task in a non-final state.
    pub fn request_approval(
        &mut self,
        task_id: &str,
        subject: &str,
        by: &Principal,
    ) -> Result<Approval> {
        self.atomic(|t| t.request_approval(task_id, subject, by))
    }

    /// Runs `f` in one event-store transaction: every event, approval consumption and state
    /// change made through the [`TaskTx`] is committed together or not at all (AP 3, S3-1:
    /// the sandbox harness anchors broker journal positions together with its own events).
    pub fn atomic<T>(&mut self, f: impl FnOnce(&mut TaskTx<'_, '_>) -> Result<T>) -> Result<T> {
        self.store.transaction_with(|tx| f(&mut TaskTx { tx }))
    }

    /// Grants or denies a pending approval. Only human users may decide.
    pub fn decide(&mut self, approval_id: i64, granted: bool, by: &Principal) -> Result<Approval> {
        self.atomic(|t| t.decide(approval_id, granted, by))
    }

    /// Cancels a pending or granted approval.
    pub fn cancel_approval(&mut self, approval_id: i64, by: &Principal) -> Result<Approval> {
        let a = self.approval(approval_id)?;
        if !matches!(a.status, ApprovalStatus::Pending | ApprovalStatus::Granted) {
            return Err(TaskError::ApprovalState {
                id: approval_id,
                status: a.status.as_str().into(),
                expected: "PENDING or GRANTED".into(),
            });
        }
        self.store.transaction(|tx| {
            tx.append(NewEvent::new(
                Some(&a.task_id),
                "approval.cancelled",
                json!({ "approval_id": approval_id, "by": by }),
            ))?;
            set_approval(tx, approval_id, ApprovalStatus::Cancelled, None)?;
            Ok(())
        })?;
        self.approval(approval_id)
    }

    /// Reads an approval.
    pub fn approval(&self, id: i64) -> Result<Approval> {
        load_approval(self.store.conn(), id)?.ok_or(TaskError::ApprovalNotFound(id))
    }

    /// Appends a sandbox event (`sandbox.*`) to a task that is not final. Only
    /// [`Principal::System`] may record sandbox events (AP 3: agents cannot forge run history).
    pub fn record(
        &mut self,
        task_id: &str,
        kind: &str,
        payload: serde_json::Value,
        by: &Principal,
    ) -> Result<proxy_store::Event> {
        self.atomic(|t| t.record(task_id, kind, payload, by))
    }

    /// Appends a `policy.decision` event (decision of `proxy-policy`, for example from the
    /// Goose bridge, AP 4.C). Only [`Principal::System`] records decisions; `task_id`, if
    /// given, must exist. The projection does not change.
    pub fn record_policy(
        &mut self,
        task_id: Option<&str>,
        payload: serde_json::Value,
        by: &Principal,
    ) -> Result<proxy_store::Event> {
        self.atomic(|t| t.record_policy(task_id, payload, by))
    }

    /// Appends an event of the Goose bridge (`goose.*`, AP 4.C G-3) to an existing task, for
    /// example the link between a Goose session and the task. Only [`Principal::System`]; the
    /// task projection does not change (the bridge keeps its own table, see [`Self::atomic`]).
    pub fn record_goose(
        &mut self,
        task_id: &str,
        kind: &str,
        payload: serde_json::Value,
        by: &Principal,
    ) -> Result<proxy_store::Event> {
        self.atomic(|t| t.record_goose(task_id, kind, payload, by))
    }

    /// Runs the projection migrations of another component (for example `proxy-sandbox`).
    pub fn migrate_component(&mut self, component: &str, migrations: &[&str]) -> Result<i64> {
        Ok(self.store.migrate_component(component, migrations)?)
    }

    /// The approval consumed by the latest transition into `READY`, if the task is `READY` now.
    ///
    /// A sandbox run may only start with exactly this approval: an older approval of the same task
    /// does not authorise a new run.
    pub fn ready_approval(&self, task_id: &str) -> Result<Option<i64>> {
        let task = self.get(task_id)?;
        if task.state != TaskState::Ready {
            return Ok(None);
        }
        let mut pending: Option<i64> = None;
        let mut current: Option<i64> = None;
        for e in self.store.task_events(task_id)? {
            match e.kind.as_str() {
                // AP 4.E-1: a draw from the check-plan approval of the parent
                "approval.consumed"
                | "approval.drawn"
                | "approval.test_drawn"
                | "approval.shell_drawn" => {
                    pending = e.payload_value()?["approval_id"].as_i64();
                }
                "task.transition" => {
                    let p = e.payload_value()?;
                    current = if p["to"].as_str() == Some(TaskState::Ready.as_str()) {
                        pending
                    } else {
                        None
                    };
                    pending = None;
                }
                _ => {}
            }
        }
        Ok(current)
    }

    /// Rebuilds the projection from events in memory and compares it with the
    /// stored projection. Returns `true` if both are identical.
    pub fn projection_matches_events(&self) -> Result<bool> {
        let rebuilt = rebuild(&self.store)?;
        let current = snapshot(self.store.conn())?;
        Ok(rebuilt == current)
    }
}

/// Operations inside one event-store transaction (see [`TaskManager::atomic`]).
pub struct TaskTx<'a, 'b> {
    tx: &'a mut StoreTx<'b>,
}

fn sandbox_kind(kind: &str) -> bool {
    component_kind("sandbox.", kind)
}

/// `<prefix><name>` with a non-empty name of lowercase letters, `_` and `.`, at most 64 bytes.
fn component_kind(prefix: &str, kind: &str) -> bool {
    kind.len() > prefix.len()
        && kind.len() <= 64
        && kind.starts_with(prefix)
        && kind
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b == b'_' || b == b'.')
}

impl TaskTx<'_, '_> {
    /// Reads a task inside the transaction.
    pub fn get(&self, id: &str) -> Result<Task> {
        load_task(self.tx.sql(), id)?.ok_or_else(|| TaskError::NotFound(id.to_owned()))
    }

    /// Reads a task if it exists.
    pub fn find(&self, id: &str) -> Result<Option<Task>> {
        Ok(load_task(self.tx.sql(), id)?)
    }

    /// Reads an approval inside the transaction.
    pub fn approval(&self, id: i64) -> Result<Approval> {
        load_approval(self.tx.sql(), id)?.ok_or(TaskError::ApprovalNotFound(id))
    }

    /// Current time of the store clock.
    pub fn now_ms(&self) -> i64 {
        self.tx.now_ms()
    }

    /// Read access for projections of other components (events, own tables).
    pub fn sql(&self) -> &rusqlite::Transaction<'_> {
        self.tx.sql()
    }

    /// Creates a task in state `CREATED` (no parent, no dependencies).
    pub fn create(&mut self, id: &str, title: &str, by: &Principal) -> Result<Task> {
        if !valid_id(id) {
            return Err(TaskError::InvalidId(id.to_owned()));
        }
        if self.find(id)?.is_some() {
            return Err(TaskError::Exists(id.to_owned()));
        }
        let ev = self.tx.append(NewEvent::new(
            Some(id),
            "task.created",
            json!({ "title": title, "parent_id": null, "depends_on": [], "by": by }),
        ))?;
        apply_created(self.tx, id, title, None, &[], ev.seq)?;
        self.get(id)
    }

    /// Creates a task in state `CREATED` below `parent_id`, without dependencies.
    pub fn create_child(
        &mut self,
        id: &str,
        title: &str,
        parent_id: &str,
        by: &Principal,
    ) -> Result<Task> {
        if !valid_id(id) || id == parent_id {
            return Err(TaskError::InvalidId(id.to_owned()));
        }
        self.get(parent_id)?;
        if self.find(id)?.is_some() {
            return Err(TaskError::Exists(id.to_owned()));
        }
        let ev = self.tx.append(NewEvent::new(
            Some(id),
            "task.created",
            json!({ "title": title, "parent_id": parent_id, "depends_on": [], "by": by }),
        ))?;
        apply_created(self.tx, id, title, Some(parent_id), &[], ev.seq)?;
        self.get(id)
    }

    /// See [`TaskManager::transition`].
    pub fn transition(
        &mut self,
        id: &str,
        to: TaskState,
        input: TransitionInput,
        by: &Principal,
    ) -> Result<Task> {
        let task = self.get(id)?;
        let from = task.state;
        if !from.can_transition_to(to) {
            return Err(TaskError::TransitionNotAllowed { from, to });
        }
        check_evidence(to, &input)?;
        let mut consume_work_plan = None;
        if matches!(to, TaskState::Completed | TaskState::CompletedWithWarnings) {
            check_plan::check_plan_completion(self.tx.sql(), id, to, &input)?;
            // AP 4.I (AB-1, AB-2)
            consume_work_plan = work_plan::completion(self.tx.sql(), &task, to, &input)?;
        }
        if to == TaskState::Running {
            for dep in &task.depends_on {
                let d = self.get(dep)?;
                if !d.state.is_successful() {
                    return Err(TaskError::GuardFailed {
                        to,
                        reason: format!("dependency {dep} is {}", d.state),
                    });
                }
            }
        }
        // Every way into READY (also from BLOCKED, NEEDS_REVIEW and
        // RECOVERY_REQUIRED) needs a fresh granted approval, so a detour cannot
        // bypass the approval step.
        if to == TaskState::Ready {
            let aid = input.approval_id.ok_or_else(|| TaskError::GuardFailed {
                to,
                reason: "a granted approval is required".into(),
            })?;
            let a = self.approval(aid)?;
            if a.task_id != id {
                return Err(TaskError::GuardFailed {
                    to,
                    reason: format!("approval {aid} belongs to task {}", a.task_id),
                });
            }
            // AP 4.E-1 (A-9): a check-plan approval is drawn by check tasks only
            if check_plan::is_check_plan_subject(&a.subject) {
                return Err(TaskError::GuardFailed {
                    to,
                    reason: format!(
                        "approval {aid} is a check-plan approval: only check tasks draw from it"
                    ),
                });
            }
            // AP 4.I (Z-10, specification 5.2): work-plan approvals are only drawn; tasks with a
            // work plan and step tasks reach READY only through draws
            work_plan::ordinary_ready(self.tx.sql(), &task, &a.subject)?;
            // AP 4.K-a (F-K3)
            unchecked::ready(self.tx.sql(), &task, &a.subject)?;
            // AP 4, step 6b: it lets a task write somewhere, it starts none
            if write_access::is_write_access_subject(&a.subject) {
                return Err(TaskError::GuardFailed {
                    to,
                    reason: format!("approval {aid} only grants write access"),
                });
            }
            // ADR-049: the shell is only drawn, a takeover starts nothing
            if shell_access::is_shell_subject(&a.subject) {
                return Err(TaskError::GuardFailed {
                    to,
                    reason: format!("approval {aid} belongs to the project shell"),
                });
            }
            if a.status != ApprovalStatus::Granted {
                return Err(TaskError::ApprovalState {
                    id: aid,
                    status: a.status.as_str().into(),
                    expected: "GRANTED".into(),
                });
            }
            self.tx.append(NewEvent::new(
                Some(id),
                "approval.consumed",
                json!({ "approval_id": aid, "by": by }),
            ))?;
            set_approval(self.tx, aid, ApprovalStatus::Consumed, None)?;
        }
        // AP 4.I (AB-2): completing the workflow consumes its work-plan approval
        if let Some(aid) = consume_work_plan {
            self.tx.append(NewEvent::new(
                Some(id),
                "approval.consumed",
                json!({ "approval_id": aid, "by": by }),
            ))?;
            set_approval(self.tx, aid, ApprovalStatus::Consumed, None)?;
        }
        let ev = self.tx.append(NewEvent::new(
            Some(id),
            "task.transition",
            json!({ "from": from.as_str(), "to": to.as_str(), "input": input, "by": by }),
        ))?;
        set_state(self.tx, id, to, ev.seq)?;
        self.get(id)
    }

    /// See [`TaskManager::request_approval`].
    pub fn request_approval(
        &mut self,
        task_id: &str,
        subject: &str,
        by: &Principal,
    ) -> Result<Approval> {
        if check_plan::is_check_plan_subject(subject) {
            return Err(TaskError::GuardFailed {
                to: self.get(task_id)?.state,
                reason: "check-plan approvals are requested with present_check_plan".into(),
            });
        }
        if work_plan::is_work_plan_subject(subject) {
            return Err(TaskError::GuardFailed {
                to: self.get(task_id)?.state,
                reason: "work-plan approvals are requested with present_work_plan".into(),
            });
        }
        if unchecked::is_unchecked_subject(subject) {
            return Err(TaskError::GuardFailed {
                to: self.get(task_id)?.state,
                reason: "a start without a check plan is requested with request_unchecked_start"
                    .into(),
            });
        }
        if write_access::is_write_access_subject(subject) {
            return Err(TaskError::GuardFailed {
                to: self.get(task_id)?.state,
                reason: "write access is requested with request_write_access".into(),
            });
        }
        if shell_access::is_shell_subject(subject) {
            return Err(TaskError::GuardFailed {
                to: self.get(task_id)?.state,
                reason: "the shell is requested with present_shell or request_takeover".into(),
            });
        }
        self.insert_approval_request(task_id, subject, by)
    }

    fn insert_approval_request(
        &mut self,
        task_id: &str,
        subject: &str,
        by: &Principal,
    ) -> Result<Approval> {
        let task = self.get(task_id)?;
        if task.state.is_final() {
            return Err(TaskError::GuardFailed {
                to: task.state,
                reason: "task is in a final state".into(),
            });
        }
        let next: i64 =
            self.tx
                .sql()
                .query_row("SELECT COALESCE(MAX(id), 0) + 1 FROM approvals", [], |r| {
                    r.get(0)
                })?;
        self.tx.append(NewEvent::new(
            Some(task_id),
            "approval.requested",
            json!({ "approval_id": next, "subject": subject, "by": by }),
        ))?;
        insert_approval(self.tx, next, task_id, subject)?;
        self.approval(next)
    }

    /// See [`TaskManager::decide`].
    pub fn decide(&mut self, approval_id: i64, granted: bool, by: &Principal) -> Result<Approval> {
        if !matches!(by, Principal::User(_)) {
            return Err(TaskError::NotAuthorized(by.label()));
        }
        let a = self.approval(approval_id)?;
        if a.status != ApprovalStatus::Pending {
            return Err(TaskError::ApprovalState {
                id: approval_id,
                status: a.status.as_str().into(),
                expected: "PENDING".into(),
            });
        }
        let status = if granted {
            ApprovalStatus::Granted
        } else {
            ApprovalStatus::Denied
        };
        self.tx.append(NewEvent::new(
            Some(&a.task_id),
            "approval.decided",
            json!({ "approval_id": approval_id, "granted": granted, "by": by }),
        ))?;
        set_approval(self.tx, approval_id, status, Some(&by.label()))?;
        self.approval(approval_id)
    }

    /// Consumes a granted approval of `task_id` without a state change (approvals that
    /// authorise an action instead of a transition, for example a broker recovery). Only
    /// [`Principal::System`] consumes; a second use fails because the approval is no longer
    /// `GRANTED`.
    pub fn consume_approval(
        &mut self,
        approval_id: i64,
        task_id: &str,
        by: &Principal,
    ) -> Result<Approval> {
        if *by != Principal::System {
            return Err(TaskError::NotAuthorized(by.label()));
        }
        let a = self.approval(approval_id)?;
        if a.task_id != task_id {
            return Err(TaskError::GuardFailed {
                to: TaskState::Ready,
                reason: format!("approval {approval_id} belongs to task {}", a.task_id),
            });
        }
        if check_plan::is_check_plan_subject(&a.subject) {
            return Err(TaskError::GuardFailed {
                to: TaskState::Ready,
                reason: format!("approval {approval_id} is a check-plan approval"),
            });
        }
        // AP 4.I (Z-10)
        if work_plan::is_work_plan_subject(&a.subject) {
            return Err(TaskError::GuardFailed {
                to: TaskState::Ready,
                reason: format!("approval {approval_id} is a work-plan approval"),
            });
        }
        // AP 4.K-a (F-K3): it only moves its own task into READY
        if unchecked::is_unchecked_subject(&a.subject) {
            return Err(TaskError::GuardFailed {
                to: TaskState::Ready,
                reason: format!("approval {approval_id} starts a task without a check plan"),
            });
        }
        // AP 4, step 6b: it stays granted for the whole task
        if write_access::is_write_access_subject(&a.subject) {
            return Err(TaskError::GuardFailed {
                to: TaskState::Ready,
                reason: format!("approval {approval_id} grants write access"),
            });
        }
        // ADR-049
        if shell_access::is_shell_subject(&a.subject) {
            return Err(TaskError::GuardFailed {
                to: TaskState::Ready,
                reason: format!("approval {approval_id} belongs to the project shell"),
            });
        }
        if a.status != ApprovalStatus::Granted {
            return Err(TaskError::ApprovalState {
                id: approval_id,
                status: a.status.as_str().into(),
                expected: "GRANTED".into(),
            });
        }
        self.tx.append(NewEvent::new(
            Some(task_id),
            "approval.consumed",
            json!({ "approval_id": approval_id, "by": by }),
        ))?;
        set_approval(self.tx, approval_id, ApprovalStatus::Consumed, None)?;
        self.approval(approval_id)
    }

    /// See [`TaskManager::record`].
    pub fn record(
        &mut self,
        task_id: &str,
        kind: &str,
        payload: serde_json::Value,
        by: &Principal,
    ) -> Result<proxy_store::Event> {
        let mut map = sandbox_payload(kind, payload, by)?;
        let task = self.get(task_id)?;
        if task.state.is_final() {
            return Err(TaskError::GuardFailed {
                to: task.state,
                reason: "task is in a final state".into(),
            });
        }
        map.insert("by".into(), json!(by));
        Ok(self.tx.append(NewEvent::new(
            Some(task_id),
            kind,
            serde_json::Value::Object(map),
        ))?)
    }

    /// See [`TaskManager::record_goose`].
    pub fn record_goose(
        &mut self,
        task_id: &str,
        kind: &str,
        payload: serde_json::Value,
        by: &Principal,
    ) -> Result<proxy_store::Event> {
        if *by != Principal::System {
            return Err(TaskError::NotAuthorized(by.label()));
        }
        if !component_kind("goose.", kind) {
            return Err(TaskError::GuardFailed {
                to: TaskState::RecoveryRequired,
                reason: format!("event kind {kind:?} is not a goose event"),
            });
        }
        let serde_json::Value::Object(mut map) = payload else {
            return Err(TaskError::GuardFailed {
                to: TaskState::RecoveryRequired,
                reason: "goose event payload must be an object".into(),
            });
        };
        self.get(task_id)?;
        map.insert("by".into(), json!(by));
        Ok(self.tx.append(NewEvent::new(
            Some(task_id),
            kind,
            serde_json::Value::Object(map),
        ))?)
    }

    /// See [`TaskManager::record_policy`].
    pub fn record_policy(
        &mut self,
        task_id: Option<&str>,
        payload: serde_json::Value,
        by: &Principal,
    ) -> Result<proxy_store::Event> {
        if *by != Principal::System {
            return Err(TaskError::NotAuthorized(by.label()));
        }
        let serde_json::Value::Object(mut map) = payload else {
            return Err(TaskError::GuardFailed {
                to: TaskState::RecoveryRequired,
                reason: "policy decision payload must be an object".into(),
            });
        };
        if let Some(id) = task_id {
            self.get(id)?;
        }
        map.insert("by".into(), json!(by));
        Ok(self.tx.append(NewEvent::new(
            task_id,
            "policy.decision",
            serde_json::Value::Object(map),
        ))?)
    }

    /// Appends a sandbox event that belongs to no task (broker journal anchor, genesis,
    /// integrity). Only [`Principal::System`].
    pub fn record_system(
        &mut self,
        kind: &str,
        payload: serde_json::Value,
        by: &Principal,
    ) -> Result<proxy_store::Event> {
        let mut map = sandbox_payload(kind, payload, by)?;
        map.insert("by".into(), json!(by));
        Ok(self
            .tx
            .append(NewEvent::new(None, kind, serde_json::Value::Object(map)))?)
    }
}

fn sandbox_payload(
    kind: &str,
    payload: serde_json::Value,
    by: &Principal,
) -> Result<serde_json::Map<String, serde_json::Value>> {
    if *by != Principal::System {
        return Err(TaskError::NotAuthorized(by.label()));
    }
    if !sandbox_kind(kind) {
        return Err(TaskError::GuardFailed {
            to: TaskState::RecoveryRequired,
            reason: format!("event kind {kind:?} is not a sandbox event"),
        });
    }
    let serde_json::Value::Object(map) = payload else {
        return Err(TaskError::GuardFailed {
            to: TaskState::RecoveryRequired,
            reason: "sandbox event payload must be an object".into(),
        });
    };
    Ok(map)
}

fn load_approval(conn: &rusqlite::Connection, id: i64) -> rusqlite::Result<Option<Approval>> {
    Ok(conn
        .query_row(
            "SELECT id, task_id, subject, status, decided_by FROM approvals WHERE id = ?1",
            [id],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, Option<String>>(4)?,
                ))
            },
        )
        .optional()?
        .map(|(id, task_id, subject, status, decided_by)| Approval {
            id,
            task_id,
            subject,
            status: ApprovalStatus::parse(&status).unwrap_or(ApprovalStatus::Cancelled),
            decided_by,
        }))
}

fn map_create_err(e: StoreError) -> TaskError {
    match e {
        StoreError::InvalidEvent(m) if m.ends_with("already exists") => {
            TaskError::Exists(m.split_whitespace().nth(1).unwrap_or_default().to_owned())
        }
        StoreError::InvalidEvent(m) if m.ends_with("not found") => {
            TaskError::NotFound(m.split_whitespace().nth(1).unwrap_or_default().to_owned())
        }
        other => TaskError::Store(other),
    }
}

/// Evidence rules for final states (master plan section 2.2).
fn check_evidence(to: TaskState, input: &TransitionInput) -> Result<()> {
    if !matches!(to, TaskState::Completed | TaskState::CompletedWithWarnings) {
        return Ok(());
    }
    let fail = |reason: &str| {
        Err(TaskError::GuardFailed {
            to,
            reason: reason.into(),
        })
    };
    if input.evidence.is_empty() {
        return fail("evidence is required");
    }
    if input
        .evidence
        .iter()
        .any(|e| e.check.trim().is_empty() || e.reference.trim().is_empty())
    {
        return fail("every evidence item needs a check name and a reference");
    }
    if input
        .evidence
        .iter()
        .any(|e| e.status == CheckStatus::Failed)
    {
        return fail("a failed check cannot be completed (use FAILED or NEEDS_REVIEW)");
    }
    if input.evidence.iter().any(|e| {
        matches!(
            e.status,
            CheckStatus::NotExecuted | CheckStatus::NotSupported
        )
    }) {
        return fail("unexecuted or unsupported checks require NOT_VERIFIED");
    }
    if to == TaskState::CompletedWithWarnings && input.warnings.iter().all(|w| w.trim().is_empty())
    {
        return fail("COMPLETED_WITH_WARNINGS requires at least one warning");
    }
    if to == TaskState::Completed && !input.warnings.is_empty() {
        return fail("warnings present: use COMPLETED_WITH_WARNINGS");
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Projection writes (shared by live operations and rebuild)

fn apply_created(
    tx: &StoreTx<'_>,
    id: &str,
    title: &str,
    parent: Option<&str>,
    deps: &[String],
    seq: i64,
) -> std::result::Result<(), StoreError> {
    tx.sql().execute(
        "INSERT INTO tasks(id, parent_id, title, state, last_seq) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![id, parent, title, TaskState::Created.as_str(), seq],
    )?;
    for d in deps {
        tx.sql().execute(
            "INSERT INTO task_deps(task_id, depends_on) VALUES (?1, ?2)",
            params![id, d],
        )?;
    }
    Ok(())
}

fn set_state(
    tx: &StoreTx<'_>,
    id: &str,
    to: TaskState,
    seq: i64,
) -> std::result::Result<(), StoreError> {
    tx.sql().execute(
        "UPDATE tasks SET state = ?2, last_seq = ?3 WHERE id = ?1",
        params![id, to.as_str(), seq],
    )?;
    Ok(())
}

fn insert_approval(
    tx: &StoreTx<'_>,
    id: i64,
    task: &str,
    subject: &str,
) -> std::result::Result<(), StoreError> {
    tx.sql().execute(
        "INSERT INTO approvals(id, task_id, subject, status) VALUES (?1, ?2, ?3, 'PENDING')",
        params![id, task, subject],
    )?;
    Ok(())
}

fn set_approval(
    tx: &StoreTx<'_>,
    id: i64,
    status: ApprovalStatus,
    decided_by: Option<&str>,
) -> std::result::Result<(), StoreError> {
    match decided_by {
        Some(d) => tx.sql().execute(
            "UPDATE approvals SET status = ?2, decided_by = ?3 WHERE id = ?1",
            params![id, status.as_str(), d],
        )?,
        None => tx.sql().execute(
            "UPDATE approvals SET status = ?2 WHERE id = ?1",
            params![id, status.as_str()],
        )?,
    };
    Ok(())
}

fn load_task(conn: &rusqlite::Connection, id: &str) -> rusqlite::Result<Option<Task>> {
    let row = conn
        .query_row(
            "SELECT id, parent_id, title, state FROM tasks WHERE id = ?1",
            [id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            },
        )
        .optional()?;
    let Some((id, parent_id, title, state)) = row else {
        return Ok(None);
    };
    let mut stmt =
        conn.prepare("SELECT depends_on FROM task_deps WHERE task_id = ?1 ORDER BY depends_on")?;
    let depends_on = stmt
        .query_map([&id], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    Ok(Some(Task {
        id,
        parent_id,
        title,
        state: TaskState::parse(&state).unwrap_or(TaskState::RecoveryRequired),
        depends_on,
    }))
}

// ---------------------------------------------------------------------------
// Rebuild from events

/// (tasks: id -> (parent, title, state, last_seq, deps), approvals: id -> (task, subject, status, decided_by))
/// Projection row of a task: parent, title, state, last event, dependencies.
type TaskRow = (Option<String>, String, String, i64, Vec<String>);
/// Projection row of an approval: task, subject, status, decided by.
type ApprovalRow = (String, String, String, Option<String>);
type Snapshot = (BTreeMap<String, TaskRow>, BTreeMap<i64, ApprovalRow>);

fn snapshot(conn: &rusqlite::Connection) -> Result<Snapshot> {
    let mut tasks = BTreeMap::new();
    let mut stmt = conn.prepare("SELECT id, parent_id, title, state, last_seq FROM tasks")?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, Option<String>>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, i64>(4)?,
        ))
    })?;
    for row in rows {
        let (id, p, t, s, seq) = row?;
        tasks.insert(id, (p, t, s, seq, Vec::new()));
    }
    let mut stmt =
        conn.prepare("SELECT task_id, depends_on FROM task_deps ORDER BY task_id, depends_on")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    for row in rows {
        let (t, d) = row?;
        if let Some(e) = tasks.get_mut(&t) {
            e.4.push(d);
        }
    }
    let mut approvals = BTreeMap::new();
    let mut stmt =
        conn.prepare("SELECT id, task_id, subject, status, decided_by FROM approvals")?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, Option<String>>(4)?,
        ))
    })?;
    for row in rows {
        let (id, t, s, st, d) = row?;
        approvals.insert(id, (t, s, st, d));
    }
    Ok((tasks, approvals))
}

fn principal_label(v: &serde_json::Value) -> Option<String> {
    serde_json::from_value::<Principal>(v.clone())
        .ok()
        .map(|p| p.label())
}

fn rebuild(store: &Store) -> Result<Snapshot> {
    let mut tasks: BTreeMap<String, TaskRow> = BTreeMap::new();
    let mut approvals: BTreeMap<i64, ApprovalRow> = BTreeMap::new();
    for e in store.events()? {
        let Some(task_id) = e.task_id.clone() else {
            continue;
        };
        let p = e.payload_value()?;
        match e.kind.as_str() {
            "task.created" => {
                let deps = p["depends_on"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|v| v.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default();
                tasks.insert(
                    task_id,
                    (
                        p["parent_id"].as_str().map(str::to_owned),
                        p["title"].as_str().unwrap_or_default().to_owned(),
                        TaskState::Created.as_str().to_owned(),
                        e.seq,
                        deps,
                    ),
                );
            }
            "task.transition" => {
                if let Some(t) = tasks.get_mut(&task_id) {
                    t.2 = p["to"].as_str().unwrap_or_default().to_owned();
                    t.3 = e.seq;
                }
            }
            "approval.requested" => {
                if let Some(id) = p["approval_id"].as_i64() {
                    approvals.insert(
                        id,
                        (
                            task_id,
                            p["subject"].as_str().unwrap_or_default().to_owned(),
                            "PENDING".into(),
                            None,
                        ),
                    );
                }
            }
            "approval.decided" => {
                if let Some(a) = p["approval_id"]
                    .as_i64()
                    .and_then(|id| approvals.get_mut(&id))
                {
                    a.2 = if p["granted"].as_bool() == Some(true) {
                        "GRANTED"
                    } else {
                        "DENIED"
                    }
                    .into();
                    a.3 = principal_label(&p["by"]);
                }
            }
            "approval.consumed" => {
                if let Some(a) = p["approval_id"]
                    .as_i64()
                    .and_then(|id| approvals.get_mut(&id))
                {
                    a.2 = "CONSUMED".into();
                }
            }
            "approval.cancelled" => {
                if let Some(a) = p["approval_id"]
                    .as_i64()
                    .and_then(|id| approvals.get_mut(&id))
                {
                    a.2 = "CANCELLED".into();
                }
            }
            _ => {}
        }
    }
    Ok((tasks, approvals))
}
