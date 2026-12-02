//! Lifecycle events, PHP Brain's `Workflows\Events\*` and `Actions\Events\*`.
//!
//! Every event is `#[event(at_dispatch)]`: listeners run as soon as the event is dispatched,
//! even inside the workflow's database transaction, as they do in PHP. With Laravel Rust's
//! default (listeners after commit), the `Error` events of a failing run would be discarded
//! by its rollback (ADR 0001).
//!
//! Nothing in an event shows a secret (ADR 0002): action events carry the payload as a
//! redacted [`snapshot`](crate::Payload::snapshot), and error events carry the error's message
//! with every sensitive value of the payload replaced by `[redacted]`.

use laravel::event::Event;
use serde_json::Value;
use uuid::Uuid;

use crate::Payload;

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
/// The message is redacted with the payload's sensitive values (ADR 0002). The caller of `run`
/// gets the original, unredacted error.
#[derive(Debug, Clone, Event)]
#[event(at_dispatch)]
pub struct WorkflowError {
    /// The workflow's name.
    pub workflow: &'static str,
    /// This run's ID.
    pub run_id: Uuid,
    /// The error's HTTP status, such as `500`.
    pub status: u16,
    /// The error's message, with the payload's sensitive values replaced by `[redacted]`.
    pub message: String,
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
            /// The payload at that moment, with sensitive values shown as `[redacted]`.
            pub payload: Value,
        }

        impl $name {
            /// The event for `action` on `payload`, in the current run, if any.
            pub(crate) fn at<P: Payload>(action: &'static str, payload: &P) -> Self {
                let run = crate::current_run();
                Self {
                    action,
                    workflow: run.as_ref().map(|run| run.workflow.clone()),
                    run_id: run.map(|run| run.run_id),
                    payload: payload.snapshot(),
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
/// Like [`WorkflowError`], its message is redacted with the payload's sensitive values.
#[derive(Debug, Clone, Event)]
#[event(at_dispatch)]
pub struct ActionError {
    /// The action's or nested workflow's name.
    pub action: &'static str,
    /// The workflow the step runs in, or `None` for a standalone action.
    pub workflow: Option<String>,
    /// That workflow's run ID.
    pub run_id: Option<Uuid>,
    /// The payload at the failure, with sensitive values shown as `[redacted]`.
    pub payload: Value,
    /// The error's HTTP status, such as `500`.
    pub status: u16,
    /// The error's message, with the payload's sensitive values replaced by `[redacted]`.
    pub message: String,
}

impl ActionError {
    pub(crate) fn at<P: Payload>(
        action: &'static str,
        error: &laravel::Error,
        payload: &P,
        secrets: &crate::sensitive::Secrets,
    ) -> Self {
        let ActionSkipped {
            action,
            workflow,
            run_id,
            payload: snapshot,
        } = ActionSkipped::at(action, payload);
        Self {
            action,
            workflow,
            run_id,
            payload: snapshot,
            status: error.status().as_u16(),
            message: secrets.redact(&error.to_string()),
        }
    }
}
