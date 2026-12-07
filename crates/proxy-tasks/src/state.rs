use std::fmt;

/// The 15 task states of the master plan (section 2.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TaskState {
    Created,
    Analyzing,
    Planning,
    AwaitingApproval,
    Ready,
    Running,
    Validating,
    Completed,
    CompletedWithWarnings,
    Blocked,
    NeedsReview,
    Failed,
    NotVerified,
    Cancelled,
    RecoveryRequired,
}

/// All states in declaration order.
pub const ALL_STATES: [TaskState; 15] = [
    TaskState::Created,
    TaskState::Analyzing,
    TaskState::Planning,
    TaskState::AwaitingApproval,
    TaskState::Ready,
    TaskState::Running,
    TaskState::Validating,
    TaskState::Completed,
    TaskState::CompletedWithWarnings,
    TaskState::Blocked,
    TaskState::NeedsReview,
    TaskState::Failed,
    TaskState::NotVerified,
    TaskState::Cancelled,
    TaskState::RecoveryRequired,
];

impl TaskState {
    pub fn as_str(self) -> &'static str {
        use TaskState::*;
        match self {
            Created => "CREATED",
            Analyzing => "ANALYZING",
            Planning => "PLANNING",
            AwaitingApproval => "AWAITING_APPROVAL",
            Ready => "READY",
            Running => "RUNNING",
            Validating => "VALIDATING",
            Completed => "COMPLETED",
            CompletedWithWarnings => "COMPLETED_WITH_WARNINGS",
            Blocked => "BLOCKED",
            NeedsReview => "NEEDS_REVIEW",
            Failed => "FAILED",
            NotVerified => "NOT_VERIFIED",
            Cancelled => "CANCELLED",
            RecoveryRequired => "RECOVERY_REQUIRED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        ALL_STATES.iter().copied().find(|st| st.as_str() == s)
    }

    /// Final states accept no further transition.
    pub fn is_final(self) -> bool {
        matches!(
            self,
            TaskState::Completed
                | TaskState::CompletedWithWarnings
                | TaskState::Failed
                | TaskState::Cancelled
        )
    }

    /// States that count as a successfully finished dependency.
    pub fn is_successful(self) -> bool {
        matches!(
            self,
            TaskState::Completed | TaskState::CompletedWithWarnings
        )
    }

    /// Allowed targets from this state. The single source of truth for the
    /// transition table (documented in `docs/TASK_STATES.md`).
    pub fn allowed_targets(self) -> &'static [TaskState] {
        use TaskState::*;
        match self {
            Created => &[Analyzing, Blocked, Cancelled],
            Analyzing => &[Planning, NeedsReview, Blocked, Failed, Cancelled],
            Planning => &[AwaitingApproval, NeedsReview, Blocked, Failed, Cancelled],
            AwaitingApproval => &[Ready, Planning, Blocked, Cancelled],
            Ready => &[Running, Blocked, Cancelled],
            Running => &[Validating, Blocked, Failed, Cancelled, RecoveryRequired],
            Validating => &[
                Completed,
                CompletedWithWarnings,
                NotVerified,
                NeedsReview,
                Running,
                Failed,
                Cancelled,
                RecoveryRequired,
            ],
            Blocked => &[Analyzing, Planning, Ready, Failed, Cancelled],
            NeedsReview => &[Planning, Ready, Validating, Failed, Cancelled],
            NotVerified => &[Validating, NeedsReview, Cancelled],
            RecoveryRequired => &[Ready, Validating, NeedsReview, Failed, Cancelled],
            Completed | CompletedWithWarnings | Failed | Cancelled => &[],
        }
    }

    pub fn can_transition_to(self, to: TaskState) -> bool {
        self.allowed_targets().contains(&to)
    }
}

impl fmt::Display for TaskState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}
