//! Lifecycle events, PHP Brain's `Workflows\Events\*` and `Actions\Events\*`.
//!
//! Every event is `#[event(at_dispatch)]`: listeners run as soon as the event is dispatched,
//! even inside the workflow's database transaction, as they do in PHP. With Laravel Rust's
//! default (listeners after commit), the `Error` events of a failing run would be discarded
//! by its rollback (ADR 0001).

use laravel::event::Event;
use uuid::Uuid;

/// A workflow started.
#[derive(Debug, Clone, Event)]
#[event(at_dispatch)]
pub struct WorkflowProcessing {
    /// The workflow's name.
    pub workflow: &'static str,
    /// This run's ID (UUID v7).
    pub run_id: Uuid,
    /// The run of the workflow this one is nested in, if any.
    pub parent_run_id: Option<Uuid>,
}

/// A workflow finished every step it ran, or was cancelled.
#[derive(Debug, Clone, Event)]
#[event(at_dispatch)]
pub struct WorkflowProcessed {
    /// The workflow's name.
    pub workflow: &'static str,
    /// This run's ID.
    pub run_id: Uuid,
}

/// A workflow run returned an error.
///
/// The event carries the error's HTTP status, never its message: messages can hold payload
/// values such as tokens or bound SQL values, and value-aware redaction is Phase 2's job
/// (ADR 0003, D8). The caller of `run` gets the original error.
#[derive(Debug, Clone, Event)]
#[event(at_dispatch)]
pub struct WorkflowError {
    /// The workflow's name.
    pub workflow: &'static str,
    /// This run's ID.
    pub run_id: Uuid,
    /// The error's HTTP status, such as `500`.
    pub status: u16,
    /// Whether the workflow's transaction had committed before the failure.
    ///
    /// `false`: a step or the `WorkflowProcessing` listener failed and nothing was kept. `true`:
    /// every step ran and the data stayed, but follow-up work failed — an `after_commit`
    /// callback (the error is a `laravel::db::AfterCommitError`) or a `WorkflowProcessed`
    /// listener. Don't retry a committed run. Inside an enclosing transaction (a parent workflow,
    /// or the caller's own `db::transaction`), "committed" means released into that transaction,
    /// which can still roll back.
    pub committed: bool,
}

macro_rules! action_events {
    ($($(#[$doc:meta])* $name:ident),* $(,)?) => {$(
        $(#[$doc])*
        #[derive(Debug, Clone, Event)]
        #[event(at_dispatch)]
        pub struct $name {
            /// The action's or nested workflow's name.
            pub action: &'static str,
            /// The workflow the step runs in, or `None` for a standalone action.
            pub workflow: Option<String>,
            /// That workflow's run ID.
            pub run_id: Option<Uuid>,
        }

        impl $name {
            /// The event for `action`, in the current run, if any.
            pub(crate) fn at(action: &'static str) -> Self {
                let run = crate::current_run();
                Self {
                    action,
                    workflow: run.as_ref().map(|run| run.workflow.clone()),
                    run_id: run.map(|run| run.run_id),
                }
            }
        }
    )*};
}

action_events! {
    /// An action is about to run.
    ActionProcessing,
    /// An action finished.
    ActionProcessed,
    /// A step's `run_if` returned `false`, so it didn't run.
    ActionSkipped,
    /// The workflow was cancelled before this step.
    ActionCancelled,
}

/// An action or nested workflow failed, or one of its event listeners did.
///
/// Like [`WorkflowError`], it carries the error's status, not its message.
#[derive(Debug, Clone, Event)]
#[event(at_dispatch)]
pub struct ActionError {
    /// The action's or nested workflow's name.
    pub action: &'static str,
    /// The workflow the step runs in, or `None` for a standalone action.
    pub workflow: Option<String>,
    /// That workflow's run ID.
    pub run_id: Option<Uuid>,
    /// The error's HTTP status, such as `500`.
    pub status: u16,
}

impl ActionError {
    pub(crate) fn at(action: &'static str, error: &laravel::Error) -> Self {
        let ActionSkipped {
            action,
            workflow,
            run_id,
        } = ActionSkipped::at(action);
        Self {
            action,
            workflow,
            run_id,
            status: error.status().as_u16(),
        }
    }
}
